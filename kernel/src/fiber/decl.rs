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
