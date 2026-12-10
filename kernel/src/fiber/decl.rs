//! Declaration builtins: `declare`/`typeset`, `local` (L6a-1, §5.1–§5.2).
//! `readonly`/`export` keep their pre-L6a-1 paths in `vm.rs` until L6a-1b
//! (follow-up patch under `tmp/readonly-export-followup.patch`); the
//! `declare -g` hidden-global update (V31) and the transactional
//! declaration caps (V33) are in `tmp/declare-g-caps-followup.patch`.
use super::array::MAX_SAFE_INT;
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
    /// First invalid option char as `(plus, char)` (declare/typeset).
    pub(super) err: Option<(bool, u8)>,
}

impl DeclFlags {
    fn blank() -> Self {
        Self { set: 0, clear: 0, indexed: false, assoc: false, suppress_array: false, global: false, no_export: false, err: None }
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
                        (false, b'r') => flags.set |= VarAttrs::READONLY,
                        (true, b'r') => {}
                        (false, b'x') => { flags.set |= VarAttrs::EXPORTED; flags.clear &= !VarAttrs::EXPORTED; flags.no_export = false; }
                        (true, b'x') => { flags.clear |= VarAttrs::EXPORTED; flags.set &= !VarAttrs::EXPORTED; flags.no_export = true; }
                        (false, b'n') => { flags.set |= VarAttrs::NAMEREF; flags.clear &= !VarAttrs::NAMEREF; }
                        (true, b'n') => { flags.clear |= VarAttrs::NAMEREF | VarAttrs::INERT_NAMEREF; flags.set &= !VarAttrs::NAMEREF; }
                        // `-p` listing formatters deferred to L6a-1b (V37): reject as unknown.
                        (false, b'p') => { flags.err = Some((false, b'p')); break; }
                        // `-f`/`-F` listing formatters deferred to L6a-1b (V35): reject as unknown, no side effects.
                        (false, b'f') => { flags.err = Some((false, b'f')); break; }
                        (true, b'f') => {}
                        (false, b'F') => { flags.err = Some((false, b'F')); break; }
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
    /// `sum_int` (scalar path only) sums integer appends; `charge_sub` selects the subscript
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
        match kind {
            DeclKind::Declare | DeclKind::Typeset if !identifier(base) => {
                self.diag(&[b"typeset: `", lhs, b"': not a valid identifier"], 1)?;
                return Ok(false);
            }
            DeclKind::Local if !identifier(base) => {
                self.diag(&[b"local: `", item, b"': not a valid identifier"], 1)?;
                return Ok(false);
            }
            _ => {}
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
            let end = match self.ref_chain(base)? {
                Some(e) => e,
                None => {
                    self.diag(&[base, b": circular name reference"], 1)?;
                    return Ok(false);
                }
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
        // V36: associative declaration subscripts keep the raw key (plain-assign path).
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
        if rhs.is_some() && self.is_readonly(target.as_slice()) {
            return Err(Fail::Readonly(bytes_in(target.as_slice(), &self.live)?));
        }
        if kind.is_declare() && flags.assoc {
            if let Some(ShellArray::Indexed(v)) = self.arrays.arrays.get(target.as_slice()) {
                if !v.is_empty() {
                    self.diag(&[b"declare: ", target.as_slice(), b": cannot convert indexed to associative array"], 1)?;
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
                    self.env.replace_at(pos, EnvValue { value: val, exported: false });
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
        if let (Some((_, raw_sub)), Some(rhs_val)) = (sub, rhs) {
            if self.assoc_eff_pre(kind, flags, target.as_slice(), local_eff) {
                let key = super::super::expand::strip_key_quotes(raw_sub);
                let prev_at = self.assoc_elem(target.as_slice(), key)?;
                let final_val = self.subscript_final(target.as_slice(), prev_at.as_slice(), rhs_val, append)?;
                if !self.arrays.arrays.contains_key(target.as_slice()) {
                    if let Some(pos) = self.env.position(target.as_slice()) {
                        drop(self.env.remove_at(pos));
                    }
                }
                let arr = self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
                arr.set_assoc(key, final_val.as_slice(), false, cap, &self.live)?;
                self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
                return Ok(false);
            }
        }
        if let (Some(idx), Some(rhs_val)) = (idx_opt, rhs) {
            let assoc = self.arrays.is_assoc(target.as_slice());
            let prev_at: KBytes = match self.arrays.arrays.get(target.as_slice()) {
                Some(_) if assoc => self.assoc_elem(target.as_slice(), super::super::expand::number(idx as i64).bytes())?,
                Some(a) => match a.get_indexed(idx) {
                    Some(v) => bytes_in(v, &self.live)?,
                    None => KBytes::new_in(&self.live),
                },
                None => if idx == 0 { self.elem0_of(target.as_slice())? } else { KBytes::new_in(&self.live) },
            };
            let final_val = self.subscript_final(target.as_slice(), prev_at.as_slice(), rhs_val, append)?;
            if assoc {
                let key = super::super::expand::number(idx as i64);
                let arr = self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
                arr.set_assoc(key.bytes(), final_val.as_slice(), false, cap, &self.live)?;
            } else {
                if self.env.position(target.as_slice()).is_some() && !self.arrays.arrays.contains_key(target.as_slice()) {
                    let prev_scalar = self.env.position(target.as_slice()).map(|p| self.env.remove_at(p).1);
                    if let Some(prev) = prev_scalar {
                        let arr = self.arrays.ensure_indexed(target.as_slice(), &self.live)?;
                        arr.set_indexed(0, prev.value.as_slice(), false, cap, &self.live)?;
                    }
                }
                let arr = self.arrays.ensure_indexed(target.as_slice(), &self.live)?;
                arr.set_indexed(idx, final_val.as_slice(), false, cap, &self.live)?;
            }
            self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
            return Ok(false);
        }
        if rhs.is_none() {
            if kind.is_declare() && flags.assoc {
                match self.arrays.arrays.get(target.as_slice()) {
                    Some(ShellArray::Assoc(_)) => return Ok(false),
                    Some(ShellArray::Indexed(_)) => {
                        self.arrays.arrays.remove(target.as_slice());
                        self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
                        return Ok(false);
                    }
                    None => {
                        if let Some(pos) = self.env.position(target.as_slice()) {
                            drop(self.env.remove_at(pos));
                        }
                        self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
                        return Ok(false);
                    }
                }
            }
            if self.arrays.arrays.contains_key(target.as_slice()) {
                return Ok(false);
            }
            if (kind.is_declare() && flags.indexed) || (kind == DeclKind::Local && flags.indexed) {
                self.arrays.ensure_indexed(target.as_slice(), &self.live)?;
                return Ok(false);
            }
            if local_eff {
                return Ok(false);
            }
            if kind.is_declare() && flags.set & VarAttrs::EXPORTED != 0 {
                self.env.set(target.as_slice(), b"", true)?;
                return Ok(false);
            }
            if self.env.get(target.as_slice()).is_none() {
                self.arrays.set_attr(target.as_slice(), VarAttrs::DECLARED, &self.live)?;
            }
            return Ok(false);
        }
        let rhs_val = rhs.unwrap_or(b"");
        let prev0 = self.elem0_of(target.as_slice())?;
        let final_val = self.scalar_final(target.as_slice(), prev0.as_slice(), rhs_val, append, rebinding_n)?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        let prev_exported = self.env.get(target.as_slice()).is_some_and(|e| e.exported);
        if kind.is_declare() && flags.assoc && !rebinding {
            if let Some(pos) = self.env.position(target.as_slice()) {
                drop(self.env.remove_at(pos));
            }
            let arr = self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
            arr.set_assoc(b"0", final_val.as_slice(), false, cap, &self.live)?;
        } else if rebinding_n {
            let exported = self.exported_for(flags, target.as_slice(), prev_exported);
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        } else if self.arrays.arrays.contains_key(target.as_slice()) {
            match self.arrays.arrays.get_mut(target.as_slice()) {
                Some(arr) => match arr {
                    ShellArray::Indexed(_) => arr.set_indexed(0, final_val.as_slice(), false, cap, &self.live)?,
                    ShellArray::Assoc(_) => arr.set_assoc(b"0", final_val.as_slice(), false, cap, &self.live)?,
                },
                None => {}
            }
        } else {
            let exported = self.exported_for(flags, target.as_slice(), prev_exported);
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        }
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(false)
    }
}

impl Fiber {
    /// Validates an indexed declaration subscript; `None` skips the operand (diagnostic emitted
    /// for oversized subscripts, silent for negative values).
    fn subscript_idx(&mut self, lhs: &[u8], raw_sub: &[u8]) -> Result<Option<u64>, Fail> {
        if !raw_sub.is_empty() && raw_sub.iter().all(|b| b.is_ascii_digit()) {
            let mut v: u64 = 0;
            for &b in raw_sub {
                v = v.saturating_mul(10).saturating_add(u64::from(b - b'0'));
            }
            if v > MAX_SAFE_INT {
                let line = super::super::expand::number(i64::from(self.current_line.max(1)));
                self.diag(&[b"line ", line.bytes(), b": ", lhs, b": bad array subscript"], 1)?;
                return Ok(None);
            }
            return Ok(Some(v));
        }
        let v = self.eval_arith_str(raw_sub)?;
        if v < 0.0 {
            return Ok(None);
        }
        if v > MAX_SAFE_INT as f64 {
            let line = super::super::expand::number(i64::from(self.current_line.max(1)));
            self.diag(&[b"line ", line.bytes(), b": ", lhs, b": bad array subscript"], 1)?;
            return Ok(None);
        }
        Ok(Some(v as u64))
    }

    /// Applies one `name=(...)` / `name+=(...)` operand (literal-assign builtin path).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_literal_operand(&mut self, kind: DeclKind, flags: &DeclFlags, ast: &Ast, name: &[u8], append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>]) -> Result<(), Fail> {
        let end = match self.ref_chain(name)? {
            Some(e) => e,
            None => {
                self.diag(&[name, b": circular name reference"], 1)?;
                return Ok(());
            }
        };
        if end.as_slice() != name && split_sub(&end).is_some() {
            self.diag(&[kind.ident_prefix(), b": `", name, b"': not a valid identifier"], 1)?;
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
    fn ref_end(&mut self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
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

    pub(super) fn listing_no_operands(&mut self, kind: DeclKind, _flags: &DeclFlags) -> Result<(), Fail> {
        match kind {
            DeclKind::Local => {
                self.print_locals()?;
                self.last_exit = 0;
            }
            DeclKind::Declare | DeclKind::Typeset => {
                // V37/V38: bare declare/typeset listings deferred to L6a-1b (no output until then).
                self.last_exit = 0;
            }
        }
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
        if operands.is_empty() {
            return self.listing_no_operands(kind, &flags);
        }
        self.run_decl_operands(kind, &flags, operands)
    }
}



