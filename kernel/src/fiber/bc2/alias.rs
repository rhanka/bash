//! Exec-time alias expansion for `bc2` (SZ-BC2 S7b).
//! Reuses `fiber/alias.rs` storage, quoting, limit checks and coverage reorder helpers.
use super::*;
use super::alias_unit::AliasFrame;
use super::code::Emitter;
use super::compile::Front;
use super::dispatch::Run;
use crate::fiber::vm::AliasCovRec;

// The tail invocation is unique within an alias program.
pub(super) const ALIAS_TAIL_KEY: u32 = 0;

impl Fiber {

    /// Attempts exec-time alias expansion on a bare literal command word.
    /// Returns `Ok(true)` if entered (caller continues the dispatch loop).
    pub(super) fn bc_try_alias(&mut self, name: &KBytes, args: &KVec<KBytes>, alias_arg0: bool, cov_mark: usize, cov_bounds: &[usize], dispatch_key: Option<u32>) -> Result<bool, Fail> {
        if !self.shopt.expand_aliases { return Ok(false); }
        let mut eff_value = self.alias_value(name)?;
        if eff_value.is_empty() { return Ok(false); }
        let depth_name = bytes_in(name, &self.live)?;
        let mut eff_name = bytes_in(name, &self.live)?;
        let mut skip = 0usize;
        let mut shape = self.value_shape(&eff_value);
        if eff_value.ends_with(b" ") && shape.single && shape.name_only && alias_arg0 {
            if let Some(first) = args.first() {
                let v2 = self.alias_value(first)?;
                if !v2.is_empty() {
                    eff_name = bytes_in(first, &self.live)?;
                    eff_value = v2;
                    skip = 1;
                    shape = self.value_shape(&eff_value);
                }
            }
        }
        let mut text = KBytes::new_in(&self.scratch);
        self.alias_push(&mut text, &eff_value, &eff_name)?;
        let own_end = text.len() as u32;
        for arg in args.iter().skip(skip) {
            self.alias_push_quoted(&mut text, arg, &eff_name)?;
        }
        let text = bytes_in(&text, &self.live)?;
        self.alias_depth_check(&depth_name)?;
        let cov_pre = self.coverage.len();
        if self.shell.coverage {
            let multi_cov = if !shape.single {
                self.alias_multi_cov(cov_mark, cov_bounds, shape.target_named && shape.target_key != u32::MAX)?
            } else {
                None
            };
            let (args_at, entered_at) = match multi_cov {
                Some(rec) => rec,
                None if shape.single && shape.named => (cov_bounds.first().copied().unwrap_or(self.coverage.len()), self.coverage.len()),
                None => (self.coverage.len(), self.coverage.len()),
            };
            let target_key = if (shape.single && shape.named) || multi_cov.is_some() { shape.target_key } else { u32::MAX };
            self.vm.bc.alias_seq = self.vm.bc.alias_seq.wrapping_add(1);
            let prog = self.vm.bc.alias_seq as usize;
            let rec = AliasCovRec {
                args_at, entered_at, dispatch_at: 0, prog, target_key,
                wg_from: if shape.single { shape.argc } else { shape.target_argc },
                single: shape.single && target_key != u32::MAX, consumed: false, chained: false, finalized: target_key == u32::MAX,
            };
            if let (Some(parent), Some(key)) = (self.vm.bc.aliases.last(), dispatch_key) {
                let pprog = parent.cov_prog;
                for pr in self.vm.alias_cov_stack.as_mut_slice().iter_mut().rev() {
                    if pr.prog == pprog && pr.target_key == key { pr.chained = true; break; }
                }
            }
            self.vm.alias_cov_stack.try_push(rec)?;
        }
        self.vm.alias_active.try_push(eff_name)?;
        self.vm.source_depth = self.vm.source_depth.saturating_add(1);
        let fallback_name = bytes_in(name, &self.live)?;
        let mut fallback_args = KVec::with_capacity_in(args.len(), &self.live)?;
        for a in args.iter() { fallback_args.try_push(bytes_in(a, &self.live)?)?; }
        let (cov_prog, m) = (self.vm.bc.alias_seq as usize, &mut self.vm.bc);
        let (old_unit, old_own_end) = (m.cur_unit, m.own_end);
        (m.unit_seq, m.own_end) = (m.unit_seq.saturating_add(1), own_end);
        m.cur_unit = m.unit_seq;
        let mut new_pool = Pool::new(&self.live);
        new_pool.src = text;
        let (old_pool, old_chunk) = (core::mem::replace(&mut m.pool, new_pool), m.chunk.take().ok_or(code::Fault::Invalid)?);
        let (old_run, old_spans) = (core::mem::replace(&mut m.run, Run::new(&self.live)), core::mem::replace(&mut m.fn_spans, KVec::new_in(&self.live)));
        (m.front, m.writing, m.checking) = (Front::new(&self.live), Some(Emitter::new(&self.live)), None);
        m.front.in_alias = true;
        let frame = AliasFrame {
            unit: old_unit, own_end: old_own_end, pool: old_pool, chunk: old_chunk, run: old_run,
            fn_spans: old_spans, line: self.current_line, depth_name, fallback_name, fallback_args,
            single: shape.single, skip_sc: shape.single && shape.named, disp_done: false, cov_prog, cov_pre,
            target_last: shape.target_named && shape.target_key != u32::MAX,
        };
        m.aliases.try_push(frame)?;
        self.current_line = 1;
        Ok(true)
    }

    /// Classifies an alias value using the `bc2` front end without `Ast::parse`.
    pub(in crate::fiber) fn bc_value_shape(&mut self, value: &[u8]) -> super::super::alias::ValueShape {
        use super::super::alias::ValueShape;
        use lex::{Tok, OP_BIN, OP_LP, OP_REDIR, OP_RP, OP_SEMI, W_ARITH, W_EQ, W_IO, W_QUOTED, W_SPECIAL};
        let empty = || ValueShape { single: false, name_only: false, argc: 0, named: false, lit_assign: false, target_key: u32::MAX, target_argc: 0, target_named: false };
        let (live, shell) = (self.live.clone(), self.shell.clone());
        let Ok(cwd) = bytes_in(&self.cwd, &live) else { return empty() };
        let ok = bc_parse_check(value, &live, &shell, &cwd, &mut |u| self.charge_work(u));
        if !matches!(ok, Ok(ParseCheck::Ok)) { return empty(); }
        let mut pool = Pool::new(&self.live);
        if pool.src.try_extend_from_slice(value).is_err() { return empty(); }
        pool.src_len = pool.src.len();
        let mut lx = lex::Lex::new(&self.live);
        lx.end = pool.src_len;
        let (mut stmts, mut pipes, mut cmds, mut depth) = (0usize, 0usize, 0usize, 0u32);
        let (mut has_cmd, mut simple, mut named, mut has_asg, mut has_redir, mut argc) = (false, true, false, false, false, 0usize);
        let (mut exp_redir, mut arr_d, mut pend_asg, mut neg_ok, mut cmd_s) = (false, 0u32, false, true, true);
        let (mut last_named, mut last_argc, mut single_snap) = (false, 0usize, empty());
        let mut end_cmd = |cmds: &mut usize, has_cmd: &mut bool, simple: bool, named: bool, argc: usize| {
            if *has_cmd { *cmds += 1; (last_named, last_argc) = (simple && named, if simple { argc } else { 0 }); *has_cmd = false; }
        };
        loop {
            let tok = match lx.step(&mut pool) { Ok(Some(t)) => t, Ok(None) => continue, Err(_) => return empty() };
            if arr_d > 0 {
                match tok { Tok::Op { kind: OP_LP, .. } => arr_d += 1, Tok::Op { kind: OP_RP, .. } => arr_d -= 1, _ => {} }
                continue;
            }
            if exp_redir { exp_redir = false; if !matches!(tok, Tok::Word { .. }) { return empty(); } continue; }
            if depth > 0 {
                match tok {
                    Tok::Op { kind: OP_LP, .. } => { depth += 1; cmd_s = true; }
                    Tok::Op { kind: OP_RP, .. } => { depth -= 1; (simple, has_cmd, cmd_s) = (false, true, false); }
                    Tok::Op { kind: OP_REDIR, .. } => exp_redir = true,
                    Tok::Op { kind: OP_SEMI | OP_BIN, .. } | Tok::Newline(..) => cmd_s = true,
                    Tok::Word { start, end, flags, .. } => {
                        let raw = pool.slice(start as usize, end as usize).unwrap_or(b"");
                        let bare = flags & (W_QUOTED | W_SPECIAL) == 0;
                        if bare && cmd_s && matches!(raw, b"if" | b"for" | b"while" | b"until" | b"case" | b"{" | b"[[") {
                            depth += 1; cmd_s = matches!(raw, b"{" | b"if" | b"while" | b"until");
                        } else if bare && matches!(raw, b"fi" | b"done" | b"esac" | b"}" | b"]]") && (cmd_s || raw == b"]]") {
                            depth -= 1; (simple, has_cmd, cmd_s) = (false, true, false);
                        } else {
                            cmd_s = bare && matches!(raw, b"then" | b"do" | b"else" | b"elif" | b"!");
                        }
                    }
                    Tok::Eof(..) => break,
                    _ => cmd_s = false,
                }
                continue;
            }
            match tok {
                Tok::Op { kind: OP_REDIR, .. } => { exp_redir = true; has_redir = true; has_cmd = true; pend_asg = false; }
                Tok::Op { kind: OP_LP, .. } => if pend_asg { arr_d = 1; pend_asg = false; } else { depth = 1; (simple, has_cmd, cmd_s) = (false, true, true); }
                Tok::Op { kind: OP_BIN, start, end, .. } => {
                    end_cmd(&mut cmds, &mut has_cmd, simple, named, argc);
                    if pool.slice(start as usize, end as usize) != Some(b"|") { pipes += 1; cmds = 0; }
                    (simple, named, has_asg, has_redir, argc, pend_asg, neg_ok) = (true, false, false, false, 0, false, true);
                }
                Tok::Op { kind: OP_SEMI, .. } | Tok::Newline(..) | Tok::Eof(..) => {
                    let eof = matches!(tok, Tok::Eof(..));
                    end_cmd(&mut cmds, &mut has_cmd, simple, named, argc);
                    if cmds > 0 {
                        pipes += 1; stmts += 1;
                        if stmts == 1 && pipes == 1 && cmds == 1 && simple {
                            single_snap = ValueShape { single: true, name_only: named && argc == 0 && !has_asg && !has_redir, argc, named, lit_assign: false, target_key: if named { ALIAS_TAIL_KEY } else { u32::MAX }, target_argc: argc, target_named: named };
                        }
                    }
                    if eof { break; }
                    (pipes, cmds, simple, named, has_asg, has_redir, argc, pend_asg, neg_ok) = (0, 0, true, false, false, false, 0, false, true);
                }
                Tok::Word { start, end, flags, .. } => {
                    if flags & W_IO != 0 { continue; }
                    let raw = pool.slice(start as usize, end as usize).unwrap_or(b"");
                    if !named && !has_asg && !has_redir && flags & (W_QUOTED | W_SPECIAL) == 0 {
                        if neg_ok && raw == b"!" { neg_ok = false; continue; }
                        if matches!(raw, b"if" | b"for" | b"while" | b"until" | b"case" | b"{" | b"[[") {
                            depth = 1; (simple, has_cmd, cmd_s) = (false, true, matches!(raw, b"{" | b"if" | b"while" | b"until")); continue;
                        }
                        if matches!(raw, b"select" | b"coproc" | b"function" | b"time") { simple = false; has_cmd = true; continue; }
                    }
                    if flags & W_ARITH != 0 && !named { simple = false; has_cmd = true; continue; }
                    has_cmd = true; pend_asg = false;
                    if !named && flags & W_EQ != 0 { has_asg = true; pend_asg = raw.ends_with(b"="); }
                    else if !named { named = true; }
                    else { argc += 1; }
                }
                _ => { simple = false; has_cmd = true; }
            }
        }
        if stmts == 1 && single_snap.single { return single_snap; }
        ValueShape { single: false, name_only: false, argc: 0, named: false, lit_assign: false, target_key: if last_named { ALIAS_TAIL_KEY } else { u32::MAX }, target_argc: last_argc, target_named: last_named }
    }
}
