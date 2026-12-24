//! Declaration builtins: `declare`/`typeset`, `local` (L6a-1, §5.1–§5.2).
//! `readonly`/`export` keep their pre-L6a-1 paths in `vm.rs` until L6a-1b
//! (follow-up patch under `tmp/readonly-export-followup.patch`); the
//! `declare -g` hidden-global update (V31) and the transactional
//! declaration caps (V33) are in `tmp/declare-g-caps-followup.patch`.
use super::array::MAX_SAFE_INT;
use super::xform::{quote_shell_word, quote_single};
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DeclKind {
    Declare,
    Typeset,
    Local,
}

impl DeclKind {
    pub(super) fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"declare" => Some(Self::Declare),
            b"typeset" => Some(Self::Typeset),
            b"local" => Some(Self::Local),
            _ => None,
        }
    }

    /// Prefix for invalid-identifier diagnostics (`declare` reports as `typeset`, §5.1.2).
    fn ident_prefix(self) -> &'static [u8] {
        match self {
            Self::Declare | Self::Typeset => b"typeset",
            Self::Local => b"local",
        }
    }

    pub(super) fn is_declare(self) -> bool {
        matches!(self, Self::Declare | Self::Typeset)
    }
}

#[derive(Clone, Copy)]
pub(super) struct DeclFlags {
    pub(super) set: u8,
    pub(super) clear: u8,
    /// `-a` seen.
    pub(super) indexed: bool,
    /// `-A` seen (declare/typeset only forces the kind).
    pub(super) assoc: bool,
    /// `+a`: array literals stay literal scalars (declare/typeset).
    pub(super) suppress_array: bool,
    /// `-g` seen (declare/typeset).
    pub(super) global: bool,
    /// A trailing `+x` clears EXPORTED and suppresses `set -a` for this command.
    pub(super) no_export: bool,
    /// Listing modes: `-p` (1) prints variables, `-f` (2) checks function existence,
    /// `-F` (3) prints function names. Precedence is `F` over `f` over `p`.
    pub(super) print: bool,
    pub(super) func: bool,
    pub(super) func_names: bool,
    /// Minus-form attribute letters seen (`r`/`x`/`n` filters of a `-p` listing);
    /// sticky across later plus forms.
    pub(super) seen: u8,
    /// First invalid option char as `(plus, char)` (declare/typeset).
    pub(super) err: Option<(bool, u8)>,
    /// A leading `--` was consumed: later words are operands, not options.
    pub(super) after_dd: bool,
}

impl DeclFlags {
    fn blank() -> Self {
        Self { set: 0, clear: 0, indexed: false, assoc: false, suppress_array: false, global: false, no_export: false, print: false, func: false, func_names: false, seen: 0, err: None, after_dd: false }
    }

    /// Listing mode: 3 (`-F`) over 2 (`-f`) over 1 (`-p`); 0 assigns.
    pub(super) fn print_mode(&self) -> u8 {
        if self.func_names { 3 } else if self.func { 2 } else if self.print { 1 } else { 0 }
    }

    pub(super) fn local_effective(&self, kind: DeclKind, call_depth: u64) -> bool {
        kind == DeclKind::Local || (kind.is_declare() && call_depth > 0 && !self.global)
    }
}

/// Element selector for `prev_elem`.
enum ElemKey<'a> {
    Zero,
    Idx(u64),
    Key(&'a [u8]),
}

fn is_flag_word(arg: &[u8]) -> bool {
    arg.len() >= 2 && matches!(arg[0], b'-' | b'+') && !arg.contains(&b'=')
}

/// Scans leading option words for `kind`; returns the flags and the operand index.
pub(super) fn parse_flag_words(kind: DeclKind, words: &[&[u8]]) -> (DeclFlags, usize) {
    let mut flags = DeclFlags::blank();
    let mut i = 0;
    while i < words.len() {
        let arg = words[i];
        match kind {
            DeclKind::Declare | DeclKind::Typeset => {
                if arg == b"--" {
                    flags.after_dd = true;
                    i += 1;
                    break;
                }
                if arg == b"-" || arg == b"+" {
                    i += 1;
                    continue;
                }
                if !is_flag_word(arg) {
                    break;
                }
                let plus = arg[0] == b'+';
                for &c in &arg[1..] {
                    match (plus, c) {
                        (false, b'a') => flags.indexed = true,
                        (true, b'a') => flags.suppress_array = true,
                        (false, b'A') => flags.assoc = true,
                        (false, b'i') => flags.set |= VarAttrs::INTEGER,
                        (true, b'i') => {}
                        (false, b'l') => { flags.set |= VarAttrs::LOWER; flags.set &= !VarAttrs::UPPER; flags.clear |= VarAttrs::UPPER; flags.clear &= !VarAttrs::LOWER; }
                        (false, b'u') => { flags.set |= VarAttrs::UPPER; flags.set &= !VarAttrs::LOWER; flags.clear |= VarAttrs::LOWER; flags.clear &= !VarAttrs::UPPER; }
                        (false, b'r') => { flags.set |= VarAttrs::READONLY; flags.seen |= VarAttrs::READONLY; }
                        (true, b'r') => {}
                        (false, b'x') => { flags.set |= VarAttrs::EXPORTED; flags.clear &= !VarAttrs::EXPORTED; flags.no_export = false; flags.seen |= VarAttrs::EXPORTED; }
                        (true, b'x') => { flags.clear |= VarAttrs::EXPORTED; flags.set &= !VarAttrs::EXPORTED; flags.no_export = true; }
                        (false, b'n') => { flags.set |= VarAttrs::NAMEREF; flags.clear &= !VarAttrs::NAMEREF; flags.seen |= VarAttrs::NAMEREF; }
                        (true, b'n') => { flags.clear |= VarAttrs::NAMEREF | VarAttrs::INERT_NAMEREF; flags.set &= !VarAttrs::NAMEREF; }
                        (false, b'p') => flags.print = true,
                        (false, b'f') => flags.func = true,
                        (true, b'f') => {}
                        (false, b'F') => flags.func_names = true,
                        (true, b'F') => {}
                        (false, b'g') => flags.global = true,
                        _ => { flags.err = Some((plus, c)); break; }
                    }
                }
                i += 1;
                if flags.err.is_some() {
                    break;
                }
            }
            DeclKind::Local => {
                if arg.len() < 2 || arg[0] != b'-' || arg.contains(&b'=') {
                    break;
                }
                for &c in &arg[1..] {
                    match c {
                        b'a' => flags.indexed = true,
                        b'n' => flags.set |= VarAttrs::NAMEREF,
                        _ => {}
                    }
                }
                i += 1;
            }
        }
    }
    (flags, i)
}

/// `declare -p` scalar quoting: `"..."` with `\\`, `\"`, `\$` and `` \` `` escapes,
/// or `$'...'` ANSI-C quoting when a control byte is present.
fn decl_quote(s: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    if !s.iter().any(|&b| b < 0x20 || b == 0x7f) {
        out.try_push(b'"')?;
        for &b in s {
            if matches!(b, b'\\' | b'"' | b'$' | b'`') {
                out.try_push(b'\\')?;
            }
            out.try_push(b)?;
        }
        return Ok(out.try_push(b'"')?);
    }
    out.try_extend_from_slice(b"$'")?;
    for &b in s {
        match b {
            7 => out.try_extend_from_slice(b"\\a")?,
            8 => out.try_extend_from_slice(b"\\b")?,
            b'\t' => out.try_extend_from_slice(b"\\t")?,
            b'\n' => out.try_extend_from_slice(b"\\n")?,
            0x0b => out.try_extend_from_slice(b"\\v")?,
            0x0c => out.try_extend_from_slice(b"\\f")?,
            b'\r' => out.try_extend_from_slice(b"\\r")?,
            0x1b => out.try_extend_from_slice(b"\\e")?,
            b'\'' => out.try_extend_from_slice(b"\\'")?,
            b'\\' => out.try_extend_from_slice(b"\\\\")?,
            b if b < 0x20 || b == 0x7f => out.try_extend_from_slice(&[b'\\', b'0' + (b >> 6), b'0' + ((b >> 3) & 7), b'0' + (b & 7)])?,
            b => out.try_push(b)?,
        }
    }
    Ok(out.try_push(b'\'')?)
}

fn valid_ref_target(s: &[u8]) -> bool {
    match split_sub(s) {
        Some((base, _)) => identifier(base),
        None => identifier(s),
    }
}

impl Fiber {
    /// Current element value for `key`, or empty when absent. With no array, `Zero`/`Idx(0)`
    /// fall back to the scalar env value; other selectors stay empty.
    fn prev_elem(&self, target: &[u8], key: ElemKey) -> Result<KBytes, Fail> {
        let arr = self.arrays.arrays.get(target);
        let num = match (&key, arr) {
            (ElemKey::Idx(i), Some(ShellArray::Assoc(_))) => Some(super::super::expand::number(*i as i64)),
            _ => None,
        };
        let found: Option<&[u8]> = match arr {
            Some(a @ ShellArray::Indexed(_)) => match key {
                ElemKey::Zero => a.get_indexed(0),
                ElemKey::Idx(i) => a.get_indexed(i),
                ElemKey::Key(_) => None,
            },
            Some(a @ ShellArray::Assoc(_)) => {
                let k: &[u8] = match key {
                    ElemKey::Zero => b"0",
                    ElemKey::Key(k) => k,
                    ElemKey::Idx(_) => num.as_ref().map_or(b"", |n| n.bytes()),
                };
                a.get_assoc(k)
            }
            None => match key {
                ElemKey::Zero | ElemKey::Idx(0) => self.env.get(target).map(|e| e.value.as_slice()),
                _ => None,
            },
        };
        Ok(match found {
            Some(v) => bytes_in(v, &self.live)?,
            None => KBytes::new_in(&self.live),
        })
    }

    /// Computes the stored value for `=`/`+=` (transform, optional integer sum, join, charge).
    /// `sum_int` sums integer appends; `charge_sub` selects the subscript
    /// charge (always, after the join) over the scalar append charge (before the extend).
    fn decl_final(&mut self, target: &[u8], prev: &[u8], rhs: &[u8], append: bool, rebinding_n: bool, sum_int: bool, charge_sub: bool) -> Result<KBytes, Fail> {
        if sum_int && append && !rebinding_n && self.arrays.has_attr(target, VarAttrs::INTEGER) {
            let a = self.eval_arith_str(prev).unwrap_or(0.0);
            let b = self.eval_arith_str(rhs).unwrap_or(0.0);
            return Ok(crate::num::f64_to_js_text(a + b, &self.live)?.into_bytes());
        }
        let transformed = if rebinding_n { bytes_in(rhs, &self.live)? } else { self.apply_var_attrs(target, bytes_in(rhs, &self.live)?)? };
        let final_val = if append {
            let mut joined = bytes_in(prev, &self.live)?;
            if !charge_sub {
                self.charge_work(1 + ((joined.len() + transformed.len()) / BYTE_CHUNK) as u64)?;
            }
            joined.try_extend_from_slice(&transformed)?;
            joined
        } else {
            transformed
        };
        if charge_sub {
            self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        }
        Ok(final_val)
    }

    /// Stores `val` as element `key`/`idx` of `target` through `prepare_array`, folding the
    /// ensure/set tails of the subscript and scalar-into-array paths. `mode` selects the env
    /// tail: 0 removes a scalar env entry left without an array, 1 promotes it to element 0,
    /// 2 always removes it, 3 leaves it. `key=None` keys an associative store by `idx`.
    #[inline(never)]
    fn store_elem(&mut self, target: &[u8], assoc: bool, key: Option<&[u8]>, idx: u64, val: &[u8], cap: u64, mode: u8) -> Result<(), Fail> {
        let had = self.arrays.arrays.contains_key(target);
        let mut promoted: Option<EnvValue> = None;
        if mode == 1 && !had {
            if let Some(pos) = self.env.position(target) {
                promoted = Some(self.env.remove_at(pos).1);
            }
        }
        self.prepare_array(target, assoc, false, promoted.as_ref().map(|e| e.value.as_slice()), cap)?;
        if (mode == 0 && !had) || mode == 2 {
            if let Some(pos) = self.env.position(target) {
                drop(self.env.remove_at(pos));
            }
        }
        match self.arrays.arrays.get_mut(target) {
            Some(arr) => match arr {
                ShellArray::Assoc(_) => {
                    let num;
                    let k: &[u8] = match key {
                        Some(k) => k,
                        None => {
                            num = super::super::expand::number(idx as i64);
                            num.bytes()
                        }
                    };
                    arr.set_assoc(k, val, false, cap, &self.live)
                }
                ShellArray::Indexed(_) => arr.set_indexed(idx, val, false, cap, &self.live),
            },
            None => Ok(()),
        }
    }

    /// Applies the flag attribute masks to `target`; returns the clear mask.
    fn apply_flag_attrs(&mut self, flags: &DeclFlags, target: &[u8]) -> Result<u8, Fail> {
        if flags.set != 0 {
            self.arrays.set_attr(target, flags.set, &self.live)?;
        }
        if flags.clear != 0 {
            self.arrays.clear_attr(target, flags.clear);
        }
        Ok(flags.clear)
    }

    fn exported_for(&self, flags: &DeclFlags, name: &[u8], prev_exported: bool) -> bool {
        (self.opts.allexport && !flags.no_export) || self.arrays.has_attr(name, VarAttrs::EXPORTED) || (prev_exported && flags.clear & VarAttrs::EXPORTED == 0)
    }

    /// Effective associative kind for a subscript operand (V36): `-A` on declare/typeset, or an
    /// existing associative target that a fresh local cell does not drop. Stable across
    /// `declare_local`, so callers may evaluate it before or after that call.
    fn assoc_eff_pre(&self, kind: DeclKind, flags: &DeclFlags, target: &[u8], local_eff: bool) -> bool {
        if kind.is_declare() && flags.assoc {
            return true;
        }
        if !self.arrays.is_assoc(target) {
            return false;
        }
        if !local_eff {
            return true;
        }
        self.innermost_has_cell(target)
    }

    /// Splits `name[sub]` into base and subscript; `None` for plain names.
    fn split_operand_sub(lhs: &[u8]) -> Option<(&[u8], &[u8])> {
        let open = lhs.iter().position(|&b| b == b'[')?;
        if lhs.last() != Some(&b']') {
            return None;
        }
        Some((&lhs[..open], &lhs[open + 1..lhs.len() - 1]))
    }

    /// Applies one scalar, subscript, or bare operand.
    #[inline(never)]
    pub(super) fn apply_operand(&mut self, kind: DeclKind, flags: &DeclFlags, item: &[u8]) -> Result<bool, Fail> {
        let (lhs, rhs, append) = match item.iter().position(|&b| b == b'=') {
            Some(p) if p > 0 && item[p - 1] == b'+' => (&item[..p - 1], Some(&item[p + 1..]), true),
            Some(p) => (&item[..p], Some(&item[p + 1..]), false),
            None => (item, None, false),
        };
        let sub = Self::split_operand_sub(lhs);
        let base = sub.map_or(lhs, |(b, _)| b);
        let invalid = match kind {
            DeclKind::Declare | DeclKind::Typeset if !identifier(base) => Some((&b"typeset"[..], lhs)),
            DeclKind::Local if !identifier(base) => Some((&b"local"[..], item)),
            _ => None,
        };
        if let Some((prefix, shown)) = invalid {
            self.ident_diag(prefix, shown)?;
            return Ok(false);
        }
        // Valueless subscript operands (`declare a[0]`) are not valid identifiers.
        if rhs.is_none() && sub.is_some() {
            let prefix: &[u8] = if kind == DeclKind::Local { b"local" } else { b"typeset" };
            self.ident_diag(prefix, lhs)?;
            return Ok(false);
        }
        let rebinding_n = flags.set & VarAttrs::NAMEREF != 0 && (kind.is_declare() || kind == DeclKind::Local);
        if rebinding_n {
            if let Some(t) = rhs.filter(|t| !t.is_empty()) {
                if !valid_ref_target(t) {
                    let prefix: &[u8] = if kind == DeclKind::Local { b"local" } else { b"declare" };
                    self.diag(&[prefix, b": `", t, b"': invalid variable name for name reference"], 1)?;
                    return Ok(false);
                }
            }
        }
        let pre_val: Option<KBytes> = self.env.get(base).map(|e| bytes_in(&e.value, &self.live)).transpose()?;
        let local_eff = flags.local_effective(kind, self.vm.call_depth);
        let rebinding = rebinding_n || (flags.clear & VarAttrs::NAMEREF != 0 && kind.is_declare());
        let target: KBytes = if rebinding {
            bytes_in(base, &self.live)?
        } else {
            let end = match self.ref_end(base)? {
                Some(e) => e,
                None => return Ok(false),
            };
            if end.as_slice() == base {
                if sub.is_none() && rhs.is_some() && self.arrays.has_attr(base, VarAttrs::NAMEREF) && !self.arrays.has_attr(base, VarAttrs::INERT_NAMEREF) {
                    if self.env.get(base).is_some_and(|e| e.value.is_empty()) {
                        let v = rhs.unwrap_or(b"");
                        if identifier(v) && (self.env.get(v).is_some() || self.arrays.arrays.contains_key(v)) {
                            let exported = self.exported_for(flags, base, false);
                            self.env.set(base, v, exported)?;
                        }
                        return Ok(false);
                    }
                }
                bytes_in(base, &self.live)?
            } else if split_sub(&end).is_some() {
                if rhs.is_some() {
                    return Ok(false);
                }
                bytes_in(base, &self.live)?
            } else {
                end
            }
        };
        // V36: associative declaration subscripts name a key (plain-assign path).
        let assoc_sub = sub.is_some() && rhs.is_some() && self.assoc_eff_pre(kind, flags, target.as_slice(), local_eff);
        let mut idx_opt: Option<u64> = None;
        if let (Some((_, raw_sub)), Some(_)) = (sub, rhs) {
            if !assoc_sub {
                match self.subscript_idx(lhs, raw_sub)? {
                    Some(v) => idx_opt = Some(v),
                    None => return Ok(false),
                }
            }
        }
        if rhs.is_some() {
            self.readonly_fail(target.as_slice())?;
        }
        if kind.is_declare() && flags.assoc {
            if let Some(ShellArray::Indexed(v)) = self.arrays.arrays.get(target.as_slice()) {
                if !v.is_empty() {
                    self.convert_diag(target.as_slice(), true)?;
                    return Ok(false);
                }
            }
        }
        if local_eff {
            self.declare_local(target.as_slice())?;
        }
        let clear_mask = self.apply_flag_attrs(flags, target.as_slice())?;
        if clear_mask & VarAttrs::EXPORTED != 0 {
            if let Some(pos) = self.env.position(target.as_slice()) {
                if let Some((_, e)) = self.env.entry(pos) {
                    let val = e.value.clone();
                    self.env.replace_at(pos, EnvValue { value: val, exported: false, materialized: core::cell::Cell::new(false) });
                }
            }
        }
        if rebinding_n {
            if rhs.is_some() {
                self.arrays.clear_attr(target.as_slice(), VarAttrs::INERT_NAMEREF);
            } else if let Some(v) = pre_val.as_deref() {
                if !v.is_empty() {
                    if valid_ref_target(v) {
                        self.arrays.clear_attr(target.as_slice(), VarAttrs::INERT_NAMEREF);
                    } else {
                        self.arrays.set_attr(target.as_slice(), VarAttrs::INERT_NAMEREF, &self.live)?;
                    }
                }
            }
        }
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let key = if assoc_sub { Some(self.text_key(sub.map_or(b"", |(_, s)| s))?) } else { None };
        let sub_args: Option<(ElemKey, Option<&[u8]>, u64, bool, u8)> = if let Some(key) = key.as_deref() {
            Some((ElemKey::Key(key), Some(key), 0, true, 0))
        } else {
            idx_opt.map(|idx| {
                let assoc = self.arrays.is_assoc(target.as_slice());
                (ElemKey::Idx(idx), None, idx, assoc, if assoc { 3 } else { 1 })
            })
        };
        if let (Some((sel, key, idx, assoc, mode)), Some(rhs_val)) = (sub_args, rhs) {
            let prev_at = self.prev_elem(target.as_slice(), sel)?;
            let final_val = self.decl_final(target.as_slice(), prev_at.as_slice(), rhs_val, append, false, true, true)?;
            self.store_elem(target.as_slice(), assoc, key, idx, final_val.as_slice(), cap, mode)?;
            self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
            return Ok(false);
        }
        if rhs.is_none() {
            self.decl_no_rhs(kind, flags, target.as_slice(), local_eff)?;
            return Ok(false);
        }
        let rhs_val = rhs.unwrap_or(b"");
        let prev0 = self.prev_elem(target.as_slice(), ElemKey::Zero)?;
        let final_val = self.decl_final(target.as_slice(), prev0.as_slice(), rhs_val, append, rebinding_n, true, false)?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        let prev_exported = self.env.get(target.as_slice()).is_some_and(|e| e.exported);
        let exported = self.exported_for(flags, target.as_slice(), prev_exported);
        if kind.is_declare() && flags.assoc && !rebinding {
            self.store_elem(target.as_slice(), true, None, 0, final_val.as_slice(), cap, 2)?;
        } else if rebinding_n {
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        } else if self.arrays.arrays.contains_key(target.as_slice()) {
            self.store_elem(target.as_slice(), self.arrays.is_assoc(target.as_slice()), None, 0, final_val.as_slice(), cap, 3)?;
        } else {
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
            if local_eff {
                self.mark_local_valued(target.as_slice());
            }
        }
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(false)
    }

    /// Cold arm of `apply_operand` for an operand without a value: every path
    /// ends the operand, so the caller only propagates errors.
    #[inline(never)]
    fn decl_no_rhs(&mut self, kind: DeclKind, flags: &DeclFlags, target: &[u8], local_eff: bool) -> Result<(), Fail> {
        if kind.is_declare() && flags.assoc {
            match self.arrays.arrays.get(target) {
                Some(ShellArray::Assoc(_)) => return Ok(()),
                Some(ShellArray::Indexed(_)) => {
                    self.arrays.arrays.remove(target);
                    self.arrays.ensure_assoc(target, &self.live)?;
                    return Ok(());
                }
                None => {
                    if let Some(pos) = self.env.position(target) {
                        drop(self.env.remove_at(pos));
                    }
                    self.arrays.ensure_assoc(target, &self.live)?;
                    return Ok(());
                }
            }
        }
        if self.arrays.arrays.contains_key(target) {
            return Ok(());
        }
        if flags.indexed {
            self.arrays.ensure_indexed(target, &self.live)?;
            return Ok(());
        }
        if local_eff {
            return Ok(());
        }
        if self.env.get(target).is_none() && flags.clear & !(VarAttrs::LOWER | VarAttrs::UPPER) == 0 {
            self.arrays.set_attr(target, VarAttrs::DECLARED, &self.live)?;
        }
        Ok(())
    }
}

impl Fiber {
    /// Validates an indexed declaration subscript; `None` skips the operand (diagnostic emitted
    /// for oversized subscripts, silent for negative values).
    fn subscript_idx(&mut self, lhs: &[u8], raw_sub: &[u8]) -> Result<Option<u64>, Fail> {
        let v: u64 = if !raw_sub.is_empty() && raw_sub.iter().all(|b| b.is_ascii_digit()) {
            let mut v: u64 = 0;
            for &b in raw_sub {
                v = v.saturating_mul(10).saturating_add(u64::from(b - b'0'));
            }
            v
        } else {
            let f = self.eval_arith_str(raw_sub)?;
            if f < 0.0 {
                return Ok(None);
            }
            if f > MAX_SAFE_INT as f64 { u64::MAX } else { f as u64 }
        };
        if v > MAX_SAFE_INT {
            let line = super::super::expand::number(i64::from(self.current_line.max(1)));
            self.diag(&[b"line ", line.bytes(), b": ", lhs, b": bad array subscript"], 1)?;
            return Ok(None);
        }
        Ok(Some(v))
    }

    /// Applies one `name=(...)` / `name+=(...)` operand (literal-assign builtin path).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_literal_operand(&mut self, kind: DeclKind, flags: &DeclFlags, ast: &Ast, name: &[u8], append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>]) -> Result<(), Fail> {
        let end = match self.ref_end(name)? {
            Some(e) => e,
            None => return Ok(()),
        };
        if end.as_slice() != name && split_sub(&end).is_some() {
            self.ident_diag(kind.ident_prefix(), name)?;
            return Ok(());
        }
        let target: KBytes = if end.as_slice() == name { bytes_in(name, &self.live)? } else { end };
        let existing_assoc = self.arrays.is_assoc(target.as_slice());
        let assoc_eff = if kind == DeclKind::Local { existing_assoc } else { flags.assoc || existing_assoc };
        let raw = kind == DeclKind::Local && !assoc_eff;
        if kind.is_declare() {
            match self.arrays.arrays.get(target.as_slice()) {
                Some(ShellArray::Indexed(v)) if flags.assoc && !v.is_empty() => {
                    self.convert_diag(target.as_slice(), true)?;
                    return Ok(());
                }
                Some(ShellArray::Assoc(_)) if !flags.assoc => {
                    self.convert_diag(target.as_slice(), false)?;
                    return Ok(());
                }
                _ => {}
            }
        }
        self.readonly_fail(target.as_slice())?;
        if flags.local_effective(kind, self.vm.call_depth) {
            self.declare_local(target.as_slice())?;
        }
        self.apply_flag_attrs(flags, target.as_slice())?;
        self.fill_literal(ast, target.as_slice(), assoc_eff, append, groups, pre, raw)?;
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(())
    }

}
impl Fiber {
    /// Shared option-error and outside-function checks for both dispatch paths; `true`: done.
    /// The invalid-option branch records exit 2 in `decl_exit` (the expanded path discards it).
    #[inline(never)]
    pub(super) fn decl_precheck(&mut self, kind: DeclKind, flags: &DeclFlags, decl_exit: &mut i32) -> Result<bool, Fail> {
        if let Some((plus, c)) = flags.err {
            let sign = if plus { b'+' } else { b'-' };
            let opt = [sign, c];
            self.diag(&[b"typeset: ", opt.as_slice(), b": invalid option"], 2)?;
            *decl_exit = 2;
            return Ok(true);
        }
        if kind == DeclKind::Local && self.vm.call_depth == 0 {
            self.diag(&[b"local: can only be used in a function"], 1)?;
            return Ok(true);
        }
        Ok(false)
    }

    /// Emits the not-a-valid-identifier diagnostic (`prefix` reports as the builtin).
    #[inline(never)]
    fn ident_diag(&mut self, prefix: &[u8], shown: &[u8]) -> Result<(), Fail> {
        self.diag(&[prefix, b": `", shown, b"': not a valid identifier"], 1)
    }

    /// Follows the nameref chain for `name`; `None` after emitting the circular diagnostic.
    #[inline(never)]
    pub(super) fn ref_end(&mut self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        match self.ref_chain(name)? {
            Some(e) => Ok(Some(e)),
            None => {
                self.diag(&[name, b": circular name reference"], 1)?;
                Ok(None)
            }
        }
    }

    /// Fatal readonly-assignment failure for `target`, if it is readonly.
    #[inline(never)]
    fn readonly_fail(&self, target: &[u8]) -> Result<(), Fail> {
        if self.is_readonly(target) {
            Err(Fail::Readonly(bytes_in(target, &self.live)?))
        } else {
            Ok(())
        }
    }

    /// Emits the indexed/associative conversion diagnostic for `target`.
    #[inline(never)]
    fn convert_diag(&mut self, target: &[u8], to_assoc: bool) -> Result<(), Fail> {
        let what: &[u8] = if to_assoc { b"cannot convert indexed to associative array" } else { b"cannot convert associative to indexed array" };
        self.diag(&[b"declare: ", target, b": ", what], 1)
    }

    /// Sorted candidate names of a listing: env scalars beside no array, plus every array.
    fn decl_candidates(&mut self) -> Result<KVec<KBytes>, Fail> {
        if self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        let mut names: KVec<KBytes> = KVec::new_in(&self.scratch);
        for (name, _) in self.env.iter() {
            if !self.arrays.arrays.contains_key(name.bytes()) {
                names.try_push(bytes_in(name.bytes(), &self.scratch)?)?;
            }
        }
        for name in self.arrays.arrays.keys() {
            names.try_push(bytes_in(name, &self.scratch)?)?;
        }
        self.charge_work(1 + (names.len() as u64 * (1 + u64::from((names.len().max(1) as u64).ilog2()))) / 16)?;
        Self::sort_kbytes(names.as_mut_slice());
        Ok(names)
    }

    fn print_bare_scalars(&mut self) -> Result<(), Fail> {
        let names = self.decl_candidates()?;
        for name in names.iter() {
            if self.arrays.arrays.contains_key(name.as_slice()) {
                continue;
            }
            let Some(entry) = self.env.get(name) else { continue };
            let mut line = bytes_in(name, &self.scratch)?;
            line.try_push(b'=')?;
            quote_shell_word(&entry.value, &mut line)?;
            self.write_parts(Chan::Stdout, &[&line, b"\n"])?;
        }
        Ok(())
    }

    fn print_array_kind(&mut self, assoc: bool) -> Result<(), Fail> {
        let names = self.decl_candidates()?;
        for name in names.iter() {
            let hit = match self.arrays.arrays.get(name.as_slice()) {
                Some(ShellArray::Assoc(_)) => assoc,
                Some(ShellArray::Indexed(_)) => !assoc,
                None => false,
            };
            if hit {
                if let Some(line) = self.fmt_decl(name)? {
                    self.write_parts(Chan::Stdout, &[&line, b"\n"])?;
                }
            }
        }
        Ok(())
    }

    /// `-p` no-operand filter: kind and seen minus-form attribute letters, all conjunctive.
    fn decl_passes(&self, flags: &DeclFlags, name: &[u8]) -> bool {
        if flags.indexed && !matches!(self.arrays.arrays.get(name), Some(ShellArray::Indexed(_))) {
            return false;
        }
        if flags.assoc && !matches!(self.arrays.arrays.get(name), Some(ShellArray::Assoc(_))) {
            return false;
        }
        if flags.seen & VarAttrs::READONLY != 0 && !self.is_readonly(name) {
            return false;
        }
        if flags.seen & VarAttrs::EXPORTED != 0 && !(self.env.get(name).is_some_and(|e| e.exported) || self.arrays.has_attr(name, VarAttrs::EXPORTED)) {
            return false;
        }
        if flags.seen & VarAttrs::NAMEREF != 0 && !self.arrays.has_attr(name, VarAttrs::NAMEREF) {
            return false;
        }
        true
    }

    fn print_filtered(&mut self, flags: &DeclFlags, names: &[KBytes]) -> Result<(), Fail> {
        for name in names {
            if self.decl_passes(flags, name.as_slice()) {
                if let Some(line) = self.fmt_decl(name)? {
                    self.write_parts(Chan::Stdout, &[&line, b"\n"])?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn listing_no_operands(&mut self, kind: DeclKind, flags: &DeclFlags) -> Result<(), Fail> {
        match kind {
            DeclKind::Local => {
                self.print_locals()?;
                self.last_exit = 0;
            }
            DeclKind::Declare | DeclKind::Typeset => {
                if flags.print_mode() != 0 {
                    self.exec_print(flags, &[])?;
                } else if flags.assoc {
                    self.print_array_kind(true)?;
                    self.last_exit = 0;
                } else if flags.indexed {
                    self.print_array_kind(false)?;
                    self.last_exit = 0;
                } else {
                    self.print_bare_scalars()?;
                    self.last_exit = 0;
                }
            }
        }
        Ok(())
    }

    /// Bare `export`/`readonly` listing: formatted env scalars with the builtin's attribute.
    pub(super) fn print_legacy_listing(&mut self, readonly: bool) -> Result<(), Fail> {
        let names = self.decl_candidates()?;
        for name in names.iter() {
            if self.arrays.arrays.contains_key(name.as_slice()) {
                continue;
            }
            let pass = if readonly {
                self.is_readonly(name)
            } else {
                self.env.get(name).is_some_and(|e| e.exported) || self.arrays.has_attr(name, VarAttrs::EXPORTED)
            };
            if pass {
                if let Some(line) = self.fmt_decl(name)? {
                    self.write_parts(Chan::Stdout, &[&line, b"\n"])?;
                }
            }
        }
        self.last_exit = 0;
        Ok(())
    }

    /// Sorted names of every defined function (shipped table plus bc2 definitions).
    fn func_names(&mut self) -> Result<KVec<KBytes>, Fail> {
        let mut names: KVec<KBytes> = KVec::new_in(&self.scratch);
        for name in self.vm.functions.keys() {
            names.try_push(bytes_in(name, &self.scratch)?)?;
        }
        #[cfg(feature = "bc2")]
        self.bc_fn_names(&mut names)?;
        self.charge_work(1 + (names.len() as u64 * (1 + u64::from((names.len().max(1) as u64).ilog2()))) / 16)?;
        Self::sort_kbytes(names.as_mut_slice());
        let mut uniq: KVec<KBytes> = KVec::new_in(&self.scratch);
        for name in names.iter() {
            if uniq.last().is_none_or(|last| last.as_slice() != name.as_slice()) {
                uniq.try_push(bytes_in(name, &self.scratch)?)?;
            }
        }
        Ok(uniq)
    }

    fn is_func(&self, name: &[u8]) -> bool {
        self.vm.functions.contains_key(name)
            || { #[cfg(feature = "bc2")] { self.bc_fn(name).is_some() } #[cfg(not(feature = "bc2"))] { false } }
    }

    /// Prints one `-p`/`-f`/`-F` operand; `true` when missing (the `-p` diagnostic is emitted here).
    pub(super) fn print_operand(&mut self, mode: u8, op: &[u8]) -> Result<bool, Fail> {
        match mode {
            3 => {
                if self.is_func(op) {
                    self.write_parts(Chan::Stdout, &[op, b"\n"])?;
                    Ok(false)
                } else {
                    Ok(true)
                }
            }
            2 => Ok(!self.is_func(op)),
            _ => match self.fmt_decl(op)? {
                Some(line) => {
                    self.write_parts(Chan::Stdout, &[&line, b"\n"])?;
                    Ok(false)
                }
                None => {
                    self.diag(&[b"declare: ", op, b": not found"], 1)?;
                    Ok(true)
                }
            },
        }
    }

    /// `declare -p`/`-f`/`-F` with already-expanded operands (empty: the full listing).
    pub(super) fn exec_print(&mut self, flags: &DeclFlags, operands: &[KBytes]) -> Result<(), Fail> {
        let mut mode = flags.print_mode();
        if operands.is_empty() {
            match mode {
                3 => {
                    for name in self.func_names()?.iter() {
                        self.write_parts(Chan::Stdout, &[b"declare -f ", name, b"\n"])?;
                    }
                }
                2 => {
                    for name in self.func_names()?.iter() {
                        self.write_parts(Chan::Stdout, &[name, b" ()\n{\n    # function body\n}\n"])?;
                    }
                }
                _ => {
                    let names = self.decl_candidates()?;
                    self.print_filtered(flags, &names)?;
                }
            }
            self.last_exit = 0;
            return Ok(());
        }
        // Trailing option words still parse as options (`declare -p x -i` ignores `-i`,
        // `-f`/`-F` switch the mode, an invalid letter aborts before printing), until a
        // `--` word: words after it are operand names.
        let mut after_dd = flags.after_dd;
        for op in operands.iter().skip(1) {
            let op = op.as_slice();
            if !after_dd && op == b"--" {
                after_dd = true;
            } else if !after_dd && is_flag_word(op) {
                let tf = parse_flag_words(DeclKind::Declare, &[op]).0;
                if let Some((plus, c)) = tf.err {
                    let sign = if plus { b'+' } else { b'-' };
                    self.diag(&[b"typeset: ", [sign, c].as_slice(), b": invalid option"], 2)?;
                    return Ok(());
                }
                if tf.func_names {
                    mode = 3;
                } else if tf.func && mode < 3 {
                    mode = 2;
                }
            }
        }
        let mut sticky = 0;
        let mut after_dd = flags.after_dd;
        for (idx, op) in operands.iter().enumerate() {
            if idx > 0 && !after_dd {
                if op.as_slice() == b"--" {
                    after_dd = true;
                    continue;
                }
                if is_flag_word(op.as_slice()) {
                    continue;
                }
            }
            self.last_exit = 0;
            if self.print_operand(mode, op.as_slice())? {
                sticky = 1;
            }
        }
        self.last_exit = sticky;
        Ok(())
    }

    fn run_decl_operands(&mut self, kind: DeclKind, flags: &DeclFlags, operands: &[KBytes]) -> Result<(), Fail> {
        let mut sticky = 0;
        for item in operands {
            if kind.is_declare() && item.as_slice() == b"--" {
                continue;
            }
            self.last_exit = 0;
            if self.apply_operand(kind, flags, item.as_slice())? {
                sticky = 1;
                break;
            }
            if self.last_exit != 0 {
                sticky = self.last_exit;
            }
        }
        self.last_exit = sticky;
        Ok(())
    }

    /// True when the nearest visible function-frame cell for `name` is active (not a
    /// retired tombstone): a declared-unset local prints `declare -- name`, while a
    /// retired cell reveals the binding beneath it instead (case `l6a/13`).
    fn has_active_local_cell(&self, name: &[u8]) -> bool {
        for f in self.vm.frames.iter().rev() {
            match f {
                Frame::Func(fr) => {
                    if let Some(c) = fr.cells.get(name) {
                        return !c.fully_unset;
                    }
                }
                _ if matches!(f, Frame::ScriptEnd(_) | Frame::Nested { .. }) => return false,
                _ => {}
            }
        }
        false
    }

    /// Formatted `declare ...` line for `name` without newline; `None` when unset and not declared.
    fn fmt_decl(&mut self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        if name == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        let mut line = KBytes::new_in(&self.live);
        if let Some(arr) = self.arrays.arrays.get(name) {
            let flag: u8 = match arr {
                ShellArray::Indexed(_) => b'a',
                ShellArray::Assoc(_) => b'A',
            };
            line.try_extend_from_slice(b"declare -")?;
            line.try_push(flag)?;
            line.try_push(b' ')?;
            line.try_extend_from_slice(name)?;
            line.try_extend_from_slice(b"=(")?;
            match arr {
                ShellArray::Indexed(v) => {
                    for (i, (idx, val)) in v.iter().enumerate() {
                        if i > 0 {
                            line.try_push(b' ')?;
                        }
                        line.try_push(b'[')?;
                        line.try_extend_from_slice(super::super::expand::number(*idx as i64).bytes())?;
                        line.try_extend_from_slice(b"]=")?;
                        decl_quote(val, &mut line)?;
                    }
                }
                ShellArray::Assoc(v) => {
                    for (i, (key, val)) in v.iter().enumerate() {
                        if i > 0 {
                            line.try_push(b' ')?;
                        }
                        line.try_push(b'[')?;
                        quote_single(key, &mut line)?;
                        line.try_extend_from_slice(b"]=")?;
                        quote_shell_word(val, &mut line)?;
                    }
                }
            }
            line.try_push(b')')?;
            self.charge_work(1 + (line.len() / BYTE_CHUNK) as u64)?;
            return Ok(Some(line));
        }
        let scalar = self.env.get(name).map(|e| bytes_in(&e.value, &self.live)).transpose()?;
        let declared = scalar.is_none() && (self.has_active_local_cell(name) || (self.arrays.has_attr(name, VarAttrs::DECLARED) && !self.arrays.has_attr(name, VarAttrs::NAMEREF)));
        if scalar.is_none() && !declared {
            return Ok(None);
        }
        let letters = self.decl_letters(name)?;
        line.try_extend_from_slice(b"declare -")?;
        if letters.is_empty() {
            line.try_push(b'-')?;
        } else {
            line.try_extend_from_slice(&letters)?;
        }
        line.try_push(b' ')?;
        line.try_extend_from_slice(name)?;
        if let Some(val) = &scalar {
            line.try_push(b'=')?;
            decl_quote(val, &mut line)?;
        }
        self.charge_work(1 + (line.len() / BYTE_CHUNK) as u64)?;
        Ok(Some(line))
    }

    /// Scalar attribute letters: namerefs print only `n` (plus `r`/`x`); others `i`, `l`, `r`, `u`, `x`.
    fn decl_letters(&self, name: &[u8]) -> Result<KBytes, Fail> {
        let mut letters = KBytes::new_in(&self.live);
        let flags = self.arrays.attrs.get(name).map_or(0, |a| a.0);
        let ro = self.is_readonly(name);
        if flags & VarAttrs::NAMEREF != 0 {
            letters.try_push(b'n')?;
            if ro {
                letters.try_push(b'r')?;
            }
        } else {
            if flags & VarAttrs::INTEGER != 0 {
                letters.try_push(b'i')?;
            }
            if flags & VarAttrs::LOWER != 0 {
                letters.try_push(b'l')?;
            }
            if ro {
                letters.try_push(b'r')?;
            }
            if flags & VarAttrs::UPPER != 0 {
                letters.try_push(b'u')?;
            }
        }
        if self.env.get(name).is_some_and(|e| e.exported) || flags & VarAttrs::EXPORTED != 0 {
            letters.try_push(b'x')?;
        }
        Ok(letters)
    }

    /// Entry point for the already-expanded dispatch path (`try_shell_builtin`).
    #[inline(never)]
    pub(super) fn exec_decl_cmd(&mut self, builtin: &[u8], args: &[KBytes]) -> Result<(), Fail> {
        let Some(kind) = DeclKind::from_name(builtin) else {
            self.last_exit = 0;
            return Ok(());
        };
        let mut words: KVec<&[u8]> = KVec::new_in(&self.scratch);
        for a in args {
            words.try_push(a.as_slice())?;
        }
        let (flags, start) = parse_flag_words(kind, words.as_slice());
        let mut discard_exit = 0;
        if self.decl_precheck(kind, &flags, &mut discard_exit)? {
            return Ok(());
        }
        let operands = &args[start..];
        if flags.print_mode() != 0 {
            return self.exec_print(&flags, operands);
        }
        if operands.is_empty() {
            return self.listing_no_operands(kind, &flags);
        }
        self.run_decl_operands(kind, &flags, operands)
    }
}



