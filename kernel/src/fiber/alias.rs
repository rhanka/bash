//! `alias`/`unalias` builtins and exec-time alias expansion (L6b-1 S3, §5.4, §4.4).
use super::array::I_SOURCE_DEPTH;
use super::syntax::{Ast, Command, WordId, WordPart};
use super::vm::split_builtin_array_arg;
use super::xform::{quote_shell_word, shell_word_bare};
use super::*;
use crate::limits::{I_SOURCE_BYTES, I_STRING_LENGTH};
use crate::util::bytes_in;

const ALIAS_PREFIX: &[u8] = b"BASH_ALIAS_";

fn alias_key(name: &[u8], live: &Budget) -> Result<KBytes, Fail> {
    let mut key = KBytes::with_capacity_in(ALIAS_PREFIX.len() + name.len(), live)?;
    key.try_extend_from_slice(ALIAS_PREFIX)?;
    key.try_extend_from_slice(name)?;
    Ok(key)
}

impl Fiber {
    fn alias_set(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        let key = alias_key(name, &self.live)?;
        let exported = self.env.get(&key).is_some_and(|e| e.exported);
        self.env.set(&key, value, exported)?;
        Ok(())
    }

    fn alias_print(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        self.write_out(Chan::Stdout, b"alias ")?;
        self.write_out(Chan::Stdout, name)?;
        self.write_out(Chan::Stdout, b"='")?;
        let mut rest = value;
        while let Some(pos) = rest.iter().position(|&b| b == b'\'') {
            self.write_out(Chan::Stdout, &rest[..pos])?;
            self.write_out(Chan::Stdout, b"'\\''")?;
            rest = &rest[pos + 1..];
        }
        self.write_out(Chan::Stdout, rest)?;
        self.write_out(Chan::Stdout, b"'\n")
    }

    fn alias_not_found(&mut self, builtin: &[u8], name: &[u8]) -> Result<(), Fail> {
        self.write_out(Chan::Stderr, builtin)?;
        self.write_out(Chan::Stderr, b": ")?;
        self.write_out(Chan::Stderr, name)?;
        self.write_out(Chan::Stderr, b": not found\n")
    }

    /// `alias` (§5.4.1): definitions apply left to right before any lookup prints.
    #[inline(never)]
    pub(super) fn exec_alias(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let dashdash = args.first().is_some_and(|a| a.as_slice() == b"--");
        let rest: &[KBytes] = if dashdash { args.get(1..).unwrap_or(&[]) } else { args };
        if rest.is_empty() {
            self.last_exit = 0;
            if dashdash {
                return Ok(());
            }
            let mut i = 0;
            while i < self.env.len() {
                let (name, value) = match self.env.entry(i) {
                    Some((n, v)) => (bytes_in(n.bytes(), &self.scratch)?, bytes_in(&v.value, &self.scratch)?),
                    None => break,
                };
                i += 1;
                self.charge_work(1 + (name.len() + value.len()) as u64 / BYTE_CHUNK as u64)?;
                if let Some(suffix) = name.as_slice().strip_prefix(ALIAS_PREFIX) {
                    let suffix = bytes_in(suffix, &self.scratch)?;
                    self.alias_print(&suffix, &value)?;
                }
            }
            return Ok(());
        }
        for arg in rest {
            self.charge_work(1 + arg.len() as u64 / BYTE_CHUNK as u64)?;
            if let Some(eq) = arg.iter().position(|&b| b == b'=') {
                let (name, value) = (&arg[..eq], &arg[eq + 1..]);
                // Copy before the env write borrows nothing; alias_set copies again into env.
                let (name, value) = (bytes_in(name, &self.scratch)?, bytes_in(value, &self.scratch)?);
                self.alias_set(&name, &value)?;
            }
        }
        let mut failed = false;
        for arg in rest {
            if arg.iter().any(|&b| b == b'=') {
                continue;
            }
            self.charge_work(1 + arg.len() as u64 / BYTE_CHUNK as u64)?;
            let key = alias_key(arg, &self.live)?;
            let value = self.env.get(&key).and_then(|e| {
                if e.value.is_empty() { None } else { Some(bytes_in(&e.value, &self.scratch)) }
            });
            match value {
                Some(Ok(value)) => self.alias_print(arg, &value)?,
                Some(Err(e)) => return Err(e.into()),
                None => {
                    self.alias_not_found(b"alias", arg)?;
                    failed = true;
                }
            }
        }
        self.last_exit = i32::from(failed);
        Ok(())
    }

    /// `unalias` (§5.4.2 as recorded): `-a` only as the first word clears all and ignores the rest.
    #[inline(never)]
    pub(super) fn exec_unalias(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        if args.is_empty() {
            self.write_out(Chan::Stderr, b"unalias: usage: unalias [-a] name [name ...]\n")?;
            self.last_exit = 1;
            return Ok(());
        }
        self.last_exit = 0;
        if args.first().is_some_and(|a| a.as_slice() == b"-a") {
            let mut i = self.env.len();
            while let Some(pos) = i.checked_sub(1) {
                i = pos;
                let is_alias = self.env.entry(pos).is_some_and(|(n, _)| n.bytes().starts_with(ALIAS_PREFIX));
                self.charge_work(1)?;
                if is_alias {
                    drop(self.env.remove_at(pos));
                }
            }
            return Ok(());
        }
        let names: &[KBytes] = if args.first().is_some_and(|a| a.as_slice() == b"--") { args.get(1..).unwrap_or(&[]) } else { args };
        let mut failed = false;
        for name in names {
            self.charge_work(1 + name.len() as u64 / BYTE_CHUNK as u64)?;
            let key = alias_key(name, &self.live)?;
            match self.env.position(&key) {
                Some(pos) => {
                    drop(self.env.remove_at(pos));
                }
                None => {
                    self.alias_not_found(b"unalias", name)?;
                    failed = true;
                }
            }
        }
        self.last_exit = i32::from(failed);
        Ok(())
    }
}

/// Exact output length of `quote_shell_word(s)` without rendering it.
fn quoted_len(s: &[u8]) -> u64 {
    if s.is_empty() {
        return 2;
    }
    let ctrl = |b: u8| b < 0x20 || b == 0x7f;
    if !s.iter().any(|&b| ctrl(b)) {
        if shell_word_bare(s) {
            return s.len() as u64;
        }
        return 2 + s.len() as u64 + 3 * s.iter().filter(|&&b| b == b'\'').count() as u64;
    }
    let mut n = 3u64;
    for &b in s {
        n += match b {
            7 | 8 | 9 | 10 | 11 | 12 | 13 | 0x1b | b'\'' | b'\\' => 2,
            b if ctrl(b) => 4,
            _ => 1,
        };
    }
    n
}

struct ValueShape {
    single: bool,
    name_only: bool,
}

impl Fiber {
    fn alias_value(&mut self, name: &[u8]) -> Option<KBytes> {
        if !self.shopt.expand_aliases || self.vm.alias_active.iter().any(|n| n.as_slice() == name) {
            return None;
        }
        let key = alias_key(name, &self.live).ok()?;
        let value = self.env.get(&key)?;
        if value.value.is_empty() {
            return None;
        }
        bytes_in(&value.value, &self.scratch).ok()
    }

    /// True when the command word is one unquoted literal naming an expandable alias.
    pub(super) fn alias_pending(&mut self, ast: &Ast, cmd_word: WordId) -> bool {
        if !self.shopt.expand_aliases {
            return false;
        }
        let Some(word) = ast.words.get(cmd_word.0 as usize) else { return false };
        let parts = &ast.parts[word.parts.range()];
        let [WordPart::Literal(span)] = parts else { return false };
        self.alias_value(ast.bytes(*span)).is_some()
    }

    /// Parses an alias value to classify it: one simple command (splice shape in the
    /// reference) and, for the trailing-blank rule, a bare command name with no
    /// assignments, arguments or redirections of its own.
    fn value_shape(&mut self, value: &[u8]) -> ValueShape {
        let shape = ValueShape { single: false, name_only: false };
        let max_hd = crate::limits::index_of("maxHeredocSize")
            .and_then(|i| self.shell.lim.vals.get(i).copied())
            .unwrap_or(u64::MAX);
        let (work_cell, work_cap) = (self.work.clone(), self.shell.lim.vals[I_WORK_UNITS]);
        let mut charge = |u: u64| -> Result<(), ()> {
            let next = work_cell.get().checked_add(u).ok_or(())?;
            if next > work_cap {
                return Err(());
            }
            work_cell.set(next);
            Ok(())
        };
        let Ok(ast) = Ast::parse(value, max_hd, &self.live, &mut charge) else { return shape };
        if ast.root.len() != 1 {
            return shape;
        }
        let Some(&stmt_id) = ast.stmt_lists.get(ast.root.start as usize) else { return shape };
        let Some(stmt) = ast.stmts.get(stmt_id.0 as usize) else { return shape };
        if stmt.background || stmt.pipelines.len() != 1 {
            return shape;
        }
        let Some(pipe) = ast.pipelines.get(stmt.pipelines.start as usize) else { return shape };
        if pipe.commands.len() != 1 {
            return shape;
        }
        let Some(&cmd_id) = ast.cmd_lists.get(pipe.commands.start as usize) else { return shape };
        let Some(Command::Simple(scmd)) = ast.commands.get(cmd_id.0 as usize) else { return shape };
        let name_only = scmd.name.is_some() && scmd.args.is_empty() && scmd.assigns.is_empty() && scmd.redirs.is_empty();
        ValueShape { single: true, name_only }
    }
}
