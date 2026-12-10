//! String operators of parameter expansion: pattern removal and replacement, case
//! modification, and the `@` transformations including `@P` prompt escapes (L4-2).
use super::array::{ShellArray, VarAttrs};
use super::expand::BYTE_CHUNK;
use super::param::{split_sub, target, PVal, Target};
use super::syntax::{identifier, utf16_len, CaseDir, RemovalSide, ReplaceAnchor};
use super::{Fail, Fiber};
use crate::glob::{replace_glob, strip_prefix, strip_suffix, CompiledGlob, GlobError, GlobOptions, GlobReplaceMode};
use crate::limits::{I_CALL_DEPTH, I_STRING_LENGTH, I_WORK_UNITS};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

/// Unicode scalar count; each byte of an invalid sequence counts as one.
pub(super) fn char_count(s: &[u8]) -> usize {
    s.utf8_chunks().map(|c| c.valid().chars().count() + c.invalid().len()).sum()
}

/// The bytes of scalars `start..end` (same counting as `char_count`).
pub(super) fn char_slice(s: &[u8], start: usize, end: usize) -> &[u8] {
    let (mut k, mut pos, mut from, mut to) = (0, 0, s.len(), s.len());
    for chunk in s.utf8_chunks() {
        let widths = chunk.valid().chars().map(char::len_utf8).chain(chunk.invalid().iter().map(|_| 1));
        for w in widths {
            if k == start {
                from = pos;
            }
            if k == end {
                to = pos;
            }
            k += 1;
            pos += w;
        }
    }
    if end < k { &s[from.min(to)..to] } else { &s[from..] }
}

fn push_char(out: &mut KBytes, c: char) -> Result<(), Fail> {
    let mut b = [0u8; 4];
    Ok(out.try_extend_from_slice(c.encode_utf8(&mut b).as_bytes())?)
}

impl Fiber {
    fn glob_opts(&self) -> GlobOptions {
        let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
        GlobOptions { extglob: self.shopt.extglob, nocase: false, pathname: false, dotglob: true, max_extglob_depth: depth }
    }

    fn glob_work(&self) -> impl FnMut(u64) -> Result<(), ()> + '_ {
        let cap = self.shell.lim.vals[I_WORK_UNITS];
        move |u| {
            let next = self.work.get().checked_add(u).filter(|&n| n <= cap).ok_or(())?;
            self.work.set(next);
            Ok(())
        }
    }

    fn checked(&self, out: KBytes) -> Result<KBytes, Fail> {
        if utf16_len(&out) > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        Ok(out)
    }

    /// Compiles a case-modification pattern; `None` for an invalid one (matches nothing, V10).
    pub(super) fn compile_glob(&self, pat: &[u8]) -> Result<Option<CompiledGlob>, Fail> {
        match CompiledGlob::compile(pat, self.glob_opts(), &self.scratch) {
            Ok(g) => Ok(Some(g)),
            Err(GlobError::Mem(e)) => Err(e.into()),
            Err(_) => Ok(None),
        }
    }

    /// `${v#pat}`, `${v##pat}`, `${v%pat}` and `${v%%pat}`.
    pub(super) fn strip(&mut self, v: &[u8], pat: &[u8], side: RemovalSide, greedy: bool) -> Result<KBytes, Fail> {
        let opts = self.glob_opts();
        let mut work = self.glob_work();
        let r = match side {
            RemovalSide::Prefix => strip_prefix(v, pat, greedy, opts, &self.scratch, &mut work).map(|o| o.map(|e| &v[e..])),
            RemovalSide::Suffix => strip_suffix(v, pat, greedy, opts, &self.scratch, &mut work).map(|o| o.map(|s| &v[..s])),
        };
        let kept = match r {
            Ok(o) => o.unwrap_or(v),
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(GlobError::FuelExhausted) => return Err(Fail::Work),
            Err(_) => v,
        };
        Ok(bytes_in(kept, &self.live)?)
    }

    /// `${v/pat/rep}`, `${v//pat/rep}`, `${v/#pat/rep}` and `${v/%pat/rep}`.
    pub(super) fn replace(&mut self, v: &[u8], pat: &[u8], rep: &[u8], all: bool, anchor: Option<ReplaceAnchor>) -> Result<KBytes, Fail> {
        if pat.is_empty() {
            let pieces: [&[u8]; 2] = match anchor {
                Some(ReplaceAnchor::Start) if !all => [rep, v],
                Some(ReplaceAnchor::End) if !all => [v, rep],
                _ => [v, b""],
            };
            return self.checked(self.joined(&pieces)?);
        }
        let mode = match (all, anchor) {
            (true, _) => GlobReplaceMode::All,
            (false, Some(ReplaceAnchor::Start)) => GlobReplaceMode::AnchorHead,
            (false, Some(ReplaceAnchor::End)) => GlobReplaceMode::AnchorTail,
            (false, None) => GlobReplaceMode::First,
        };
        let opts = self.glob_opts();
        let mut work = self.glob_work();
        let out = match replace_glob(v, pat, rep, mode, opts, &self.scratch, &mut work) {
            Ok(out) => bytes_in(&out, &self.live)?,
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(GlobError::FuelExhausted) => return Err(Fail::Work),
            Err(_) => bytes_in(v, &self.live)?,
        };
        self.checked(out)
    }

    /// `^`, `^^`, `,`, `,,`, `~`, `~~` (`V12` toggles like GNU bash). `glob`: `None` without a
    /// pattern, `Some(None)` for an invalid pattern that matches nothing.
    pub(super) fn case_mod(&mut self, v: &[u8], dir: CaseDir, all: bool, glob: Option<Option<&CompiledGlob>>) -> Result<KBytes, Fail> {
        let first_only = !all && (glob.is_none() || dir == CaseDir::Toggle);
        let mut out = KBytes::with_capacity_in(v.len(), &self.live)?;
        let mut done = false;
        let mut k = 0;
        for chunk in v.utf8_chunks() {
            for c in chunk.valid().chars() {
                let mut buf = [0u8; 4];
                let hit = !done
                    && !(first_only && k > 0)
                    && match glob {
                        None => true,
                        Some(None) => false,
                        Some(Some(g)) => {
                            let mut work = self.glob_work();
                            match g.is_match(c.encode_utf8(&mut buf).as_bytes(), &self.scratch, &mut work) {
                                Ok(m) => m,
                                Err(GlobError::Mem(e)) => return Err(e.into()),
                                Err(GlobError::FuelExhausted) => return Err(Fail::Work),
                                Err(_) => false,
                            }
                        }
                    };
                k += 1;
                if !hit {
                    push_char(&mut out, c)?;
                    continue;
                }
                done = !all;
                match dir {
                    CaseDir::Upper => c.to_uppercase().try_for_each(|u| push_char(&mut out, u))?,
                    CaseDir::Lower => c.to_lowercase().try_for_each(|u| push_char(&mut out, u))?,
                    CaseDir::Toggle if c.is_uppercase() => c.to_lowercase().try_for_each(|u| push_char(&mut out, u))?,
                    CaseDir::Toggle if c.is_lowercase() => c.to_uppercase().try_for_each(|u| push_char(&mut out, u))?,
                    CaseDir::Toggle => push_char(&mut out, c)?,
                }
            }
            k += chunk.invalid().len();
            out.try_extend_from_slice(chunk.invalid())?;
        }
        self.charge_work(1 + v.len() as u64 / 64)?;
        self.checked(out)
    }
}

fn ctrl(b: u8) -> bool {
    b < 0x20 || b == 0x7f
}

fn octal(out: &mut KBytes, b: u8) -> Result<(), Fail> {
    Ok(out.try_extend_from_slice(&[b'\\', b'0' + (b >> 6), b'0' + ((b >> 3) & 7), b'0' + (b & 7)])?)
}

/// `@Q`: `'...'`, or `$'...'` with `\'` and octal control bytes when needed.
pub(super) fn quote_value(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if s.is_empty() {
        return Ok(out.try_extend_from_slice(b"''")?);
    }
    if !s.iter().any(|&b| b == b'\'' || ctrl(b)) {
        out.try_push(b'\'')?;
        out.try_extend_from_slice(s)?;
        return Ok(out.try_push(b'\'')?);
    }
    out.try_extend_from_slice(b"$'")?;
    for &b in s {
        match b {
            b'\'' => out.try_extend_from_slice(b"\\'")?,
            b'\\' => out.try_extend_from_slice(b"\\\\")?,
            b'\n' => out.try_extend_from_slice(b"\\n")?,
            b'\r' => out.try_extend_from_slice(b"\\r")?,
            b'\t' => out.try_extend_from_slice(b"\\t")?,
            b if ctrl(b) => octal(out, b)?,
            b => out.try_push(b)?,
        }
    }
    Ok(out.try_push(b'\'')?)
}

/// GNU bash `@K` quoting of one key or value (`V14`).
fn quote_kv(s: &[u8], key: bool, out: &mut KBytes) -> Result<(), Fail> {
    if s.iter().any(|&b| ctrl(b)) {
        out.try_extend_from_slice(b"$'")?;
        for &b in s {
            let esc = match b {
                b'\'' => b'\'',
                b'\\' => b'\\',
                7 => b'a',
                8 => b'b',
                0x1b => b'E',
                0x0c => b'f',
                b'\n' => b'n',
                b'\r' => b'r',
                b'\t' => b't',
                0x0b => b'v',
                b if ctrl(b) => {
                    octal(out, b)?;
                    continue;
                }
                b => {
                    out.try_push(b)?;
                    continue;
                }
            };
            out.try_extend_from_slice(&[b'\\', esc])?;
        }
        return Ok(out.try_push(b'\'')?);
    }
    let meta = s.is_empty() || s == b"@" || s.iter().any(|b| b" \t\n|&;()<>'\"\\$`*?[]#~=%{}".contains(b));
    if key && !meta {
        return Ok(out.try_extend_from_slice(s)?);
    }
    out.try_push(b'"')?;
    for &b in s {
        if matches!(b, b'"' | b'\\' | b'$' | b'`') {
            out.try_push(b'\\')?;
        }
        out.try_push(b)?;
    }
    Ok(out.try_push(b'"')?)
}

/// True when any byte needs ANSI-C quoting (L6a §5.0).
pub(super) fn has_ctrl(s: &[u8]) -> bool {
    s.iter().any(|&b| ctrl(b))
}

/// `$'...'` with named escapes for the usual controls and octal for the rest.
pub(super) fn ansi_c_value(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    out.try_extend_from_slice(b"$'")?;
    for &b in s {
        let escaped = match b {
            7 => Some(b'a'),
            8 => Some(b'b'),
            b'\t' => Some(b't'),
            b'\n' => Some(b'n'),
            0x0b => Some(b'v'),
            0x0c => Some(b'f'),
            b'\r' => Some(b'r'),
            0x1b => Some(b'E'),
            b'\'' => Some(b'\''),
            b'\\' => Some(b'\\'),
            b if ctrl(b) => {
                octal(out, b)?;
                continue;
            }
            b => {
                out.try_push(b)?;
                continue;
            }
        };
        out.try_extend_from_slice(&[b'\\', escaped.unwrap_or(b'?')])?;
    }
    Ok(out.try_push(b'\'')?)
}

/// Double-quoted declaration value: ANSI-C form when a control byte is present (L6a §5.0).
pub(super) fn dq_value(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if has_ctrl(s) {
        return ansi_c_value(s, out);
    }
    out.try_push(b'"')?;
    for &b in s {
        if matches!(b, b'\\' | b'"' | b'$' | b'`') {
            out.try_push(b'\\')?;
        }
        out.try_push(b)?;
    }
    Ok(out.try_push(b'"')?)
}

/// Bare-word declaration value: ANSI-C form for controls, raw for the safe set, else single-quoted.
pub(super) fn shell_word_value(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if has_ctrl(s) {
        return ansi_c_value(s, out);
    }
    let safe = |b: u8| b.is_ascii_alphanumeric() || b"_/.:-@%+,=".contains(&b);
    if !s.is_empty() && s.iter().all(|&b| safe(b)) {
        return Ok(out.try_extend_from_slice(s)?);
    }
    out.try_push(b'\'')?;
    for &b in s {
        if b == b'\'' {
            out.try_extend_from_slice(b"'\\''")?;
        } else {
            out.try_push(b)?;
        }
    }
    Ok(out.try_push(b'\'')?)
}

/// Associative key in declaration listings: always single-quoted form (L6a §5.0).
pub(super) fn assoc_key_value(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if has_ctrl(s) {
        return ansi_c_value(s, out);
    }
    out.try_push(b'\'')?;
    for &b in s {
        if b == b'\'' {
            out.try_extend_from_slice(b"'\\''")?;
        } else {
            out.try_push(b)?;
        }
    }
    Ok(out.try_push(b'\'')?)
}

/// `@E`: backslash escapes of `$'...'` strings (unknown escapes stay as written).
fn unescape(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    let mut i = 0;
    while i < s.len() {
        let rep = match (s[i], s.get(i + 1)) {
            (b'\\', Some(&c)) => match c {
                b'a' => Some(7),
                b'b' => Some(8),
                b'e' => Some(0x1b),
                b'f' => Some(0x0c),
                b'n' => Some(b'\n'),
                b'r' => Some(b'\r'),
                b't' => Some(b'\t'),
                b'v' => Some(0x0b),
                b'\\' | b'\'' | b'"' | b'?' => Some(c),
                _ => None,
            },
            _ => None,
        };
        match rep {
            Some(b) => {
                out.try_push(b)?;
                i += 2;
            }
            None => {
                out.try_push(s[i])?;
                i += 1;
            }
        }
    }
    Ok(())
}

impl Fiber {
    /// `@Q`, `@E`, `@P`, `@A`, `@K`, `@k`, `@a`, `@u`, `@U` and `@L`.
    pub(super) fn transform(&mut self, name: &[u8], op: u8) -> Result<PVal, Fail> {
        let name = self.deref_name(name)?;
        let list = target(&name);
        let base = match list {
            Target::Arr(b, _) => b,
            _ => split_sub(&name).map_or(&name[..], |(b, _)| b),
        };
        if base == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        if let (b'K' | b'k', Target::Arr(_, star), true) = (op, &list, self.arrays.arrays.contains_key(base)) {
            return self.kv_transform(base, op == b'k', *star);
        }
        let is_list = !matches!(list, Target::Other);
        let unset = !is_list && self.scalar(&name)?.is_none();
        if op == b'a' {
            let letters = self.attr_letters(base)?;
            return Ok(match list {
                // An array named without a subscript has attributes even without element 0.
                Target::Other if unset && !(name.as_slice() == base && self.arrays.arrays.contains_key(base)) => {
                    PVal::Str(KBytes::new_in(&self.live))
                }
                Target::Other => PVal::Str(letters),
                _ => {
                    let PVal::List(mut items, star) = self.pval(&name, false)? else { unreachable!("list target") };
                    for item in items.as_mut_slice() {
                        *item = bytes_in(&letters, &self.live)?;
                    }
                    PVal::List(items, star)
                }
            });
        }
        let v = self.pval(&name, true)?;
        if unset && matches!(op, b'Q' | b'K' | b'k' | b'A') {
            return Ok(PVal::Str(KBytes::new_in(&self.live)));
        }
        match op {
            b'E' | b'A' if is_list => Ok(v),
            b'Q' | b'K' | b'k' => self.map_val(v, |f, s| {
                f.charge_work(1 + (s.len() / BYTE_CHUNK) as u64)?;
                let mut out = KBytes::new_in(&f.live);
                quote_value(s, &mut out)?;
                f.checked(out)
            }),
            b'E' => self.map_val(v, |f, s| {
                f.charge_work(1 + (s.len() / BYTE_CHUNK) as u64)?;
                let mut out = KBytes::new_in(&f.live);
                unescape(s, &mut out)?;
                Ok(out)
            }),
            b'A' => self.map_val(v, |f, s| {
                let mut out = f.joined(&[&name, b"="])?;
                quote_value(s, &mut out)?;
                f.checked(out)
            }),
            b'P' => self.map_val(v, |f, s| f.prompt(s)),
            b'u' => self.map_val(v, |f, s| f.case_mod(s, CaseDir::Upper, false, None)),
            b'U' => self.map_val(v, |f, s| f.case_mod(s, CaseDir::Upper, true, None)),
            b'L' => self.map_val(v, |f, s| f.case_mod(s, CaseDir::Lower, true, None)),
            _ => Ok(v),
        }
    }

    /// `@a` letters in order `a`, `A`, `i`, `n`, `r`, `x`.
    fn attr_letters(&self, base: &[u8]) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(&self.live);
        if !identifier(base) {
            return Ok(out);
        }
        match self.arrays.arrays.get(base) {
            Some(ShellArray::Indexed(_)) => out.try_push(b'a')?,
            Some(ShellArray::Assoc(_)) => out.try_push(b'A')?,
            None => {}
        }
        let flags = self.arrays.attrs.get(base).map_or(0, |a| a.0);
        let exported = self.env.get(base).is_some_and(|e| e.exported) || flags & VarAttrs::EXPORTED != 0;
        for (on, l) in [(flags & VarAttrs::INTEGER != 0, b'i'), (flags & VarAttrs::NAMEREF != 0, b'n'), (flags & VarAttrs::READONLY != 0, b'r'), (exported, b'x')] {
            if on {
                out.try_push(l)?;
            }
        }
        Ok(out)
    }

    /// Array `@K` (one `key "value"` string) and `@k` (alternating key and value words), `V14`.
    fn kv_transform(&mut self, base: &[u8], words: bool, star: bool) -> Result<PVal, Fail> {
        let mut keys = KVec::new_in(&self.live);
        let mut vals = KVec::new_in(&self.live);
        match self.arrays.arrays.get(base) {
            Some(ShellArray::Indexed(v)) => {
                for (i, x) in v.iter() {
                    keys.try_push(bytes_in(super::expand::number(*i as i64).bytes(), &self.live)?)?;
                    vals.try_push(bytes_in(x, &self.live)?)?;
                }
            }
            Some(ShellArray::Assoc(v)) => {
                for (k, x) in v.iter() {
                    keys.try_push(bytes_in(k, &self.live)?)?;
                    vals.try_push(bytes_in(x, &self.live)?)?;
                }
            }
            None => {}
        }
        if words {
            if keys.len() as u64 * 2 > self.shell.lim.vals[crate::limits::I_ARRAY_ELEMENTS] {
                return Err(Fail::Elements);
            }
            let mut out = KVec::with_capacity_in(keys.len() * 2, &self.live)?;
            for (k, v) in keys.as_mut_slice().iter_mut().zip(vals.as_mut_slice()) {
                out.try_push(core::mem::replace(k, KBytes::new_in(&self.live)))?;
                out.try_push(core::mem::replace(v, KBytes::new_in(&self.live)))?;
            }
            return Ok(PVal::List(out, star));
        }
        if keys.is_empty() {
            return Ok(PVal::List(keys, star));
        }
        let mut out = KBytes::new_in(&self.live);
        for (i, (k, v)) in keys.iter().zip(vals.iter()).enumerate() {
            if i > 0 {
                out.try_push(b' ')?;
            }
            quote_kv(k, true, &mut out)?;
            out.try_push(b' ')?;
            quote_kv(v, false, &mut out)?;
            self.charge_work(1 + (k.len() + v.len()) as u64 / 64)?;
        }
        Ok(PVal::Str(self.checked(out)?))
    }
}
