//! `alias`/`unalias` builtins and exec-time alias expansion (L6b-1 S3, §5.4, §4.4).
use super::array::I_SOURCE_DEPTH;
use super::syntax::{Ast, Command, WordId, WordPart};
use super::vm::{AliasCovRec, literal_assign_builtin, split_builtin_array_arg};
use super::xform::{quote_shell_word, quote_single};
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

/// The single expansion outcome computed before redirections (§4.4): every later
/// decision (redirection policy, the redirection-only fast path, dispatch) reads
/// this instead of the alias table again.
pub(super) enum AliasPrep {
    /// Nothing prepared: the command is not an alias call.
    Idle,
    /// The joined text failed lexing: run the unexpanded word.
    Rejected,
    /// The joined text parsed: enter it at dispatch.
    Entered(AliasEntered),
}

/// Outcome of `prepare_alias`.
pub(super) enum AliasPrepOutcome {
    NotAlias,
    Prep(AliasPrep),
    /// A parser failure was contained by `alias_syntax_fail`; skip this command.
    Aborted,
}

/// An entered expansion: the joined program text and the `value_shape` facts the
/// coverage replay needs at entry time.
pub(super) struct AliasEntered {
    pub(super) text: KBytes,
    pub(super) eff_name: KBytes,
    pub(super) depth_name: KBytes,
    pub(super) skip: usize,
    pub(super) single: bool,
    pub(super) lit_assign: bool,
    pub(super) named: bool,
    pub(super) argc: usize,
    pub(super) target_key: u32,
    pub(super) target_argc: usize,
    pub(super) target_named: bool,
}

impl Fiber {
    fn alias_set(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        let key = alias_key(name, &self.live)?;
        let exported = self.env.get(&key).is_some_and(|e| e.exported);
        self.env.set(&key, value, exported)?;
        Ok(())
    }

    fn alias_print(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        let mut quoted = KBytes::new_in(&self.scratch);
        quote_single(value, &mut quoted)?;
        self.write_out(Chan::Stdout, b"alias ")?;
        self.write_out(Chan::Stdout, name)?;
        self.write_out(Chan::Stdout, b"=")?;
        self.write_out(Chan::Stdout, &quoted)?;
        self.write_out(Chan::Stdout, b"\n")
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
                self.alias_set(&arg[..eq], &arg[eq + 1..])?;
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

pub(super) struct ValueShape {
    pub(super) single: bool,
    pub(super) name_only: bool,
    pub(super) argc: usize,
    pub(super) named: bool,
    pub(super) lit_assign: bool,
    /// Last statement's final simple (pipeline last stage or sole command):
    /// the rendered arguments belong to it whatever precedes it (B2).
    pub(super) target_key: u32,
    pub(super) target_argc: usize,
    pub(super) target_named: bool,
}

impl Fiber {
    /// Presence check without copying the value: expansion is on, the name is not being
    /// expanded, and a non-empty `BASH_ALIAS_<name>` exists.
    #[inline(always)]
    pub(super) fn alias_present(&self, name: &[u8]) -> Result<bool, Fail> {
        if !self.shopt.expand_aliases || self.vm.alias_active.iter().any(|n| n.as_slice() == name) {
            return Ok(false);
        }
        let key = alias_key(name, &self.live)?;
        Ok(self.env.get(&key).is_some_and(|e| !e.value.is_empty()))
    }

    /// The alias value, or empty when absent (a present value is never empty).
    pub(super) fn alias_value(&mut self, name: &[u8]) -> Result<KBytes, Fail> {
        if !self.alias_present(name)? {
            return Ok(KBytes::new_in(&self.live));
        }
        let key = alias_key(name, &self.live)?;
        match self.env.get(&key) {
            Some(value) if !value.value.is_empty() => Ok(bytes_in(&value.value, &self.scratch)?),
            _ => Ok(KBytes::new_in(&self.live)),
        }
    }

    /// True when the command word is one unquoted literal naming an expandable alias.
    pub(super) fn alias_pending(&mut self, ast: &Ast, cmd_word: WordId) -> Result<bool, Fail> {
        let Some(word) = ast.words.get(cmd_word.0 as usize) else { return Ok(false) };
        let parts = &ast.parts[word.parts.range()];
        let [WordPart::Literal(span)] = parts else { return Ok(false) };
        self.alias_present(ast.bytes(*span))
    }

    /// Parses an alias value to classify it: one simple command (splice shape in the
    /// reference) and, for the trailing-blank rule, a bare command name with no
    /// assignments, arguments or redirections of its own.
    #[inline(never)]
    pub(super) fn value_shape(&mut self, value: &[u8]) -> ValueShape {
        #[cfg(feature = "bc2")]
        { return self.bc_value_shape(value); }
        #[cfg(not(feature = "bc2"))] {
        let mut shape = ValueShape { single: false, name_only: false, argc: 0, named: false, lit_assign: false, target_key: u32::MAX, target_argc: 0, target_named: false };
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
        // Target shape for multi-statement values: the last statement receives
        // the appended arguments (its pipeline's last stage when it is a simple
        // command), whatever shapes precede it (pipelines, compounds, calls).
        if ast.root.end > ast.root.start {
            let found = (|| -> Option<(u32, usize, bool)> {
                let &stmt_id = ast.stmt_lists.get((ast.root.end - 1) as usize)?;
                let stmt = ast.stmts.get(stmt_id.0 as usize)?;
                if stmt.background || stmt.pipelines.is_empty() {
                    return None;
                }
                let pipe = ast.pipelines.get((stmt.pipelines.end - 1) as usize)?;
                if pipe.commands.is_empty() {
                    return None;
                }
                let &cmd_id = ast.cmd_lists.get((pipe.commands.end - 1) as usize)?;
                let Some(Command::Simple(scmd)) = ast.commands.get(cmd_id.0 as usize) else { return None };
                Some((scmd.name.map(|w| w.0).unwrap_or(u32::MAX), scmd.args.len(), scmd.name.is_some()))
            })();
            if let Some((key, argc, named)) = found {
                shape.target_key = key;
                shape.target_argc = argc;
                shape.target_named = named;
            }
        }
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
        let lit_assign = match scmd.name {
            Some(w) if literal_assign_builtin(&ast, w).is_some() => {
                let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
                match parts {
                    [WordPart::Literal(span)] => !self.alias_present(ast.bytes(*span)).unwrap_or(true),
                    _ => false,
                }
            }
            _ => false,
        };
        ValueShape { single: true, name_only, argc: scmd.args.len(), named: scmd.name.is_some(), lit_assign, target_key: shape.target_key, target_argc: shape.target_argc, target_named: shape.target_named }
        }
    }

    #[inline(never)]
    fn alias_cap_fail(&self, name: &[u8], what: &[u8], cap: u64, limit: &'static str) -> Result<Fail, Fail> {
        let mut text = KBytes::with_capacity_in(name.len() + what.len() + 32, &self.live)?;
        text.try_extend_from_slice(name)?;
        text.try_extend_from_slice(b": ")?;
        text.try_extend_from_slice(what)?;
        text.try_extend_from_slice(b" limit exceeded (")?;
        let n = super::expand::number(i64::try_from(cap).unwrap_or(i64::MAX));
        text.try_extend_from_slice(n.bytes())?;
        text.try_extend_from_slice(b" bytes)")?;
        Ok(Fail::CmdLimit { text, limit })
    }

    #[inline(never)]
    pub(super) fn alias_check(&self, total: u64, name: &[u8]) -> Result<(), Fail> {
        let str_cap = self.shell.lim.vals[I_STRING_LENGTH];
        if total > str_cap {
            return Err(self.alias_cap_fail(name, b"string length", str_cap, "maxStringLength")?);
        }
        let src_cap = self.shell.lim.vals[I_SOURCE_BYTES];
        if total > src_cap {
            return Err(self.alias_cap_fail(name, b"script input size", src_cap, "maxSourceBytes")?);
        }
        Ok(())
    }

    /// `maxSourceDepth` for an expansion, enforced before the value is parsed (§S-L6b1-1).
    #[inline(never)]
    pub(super) fn alias_depth_check(&self, name: &[u8]) -> Result<(), Fail> {
        let depth_cap = self.shell.lim.vals[I_SOURCE_DEPTH];
        if self.vm.source_depth < depth_cap {
            return Ok(());
        }
        let mut msg = KBytes::with_capacity_in(name.len() + 80, &self.live)?;
        msg.try_extend_from_slice(name)?;
        msg.try_extend_from_slice(b": maximum nesting depth (")?;
        let n = super::expand::number(i64::try_from(depth_cap).unwrap_or(i64::MAX));
        msg.try_extend_from_slice(n.bytes())?;
        msg.try_extend_from_slice(b") exceeded, increase executionLimits.maxSourceDepth")?;
        Err(Fail::CmdLimit { text: msg, limit: "maxSourceDepth" })
    }

    /// Builds the bare `Parse error at L:C: msg` text for a malformed joined
    /// alias expansion and aborts through `alias_syntax_abort` (B3). `Ok(true)`
    /// means the abort was contained; `Err` carries the fatal failure.
    #[inline(never)]
    pub(super) fn alias_syntax_fail(&mut self, line: u32, col: u32, message: &[u8]) -> Result<bool, Fail> {
        let mut bare = KBytes::with_capacity_in(message.len() + 24, &self.live)?;
        bare.try_extend_from_slice(b"Parse error at ")?;
        let l = super::expand::number(i64::from(line));
        bare.try_extend_from_slice(l.bytes())?;
        bare.try_push(b':')?;
        let c = super::expand::number(i64::from(col));
        bare.try_extend_from_slice(c.bytes())?;
        bare.try_extend_from_slice(b": ")?;
        bare.try_extend_from_slice(message)?;
        match self.alias_syntax_abort(&bare)? {
            Some(fail) => Err(fail),
            None => Ok(true),
        }
    }

    pub(super) fn alias_push(&mut self, text: &mut KBytes, chunk: &[u8], name: &[u8]) -> Result<(), Fail> {
        self.alias_check(text.len() as u64 + chunk.len() as u64, name)?;
        text.try_extend_from_slice(chunk)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn alias_push_quoted(&mut self, text: &mut KBytes, field: &[u8], name: &[u8]) -> Result<(), Fail> {
        let mut rendered = KBytes::new_in(&self.scratch);
        quote_shell_word(field, &mut rendered)?;
        self.alias_check(text.len() as u64 + 1 + rendered.len() as u64, name)?;
        text.try_push(b' ')?;
        text.try_extend_from_slice(&rendered)?;
        Ok(())
    }

    /// Exec-time alias expansion (§4.4), prepared once before redirections and
    /// entered later from this stored result: dispatch never re-reads the alias
    /// table, so a redirection that rebinds `BASH_ALIAS_<name>` cannot retarget it.
    #[inline(never)]
    pub(super) fn prepare_alias(
        &mut self, ast: &Ast, cmd_word: WordId, name: &[u8], args: &[KBytes],
        bounds: &[usize], arg_words: &[WordId],
    ) -> Result<AliasPrepOutcome, Fail> {
        if !self.shopt.expand_aliases {
            return Ok(AliasPrepOutcome::NotAlias);
        }
        let Some(word) = ast.words.get(cmd_word.0 as usize) else { return Ok(AliasPrepOutcome::NotAlias) };
        let parts = &ast.parts[word.parts.range()];
        let [WordPart::Literal(span)] = parts else { return Ok(AliasPrepOutcome::NotAlias) };
        if ast.bytes(*span) != name {
            return Ok(AliasPrepOutcome::NotAlias);
        }
        let mut eff_value = self.alias_value(name)?;
        if eff_value.is_empty() {
            return Ok(AliasPrepOutcome::NotAlias);
        }
        let depth_name = bytes_in(name, &self.live)?;
        let mut eff_name = bytes_in(name, &self.live)?;
        let mut skip = 0usize;
        let mut shape = self.value_shape(&eff_value);
        // Recorded reference behaviour (§9.1 contrary to §5.4.3 text): a bare-name value
        // ending in a blank makes the first argument word the expanded command instead.
        if eff_value.ends_with(b" ") && shape.single && shape.name_only {
            if let Some(first) = arg_words.first() {
                let fw = ast.words.get(first.0 as usize);
                let fparts = fw.map(|w| &ast.parts[w.parts.range()]);
                if let Some([WordPart::Literal(fspan)]) = fparts {
                    let fname = ast.bytes(*fspan);
                    let f0 = bounds.first().copied().unwrap_or(0);
                    let f1 = bounds.get(1).copied().unwrap_or(args.len());
                    if f1 == f0 + 1 && args.get(f0).is_some_and(|f| f.as_slice() == fname) {
                        let v2 = self.alias_value(fname)?;
                        if !v2.is_empty() {
                            eff_name = bytes_in(fname, &self.live)?;
                            eff_value = v2;
                            skip = 1;
                        }
                    }
                }
            }
        }
        if skip > 0 {
            shape = self.value_shape(&eff_value);
        }
        let mut text = KBytes::new_in(&self.scratch);
        self.alias_push(&mut text, &eff_value, &eff_name)?;
        for wi in skip..arg_words.len() {
            let start = bounds.get(wi).copied().unwrap_or(args.len());
            let end = bounds.get(wi + 1).copied().unwrap_or(args.len()).min(args.len());
            let fields: &[KBytes] = if start <= end { args.get(start..end).unwrap_or(&[]) } else { &[] };
            let wparts = ast.words.get(arg_words[wi].0 as usize).map(|w| &ast.parts[w.parts.range()]);
            let rendered = match wparts {
                Some(p) => self.alias_array_word(ast, p, fields, &mut text, &eff_name)?,
                None => false,
            };
            if !rendered {
                for field in fields {
                    self.alias_push_quoted(&mut text, field, &eff_name)?;
                }
            }
        }
        let covered = bounds.last().copied().unwrap_or(0).min(args.len());
        for field in args.get(covered..).unwrap_or(&[]) {
            self.alias_push_quoted(&mut text, field, &eff_name)?;
        }
        // Parse the joined text before entering it (B3): a parser failure
        // terminates or is contained like the reference; a lexer failure
        // falls back to executing the unexpanded word. Either failure is
        // reported only after the depth cap (V76), while an entered
        // expansion still defers that cap to `enter_alias`, after its
        // redirections have succeeded.
        {
            let fast = text.is_ascii()
                && !text.contains(&b'\n')
                && text.first().is_some_and(|&b| !matches!(b, b'\t'..=b'\r' | b' '));
            let mut norm = KBytes::new_in(&self.scratch);
            let src: &[u8] = if fast {
                &text
            } else {
                norm = super::syntax::normalize(&text, &self.live).map_err(Fail::Mem)?;
                &norm
            };
            if super::syntax::utf16_len(src) <= 1_000_000 {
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
                match Ast::parse(src, max_hd, &self.live, &mut charge) {
                    Ok(_) => {}
                    Err(super::syntax::Error::Memory(e)) => return Err(Fail::Mem(e)),
                    Err(super::syntax::Error::Work) => return Err(Fail::Work),
                    Err(super::syntax::Error::Lexer { .. }) => {
                        self.alias_depth_check(&depth_name)?;
                        return Ok(AliasPrepOutcome::Prep(AliasPrep::Rejected));
                    }
                    Err(super::syntax::Error::Parser { line, col, message }) => {
                        self.alias_depth_check(&depth_name)?;
                        self.alias_syntax_fail(line, col, &message)?;
                        return Ok(AliasPrepOutcome::Aborted);
                    }
                }
            }
        }
        Ok(AliasPrepOutcome::Prep(AliasPrep::Entered(AliasEntered {
            text: bytes_in(&text, &self.live)?,
            eff_name,
            depth_name,
            skip,
            single: shape.single,
            lit_assign: shape.lit_assign,
            named: shape.named,
            argc: shape.argc,
            target_key: shape.target_key,
            target_argc: shape.target_argc,
            target_named: shape.target_named,
        })))
    }

    /// Enters a prepared expansion (§4.4): the depth cap applies here, after
    /// redirections have succeeded, with the name on the active set and an
    /// `AliasPop` frame below its program.
    #[inline(never)]
    pub(super) fn enter_alias(
        &mut self, entered: AliasEntered, cmd_key: u32, cov_mark: usize,
        bounds: &[usize], cov_bounds: &[usize], args: &[KBytes], arg_count: usize,
    ) -> Result<(), Fail> {
        self.alias_depth_check(&entered.depth_name)?;
        let AliasEntered { text, eff_name, skip, single, lit_assign, named, argc, target_key: shape_target_key, target_argc, target_named, .. } = entered;
        // Assignment-builtin splices expand operands without the outer loop's
        // word_glob/word_split hits for assign-shaped operands, and the
        // trailing-blank shape consumes the first word as a command name: drop
        // only those consumed own hits and keep every expansion hit (B2).
        if single && (lit_assign || skip > 0) {
            let wg_id = crate::cmd::coverage_id("bash:expansion:word_glob");
            let ws_id = crate::cmd::coverage_id("bash:expansion:word_split");
            let cov_len = self.coverage.len();
            let args_at = cov_bounds.first().copied().unwrap_or(cov_len).min(cov_len);
            let mut write = args_at;
            for seg in 0..arg_count {
                let from = cov_bounds.get(seg).copied().unwrap_or(cov_len).clamp(args_at, cov_len);
                let to = cov_bounds.get(seg + 1).copied().unwrap_or(cov_len).clamp(from, cov_len);
                let f0 = bounds.get(seg).copied().unwrap_or(args.len());
                let assign_shaped = args.get(f0).is_some_and(|f| {
                    f.iter().position(|&b| b == b'=').is_some_and(|eq| {
                        let lhs = &f[..eq];
                        super::syntax::identifier(lhs.strip_suffix(b"+").unwrap_or(lhs))
                    })
                });
                let drop_own = (skip > 0 && seg == 0) || (lit_assign && assign_shaped);
                let mut pos = from;
                if drop_own && pos < to && Some(self.coverage[pos]) == wg_id {
                    pos += 1;
                    if pos < to && Some(self.coverage[pos]) == ws_id {
                        pos += 1;
                    }
                }
                while pos < to {
                    let id = self.coverage[pos];
                    self.coverage[write] = id;
                    write += 1;
                    pos += 1;
                }
            }
            self.coverage.truncate(write);
        }
        let multi_cov = if !single { self.alias_multi_cov(cov_mark, cov_bounds, target_named && shape_target_key != u32::MAX)? } else { None };
        let (args_at, entered_at) = match multi_cov {
            Some(rec) => rec,
            None if single && named => (cov_bounds.first().copied().unwrap_or(self.coverage.len()), self.coverage.len()),
            None => (self.coverage.len(), self.coverage.len()),
        };
        // One record per expansion, bound after entry to the spliced program and
        // its target simple; nested execution matches only its own record (B8).
        let target_key = if single && named {
            shape_target_key
        } else if multi_cov.is_some() {
            shape_target_key
        } else {
            u32::MAX
        };
        let rec = AliasCovRec {
            args_at,
            entered_at,
            dispatch_at: 0,
            prog: 0,
            target_key,
            wg_from: if single { argc } else { target_argc },
            single: single && target_key != u32::MAX,
            consumed: false,
            chained: false,
            finalized: target_key == u32::MAX,
        };
        // A nested expansion entered from a matched target simple chains that
        // record to this expansion's eventual dispatch point (alias chains).
        let cur_prog = self.vm.cur.as_ref().map_or(0, |rc| &**rc as *const super::Program as usize);
        for parent in self.vm.alias_cov_stack.as_mut_slice().iter_mut().rev() {
            if parent.prog == cur_prog && parent.target_key == cmd_key {
                parent.chained = true;
                break;
            }
        }
        self.vm.alias_cov_stack.try_push(rec)?;
        let active = bytes_in(&eff_name, &self.live)?;
        self.vm.alias_active.try_push(active)?;
        self.vm.frames.try_push(super::vm::Frame::AliasPop)?;
        let frames_before = self.vm.frames.len();
        self.parse_and_enter(text, b"syntax error", None, None)?;
        if self.vm.frames.len() == frames_before + 2 {
            if let Some(top) = self.vm.alias_cov_stack.as_mut_slice().last_mut() {
                top.prog = self.vm.cur.as_ref().map_or(0, |rc| &**rc as *const super::Program as usize);
            }
        }
        Ok(())
    }

    /// Eval-shaped (non-single) coverage replay (B2): emit the eval dispatch
    /// hits, replay the prefix hits (assignments before the command word)
    /// minus the outer SimpleCommand hit, then place every outer
    /// argument-expansion hit in a block that `AliasPop` rotates to the last
    /// entered statement's argument-expansion point, just before its dispatch
    /// hit. Returns the reorder record when the tail shape allows rotation.
    #[inline(never)]
    pub(super) fn alias_multi_cov(&mut self, cov_mark: usize, cov_bounds: &[usize], record: bool) -> Result<Option<(usize, usize)>, Fail> {
        let sc_id = crate::cmd::coverage_id("bash:cmd:SimpleCommand");
        let cov_len = self.coverage.len();
        let mut prefix: KVec<usize> = KVec::new_in(&self.scratch);
        let mut arg_hits: KVec<usize> = KVec::new_in(&self.scratch);
        // The replay re-emits the outer SimpleCommand hit dropped below. An
        // enclosing single-shape expansion may already have suppressed it
        // (mixed chains): then the replay must not invent one (B8).
        let mut dropped_sc = false;
        for seg in 0..=cov_bounds.len() {
            let from = (if seg == 0 { cov_mark } else { cov_bounds[seg - 1] }).clamp(cov_mark.min(cov_len), cov_len);
            let to = (if seg < cov_bounds.len() { cov_bounds[seg] } else { cov_len }).clamp(from, cov_len);
            for pos in from..to {
                let id = self.coverage[pos];
                if seg == 0 && pos == from && sc_id == Some(id) {
                    dropped_sc = true;
                    continue;
                }
                if seg == 0 {
                    prefix.try_push(id as usize)?;
                } else {
                    arg_hits.try_push(id as usize)?;
                }
            }
        }
        self.coverage.truncate(cov_mark.min(self.coverage.len()));
        if dropped_sc {
            self.hit_coverage("bash:cmd:SimpleCommand")?;
        }
        self.hit_coverage("bash:expansion:word_glob")?;
        self.hit_coverage("bash:builtin:eval")?;
        for id in prefix.as_slice() {
            self.hit_coverage_id(u16::try_from(*id).unwrap_or(0))?;
        }
        let arg_block_at = self.coverage.len();
        for id in arg_hits.as_slice() {
            self.hit_coverage_id(u16::try_from(*id).unwrap_or(0))?;
        }
        Ok(if record { Some((arg_block_at, self.coverage.len())) } else { None })
    }

    /// Pops one coverage reorder record at `AliasPop` (normal completion or
    /// fatal unwind). A completed rotation (target dispatched, not already
    /// finalized by a drain) is applied in both cases, so the published
    /// coverage order never depends on whether a drain finalized the record
    /// before the fatal unwind reached it (B7); unfinished rotations are
    /// discarded. Moves the spliced value's pre-dispatch hits before the
    /// outer argument hits to match the reference order (B2).
    #[inline(never)]
    pub(super) fn alias_cov_finish(&mut self) {
        let Some(rec) = self.vm.alias_cov_stack.pop() else { return };
        if rec.finalized || rec.dispatch_at <= rec.entered_at || rec.entered_at <= rec.args_at {
            return;
        }
        let disp = rec.dispatch_at.min(self.coverage.len());
        self.rotate_coverage(rec.args_at, rec.entered_at, disp);
    }

    /// Renders one `name=(...)` argument word per §4.4 item 2 into `text` (with its leading
    /// blank). Returns `false` when the word is not that shape or lacks the outer shape.
    #[inline(never)]
    fn alias_array_word(
        &mut self, ast: &Ast, parts: &[WordPart], fields: &[KBytes], text: &mut KBytes, eff_name: &[u8],
    ) -> Result<bool, Fail> {
        let Some((aname, append, _groups)) = split_builtin_array_arg(ast, parts, &self.scratch)? else {
            return Ok(false);
        };
        let mut joined = KBytes::new_in(&self.scratch);
        for (i, f) in fields.iter().enumerate() {
            if i > 0 {
                joined.try_push(b' ')?;
            }
            self.alias_check(text.len() as u64 + joined.len() as u64 + f.len() as u64, eff_name)?;
            joined.try_extend_from_slice(f)?;
        }
        let mut prefix = KBytes::new_in(&self.scratch);
        prefix.try_extend_from_slice(&aname)?;
        prefix.try_extend_from_slice(if append { b"+=(" } else { b"=(" })?;
        let j = joined.as_slice();
        if !j.starts_with(prefix.as_slice()) || !j.ends_with(b")") {
            return Ok(false);
        }
        let inner = &j[prefix.len()..j.len() - 1];
        let mut word = KBytes::new_in(&self.scratch);
        word.try_push(b' ')?;
        word.try_extend_from_slice(&prefix)?;
        let mut first = true;
        let mut i = 0;
        while i < inner.len() {
            while i < inner.len() && matches!(inner[i], b' ' | b'\t') {
                i += 1;
            }
            if i >= inner.len() {
                break;
            }
            let start = i;
            while i < inner.len() && !matches!(inner[i], b' ' | b'\t') {
                i += 1;
            }
            let piece = &inner[start..i];
            if !first {
                word.try_push(b' ')?;
            }
            first = false;
            let keyed = if piece.first() == Some(&b'[') {
                piece.iter().position(|&b| b == b']').filter(|&p| piece.get(p + 1) == Some(&b'='))
            } else {
                None
            };
            match keyed {
                Some(p) => {
                    let (pre, rest) = piece.split_at(p + 2);
                    let mut rend = KBytes::new_in(&self.scratch);
                    quote_shell_word(rest, &mut rend)?;
                    self.alias_check(text.len() as u64 + word.len() as u64 + pre.len() as u64 + rend.len() as u64, eff_name)?;
                    word.try_extend_from_slice(pre)?;
                    word.try_extend_from_slice(&rend)?;
                }
                None => {
                    let mut rend = KBytes::new_in(&self.scratch);
                    quote_shell_word(piece, &mut rend)?;
                    self.alias_check(text.len() as u64 + word.len() as u64 + rend.len() as u64, eff_name)?;
                    word.try_extend_from_slice(&rend)?;
                }
            }
        }
        word.try_push(b')')?;
        self.alias_push(text, &word, eff_name)?;
        Ok(true)
    }
}
