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
        Self { set: 0, clear: 0, indexed: false, assoc: false, suppress_array: false, print: false, global: false, unexport: false, no_export: false, err: None }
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
        Ok(Fail::DeclLimit { text, limit: "maxStringLength" })
    }

    fn elem_limit_fail(&self) -> Result<Fail, Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let cap_text = super::super::expand::number(cap as i64);
        let mut text = bytes_in(b"array element limit exceeded (", &self.live)?;
        text.try_extend_from_slice(cap_text.bytes())?;
        text.try_push(b')')?;
        Ok(Fail::DeclLimit { text, limit: "maxArrayElements" })
    }

    /// Maps a declaration `Fail::Elements` to the non-early `DeclLimit` finish (V33).
    pub(super) fn decl_limit_of(&self, fail: Fail) -> Result<Fail, Fail> {
        if matches!(fail, Fail::Elements) {
            self.elem_limit_fail()
        } else {
            Ok(fail)
        }
    }

    fn check_value_len(&self, kind: DeclKind, val: &[u8]) -> Result<(), Fail> {
        if val.len() as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(self.string_limit_fail(kind)?);
        }
        Ok(())
    }

    fn elem0_of(&self, name: &[u8]) -> Result<KBytes, Fail> {
        match self.arrays.arrays.get(name) {
            Some(a) => {
                let v = match a {
                    ShellArray::Indexed(_) => a.get_indexed(0),
                    ShellArray::Assoc(_) => a.get_assoc(b"0"),
                };
                Ok(match v {
                    Some(v) => bytes_in(v, &self.live)?,
                    None => KBytes::new_in(&self.live),
                })
            }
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
                }
            };
            if end.as_slice() == base {
                if sub.is_none() && rhs.is_some() && self.arrays.has_attr(base, VarAttrs::NAMEREF) && !self.arrays.has_attr(base, VarAttrs::INERT_NAMEREF) {
                    if self.env.get(base).is_some_and(|e| e.value.is_empty()) {
                        let v = rhs.unwrap_or(b"");
                        if identifier(v) && (self.env.get(v).is_some() || self.arrays.arrays.contains_key(v)) {
                            self.snapshot_undo(base, undo)?;
                            let exported = self.exported_for(kind, flags, base, false);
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
        let assoc_sub = sub.is_some() && rhs.is_some() && self.assoc_eff_pre(kind, flags, target.as_slice(), local_eff);
        let mut idx_opt: Option<u64> = None;
        if let (Some((_, raw_sub)), Some(_)) = (sub, rhs) {
            if assoc_sub {
                // V36: associative declaration subscripts keep the raw key (plain-assign path).
            } else if !raw_sub.is_empty() && raw_sub.iter().all(|b| b.is_ascii_digit()) {
                let mut v: u64 = 0;
                for &b in raw_sub {
                    v = v.saturating_mul(10).saturating_add(u64::from(b - b'0'));
                }
                if v > MAX_SAFE_INT {
                    let line = super::super::expand::number(i64::from(self.current_line.max(1)));
                    self.diag(&[b"line ", line.bytes(), b": ", lhs, b": bad array subscript"], 1)?;
                    return Ok(false);
                }
                idx_opt = Some(v);
            } else {
                let v = self.eval_arith_str(raw_sub)?;
                if v < 0.0 {
                    return Ok(false);
                }
                if v > MAX_SAFE_INT as f64 {
                    let line = super::super::expand::number(i64::from(self.current_line.max(1)));
                    self.diag(&[b"line ", line.bytes(), b": ", lhs, b": bad array subscript"], 1)?;
                    return Ok(false);
                }
                idx_opt = Some(v as u64);
            }
        }
        if append && rhs.is_some() && idx_opt.is_none() && sub.is_none() {
            let prev_len = self.elem0_of(target.as_slice())?.len() as u64;
            if prev_len + rhs.unwrap_or(b"").len() as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
                return Err(self.string_limit_fail(kind)?);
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
        self.snapshot_undo(target.as_slice(), undo)?;
        if local_eff {
            self.declare_local(target.as_slice())?;
        }
        let mut set_mask = flags.set;
        let mut clear_mask = flags.clear;
        if kind == DeclKind::Readonly {
            set_mask |= VarAttrs::READONLY;
        }
        if kind == DeclKind::Export && flags.unexport {
            set_mask &= !VarAttrs::EXPORTED;
            clear_mask |= VarAttrs::EXPORTED;
        }
        if kind == DeclKind::Export && !flags.unexport {
            set_mask |= VarAttrs::EXPORTED;
        }
        if set_mask != 0 {
            self.arrays.set_attr(target.as_slice(), set_mask, &self.live)?;
        }
        if clear_mask != 0 {
            self.arrays.clear_attr(target.as_slice(), clear_mask);
        }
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
                let prev_at: KBytes = match self.arrays.arrays.get(target.as_slice()) {
                    Some(a) => match a.get_assoc(key) {
                        Some(v) => bytes_in(v, &self.live)?,
                        None => KBytes::new_in(&self.live),
                    },
                    None => KBytes::new_in(&self.live),
                };
                let final_val = self.subscript_final(kind, target.as_slice(), prev_at.as_slice(), rhs_val, append)?;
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
                Some(a) if assoc => match a.get_assoc(super::super::expand::number(idx as i64).bytes()) {
                    Some(v) => bytes_in(v, &self.live)?,
                    None => KBytes::new_in(&self.live),
                },
                Some(a) => match a.get_indexed(idx) {
                    Some(v) => bytes_in(v, &self.live)?,
                    None => KBytes::new_in(&self.live),
                },
                None => if idx == 0 { self.elem0_of(target.as_slice())? } else { KBytes::new_in(&self.live) },
            };
            let final_val = self.subscript_final(kind, target.as_slice(), prev_at.as_slice(), rhs_val, append)?;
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
            if kind == DeclKind::Export {
                if flags.unexport {
                    if let Some(pos) = self.env.position(target.as_slice()) {
                        if let Some((_, e)) = self.env.entry(pos) {
                            let val = e.value.clone();
                            self.env.replace_at(pos, EnvValue { value: val, exported: false });
                        }
                    }
                } else {
                    match self.env.get(target.as_slice()) {
                        Some(e) => {
                            let val = e.value.clone();
                            self.env.set(target.as_slice(), &val, true)?;
                        }
                        None => { self.env.set(target.as_slice(), b"", true)?; }
                    }
                }
                return Ok(false);
            }
            if kind.is_declare() && flags.assoc {
                match self.arrays.arrays.get(target.as_slice()) {
                    Some(ShellArray::Assoc(_)) => return Ok(false),
                    Some(ShellArray::Indexed(_)) => {
                        self.arrays.arrays.remove(target.as_slice());
                        self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
                        return Ok(false);
                    }
                    None => {
                        if self.env.position(target.as_slice()).is_some() {
                            let pos = self.env.position(target.as_slice()).unwrap_or(0);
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
        self.check_value_len(kind, final_val.as_slice())?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        let prev_exported = self.env.get(target.as_slice()).is_some_and(|e| e.exported);
        if kind.is_declare() && flags.assoc && !rebinding {
            if let Some(pos) = self.env.position(target.as_slice()) {
                drop(self.env.remove_at(pos));
            }
            let arr = self.arrays.ensure_assoc(target.as_slice(), &self.live)?;
            arr.set_assoc(b"0", final_val.as_slice(), false, cap, &self.live)?;
        } else if rebinding_n {
            let exported = self.exported_for(kind, flags, target.as_slice(), prev_exported);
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
            let exported = self.exported_for(kind, flags, target.as_slice(), prev_exported);
            self.env.set(target.as_slice(), final_val.as_slice(), exported)?;
        }
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(false)
    }
}

impl Fiber {
    /// Takes the hidden global binding out of the outermost shadowing cell (no clone).
    fn take_hidden(&mut self, base: &[u8]) -> (Option<EnvValue>, Option<ShellArray>) {
        let mut taken = (None, None);
        let _ = self.with_hidden_cell(base, |cell| {
            taken = (cell.scalar.take(), cell.array.take());
            Ok(())
        });
        taken
    }

    /// Stores a binding back into the outermost shadowing cell with its exported/declared state.
    fn put_hidden(&mut self, base: &[u8], s: Option<EnvValue>, a: Option<ShellArray>, exported: bool, declared: bool) -> Result<(), Fail> {
        let _ = self.with_hidden_cell(base, |cell| {
            cell.scalar = s;
            cell.array = a;
            cell.was_exported = exported;
            cell.was_global_declared = declared;
            Ok(())
        })?;
        Ok(())
    }

    /// Removes the live scalar/array pair for `base` by move (no clone).
    fn live_pair_take(&mut self, base: &[u8]) -> (Option<EnvValue>, Option<ShellArray>) {
        let s = match self.env.position(base) {
            Some(p) => Some(self.env.remove_at(p).1),
            None => None,
        };
        (s, self.arrays.arrays.remove(base))
    }

    /// Installs a scalar/array pair into the live stores by move (no clone).
    fn live_pair_put(&mut self, base: &[u8], s: Option<EnvValue>, a: Option<ShellArray>) -> Result<(), Fail> {
        if let Some(ev) = s {
            let v = ev.value.clone();
            self.env.set(base, &v, ev.exported)?;
        }
        if let Some(arr) = a {
            let k = bytes_in(base, &self.live)?;
            drop(self.arrays.arrays.try_insert(k, arr)?);
        }
        Ok(())
    }

    /// Moves the hidden global binding of `base` into the live stores for a `declare -g`
    /// literal operand, saving the visible (shadowing) binding. Returns the saved visible pair.
    fn swap_in_global(&mut self, base: &[u8]) -> Result<(Option<EnvValue>, Option<ShellArray>), Fail> {
        let vis = self.live_pair_take(base);
        let hidden = self.take_hidden(base);
        match self.live_pair_put(base, hidden.0, hidden.1) {
            Ok(()) => Ok(vis),
            Err(f) => {
                let cur = self.live_pair_take(base);
                let exported = cur.0.as_ref().map_or_else(|| self.arrays.has_attr(base, VarAttrs::EXPORTED), |e| e.exported);
                let declared = cur.0.is_none() && cur.1.is_none() && self.arrays.has_attr(base, VarAttrs::DECLARED);
                let _ = self.put_hidden(base, cur.0, cur.1, exported, declared);
                let _ = self.live_pair_put(base, vis.0, vis.1);
                Err(f)
            }
        }
    }

    /// Captures the live binding back into the hidden cell and restores the visible binding.
    fn swap_out_global(&mut self, base: &[u8], saved_visible: (Option<EnvValue>, Option<ShellArray>), pre_cells: usize) -> Result<(), Fail> {
        let (mut cap_s, mut cap_a) = self.live_pair_take(base);
        if self.frame_cells() > pre_cells {
            if let Some((s, a)) = self.take_innermost_binding(base) {
                if cap_s.is_none() { cap_s = s; }
                if cap_a.is_none() { cap_a = a; }
            }
            self.truncate_cells(pre_cells);
        }
        let exported_now = cap_s.as_ref().map_or_else(|| self.arrays.has_attr(base, VarAttrs::EXPORTED), |e| e.exported);
        let declared_now = cap_s.is_none() && cap_a.is_none() && self.arrays.has_attr(base, VarAttrs::DECLARED);
        self.put_hidden(base, cap_s, cap_a, exported_now, declared_now)?;
        drop(self.live_pair_put(base, saved_visible.0, saved_visible.1));
        Ok(())
    }

    /// `declare -g` via a binding swap: run the normal operand logic on the hidden
    /// global installed live, then swap it back into the outermost cell (P-L6a-5).
    #[allow(clippy::too_many_arguments)]
    fn apply_hidden_global(&mut self, kind: DeclKind, flags: &DeclFlags, base: &[u8], rhs: Option<&[u8]>, append: bool, sub: Option<(&[u8], &[u8])>, undo: &mut KVec<DeclUndo>) -> Result<(), Fail> {
        self.snapshot_hidden(base, undo)?;
        let mut item = bytes_in(base, &self.live)?;
        if let Some((_, raw_sub)) = sub {
            item.try_push(b'[')?;
            item.try_extend_from_slice(raw_sub)?;
            item.try_push(b']')?;
        }
        if let Some(v) = rhs {
            if append {
                item.try_push(b'+')?;
            }
            item.try_push(b'=')?;
            item.try_extend_from_slice(v)?;
        }
        let saved = self.swap_in_global(base)?;
        let pre_cells = self.frame_cells();
        let mut local_undo: KVec<DeclUndo> = KVec::new_in(&self.live);
        let mut flags2 = *flags;
        flags2.global = false;
        let res = self.apply_operand(kind, &flags2, item.as_slice(), &mut local_undo);
        if let Err(f) = &res {
            if f.is_limit() {
                let truncate = flags2.local_effective(kind, self.vm.call_depth);
                self.rollback_undo(&mut local_undo, pre_cells, truncate);
            }
        }
        self.swap_out_global(base, saved, pre_cells)?;
        match res {
            Ok(_) => Ok(()),
            Err(f) => Err(f),
        }
    }

    #[allow(clippy::too_many_arguments)]
    #[allow(clippy::too_many_arguments)]
    fn mutate_hidden(&mut self, kind: DeclKind, flags: &DeclFlags, base: &[u8], rhs: Option<&[u8]>, append: bool, sub: Option<(&[u8], &[u8])>, rebinding_n: bool, assoc_eff: bool, taken_s: &mut Option<EnvValue>, taken_a: &mut Option<ShellArray>) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let mut idx_opt: Option<u64> = None;
        let mut skip_sub = false;
        if let (Some((_, raw_sub)), Some(_)) = (sub, rhs) {
            if !assoc_eff {
                let mut lhs = bytes_in(base, &self.live)?;
                lhs.try_push(b'[')?;
                lhs.try_extend_from_slice(raw_sub)?;
                lhs.try_push(b']')?;
                match self.subscript_idx(lhs.as_slice(), raw_sub)? {
                    Some(v) => idx_opt = Some(v),
                    None => skip_sub = true,
                }
            }
        }
        if skip_sub {
            return Ok(());
        }
        if append && rhs.is_some() && sub.is_none() {
            let prev_len = self.taken_elem0(taken_s, taken_a)?.len() as u64;
            if prev_len + rhs.unwrap_or(b"").len() as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
                return Err(self.string_limit_fail(kind)?);
            }
        }
        if rhs.is_some() && self.is_readonly(base) {
            return Err(Fail::Readonly(bytes_in(base, &self.live)?));
        }
        if flags.assoc {
            if let Some(ShellArray::Indexed(v)) = taken_a.as_ref() {
                if !v.is_empty() {
                    self.diag(&[b"declare: ", base, b": cannot convert indexed to associative array"], 1)?;
                    return Ok(());
                }
            }
        }
        let rebinding = rebinding_n || (flags.clear & VarAttrs::NAMEREF != 0);
        if flags.set != 0 {
            self.arrays.set_attr(base, flags.set, &self.live)?;
        }
        if flags.clear != 0 {
            self.arrays.clear_attr(base, flags.clear);
        }
        if rebinding_n {
            if rhs.is_some() {
                self.arrays.clear_attr(base, VarAttrs::INERT_NAMEREF);
            } else if let Some(ev) = taken_s.as_ref() {
                if !ev.value.is_empty() {
                    if valid_ref_target(ev.value.as_slice()) {
                        self.arrays.clear_attr(base, VarAttrs::INERT_NAMEREF);
                    } else {
                        self.arrays.set_attr(base, VarAttrs::INERT_NAMEREF, &self.live)?;
                    }
                }
            }
        }
        if let (Some((_, raw_sub)), Some(rhs_val)) = (sub, rhs) {
            if assoc_eff {
                let key = super::super::expand::strip_key_quotes(raw_sub);
                let prev_at: KBytes = match taken_a.as_ref() {
                    Some(a) => match a.get_assoc(key) {
                        Some(v) => bytes_in(v, &self.live)?,
                        None => KBytes::new_in(&self.live),
                    },
                    None => KBytes::new_in(&self.live),
                };
                let final_val = self.subscript_final(kind, base, prev_at.as_slice(), rhs_val, append)?;
                self.taken_ensure_assoc(taken_s, taken_a, true);
                if let Some(a) = taken_a.as_mut() {
                    a.set_assoc(key, final_val.as_slice(), false, cap, &self.live)?;
                }
            } else if let Some(idx) = idx_opt {
                let prev_at: KBytes = match taken_a.as_ref() {
                    Some(a) => match a.get_indexed(idx) {
                        Some(v) => bytes_in(v, &self.live)?,
                        None => KBytes::new_in(&self.live),
                    },
                    None => {
                        if idx == 0 {
                            match taken_s.as_ref() {
                                Some(e) => bytes_in(e.value.as_slice(), &self.live)?,
                                None => KBytes::new_in(&self.live),
                            }
                        } else {
                            KBytes::new_in(&self.live)
                        }
                    }
                };
                let final_val = self.subscript_final(kind, base, prev_at.as_slice(), rhs_val, append)?;
                if taken_a.is_none() {
                    if let Some(ev) = taken_s.take() {
                        let mut arr = ShellArray::Indexed(KVec::new_in(&self.live));
                        arr.set_indexed(0, ev.value.as_slice(), false, cap, &self.live)?;
                        *taken_a = Some(arr);
                    } else {
                        *taken_a = Some(ShellArray::Indexed(KVec::new_in(&self.live)));
                    }
                }
                if let Some(a) = taken_a.as_mut() {
                    a.set_indexed(idx, final_val.as_slice(), false, cap, &self.live)?;
                }
            }
            self.arrays.clear_attr(base, VarAttrs::DECLARED);
            return Ok(());
        }
        if rhs.is_none() {
            if flags.assoc {
                self.taken_ensure_assoc(taken_s, taken_a, true);
            } else if taken_a.is_some() {
                // Existing array binding stays (mirrors the live contains-key return).
            } else if flags.indexed {
                *taken_a = Some(ShellArray::Indexed(KVec::new_in(&self.live)));
            } else if flags.set & VarAttrs::EXPORTED != 0 {
                *taken_s = Some(self.plain_env_value(bytes_in(b"", &self.live)?, true)?);
            } else if taken_s.is_none() {
                self.arrays.set_attr(base, VarAttrs::DECLARED, &self.live)?;
            }
            return Ok(());
        }
        self.mutate_hidden_scalar(kind, flags, base, rhs.unwrap_or(b""), append, rebinding_n, rebinding, taken_s, taken_a)
    }

    fn mutate_hidden_scalar(&mut self, kind: DeclKind, flags: &DeclFlags, base: &[u8], rhs_val: &[u8], append: bool, rebinding_n: bool, rebinding: bool, taken_s: &mut Option<EnvValue>, taken_a: &mut Option<ShellArray>) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let prev0 = self.taken_elem0(taken_s, taken_a)?;
        let final_val = self.scalar_final(base, prev0.as_slice(), rhs_val, append, rebinding_n)?;
        self.check_value_len(kind, final_val.as_slice())?;
        self.charge_work(1 + (final_val.len() / BYTE_CHUNK) as u64)?;
        if flags.assoc && !rebinding {
            *taken_s = None;
            self.taken_ensure_assoc(taken_s, taken_a, true);
            if let Some(a) = taken_a.as_mut() {
                a.set_assoc(b"0", final_val.as_slice(), false, cap, &self.live)?;
            }
        } else if rebinding_n {
            let prev_exported = taken_s.as_ref().map_or(false, |e| e.exported);
            let exported = self.exported_for(kind, flags, base, prev_exported);
            *taken_s = Some(self.plain_env_value(final_val, exported)?);
        } else if taken_a.is_some() {
            if let Some(a) = taken_a.as_mut() {
                match a {
                    ShellArray::Indexed(_) => a.set_indexed(0, final_val.as_slice(), false, cap, &self.live)?,
                    ShellArray::Assoc(_) => a.set_assoc(b"0", final_val.as_slice(), false, cap, &self.live)?,
                }
            }
        } else {
            let prev_exported = taken_s.as_ref().map_or(false, |e| e.exported);
            let exported = self.exported_for(kind, flags, base, prev_exported);
            *taken_s = Some(self.plain_env_value(final_val, exported)?);
        }
        self.arrays.clear_attr(base, VarAttrs::DECLARED);
        Ok(())
    }

    /// Ensures the taken binding is associative (dropping a lone scalar when `drop_scalar`).
    fn taken_ensure_assoc(&self, taken_s: &mut Option<EnvValue>, taken_a: &mut Option<ShellArray>, drop_scalar: bool) {
        match taken_a {
            Some(ShellArray::Assoc(_)) => {}
            Some(ShellArray::Indexed(_)) => { *taken_a = Some(ShellArray::Assoc(KVec::new_in(&self.live))); }
            None => {
                if drop_scalar {
                    *taken_s = None;
                }
                *taken_a = Some(ShellArray::Assoc(KVec::new_in(&self.live)));
            }
        }
    }

    fn taken_elem0(&self, taken_s: &Option<EnvValue>, taken_a: &Option<ShellArray>) -> Result<KBytes, Fail> {
        match taken_a {
            Some(a) => {
                let v = match a {
                    ShellArray::Indexed(_) => a.get_indexed(0),
                    ShellArray::Assoc(_) => a.get_assoc(b"0"),
                };
                Ok(match v {
                    Some(v) => bytes_in(v, &self.live)?,
                    None => KBytes::new_in(&self.live),
                })
            }
            None => Ok(match taken_s {
                Some(e) => bytes_in(e.value.as_slice(), &self.live)?,
                None => KBytes::new_in(&self.live),
            }),
        }
    }

    fn plain_env_value(&self, value: KBytes, exported: bool) -> Result<EnvValue, Fail> {
        Ok(EnvValue { value: KRc::try_new_in(value, &self.live).map_err(|(_, e)| Fail::Mem(e))?, exported })
    }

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

    /// `declare -g` array literal via the same binding swap.

    /// `declare -g` array literal via the same binding swap.
    #[allow(clippy::too_many_arguments)]
    fn apply_hidden_literal(&mut self, flags: &DeclFlags, ast: &Ast, target: &[u8], append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>], undo: &mut KVec<DeclUndo>) -> Result<(), Fail> {
        self.snapshot_hidden(target, undo)?;
        let saved = self.swap_in_global(target)?;
        let pre_cells = self.frame_cells();
        let mut local_undo: KVec<DeclUndo> = KVec::new_in(&self.live);
        let mut flags2 = *flags;
        flags2.global = false;
        let res = self.apply_literal_operand(DeclKind::Declare, &flags2, ast, target, append, groups, pre, &mut local_undo);
        if let Err(f) = &res {
            if f.is_limit() {
                self.rollback_undo(&mut local_undo, pre_cells, true);
            }
        }
        self.swap_out_global(target, saved, pre_cells)?;
        match res {
            Ok(()) => Ok(()),
            Err(f) => Err(f),
        }
    }

    /// Applies one `name=(...)` / `name+=(...)` operand (literal-assign builtin path).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn apply_literal_operand(&mut self, kind: DeclKind, flags: &DeclFlags, ast: &Ast, name: &[u8], append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>], undo: &mut KVec<DeclUndo>) -> Result<(), Fail> {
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
        if kind.is_declare() && flags.global && self.vm.call_depth > 0 && self.has_hidden_global(target.as_slice()) {
            return self.apply_hidden_literal(flags, ast, target.as_slice(), append, groups, pre, undo);
        }
        let existing_assoc = self.arrays.is_assoc(target.as_slice());
        let assoc_eff = if matches!(kind, DeclKind::Local | DeclKind::Readonly) { existing_assoc } else { flags.assoc || existing_assoc };
        let raw = matches!(kind, DeclKind::Local | DeclKind::Readonly) && !assoc_eff;
        if kind.is_declare() {
            match self.arrays.arrays.get(target.as_slice()) {
                Some(ShellArray::Indexed(v)) if flags.assoc && !v.is_empty() => {
                    self.diag(&[b"declare: ", target.as_slice(), b": cannot convert indexed to associative array"], 1)?;
                    return Ok(());
                }
                Some(ShellArray::Assoc(_)) if !flags.assoc => {
                    self.diag(&[b"declare: ", target.as_slice(), b": cannot convert associative to indexed array"], 1)?;
                    return Ok(());
                }
                _ => {}
            }
        }
        if self.is_readonly(target.as_slice()) {
            return Err(Fail::Readonly(bytes_in(target.as_slice(), &self.live)?));
        }
        self.snapshot_undo(target.as_slice(), undo)?;
        if flags.local_effective(kind, self.vm.call_depth) {
            self.declare_local(target.as_slice())?;
        }
        let mut set_mask = flags.set;
        let mut clear_mask = flags.clear;
        if kind == DeclKind::Readonly {
            set_mask |= VarAttrs::READONLY;
        }
        if kind == DeclKind::Export && flags.unexport {
            set_mask &= !VarAttrs::EXPORTED;
            clear_mask |= VarAttrs::EXPORTED;
        }
        if kind == DeclKind::Export && !flags.unexport {
            set_mask |= VarAttrs::EXPORTED;
        }
        if set_mask != 0 {
            self.arrays.set_attr(target.as_slice(), set_mask, &self.live)?;
        }
        if clear_mask != 0 {
            self.arrays.clear_attr(target.as_slice(), clear_mask);
        }
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        self.prepare_array(target.as_slice(), assoc_eff, !append, None, cap)?;
        if let Some(pos) = self.env.position(target.as_slice()) {
            drop(self.env.remove_at(pos));
        }
        let mut slices: KVec<&[WordPart]> = KVec::with_capacity_in(groups.len(), &self.scratch)?;
        for g in groups {
            slices.try_push(g.as_slice())?;
        }
        self.fill_array(ast, target.as_slice(), assoc_eff, &slices, None, pre, raw)?;
        self.arrays.clear_attr(target.as_slice(), VarAttrs::DECLARED);
        Ok(())
    }

}

fn listable_name(name: &[u8]) -> bool {
    !name.starts_with(b"BASH_") && (identifier(name) || name == b"?")
}

impl Fiber {
    fn write_line(&mut self, parts: &[&[u8]]) -> Result<(), Fail> {
        let len: usize = parts.iter().map(|p| p.len()).sum();
        if !self.out_len_ok(len as u64) {
            return Err(Fail::Output);
        }
        for part in parts {
            self.write_out(Chan::Stdout, part)?;
        }
        Ok(())
    }

    fn charge_names(&self, k: usize) -> Result<(), Fail> {
        self.charge_work(1 + (k as u64 * (1 + u64::from((k.max(1) as u64).ilog2()))) / 16)
    }

    fn sorted_names(&mut self, include_arrays: bool) -> Result<KVec<KBytes>, Fail> {
        let mut names: KVec<KBytes> = KVec::new_in(&self.scratch);
        for (n, _) in self.env.iter() {
            if listable_name(n.bytes()) {
                names.try_push(bytes_in(n.bytes(), &self.scratch)?)?;
            }
        }
        if include_arrays {
            for k in self.arrays.arrays.keys() {
                // Dedup at collect time: env names are already present.
                if listable_name(k.as_slice()) && self.env.get(k.as_slice()).is_none() {
                    names.try_push(bytes_in(k.as_slice(), &self.scratch)?)?;
                }
            }
        }
        self.charge_names(names.len())?;
        Self::sort_kbytes(names.as_mut_slice());
        Ok(names)
    }

    fn name_exported(&self, name: &[u8]) -> bool {
        self.arrays.has_attr(name, VarAttrs::EXPORTED) || self.env.get(name).is_some_and(|e| e.exported)
    }

    fn p_entry(&mut self, name: &[u8]) -> Result<(), Fail> {
        // Streams the entry segment by segment instead of building the whole line in scratch.
        let kind = match self.arrays.arrays.get(name) {
            Some(ShellArray::Indexed(_)) => 0,
            Some(ShellArray::Assoc(_)) => 1,
            None => 2,
        };
        if kind == 2 {
            let bits = self.arrays.attrs.get(name).map_or(0, |a| a.0);
            let exported = self.name_exported(name);
            let letters = [
                (bits & VarAttrs::INTEGER != 0, b'i'),
                (bits & VarAttrs::LOWER != 0, b'l'),
                (bits & VarAttrs::NAMEREF != 0, b'n'),
                (bits & VarAttrs::READONLY != 0, b'r'),
                (bits & VarAttrs::UPPER != 0, b'u'),
                (exported, b'x'),
            ];
            let mut flags_buf = [0u8; 7];
            let mut fl = 0;
            if letters.iter().all(|(on, _)| !on) {
                flags_buf[..2].copy_from_slice(b"--");
                fl = 2;
            } else {
                flags_buf[0] = b'-';
                fl = 1;
                for (on, c) in letters {
                    if on {
                        flags_buf[fl] = c;
                        fl += 1;
                    }
                }
            }
            self.charge_work(1 + ((8 + fl + 1 + name.len()) / BYTE_CHUNK) as u64)?;
            self.write_line(&[b"declare ".as_slice(), &flags_buf[..fl], b" ".as_slice(), name])?;
            let seg_opt = match self.env.get(name) {
                Some(e) => {
                    let mut seg = KBytes::new_in(&self.scratch);
                    seg.try_push(b'=')?;
                    super::super::xform::dq_value(e.value.as_slice(), &mut seg)?;
                    Some(seg)
                }
                None => None,
            };
            match seg_opt {
                Some(seg) => {
                    self.charge_work(1 + (seg.len() / BYTE_CHUNK) as u64)?;
                    self.write_line(&[seg.as_slice(), b"\n".as_slice()])
                }
                None => self.write_line(&[b"\n".as_slice()]),
            }
        } else {
            let assoc = kind == 1;
            let prefix: &[u8] = if assoc { b"declare -A " } else { b"declare -a " };
            self.charge_work(1 + ((prefix.len() + name.len() + 2) / BYTE_CHUNK) as u64)?;
            self.write_line(&[prefix, name, b"=("])?;
            let len = match self.arrays.arrays.get(name) {
                Some(ShellArray::Indexed(v)) => v.len(),
                Some(ShellArray::Assoc(v)) => v.len(),
                None => 0,
            };
            for i in 0..len {
                let mut seg = KBytes::new_in(&self.scratch);
                if i > 0 {
                    seg.try_push(b' ')?;
                }
                seg.try_push(b'[')?;
                match self.arrays.arrays.get(name) {
                    Some(ShellArray::Indexed(v)) => {
                        let (idx, val) = &v.as_slice()[i];
                        seg.try_extend_from_slice(super::super::expand::number(*idx as i64).bytes())?;
                        seg.try_extend_from_slice(b"]=")?;
                        super::super::xform::dq_value(val.as_slice(), &mut seg)?;
                    }
                    Some(ShellArray::Assoc(v)) => {
                        let (key, val) = &v.as_slice()[i];
                        super::super::xform::assoc_key_value(key.as_slice(), &mut seg)?;
                        seg.try_extend_from_slice(b"]=")?;
                        super::super::xform::shell_word_value(val.as_slice(), &mut seg)?;
                    }
                    None => {}
                }
                self.charge_work(1 + (seg.len() / BYTE_CHUNK) as u64)?;
                self.write_line(&[seg.as_slice()])?;
            }
            self.write_line(&[b")\n".as_slice()])
        }
    }

    pub(super) fn print_named_p(&mut self, name: &[u8]) -> Result<bool, Fail> {
        if name == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        let found = self.env.get(name).is_some()
            || self.arrays.arrays.contains_key(name)
            || self.arrays.has_attr(name, VarAttrs::DECLARED)
            || self.local_declared(name);
        if found {
            self.p_entry(name)?;
            Ok(true)
        } else {
            self.diag(&[b"declare: ", name, b": not found"], 1)?;
            Ok(false)
        }
    }

    fn list_p_all(&mut self, flags: &DeclFlags) -> Result<(), Fail> {
        if self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        let names = self.sorted_names(true)?;
        let has_r = flags.set & VarAttrs::READONLY != 0;
        let has_x = flags.set & VarAttrs::EXPORTED != 0;
        let has_n = flags.set & VarAttrs::NAMEREF != 0;
        for name in names.iter() {
            let nm = name.as_slice();
            let type_ok = match self.arrays.arrays.get(nm) {
                Some(ShellArray::Indexed(_)) => !flags.assoc,
                Some(ShellArray::Assoc(_)) => !flags.indexed,
                None => !flags.indexed && !flags.assoc,
            };
            let attr_ok = (!has_r || self.arrays.has_attr(nm, VarAttrs::READONLY))
                && (!has_x || self.name_exported(nm))
                && (!has_n || self.arrays.has_attr(nm, VarAttrs::NAMEREF));
            if type_ok && attr_ok {
                self.p_entry(nm)?;
            }
        }
        Ok(())
    }

    fn list_bare(&mut self) -> Result<(), Fail> {
        let names = self.sorted_names(false)?;
        for name in names.iter() {
            let nm = name.as_slice();
            if self.arrays.arrays.contains_key(nm) {
                continue;
            }
            let mut line = KBytes::new_in(&self.scratch);
            line.try_extend_from_slice(nm)?;
            line.try_push(b'=')?;
            match self.env.get(nm) {
                Some(e) => super::super::xform::shell_word_value(e.value.as_slice(), &mut line)?,
                None => {}
            }
            self.charge_work(1 + (line.len() / BYTE_CHUNK) as u64)?;
            self.write_line(&[line.as_slice(), b"\n".as_slice()])?;
        }
        Ok(())
    }

    fn list_arrays_kind(&mut self, assoc: bool) -> Result<(), Fail> {
        if self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        let names = self.sorted_names(true)?;
        for name in names.iter() {
            let nm = name.as_slice();
            let is_assoc = matches!(self.arrays.arrays.get(nm), Some(ShellArray::Assoc(_)));
            let is_indexed = matches!(self.arrays.arrays.get(nm), Some(ShellArray::Indexed(_)));
            if (assoc && is_assoc) || (!assoc && is_indexed) {
                self.p_entry(nm)?;
            }
        }
        Ok(())
    }

    fn list_readonly(&mut self) -> Result<(), Fail> {
        let names = self.sorted_names(false)?;
        for name in names.iter() {
            let nm = name.as_slice();
            if !self.arrays.has_attr(nm, VarAttrs::READONLY) {
                continue;
            }
            let mut line = KBytes::new_in(&self.scratch);
            line.try_extend_from_slice(b"declare -r ")?;
            line.try_extend_from_slice(nm)?;
            line.try_extend_from_slice(b"=\"")?;
            match self.env.get(nm) {
                Some(e) => {
                    for &b in e.value.as_slice() {
                        if b == b'\\' || b == b'"' {
                            line.try_push(b'\\')?;
                        }
                        line.try_push(b)?;
                    }
                }
                None => {}
            }
            line.try_extend_from_slice(b"\"\n")?;
            self.charge_work(1 + (line.len() / BYTE_CHUNK) as u64)?;
            self.write_line(&[line.as_slice()])?;
        }
        Ok(())
    }

    fn list_exported(&mut self) -> Result<(), Fail> {
        let names = self.sorted_names(false)?;
        for name in names.iter() {
            if !self.name_exported(name.as_slice()) {
                continue;
            }
            let nm = name.as_slice();
            let mut line = KBytes::new_in(&self.scratch);
            line.try_extend_from_slice(b"declare -x ")?;
            line.try_extend_from_slice(nm)?;
            line.try_push(b'=')?;
            match self.env.get(nm) {
                Some(e) => super::super::xform::dq_value(e.value.as_slice(), &mut line)?,
                None => {}
            }
            self.charge_work(1 + (line.len() / BYTE_CHUNK) as u64)?;
            self.write_line(&[line.as_slice(), b"\n".as_slice()])?;
        }
        Ok(())
    }

    /// Named-operand handling for `-p` in the resumable words path.
    /// (`-f`/`-F` listings deferred to L6a-1b per the split seam.)
    pub(super) fn decl_named_word(&mut self, _flags: &DeclFlags, item: &[u8]) -> Result<(), Fail> {
        match self.print_named_p(item)? {
            true => {
                self.last_exit = 0;
                Ok(())
            }
            false => Ok(()),
        }
    }

    pub(super) fn listing_no_operands(&mut self, kind: DeclKind, flags: &DeclFlags) -> Result<(), Fail> {
        match kind {
            DeclKind::Local => {
                self.print_locals()?;
                self.last_exit = 0;
            }
            DeclKind::Declare | DeclKind::Typeset => {
                if flags.print {
                    self.list_p_all(flags)?;
                    self.last_exit = 0;
                } else if flags.assoc {
                    self.list_arrays_kind(true)?;
                    self.last_exit = 0;
                } else if flags.indexed {
                    self.list_arrays_kind(false)?;
                    self.last_exit = 0;
                } else {
                    self.list_bare()?;
                    self.last_exit = 0;
                }
            }
            DeclKind::Readonly => {
                self.list_readonly()?;
                self.last_exit = 0;
            }
            DeclKind::Export => {
                if !flags.unexport {
                    self.list_exported()?;
                }
                self.last_exit = 0;
            }
        }
        Ok(())
    }

    fn run_decl_operands(&mut self, kind: DeclKind, flags: &DeclFlags, operands: &[KBytes]) -> Result<(), Fail> {
        let pre_cells = self.frame_cells();
        let truncate = flags.local_effective(kind, self.vm.call_depth);
        let mut undo: KVec<DeclUndo> = KVec::new_in(&self.live);
        let mut sticky = 0;
        for item in operands {
            if kind.is_declare() && item.as_slice() == b"--" {
                continue;
            }
            self.last_exit = 0;
            match self.apply_operand(kind, flags, item.as_slice(), &mut undo) {
                Ok(true) => {
                    sticky = 1;
                    break;
                }
                Ok(false) => {}
                Err(f) if f.is_limit() => {
                    self.rollback_undo(&mut undo, pre_cells, truncate);
                    return Err(self.decl_limit_of(f)?);
                }
                Err(f) => return Err(f),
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
        if let Some((plus, c)) = flags.err {
            let sign = if plus { b'+' } else { b'-' };
            let opt = [sign, c];
            self.diag(&[b"typeset: ", opt.as_slice(), b": invalid option"], 2)?;
            return Ok(());
        }
        if kind == DeclKind::Local && self.vm.call_depth == 0 {
            self.diag(&[b"local: can only be used in a function"], 1)?;
            return Ok(());
        }
        let operands = &args[start..];
        if operands.is_empty() {
            return self.listing_no_operands(kind, &flags);
        }
        if kind.is_declare() && flags.print {
            let mut sticky = 0;
            for item in operands {
                self.last_exit = 0;
                match self.print_named_p(item.as_slice())? {
                    true => {}
                    false => { sticky = 1; }
                }
                if self.last_exit != 0 {
                    sticky = self.last_exit;
                }
            }
            self.last_exit = sticky;
            return Ok(());
        }
        self.run_decl_operands(kind, &flags, operands)
    }
}



