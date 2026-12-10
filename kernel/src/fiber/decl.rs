//! Declaration builtins: `declare`/`typeset`, `local`, `readonly`, `export` (L6a-1, §5.1–§5.4).
use super::array::MAX_SAFE_INT;
use super::scope::SavedSnap;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DeclKind {
    Declare,
    Typeset,
    Local,
    Readonly,
    Export,
}

impl DeclKind {
    pub(super) fn from_name(name: &[u8]) -> Option<Self> {
        match name {
            b"declare" => Some(Self::Declare),
            b"typeset" => Some(Self::Typeset),
            b"local" => Some(Self::Local),
            b"readonly" => Some(Self::Readonly),
            b"export" => Some(Self::Export),
            _ => None,
        }
    }

    fn name(self) -> &'static [u8] {
        match self {
            Self::Declare => b"declare",
            Self::Typeset => b"typeset",
            Self::Local => b"local",
            Self::Readonly => b"readonly",
            Self::Export => b"export",
        }
    }

    /// Prefix for invalid-identifier diagnostics (`declare` reports as `typeset`, §5.1.2).
    fn ident_prefix(self) -> &'static [u8] {
        match self {
            Self::Declare | Self::Typeset => b"typeset",
            Self::Local => b"local",
            Self::Export => b"export",
            Self::Readonly => b"readonly",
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
    /// `-p` seen.
    pub(super) print: bool,
    /// 0 none, 1 `-f`, 2 `-F` (declare/typeset).
    pub(super) func_mode: u8,
    /// `-g` seen (declare/typeset).
    pub(super) global: bool,
    /// `export -n` seen.
    pub(super) unexport: bool,
    /// A trailing `+x` clears EXPORTED and suppresses `set -a` for this command.
    pub(super) no_export: bool,
    /// First invalid option char as `(plus, char)` (declare/typeset).
    pub(super) err: Option<(bool, u8)>,
}

impl DeclFlags {
    fn blank() -> Self {
        Self { set: 0, clear: 0, indexed: false, assoc: false, suppress_array: false, print: false, func_mode: 0, global: false, unexport: false, no_export: false, err: None }
    }

    pub(super) fn local_effective(&self, kind: DeclKind, call_depth: u64) -> bool {
        kind == DeclKind::Local || (kind.is_declare() && call_depth > 0 && !self.global)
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
                        (false, b'p') => flags.print = true,
                        (false, b'f') => flags.func_mode = 1,
                        (true, b'f') => {}
                        (false, b'F') => flags.func_mode = 2,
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
                        b'p' => flags.print = true,
                        _ => {}
                    }
                }
                i += 1;
            }
            DeclKind::Readonly => {
                if arg == b"--" {
                    i += 1;
                    break;
                }
                if arg.len() < 2 || arg[0] != b'-' || arg.contains(&b'=') {
                    break;
                }
                for &c in &arg[1..] {
                    match c {
                        b'a' => flags.indexed = true,
                        b'A' => flags.assoc = true,
                        b'p' => flags.print = true,
                        _ => {}
                    }
                }
                i += 1;
            }
            DeclKind::Export => {
                if arg == b"--" {
                    i += 1;
                    continue;
                }
                if arg == b"-n" {
                    flags.unexport = true;
                    i += 1;
                    continue;
                }
                if arg == b"-p" {
                    flags.print = true;
                    i += 1;
                    continue;
                }
                break;
            }
        }
    }
    (flags, i)
}

/// Per-invocation undo entry for transactional rollback on limit failure (L6a §4.2 item 5).
pub(super) struct DeclUndo {
    name: KBytes,
    scalar: Option<EnvValue>,
    array: Option<ShellArray>,
    attrs: u8,
    has_attrs: bool,
    snap: Option<SavedSnap>,
}

fn valid_ref_target(s: &[u8]) -> bool {
    match split_sub(s) {
        Some((base, _)) => identifier(base),
        None => identifier(s),
    }
}

impl Fiber {
    fn snapshot_undo(&mut self, name: &[u8], undo: &mut KVec<DeclUndo>) -> Result<(), Fail> {
        if undo.iter().any(|u| u.name.as_slice() == name && u.snap.is_none()) {
            return Ok(());
        }
        let scalar = self.env.get(name).cloned();
        let array = self.arrays.arrays.get(name).map(|a| a.try_clone_in(&self.live)).transpose()?;
        let entry = self.arrays.attrs.get(name).copied();
        undo.try_push(DeclUndo {
            name: bytes_in(name, &self.live)?,
            scalar,
            array,
            attrs: entry.map_or(0, |a| a.0),
            has_attrs: entry.is_some(),
            snap: None,
        })?;
        Ok(())
    }

    fn snapshot_hidden(&mut self, name: &[u8], undo: &mut KVec<DeclUndo>) -> Result<(), Fail> {
        if undo.iter().any(|u| u.name.as_slice() == name && u.snap.is_some()) {
            return Ok(());
        }
        let Some(snap) = self.hidden_snapshot(name)? else { return Ok(()) };
        undo.try_push(DeclUndo { name: bytes_in(name, &self.live)?, scalar: None, array: None, attrs: 0, has_attrs: false, snap: Some(snap) })?;
        Ok(())
    }

    pub(super) fn rollback_undo(&mut self, undo: &mut KVec<DeclUndo>, pre_cells: usize, truncate: bool) {
        if truncate {
            self.truncate_cells(pre_cells);
        }
        while let Some(u) = undo.pop() {
            if let Some(snap) = u.snap {
                if let Ok(nm) = bytes_in(&u.name, &self.live) {
                    let _ = self.with_hidden_cell(&nm, |cell| {
                        cell.scalar = snap.scalar;
                        cell.array = snap.array;
                        cell.was_exported = snap.was_exported;
                        cell.was_global_declared = snap.was_global_declared;
                        Ok(())
                    });
                }
                continue;
            }
            match (self.env.position(&u.name), u.scalar) {
                (Some(p), Some(v)) => { self.env.replace_at(p, v); }
                (Some(p), None) => { drop(self.env.remove_at(p)); }
                (None, Some(v)) => { let val = v.value.clone(); let _ = self.env.set(&u.name, &val, v.exported); }
                (None, None) => {}
            }
            match u.array {
                Some(a) => {
                    if let Some(s) = self.arrays.arrays.get_mut(&u.name) {
                        *s = a;
                    } else if let Ok(k) = bytes_in(&u.name, &self.live) {
                        let _ = self.arrays.arrays.try_insert(k, a);
                    }
                }
                None => { drop(self.arrays.arrays.remove(&u.name)); }
            }
            if u.has_attrs {
                match self.arrays.attrs.get_mut(&u.name) {
                    Some(x) => { x.0 = u.attrs; }
                    None => {
                        if let Ok(k) = bytes_in(&u.name, &self.live) {
                            let _ = self.arrays.attrs.try_insert(k, VarAttrs(u.attrs));
                        }
                    }
                }
            } else {
                let _ = self.arrays.attrs.remove(&u.name);
            }
        }
    }

    fn string_limit_fail(&self, kind: DeclKind) -> Result<Fail, Fail> {
        let cap = self.shell.lim.vals[I_STRING_LENGTH];
        let cap_text = super::super::expand::number(cap as i64);
        let mut text = bytes_in(kind.name(), &self.live)?;
        text.try_extend_from_slice(b": string length limit exceeded (")?;
        text.try_extend_from_slice(cap_text.bytes())?;
        text.try_extend_from_slice(b" bytes)")?;
        Ok(Fail::CmdLimit { text, limit: "maxStringLength" })
    }

    fn check_value_len(&self, kind: DeclKind, val: &[u8]) -> Result<(), Fail> {
        if val.len() as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(self.string_limit_fail(kind)?);
        }
        Ok(())
    }

    fn elem0_of(&self, name: &[u8]) -> Result<KBytes, Fail> {
        match self.arrays.arrays.get(name) {
            Some(ShellArray::Indexed(_)) => Ok(match self.arrays.arrays.get(name).and_then(|a| a.get_indexed(0)) {
                Some(v) => bytes_in(v, &self.live)?,
                None => KBytes::new_in(&self.live),
            }),
            Some(ShellArray::Assoc(_)) => Ok(match self.arrays.arrays.get(name).and_then(|a| a.get_assoc(b"0")) {
                Some(v) => bytes_in(v, &self.live)?,
                None => KBytes::new_in(&self.live),
            }),
            None => Ok(match self.env.get(name) {
                Some(e) => bytes_in(&e.value, &self.live)?,
                None => KBytes::new_in(&self.live),
            }),
        }
    }

    /// Computes the stored scalar for `=`/`+=` (transform, integer sum, len charge).
    fn scalar_final(&mut self, target: &[u8], prev: &[u8], rhs: &[u8], append: bool, rebinding_n: bool) -> Result<KBytes, Fail> {
        if append && !rebinding_n && self.arrays.has_attr(target, VarAttrs::INTEGER) {
            let a = self.eval_arith_str(prev).unwrap_or(0.0);
            let b = self.eval_arith_str(rhs).unwrap_or(0.0);
            return Ok(crate::num::f64_to_js_text(a + b, &self.live)?.into_bytes());
        }
        let rhs_owned = bytes_in(rhs, &self.live)?;
        let transformed = if rebinding_n { rhs_owned } else { self.apply_var_attrs(target, rhs_owned)? };
        if append {
            let mut joined = bytes_in(prev, &self.live)?;
            self.charge_work(1 + ((joined.len() + transformed.len()) / BYTE_CHUNK) as u64)?;
            joined.try_extend_from_slice(&transformed)?;
            Ok(joined)
        } else {
            Ok(transformed)
        }
    }

    /// Computes the stored element for a subscript operand (transform, join, cap, charge).
    fn subscript_final(&mut self, kind: DeclKind, target: &[u8], prev_at: &[u8], rhs: &[u8], append: bool) -> Result<KBytes, Fail> {
        let transformed = self.apply_var_attrs(target, bytes_in(rhs, &self.live)?)?;
        let final_val = if append {
            let mut joined = bytes_in(prev_at, &self.live)?;
            joined.try_extend_from_slice(&transformed)?;
            joined
        } else {
            transformed
        };
        self.check_value_len(kind, final_val.as_slice())?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        Ok(final_val)
    }

    fn exported_for(&self, kind: DeclKind, flags: &DeclFlags, name: &[u8], prev_exported: bool) -> bool {
        if kind == DeclKind::Export {
            return !flags.unexport;
        }
        (self.opts.allexport && !flags.no_export) || self.arrays.has_attr(name, VarAttrs::EXPORTED) || (prev_exported && flags.clear & VarAttrs::EXPORTED == 0)
    }

    /// Splits `name[sub]` into base and subscript; `None` for plain names.
    fn split_operand_sub(lhs: &[u8]) -> Option<(&[u8], &[u8])> {
        let open = lhs.iter().position(|&b| b == b'[')?;
        if lhs.last() != Some(&b']') {
            return None;
        }
        Some((&lhs[..open], &lhs[open + 1..lhs.len() - 1]))
    }

    /// Applies one scalar, subscript, or bare operand. `true` stops the operand loop
    /// (`export -n` after an invalid identifier, §5.4.2).
    #[inline(never)]
    pub(super) fn apply_operand(&mut self, kind: DeclKind, flags: &DeclFlags, item: &[u8], undo: &mut KVec<DeclUndo>) -> Result<bool, Fail> {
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
            DeclKind::Export if !identifier(base) || sub.is_some() => {
                self.diag(&[b"export: `", item, b"': not a valid identifier"], 1)?;
                return Ok(flags.unexport);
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
        if kind.is_declare() && flags.global && self.vm.call_depth > 0 && self.has_hidden_global(base) {
            self.apply_hidden_global(kind, flags, base, rhs, append, sub, undo)?;
            return Ok(false);
        }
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
