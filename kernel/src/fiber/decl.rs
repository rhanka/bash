//! Declaration builtins: `declare`/`typeset` (L6a-1, §5.1).
//! `local` (§5.2), declaration subscript operands and nameref resolution on
//! declaration writes move to `tmp/local-array-followup.patch` until L6a-1b
//! (`local` keeps its pre-L6a-1 path in `vm.rs` until then);
//! `readonly`/`export` keep their pre-L6a-1 paths in `vm.rs` until L6a-1b
//! (follow-up patch under `tmp/readonly-export-followup.patch`); the
//! `declare -g` hidden-global update (V31) and the transactional
//! declaration caps (V33) are in `tmp/declare-g-caps-followup.patch`.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DeclKind {
    Declare,
    Typeset,
}

impl DeclKind {
    pub(super) fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"declare" => Some(Self::Declare),
            b"typeset" => Some(Self::Typeset),
            _ => None,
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
        kind.is_declare() && call_depth > 0 && !self.global
    }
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
    /// Current scalar value of `target` for `+=`: element 0 (key `0`) of an existing
    /// array, else the scalar env value, else empty.
    fn prev0(&self, target: &[u8]) -> Result<KBytes, Fail> {
        let found: Option<&[u8]> = match self.arrays.arrays.get(target) {
            Some(a @ ShellArray::Indexed(_)) => a.get_indexed(0),
            Some(a @ ShellArray::Assoc(_)) => a.get_assoc(b"0"),
            None => self.env.get(target).map(|e| e.value.as_slice()),
        };
        Ok(match found {
            Some(v) => bytes_in(v, &self.live)?,
            None => KBytes::new_in(&self.live),
        })
    }

    /// Computes the stored scalar value for `=`/`+=` (transform, integer-sum appends, join, charge).
    fn decl_final(&mut self, target: &[u8], prev: &[u8], rhs: &[u8], append: bool, rebinding_n: bool) -> Result<KBytes, Fail> {
        if append && !rebinding_n && self.arrays.has_attr(target, VarAttrs::INTEGER) {
            let a = self.eval_arith_str(prev).unwrap_or(0.0);
            let b = self.eval_arith_str(rhs).unwrap_or(0.0);
            return Ok(crate::num::f64_to_js_text(a + b, &self.live)?.into_bytes());
        }
        let transformed = if rebinding_n { bytes_in(rhs, &self.live)? } else { self.apply_var_attrs(target, bytes_in(rhs, &self.live)?)? };
        let final_val = if append {
            let mut joined = bytes_in(prev, &self.live)?;
            self.charge_work(1 + ((joined.len() + transformed.len()) / BYTE_CHUNK) as u64)?;
            joined.try_extend_from_slice(&transformed)?;
            joined
        } else {
            transformed
        };
        Ok(final_val)
    }

    /// Stores `val` as element 0 (key `0`) of `target` through `prepare_array`, for a
    /// scalar operand whose target is (or must become, under `-A`) an array.
    /// `remove_env` drops the scalar env entry (the `-A` scalar form).
    #[inline(never)]
    fn store_elem0(&mut self, target: &[u8], assoc: bool, val: &[u8], cap: u64, remove_env: bool) -> Result<(), Fail> {
        self.prepare_array(target, assoc, false, None, cap)?;
        if remove_env {
            if let Some(pos) = self.env.position(target) {
                drop(self.env.remove_at(pos));
            }
        }
        match self.arrays.arrays.get_mut(target) {
            Some(arr @ ShellArray::Assoc(_)) => arr.set_assoc(b"0", val, false, cap, &self.live),
            Some(arr @ ShellArray::Indexed(_)) => arr.set_indexed(0, val, false, cap, &self.live),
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

    /// Applies one scalar or bare operand.
    #[inline(never)]
    pub(super) fn apply_operand(&mut self, kind: DeclKind, flags: &DeclFlags, item: &[u8]) -> Result<bool, Fail> {
        let (lhs, rhs, append) = match item.iter().position(|&b| b == b'=') {
            Some(p) if p > 0 && item[p - 1] == b'+' => (&item[..p - 1], Some(&item[p + 1..]), true),
            Some(p) => (&item[..p], Some(&item[p + 1..]), false),
            None => (item, None, false),
        };
        let base = lhs;
        let invalid = match kind {
            DeclKind::Declare | DeclKind::Typeset if !identifier(base) => Some((&b"typeset"[..], lhs)),
            _ => None,
        };
        if let Some((prefix, shown)) = invalid {
            self.ident_diag(prefix, shown)?;
            return Ok(false);
        }
        let rebinding_n = flags.set & VarAttrs::NAMEREF != 0 && kind.is_declare();
        if rebinding_n {
            if let Some(t) = rhs.filter(|t| !t.is_empty()) {
                if !valid_ref_target(t) {
                    self.diag(&[b"declare", b": `", t, b"': invalid variable name for name reference"], 1)?;
                    return Ok(false);
                }
            }
        }
        let pre_val: Option<KBytes> = self.env.get(base).map(|e| bytes_in(&e.value, &self.live)).transpose()?;
        let local_eff = flags.local_effective(kind, self.vm.call_depth);
        let rebinding = rebinding_n || (flags.clear & VarAttrs::NAMEREF != 0 && kind.is_declare());
        let target: KBytes = bytes_in(base, &self.live)?;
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
            if flags.indexed {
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
        let prev0 = self.prev0(target.as_slice())?;
        let final_val = self.decl_final(target.as_slice(), prev0.as_slice(), rhs_val, append, rebinding_n)?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        let prev_exported = self.env.get(target.as_slice()).is_some_and(|e| e.exported);
        let exported = self.exported_for(flags, target.as_slice(), prev_exported);
        if kind.is_declare() && flags.assoc && !rebinding {
            self.store_elem0(target.as_slice(), true, final_val.as_slice(), cap, true)?;
        } else if rebinding_n {
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        } else if self.arrays.arrays.contains_key(target.as_slice()) {
            self.store_elem0(target.as_slice(), self.arrays.is_assoc(target.as_slice()), final_val.as_slice(), cap, false)?;
        } else {
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        }
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(false)
    }
}

impl Fiber {
    /// Applies one `name=(...)` / `name+=(...)` operand (literal-assign builtin path).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_literal_operand(&mut self, kind: DeclKind, flags: &DeclFlags, ast: &Ast, name: &[u8], append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>]) -> Result<(), Fail> {
        let target: KBytes = bytes_in(name, &self.live)?;
        let existing_assoc = self.arrays.is_assoc(target.as_slice());
        let assoc_eff = flags.assoc || existing_assoc;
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
        self.fill_literal(ast, target.as_slice(), assoc_eff, append, groups, pre)?;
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
        let _ = kind;
        Ok(false)
    }

    /// Emits the not-a-valid-identifier diagnostic (`prefix` reports as the builtin).
    #[inline(never)]
    fn ident_diag(&mut self, prefix: &[u8], shown: &[u8]) -> Result<(), Fail> {
        self.diag(&[prefix, b": `", shown, b"': not a valid identifier"], 1)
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

    pub(super) fn listing_no_operands(&mut self, _kind: DeclKind, _flags: &DeclFlags) -> Result<(), Fail> {
        // V37/V38: bare declare/typeset listings deferred to L6a-1b (no output until then).
        self.last_exit = 0;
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



