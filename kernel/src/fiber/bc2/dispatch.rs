//! An invocation keeps its PC until the command and any host exchange finish.
use super::*;
use super::arrays::{arr_list, ArrR, Stash, F_FIRST};
use super::code::{decl_mark_flags, Fault::Invalid, Insn, AEND, APND, ASET, ASETA, CAPTURE, CHILD, DECL, ELEM, ITER, JUMP, JNZ, JZ, MARK, M_COND, M_FOR, M_IF, M_PIPE, M_PIPE_END, M_PIPE_ONE, M_POP, M_SAVE, M_STAGE_END, M_STMT, M_TOP, M_ARITH, M_GROUP, M_GLOB, M_BRACE, M_SUB, M_CEND, M_PAT, M_RELIT, T_ARITH, T_N, T_Z, NOT, QUOTED, QVAR, REDIRECT, SET, STAGE, STATUS, TEST, VAR};
use crate::fiber::array::{I_LOOP_ITER, I_SUBST_DEPTH};
use crate::fiber::expand::{Delimiters, Expander, Fields, Piece};
use crate::fiber::fdtab::{FdEntry, FdUndo, OpenFile, StdinMode};
use crate::fiber::param::{push_escaped, Kind, Seg};
use crate::fs::{Code, Kind as FsKind, Ok_, Op};
use crate::util::bytes_in;

mod forms;
pub(super) mod func;
mod proc;

const COVER: [&str; 4] = ["bash:cmd:If", "bash:cmd:While", "bash:cmd:Until", "bash:cmd:For"];

// One open loop: its kind, last body status, iteration count, list cursor, compound-fd depth and in_cond depth.
struct Loop { kind: u32, status: i32, iter: u64, at: usize, cundo: usize, cond_depth: u32 }

// Resumable snapshot of parent env and state cost before entering a stage.
struct StagePrep { env: Env, left: usize, state_ticks: u64, copied: bool }

// Saved parent scope for one active isolated pipeline stage.
pub(super) struct Stage {
    env: Env, state: vm::ShellState, prev_exit: i32, exit: i32, end_pc: u32, has_next: bool,
    vals: usize, marks: usize, loops: usize, cundo: usize, calls: usize, aliases: usize, tearing: bool, left: usize, pub(super) shell: bool, fns: KVec<(u32, u32, u32, u32)>,
    comps: Option<(KVec<KBytes>, KBytes)>, cond_depth: u32,
}

// One active multi-stage pipeline and its buffered hand-off between stages.
pub(super) struct Pipe { input: Option<KChunks>, pub(super) stage: Option<KBox<Stage>> }

// Field assembly of a split word, resumed one piece per tick.
struct Asm { fields: Fields, delims: Delimiters, ready: bool, split: bool, seg: usize, off: usize }

struct Call {
    name: KBytes,
    args: KVec<KBytes>,
    search: vm::PathSearch,
}

struct RedirRead { path: KBytes, target: KBytes, fd: u32, size: u64, off: u64, buf: KChunks }
struct StdinPrep { call: KBox<Call>, ready: vm::BcReady, buf: KChunks, at: u64 }
struct BcLease { prior: KChunks, pos: Option<(KRc<OpenFile>, u64)>, fd0: FdEntry }

pub(super) enum Phase {
    Ready,
    PrepStdin(KBox<StdinPrep>),
    Start(KBox<Call>, vm::BcReady),
    Lookup(KBox<Call>),
    Waiting,
}

pub(super) struct Run {
    pc: u32,
    off: usize,
    pub(super) phase: Phase,
    pub(super) last: Option<KRc<KBytes>>,
    field: KBytes,
    pub(super) values: KVec<KBytes>,
    // Runtime start of each completed static word. Splitting decouples the two counts.
    pub(super) marks: KVec<usize>, segs: KVec<Seg>, held: Option<KBytes>, param: usize, split: bool, present: bool,
    open: bool, start: usize, cmd_base: usize, word_kind: u8, meta: bool, asm: Option<Asm>, started: bool, cond: bool, esc: u32, extra: usize,
    // A condition keeps primary results private until its end publishes the last.
    truth: i32, cmp: usize,
    // A substitution's run holds its parent; the parent receives the capture.
    pub(super) parent: Option<KBox<Run>>, cap: Option<KBytes>, subst: bool,
    // A process capture (`<(...)`, out=false) or consumer (`>(...)`, out=true) keeps its descriptor and prior status;
    // a command owns the descriptors it took and its deferred `>(...)` consumers.
    proc: Option<(u32, i32, bool)>, procs: u64, out_procs: KVec<(u32, u32, u32)>, proc_read: Option<KBox<proc::ProcRead>>, cons_end: u32, pub(super) abort: bool, loops: KVec<Loop>,
    prep: Option<StagePrep>, pub(super) pipes: KVec<Pipe>,
    pub(super) undo: Option<FdUndo>, rd: Option<KBox<RedirRead>>, lease: Option<KBox<BcLease>>, pub(super) fd0: bool, pub(super) fd0_dup: bool, redir_err: bool,
    // A shared redirection setup parked on a host exchange.
    rs: Option<vm::bc_redir::BcRedir>,
    // A brace word waiting on a host-mount listing.
    brace: Option<(KVec<KBytes>, KVec<KBytes>)>,
    // An open array literal (ASET..AEND), its cached element list and declare flags.
    pub(super) arr: Option<ArrR>, pub(super) elems: Option<KVec<KBytes>>, pub(super) dflags: u16,
    pub(super) stash: Option<KBox<Stash>>, pub(super) dfail: bool,
    // Active calls; a numeric `return` leaves its function once its own invocation completes.
    pub(super) calls: KVec<func::CallFrame>, pub(super) ret: bool,
    // Descriptor undo of each running redirected compound.
    pub(super) cundo: KVec<Option<FdUndo>>,
    // Dynamic condition depth (`if`/`while`/`until` cond, `!`, `&&`/`||` LHS) and `errexit_safe` for `errexit`/`ERR`.
    pub(super) cond_depth: u32,
    pub(super) err_safe: bool,
    // Saved caller `current_line` across inline command substitutions.
    saved_line: u32,
    // Exec-time alias candidate flags and coverage segment marks for the current command.
    alias_cmd: bool, alias_arg0: bool, cov_mark: usize, cov_bounds: KVec<usize>,
}

impl Run {
    pub(super) fn new(live: &Budget) -> Self {
        Self { pc: 0, off: 0, phase: Phase::Ready, last: None, field: KBytes::new_in(live), values: KVec::new_in(live),
            marks: KVec::new_in(live), segs: KVec::new_in(live), held: None, param: 0, split: false,
            present: false, open: false, start: 0, cmd_base: 0, word_kind: 0, meta: false, asm: None, started: false, cond: false, esc: 0, extra: 0, truth: 0, cmp: 0, parent: None, cap: None, subst: false, proc: None, procs: 0, out_procs: KVec::new_in(live), proc_read: None, cons_end: 0, abort: false,
            loops: KVec::new_in(live), prep: None, pipes: KVec::new_in(live),
            undo: None, rd: None, lease: None, fd0: false, fd0_dup: false, redir_err: false, arr: None, elems: None, dflags: 0, stash: None, dfail: false,
            calls: KVec::new_in(live), ret: false, cundo: KVec::new_in(live), rs: None, brace: None, cond_depth: 0, err_safe: false, saved_line: 1,
            alias_cmd: false, alias_arg0: false, cov_mark: 0, cov_bounds: KVec::new_in(live) }
    }
}

impl Run {
    pub(super) fn take_last(&mut self) -> Option<KRc<KBytes>> { self.last.take() }
    pub(super) fn set_call_comp(&mut self, c: KBox<vm::CompgenCollect>) {
        if let Some(f) = self.calls.last_mut() { f.comp = Some(c); }
        self.phase = Phase::Ready;
    }
    pub(super) fn set_comp_word_flags(&mut self) { (self.started, self.cond) = (true, true); }
    pub(super) fn take_values(&mut self, live: &Budget) -> KVec<KBytes> {
        core::mem::replace(&mut self.values, KVec::new_in(live))
    }
    // `<` and `>` skip their common prefix one chunk per tick, by whole UTF-16
    // decoder steps whose lookahead both operands share. True while a chunk remains.
    fn skip_prefix(&mut self) -> bool {
        let n = self.values.len();
        let (Some(a), Some(b)) = (self.values.get(n.wrapping_sub(2)), self.values.last()) else { return false };
        let stop = self.cmp.saturating_add(BYTE_CHUNK);
        while self.cmp < stop {
            let j = self.cmp;
            let w = a.get(j).map_or(1, |&c| match c { 0xC2..=0xDF => 2, 0xE0..=0xEF => 3, 0xF0..=0xF4 => 4, _ => 1 });
            let Some(s) = a.get(j..j + w).filter(|s| b.get(j..j + w) == Some(*s)) else { return false };
            self.cmp += if core::str::from_utf8(s).is_ok() { w } else { 1 };
        }
        true
    }
}

impl Fiber {
    fn start_call(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        let base = *r.marks.get(i.a as usize).ok_or(Invalid)?;
        if i.b == 0 || i.a as usize + i.b as usize != r.marks.len() || base >= r.values.len() {
            return Err(Invalid.into());
        }
        let len = ((r.values.len() - base - 1) as u64).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
        if len > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Arguments); }
        let last_src = self.args.last().or_else(|| r.values.last()).ok_or(Invalid)?;
        if !last_src.is_empty() {
            let end = r.off.saturating_add(BYTE_CHUNK).min(last_src.len());
            r.field.try_extend_from_slice(last_src.get(r.off..end).ok_or(Invalid)?)?;
            if end < last_src.len() { r.off = end; return Ok(()); }
            r.off = 0;
        }
        let last = if r.field.is_empty() { None } else {
            let copy = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
            Some(KRc::try_new_in(copy, &self.live).map_err(|(_, e)| e)?)
        };
        let mut args = KVec::with_capacity_in(r.values.len() - base, &self.live)?;
        for value in r.values.as_mut_slice().get_mut(base..).ok_or(Invalid)? {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        r.values.truncate(base);
        r.marks.truncate(i.a as usize);
        let name = args.remove(0);
        for value in self.args.as_mut_slice() {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        self.args.clear();
        let alias_cmd = core::mem::take(&mut self.vm.bc.run.alias_cmd);
        let alias_arg0 = core::mem::take(&mut self.vm.bc.run.alias_arg0);
        let cov_mark = core::mem::take(&mut self.vm.bc.run.cov_mark);
        let cov_bounds = core::mem::replace(&mut self.vm.bc.run.cov_bounds, KVec::new_in(&self.live));
        let dispatch_key = self.bc_alias_dispatch_key(i.next);
        if alias_cmd && self.bc_try_alias(&name, &args, alias_arg0, cov_mark, &cov_bounds, dispatch_key)? { return Ok(()); }
        self.bc_alias_mark_dispatch(dispatch_key);
        if let Some(((_, _, body, unit), swap)) = self.bc_fn_entry_loc(&name) { return self.bc_enter(body, unit, swap, &name, args, last); }
        self.vm.bc.run.ret = name.as_slice() == b"return" && (!self.vm.bc.run.calls.is_empty() || self.bc_in_fn_trap()) && func::ret_ok(&args);
        if !is_wrapper(&name) { self.bc_builtin_hit(&name)?; }
        self.vm.bc.run.last = last;
        self.bc_start_lookup(name, args)
    }

    pub(super) fn bc_start_lookup(&mut self, name: KBytes, args: KVec<KBytes>) -> Result<(), Fail> {
        let call = KBox::try_new_in(Call { name, args, search: vm::PathSearch::default() }, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.run.phase = Phase::Lookup(call);
        Ok(())
    }

    pub(super) fn bc_stage_unwind_pub(&mut self) -> bool { self.bc_stage_unwind() }

    fn bc_cur_chunk(&self) -> Result<&code::Chunk, Fail> {
        self.vm.bc.chunk.as_deref().ok_or(Invalid.into())
    }

    // Fires the stage's own EXIT trap (if armed) before unwinding the stage's outer redirects.
    fn bc_stage_exit_trap(&mut self) -> Result<bool, Fail> {
        if !self.traps.can_fire_exit() { return Ok(false); }
        let Some(stage) = self.vm.bc.run.pipes.last().and_then(|p| p.stage.as_deref()) else { return Ok(false) };
        let (cundo, calls) = (stage.cundo, stage.calls);
        self.bc_unwind_fds(cundo, calls);
        self.bc_clear_redir_io();
        self.bc_trap_enter(false, false, traps::TF_STAGE)
    }

    // Leaves the innermost stage for its end with open commands, calls and FDs unwound.
    fn bc_stage_unwind(&mut self) -> bool {
        let Some(stage) = self.vm.bc.run.pipes.last().and_then(|p| p.stage.as_deref()) else { return false };
        let (pc, vals, marks, loops, cundo, calls, aliases, cond_depth) = (stage.end_pc, stage.vals, stage.marks, stage.loops, stage.cundo, stage.calls, stage.aliases, stage.cond_depth);
        self.bc_alias_unwind(aliases);
        self.bc_end_io();
        self.bc_unwind_fds(cundo, calls);
        self.bc_clear_redir_io();
        let r = &mut self.vm.bc.run;
        r.values.truncate(vals);
        r.marks.truncate(marks);
        r.loops.truncate(loops);
        r.segs.clear();
        r.field.clear();
        r.cov_bounds.clear();
        (r.phase, r.last, r.held, r.asm, r.rd, r.rs, r.arr, r.stash, r.elems, r.brace, r.dflags, r.pc, r.cond_depth) = (Phase::Ready, None, None, None, None, None, None, None, None, None, 0, pc, cond_depth);
        (r.off, r.param, r.split, r.present, r.open, r.meta, r.started, r.fd0, r.fd0_dup, r.redir_err, r.subst, r.alias_cmd, r.alias_arg0) = (0, 0, false, false, false, false, false, false, false, false, false, false, false);
        (r.abort, r.cond, r.truth, r.cmp, r.extra, r.esc, r.dfail, r.ret) = (false, false, 0, 0, 0, 0, false, false);
        true
    }

    fn poll_call(&mut self, mut call: KBox<Call>) -> Result<Option<Step>, Fail> {
        let Call { name, args, search } = &mut *call;
        match self.bc_lookup(name, args, search)? {
            vm::BcLook::Prep(ready) => {
                let at = match &self.fds.std[0] { FdEntry::Input(f) | FdEntry::ReadWrite(f) => if self.fds.grouped() { f.group_pos.get() } else { f.pos.get() }, _ => 0 };
                self.vm.bc.run.phase = Phase::PrepStdin(KBox::try_new_in(StdinPrep { call, ready, buf: KChunks::new_in(&self.live), at }, &self.live).map_err(|(_, e)| e)?);
                Ok(None)
            }
            vm::BcLook::Done(flow) => self.bc_handle_flow(Some(call), flow),
        }
    }

    fn bc_handle_flow(&mut self, call: Option<KBox<Call>>, flow: Option<Flow>) -> Result<Option<Step>, Fail> {
        match flow {
            None => { if let Some(call) = call { self.vm.bc.run.phase = Phase::Lookup(call); } Ok(Some(Step::OutOfFuel)) }
            Some(Flow::Host(pending, req)) => {
                if matches!(pending, Pending::ResolveStat) { if let Some(call) = call { self.vm.bc.run.phase = Phase::Lookup(call); } }
                Ok(Some(self.host(pending, req)))
            }
            Some(Flow::Next) => Ok(None),
            Some(Flow::Yield) if self.has_active_cmd() => Ok(Some(Step::OutOfFuel)),
            Some(Flow::Exit) if self.vm.exit_script => Ok(None),
            Some(Flow::Fail(f)) => Err(f),
            #[cfg(not(feature = "test-commands"))] _ => Err(Invalid.into()), #[cfg(feature = "test-commands")] other => self.bc_test_flow(other).map(Some).ok_or(Invalid.into()),
        }
    }
}

impl Fiber {
    #[inline(never)]
    fn bc_nested_fail(&mut self, fail: Fail) -> Result<(), Fail> {
        self.bc_end_io();
        self.bc_alias_unwind(0);
        self.bc_unwind_fds(0, 0);
        match fail {
            Fail::Nounset(name) => self.write_error(&name, b"unbound variable")?,
            Fail::ParamExit(msg) => {
                if !self.out_len_ok((msg.len() + b"bash: \n".len()) as u64) { return Err(Fail::Output); }
                for part in [b"bash: ".as_slice(), &msg, b"\n"] { self.write_out(Chan::Stderr, part)?; }
            }
            other => return Err(other),
        }
        self.last_exit = 1;
        self.update_status()?;
        self.bc_pop_script();
        Ok(())
    }

    #[inline(never)]
    pub(in crate::fiber) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        loop {
            match self.run_vm_inner() {
                Err(f @ (Fail::Nounset(_) | Fail::ParamExit(_)))
                    if self.bc_in_nested()
                        && !self.traps.can_fire_exit()
                        && self.vm.bc.run.parent.is_none()
                        && !self.vm.bc.run.pipes.iter().any(|p| p.stage.is_some()) =>
                {
                    self.bc_nested_fail(f)?;
                    continue;
                }
                Ok(None) if self.vm.bc.cap_nest.is_some() => {
                    if let Some(step) = self.bc_capture_exit()? { return Ok(Some(step)); }
                }
                Err(fail) => self.bc_catch_fatal(fail)?,
                done => return done,
            }
        }
    }

    #[inline(never)]
    fn run_vm_inner(&mut self) -> Result<Option<Step>, Fail> {
        loop {
            while self.bc_saved_above(self.vm.frames.len()) {
                self.bc_alias_unwind(0);
                self.bc_proc_end();
                self.bc_pop_script();
            }
            if self.vm.bc.blank_done { return Ok(None); }
            if let Some(step) = self.bc_flush()? { return Ok(Some(step)); }
            if self.vm.frames.len() > self.bc_nested_floor() {
                if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
                if let Some(step) = self.bc_nested()? { return Ok(Some(step)); }
                continue;
            }
            if self.vm.bc.chunk.is_none() {
                if let Some(step) = self.prepare_chunk()? { return Ok(Some(step)); }
                if self.vm.bc.blank_done { return Ok(None); }
                continue;
            }
            if self.vm.exit_script {
                self.bc_end_io();
                if self.vm.bc.run.pipes.last().is_some_and(|p| p.stage.is_some()) {
                    if self.bc_stage_exit_trap()? { self.vm.exit_script = false; continue; }
                    if self.bc_stage_unwind() { self.vm.exit_script = false; self.vm.bc.comp_exit = false; continue; }
                }
                if !self.vm.bc.traps.is_empty() {
                    if !self.bc_trap_finish(true, false)? && !self.bc_pop_script() { return Ok(None); }
                    continue;
                }
                if self.vm.bc.run.parent.is_some() {
                    if self.traps.can_fire_exit() {
                        self.vm.exit_script = false;
                        if self.bc_trap_enter(false, false, traps::TF_CAP)? { continue; }
                    }
                    self.bc_alias_unwind(0);
                    self.bc_unwind_fds(0, 0);
                    let p_pc = self.vm.bc.run.parent.as_deref().ok_or(Invalid)?.pc;
                    let c = self.vm.bc.chunk.as_ref().ok_or(Invalid)?.at(p_pc)?;
                    if c.op != CHILD { return Err(Invalid.into()); }
                    let r = &mut self.vm.bc.run;
                    (r.pc, r.abort, r.phase) = (c.b.checked_add(5).ok_or(Invalid)?, false, Phase::Ready);
                    r.field.clear();
                    self.vm.exit_script = false;
                    continue;
                }
                self.bc_alias_unwind(0);
                self.bc_unwind_fds(0, 0);
                if self.bc_comp_drop_child() { continue; }
                if self.vm.bc.comp_exit && !self.bc_in_nested() { self.vm.report_initial_env = true; } else { self.update_status()?; }
                if self.traps.can_fire_exit() && self.bc_trap_enter(false, false, traps::TF_TOP)? {
                    self.vm.exit_script = false;
                    continue;
                }
                if self.bc_pop_script() { self.vm.exit_script = false; continue; }
                return Ok(None);
            }
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            let i = self.bc_cur_chunk()?.at(self.vm.bc.run.pc)?;
            let m = &mut self.vm.bc;
            if matches!(m.run.phase, Phase::PrepStdin(_)) {
                let Phase::PrepStdin(prep) = core::mem::replace(&mut m.run.phase, Phase::Ready) else { return Err(Invalid.into()) };
                let Some((call, ready)) = self.bc_prep_stdin(prep)? else { return Ok(Some(Step::OutOfFuel)); };
                self.vm.bc.run.phase = Phase::Start(call, ready);
                continue;
            }
            if matches!(m.run.phase, Phase::Start(..)) {
                let Phase::Start(call, ready) = core::mem::replace(&mut m.run.phase, Phase::Waiting) else { return Err(Invalid.into()) };
                let Call { name, args, .. } = KBox::into_inner(call);
                let flow = self.bc_invoke_ready(ready, &name, args)?;
                if let Some(step) = self.bc_handle_flow(None, Some(flow))? { return Ok(Some(step)); }
                continue;
            }
            if matches!(m.run.phase, Phase::Lookup(_)) {
                let Phase::Lookup(call) = core::mem::replace(&mut m.run.phase, Phase::Waiting)
                    else { return Err(Invalid.into()) };
                // Poll entry consumes no ticks. A host exchange or native yield keeps
                // this instruction parked. The shared driver resumes active frames.
                match self.poll_call(call) {
                    Ok(Some(step)) => return Ok(Some(step)),
                    Ok(None) => {}
                    Err(f @ Fail::Readonly(_)) => { self.bc_cmd_fail(Err(f))?; }
                    Err(f) => return Err(f),
                }
                if self.vm.bc.chunk.is_none() { continue; }
                continue;
            }
            if self.vm.bc.run.cons_end != 0 {
                let end_pc = self.vm.bc.run.cons_end;
                if self.bc_stage_start(&Insn { op: STAGE, a: 0, b: end_pc, next: self.vm.bc.run.pc })? { continue; }
                self.vm.bc.run.cons_end = 0;
                continue;
            }
            // Resuming stage snapshot/teardown or chunked VFS/host reads charges its own ticks.
            let r = &self.vm.bc.run;
            let resume_stage = (matches!(i.op, STAGE | CHILD) && r.prep.is_some())
                || (matches!(i.op, INVOKE | STATUS | code::RSAVE) && r.proc_read.is_some())
                || (i.op == REDIRECT && (r.rd.is_some() || r.rs.is_some()))
                || (i.op == MARK && i.a == M_STAGE_END && r.pipes.last().and_then(|p| p.stage.as_deref()).is_some_and(|s| s.tearing));
            if !resume_stage { self.charge_work(1)?; }
            let r = &mut self.vm.bc.run;
            let mut next = i.next;
            // An aborted command skips its words, redirections and inline substitution bodies.
            if r.abort {
                match i.op {
                    CHILD => next = i.b.checked_add(10).ok_or(Invalid)?,
                    INVOKE | AEND => {
                        // A failed element has already dropped its own mark.
                        if let Some(&m) = r.marks.get(i.a as usize) { r.values.truncate(m); }
                        r.marks.truncate(i.a as usize);
                    }
                    LIT | QUOTED | VAR | QVAR | END_WORD | SET | STATUS | REDIRECT | code::RSAVE | ASET | ASETA | ELEM | APND | DECL => {}
                    MARK if i.a == code::M_RENTRY || i.a == M_GLOB || i.a == M_BRACE || i.a == code::M_ALIAS || i.a == code::M_ALIAS_ARG || decl_mark_flags(i.a).is_some() || code::line_mark(i.a).is_some() => {}
                    _ => return Err(Invalid.into()),
                }
                if matches!(i.op, INVOKE | STATUS | code::RSAVE) {
                    if i.op == STATUS && i.a == code::ASSIGNED && r.redir_err { self.last_arg = None; }
                    if i.op == code::RSAVE && self.vm.bc.chunk.as_ref().and_then(|c| c.at(i.a).ok()).is_some_and(|t| t.op == MARK && t.a == M_GROUP) {
                        self.hit_coverage("bash:cmd:Group")?;
                    }
                    self.bc_restore_fds();
                    if self.bc_proc_drain(1)? { continue; }
                    let r = &mut self.vm.bc.run;
                    (r.abort, r.started, r.subst, r.fd0, r.fd0_dup, r.redir_err, self.last_exit) = (false, false, false, false, false, false, 1);
                }
                self.vm.bc.run.pc = next;
                continue;
            }
            match i.op {
                LIT | QUOTED | VAR | QVAR => if self.bc_piece(&i)? {
                    if let Some(req) = self.vm.host_req.take() { return Ok(Some(self.host(Pending::Glob, req))); }
                    continue;
                },
                END_WORD => if !self.bc_end_word()? {
                    if let Some(req) = self.vm.host_req.take() { return Ok(Some(self.host(Pending::Glob, req))); }
                    continue;
                } else if self.shell.coverage && self.vm.bc.run.started && !self.vm.bc.run.cond {
                    self.vm.bc.run.cov_bounds.try_push(self.coverage.len())?;
                },
                SET | APND => {
                    let base = r.marks.pop().ok_or(Invalid)?;
                    if r.values.len() != base + 1 { return Err(Invalid.into()); }
                    let value = r.values.pop().ok_or(Invalid)?;
                    let name = bytes_in(self.vm.bc.pool.slice(i.a as usize, i.b as usize).ok_or(Invalid)?, &self.live)?;
                    // Subscript arithmetic and value copies are one-shot shared calls.
                    // A subscript or integer arithmetic error is a status-1 command error.
                    let res = self.bc_step(|f| f.bc_assign(&name, value, i.op == APND));
                    if self.bc_cmd_fail(res)? { continue; }
                }
                ASET | ASETA => {
                    if !r.started { r.started = true; self.bc_count("bash:cmd:SimpleCommand")?; }
                    let res = self.bc_step(|f| f.bc_aset(&i));
                    if self.bc_cmd_fail(res)? { continue; }
                }
                ELEM => { let res = self.bc_step(|f| f.bc_elem(&i)); if self.bc_cmd_fail(res)? { continue; } }
                AEND => { let res = self.bc_step(|f| f.bc_aend(&i)); if self.bc_cmd_fail(res)? { continue; } }
                DECL => { let res = self.bc_step(|f| f.bc_decl(&i)); if self.bc_cmd_fail(res)? { continue; } }
                ITER => {
                    let base = r.marks.get(i.a as usize).copied().unwrap_or(r.values.len());
                    let l = r.loops.last_mut().ok_or(Invalid)?;
                    l.at = l.at.max(base);
                    r.started = false;
                    if let Some(v) = r.values.get_mut(l.at) {
                        l.iter += 1;
                        if l.iter > self.shell.lim.vals[I_LOOP_ITER] { return Err(Fail::LoopLimit("for")); }
                        l.at += 1;
                        let v = core::mem::replace(v, KBytes::new_in(&self.live));
                        r.marks.try_push(r.values.len())?;
                        r.values.try_push(v)?;
                    } else {
                        r.values.truncate(base);
                        r.marks.truncate(i.a as usize);
                        next = i.b;
                    }
                }
                STAGE => if self.bc_stage_start(&i)? { continue; },
                MARK if i.a == M_STAGE_END => if self.bc_stage_end()? { continue; },
                MARK if i.a == code::M_CHECK => {
                    self.vm.bc.run.pc = next;
                    if self.bc_check()? { continue; }
                    continue;
                }
                MARK => self.bc_mark(i.a)?,
                REDIRECT => if let Some(step) = self.bc_redirect(&i)? { return Ok(Some(step)); },
                INVOKE if matches!(r.phase, Phase::Waiting) => {
                    if self.bc_comp_dispatch()? { continue; }
                    self.bc_end_lease();
                    self.bc_restore_fds();
                    if self.bc_proc_drain(self.last_exit)? { continue; }
                    let r = &mut self.vm.bc.run;
                    (r.phase, r.subst, r.started, r.fd0, r.fd0_dup, r.redir_err) = (Phase::Ready, false, false, false, false, false);
                    self.last_arg = r.last.take();
                    if core::mem::take(&mut r.ret) {
                        if r.calls.is_empty() && !self.vm.bc.traps.is_empty() {
                            if !self.bc_trap_finish(true, true)? && !self.bc_pop_script() { return Ok(None); }
                        } else {
                            self.bc_leave()?;
                        }
                        continue;
                    }
                }
                INVOKE => {
                    if r.parent.is_none() && self.bc_comp_in_word() { self.bc_comp_finish_child(true)?; continue; }
                    self.start_call(&i)?;
                    continue;
                }
                TEST if matches!(i.b >> 2, 2 | 3) && r.skip_prefix() => continue,
                TEST if matches!(i.b >> 2, code::T_CASE | code::T_DROP) => self.bc_case_test(&i)?,
                TEST => {
                    let base = *r.marks.get(i.a as usize).ok_or(Invalid)?;
                    if r.values.len() != base + (i.b & 3) as usize { return Err(Invalid.into()); }
                    let rhs = if i.b & 3 == 2 { r.values.pop() } else { None };
                    let l = r.values.pop().ok_or(Invalid)?;
                    r.marks.truncate(i.a as usize);
                    let (prior, cut) = (self.last_exit, core::mem::take(&mut r.cmp));
                    // A regex syntax error has already reported status 2.
                    let ok = match i.b >> 2 {
                        op @ (T_ARITH | code::T_CINIT) => match self.bc_step(|f| f.eval_arith_cmd_text(&l)) {
                            Ok(v) => Some(op == code::T_CINIT || (v != 0.0 && !v.is_nan())),
                            Err(Fail::Arith(m)) => { self.bc_arith_error(&m, true)?; None }
                            Err(e) => return Err(e),
                        },
                        T_Z => Some(l.is_empty()),
                        T_N => Some(!l.is_empty()),
                        op => self.bc_step(|f| f.bc_cond(op, l.get(cut..).unwrap_or(b""), rhs.as_ref().and_then(|v| v.get(cut..)).unwrap_or(b"")))?,
                    };
                    let r = &mut self.vm.bc.run;
                    r.truth = ok.map_or(self.last_exit, |ok| i32::from(!ok));
                    // A C-style for part error leaves its status for the loop exit; a body overwrites it.
                    if ok.is_none() {
                        if let Some(l) = r.loops.last_mut().filter(|l| l.kind == code::M_CFOR) { l.status = self.last_exit; }
                        self.last_exit = prior;
                    }
                }
                JUMP => next = i.a,
                JZ | JNZ => {
                    if ((if r.cond { r.truth } else { self.last_exit }) == 0) == (i.op == JZ) { next = i.a; }
                }
                STATUS => {
                    self.bc_restore_fds();
                    let r = &mut self.vm.bc.run;
                    if i.a == code::ASSIGNED { self.last_arg = None; }
                    // A bare assignment keeps its last substitution status unless fd 0 was redirected;
                    // a decl-only command keeps the status its DECL op already set.
                    let assigned = if r.fd0 { 0 } else if r.subst { self.last_exit } else { 0 };
                    let st = if i.a == code::ASSIGNED { assigned } else if i.a == code::KEEP { self.last_exit } else { i.a as i32 };
                    if self.bc_proc_drain(st)? { continue; }
                    let r = &mut self.vm.bc.run;
r.cov_bounds.clear();
                    (self.last_exit, r.started, r.subst, r.fd0, r.fd0_dup, r.redir_err, r.dflags, r.alias_cmd, r.alias_arg0) = (st, false, false, false, false, false, 0, false, false);
                }
                NOT if r.cond => r.truth = i32::from(r.truth == 0),
                NOT => { self.last_exit = i32::from(self.last_exit == 0); self.vm.bc.run.err_safe = true; }
                RETURN if i.a == EXIT && r.parent.is_none() => {
                    if self.bc_alias_pop() { continue; }
                    if !self.vm.bc.traps.is_empty() {
                        if !self.bc_trap_finish(false, false)? && !self.bc_pop_script() { return Ok(None); }
                        continue;
                    }
                    if !self.vm.bc.comp_stack.is_empty() { self.bc_comp_finish_child(false)?; continue; }
                    if self.traps.can_fire_exit() && self.bc_trap_enter(false, false, traps::TF_TOP)? { continue; }
                    if self.bc_pop_script() { continue; }
                    return Ok(None);
                }
                RETURN if i.a == code::FUNC => { self.bc_leave()?; continue; }
                code::DEF => self.bc_define(&i)?,
                code::BRK => next = self.bc_jump(&i)?,
                code::RSAVE => {
                    self.bc_compound_stdin_mode();
                    let r = &mut self.vm.bc.run;
                    let u = r.undo.take();
                    r.cundo.try_push(u)?;
                    (r.started, r.fd0, r.fd0_dup, r.redir_err, next) = (false, false, false, false, i.a);
                }
                CHILD if r.parent.is_none() || r.pipes.first().is_some_and(|p| p.stage.is_some()) => {
                    let pc = r.pc;
                    self.bc_subst_depth(i.a & 6 != 0)?;
                    if i.a & 4 != 0 {
                        let path = self.bc_proc_open_out(i.next, i.b)?;
                        let r = &mut self.vm.bc.run;
                        (r.cap, r.pc) = (Some(path), i.b.checked_add(10).ok_or(Invalid)?);
                        continue;
                    }
                    let proc = if i.a & 2 != 0 { Some((self.bc_proc_open()?, self.last_exit, false)) } else { None };
                    self.bc_enter_subst()?;
                    let r = &mut self.vm.bc.run;
                    if let Some((fd, _, _)) = proc { r.procs |= 1u64 << fd; }
                    let mut parent = core::mem::replace(r, Run::new(&self.live));
                    parent.saved_line = self.current_line;
                    let r = &mut self.vm.bc.run;
                    (r.parent, r.pc, r.proc) = (Some(KBox::try_new_in(parent, &self.live).map_err(|(_, e)| e)?), pc, proc);
                    r.pipes.try_push(Pipe { input: None, stage: None })?;
                    continue;
                }
                CHILD => if self.bc_stage_start(&Insn { op: STAGE, a: 1, b: i.b, next: i.next })? { continue; },
                // The capture moves one block per tick, then resumes the parent after its CHILD.
                RETURN if i.a == CAPTURE => {
                    if let Some((fd, st, true)) = r.proc {
                        *r = KBox::into_inner(r.parent.take().ok_or(Invalid)?);
                        self.current_line = r.saved_line;
                        self.last_exit = st;
                        self.bc_proc_unlink(fd);
                        continue;
                    }
                    let buf = r.pipes.last_mut().and_then(|p| p.input.as_mut()).ok_or(Invalid)?;
                    let (field, mut res) = (&mut r.field, Ok(()));
                    buf.drain_front(BYTE_CHUNK, |b| if res.is_ok() { res = field.try_extend_from_slice(b); });
                    res?;
                    if !buf.is_empty() { continue; }
                    let mut out = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
                    let proc = r.proc;
                    if proc.is_none() {
                        out.truncate(out.iter().rposition(|&b| b != b'\n').map_or(0, |p| p + 1));
                        // The captured text obeys the string limit like shipped, in UTF-16 units.
                        let lim = self.shell.lim.vals[I_STRING_LENGTH];
                        if out.len() as u64 > lim.saturating_mul(3) || (out.len() as u64 > lim && syntax::utf16_len(&out) > lim) { return Err(Fail::StringLength); }
                    }
                    self.bc_leave_subst();
                    let r = &mut self.vm.bc.run;
                    *r = KBox::into_inner(r.parent.take().ok_or(Invalid)?);
                    self.current_line = r.saved_line;
                    let c = self.vm.bc.chunk.as_ref().ok_or(Invalid)?.at(r.pc)?;
                    if c.op != CHILD { return Err(Invalid.into()); }
                    let pc = c.b.checked_add(10).ok_or(Invalid)?;
                    // A process capture hands back its path and keeps the prior status.
                    if let Some((fd, st, false)) = proc {
                        let path = self.bc_proc_fill(fd, &out)?;
                        (self.vm.bc.run.pc, self.vm.bc.run.cap, self.last_exit) = (pc, Some(path), st);
                    } else { (r.pc, r.cap, r.subst) = (pc, Some(out), true); }
                    continue;
                }
                _ => return Err(Invalid.into()),
            }
            self.vm.bc.run.pc = next;
        }
    }
}

impl Fiber {
    fn bc_count(&mut self, feature: &str) -> Result<(), Fail> {
        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
        self.work.cmds.set(count);
        self.vm.bc.run.err_safe = false;
        self.traps.clear_err_fired();
        self.hit_coverage(feature)
    }

    fn bc_mark(&mut self, op: u32) -> Result<(), Fail> {
        if let Some(l) = code::line_mark(op) {
            self.current_line = l;
            return Ok(());
        }
        // A declare mark packs its flags behind the sentinel bit above the low M_DECL byte.
        if let Some(fl) = decl_mark_flags(op) {
            if fl == arrays::F_WG_ONLY {
                let wg = code::decl_mark_wg(op);
                if wg > 0 {
                    for _ in 0..wg { self.hit_coverage("bash:expansion:word_glob")?; }
                } else {
                    self.vm.bc.run.dflags = arrays::F_WG_ONLY;
                }
                return Ok(());
            }
            let r = &mut self.vm.bc.run;
            (r.dflags, r.dfail) = (fl, r.dfail && fl & F_FIRST == 0);
            let kind = ((fl >> arrays::KIND_SHIFT) & 3) as u8;
            if fl & F_FIRST != 0 || kind == arrays::D_LOCAL {
                let start = !r.started;
                r.started = true;
                if start { self.bc_count("bash:cmd:SimpleCommand")?; }
                for _ in 0..code::decl_mark_wg(op) { self.hit_coverage("bash:expansion:word_glob")?; }
                let feat = match kind { arrays::D_READONLY => "bash:builtin:readonly", arrays::D_EXPORT => "bash:builtin:export", arrays::D_LOCAL => "bash:builtin:local", _ if fl & arrays::F_TYPESET != 0 => "bash:builtin:typeset", _ => "bash:builtin:declare" };
                self.hit_coverage(feat)?;
            }
            return Ok(());
        }
        if op <= M_FOR {
            self.bc_count(COVER.get(op as usize).ok_or(Invalid)?)?;
            let r = &mut self.vm.bc.run;
            r.started = op == M_FOR;
            if op != M_IF { r.loops.try_push(Loop { kind: op, status: 0, iter: 0, at: r.values.len(), cundo: r.cundo.len(), cond_depth: r.cond_depth })?; }
            return Ok(());
        }
        // Only a completed top-level statement publishes its status variable.
        if op == M_STMT { return self.update_status(); }
        if op == code::M_ALIAS { self.vm.bc.run.alias_cmd = true; return Ok(()); }
        if op == code::M_ALIAS_ARG { self.vm.bc.run.alias_arg0 = true; return Ok(()); }
        if op == code::M_C_PUSH { self.vm.bc.run.cond_depth = self.vm.bc.run.cond_depth.saturating_add(1); return Ok(()); }
        if op == code::M_C_POP { self.vm.bc.run.cond_depth = self.vm.bc.run.cond_depth.saturating_sub(1); return Ok(()); }
        if op == code::M_SAFE { self.vm.bc.run.err_safe = true; return Ok(()); }
        let r = &mut self.vm.bc.run;
        if op == M_GLOB { r.split = true; return Ok(()); }
        if op == M_BRACE { r.esc = op; return Ok(()); }
        if op >= code::M_RENTRY { return self.bc_cred_mark(op); }
        if op >= code::M_CASE { return self.bc_form_mark(op); }
        if op == M_SUB || op == M_GROUP {
            self.bc_count(if op == M_SUB { "bash:cmd:Subshell" } else { "bash:cmd:Group" })?;
            if op == M_SUB { self.vm.bc.run.pipes.try_push(Pipe { input: None, stage: None })?; }
            return Ok(());
        }
        let r = &mut self.vm.bc.run;
        if op == M_COND || op == M_ARITH {
            self.bc_count(if op == M_COND { "bash:cmd:ConditionalCommand" } else { "bash:cmd:ArithmeticCommand" })?;
            let r = &mut self.vm.bc.run;
            // An arithmetic command body is no expanded word: no string length cap.
            (r.started, r.cond, r.esc) = (true, true, if op == M_ARITH { op } else { 0 });
            return Ok(());
        }
        // A pattern escapes its quoted pieces, a literal regex all of them.
        if op == M_PAT || op == M_RELIT { (r.esc, r.present) = (op, true); return Ok(()); }
        if op == M_CEND { (r.started, r.cond, self.last_exit) = (false, false, r.truth); return Ok(()); }
        if op == M_PIPE {
            self.vm.bc.run.err_safe = false;
            self.bc_start_pipe()?;
            self.vm.bc.run.pipes.try_push(Pipe { input: None, stage: None })?;
            return Ok(());
        }
        if op == M_PIPE_END || op == M_PIPE_ONE {
            if op == M_PIPE_END { self.vm.bc.run.pipes.pop().ok_or(Invalid)?; }
            self.bc_finish_pipe(if op == M_PIPE_END { 2 } else { 1 })?;
            self.vm.bc.run.started = false;
            return Ok(());
        }
        let r = &mut self.vm.bc.run;
        let l = r.loops.last_mut().ok_or(Invalid)?;
        match op {
            M_TOP => {
                l.iter += 1;
                if l.iter > self.shell.lim.vals[I_LOOP_ITER] {
                    return Err(Fail::LoopLimit(match l.kind { 2 => "until", code::M_CFOR => "for", _ => "while" }));
                }
            }
            M_SAVE => l.status = self.last_exit,
            // A C-style for exits from a part with its truth still private.
            M_POP => {
                self.last_exit = l.status;
                r.loops.pop();
                (r.started, r.cond) = (false, false);
            }
            _ => return Err(Invalid.into()),
        }
        Ok(())
    }

    // Snapshots parent env and state cost incrementally before entering a stage.
    fn bc_stage_start(&mut self, i: &Insn) -> Result<bool, Fail> {
        let mut prep = match self.vm.bc.run.prep.take() {
            Some(p) => p,
            None => {
                let mut env = Env::new_in(&self.live);
                env.reserve_entries(self.env.len())?;
                let ticks = self.state_cost().saturating_add(if i.a == 2 { self.comp_cost() } else { 0 });
                StagePrep { env, left: 0, state_ticks: ticks, copied: false }
            }
        };
        while !self.bc_spent() {
            if !prep.copied {
                if prep.left == 0 {
                    let Some((name, _)) = self.env.entry(prep.env.len()) else { prep.copied = true; continue; };
                    prep.left = Self::name_work(name.bytes().len(), prep.env.len(), 2);
                }
                self.charge_work(1)?;
                prep.left = prep.left.saturating_sub(BYTE_CHUNK);
                if prep.left == 0 {
                    let Some((name, entry)) = self.env.entry(prep.env.len()) else { return Err(Invalid.into()); };
                    prep.env.insert_shared(name, entry.clone())?;
                }
            } else if prep.state_ticks > 0 {
                self.charge_work(1)?;
                prep.state_ticks -= 1;
            } else {
                let has_next = i.a & 1 != 0;
                let sub = self.vm.bc.run.parent.is_some() && self.vm.bc.run.pipes.len() == 1;
                let input = self.vm.bc.run.pipes.last_mut().ok_or(Invalid)?.input.take();
                let state = self.bc_save_stage_state(i.a == 2)?;
                let comps = if i.a == 2 {
                    let (mut cs, mut def) = (KVec::new_in(&self.live), KBytes::new_in(&self.live));
                    self.save_comps(&mut cs, &mut def)?;
                    Some((cs, def))
                } else { None };
                let mut fns = KVec::new_in(&self.live);
                fns.try_extend_from_slice(&self.vm.bc.fns)?;
                self.bc_setup_stage(input, has_next, sub)?;
                let prior_env = core::mem::replace(&mut self.env, prep.env);
                let r = &mut self.vm.bc.run;
                let stage = Stage {
                    env: prior_env, state, prev_exit: self.last_exit, exit: 0, end_pc: i.b, has_next,
                    vals: r.values.len(), marks: r.marks.len(), loops: r.loops.len(), cundo: r.cundo.len(), calls: r.calls.len(), aliases: self.vm.bc.aliases.len(), tearing: false, left: 0, shell: i.a == 2, fns, comps, cond_depth: r.cond_depth,
                };
                let stage = KBox::try_new_in(stage, &self.live).map_err(|(_, e)| e)?;
                r.pipes.last_mut().ok_or(Invalid)?.stage = Some(stage);
                r.started = false;
                return Ok(false);
            }
        }
        self.vm.bc.run.prep = Some(prep);
        Ok(true)
    }

    // Tears down an isolated stage env one chunk per tick, then hands off its pipe buffer.
    fn bc_stage_end(&mut self) -> Result<bool, Fail> {
        let mut stage = self.vm.bc.run.pipes.last_mut().and_then(|p| p.stage.take()).ok_or(Invalid)?;
        if !stage.tearing && self.traps.can_fire_exit() {
            self.vm.bc.run.pipes.last_mut().ok_or(Invalid)?.stage = Some(stage);
            if self.bc_trap_enter(false, false, 0)? { return Ok(true); }
            stage = self.vm.bc.run.pipes.last_mut().and_then(|p| p.stage.take()).ok_or(Invalid)?;
        }
        if !stage.tearing {
            stage.tearing = true;
            stage.exit = self.last_exit;
        }
        while !self.bc_spent() {
            if stage.left == 0 {
                let Some(pos) = self.env.len().checked_sub(1) else {
                    let Stage { env, state, prev_exit, exit, has_next, shell, fns, comps, cond_depth, .. } = KBox::into_inner(stage);
                    (self.env, self.vm.bc.fns, self.vm.bc.run.cond_depth, self.vm.bc.run.err_safe) = (env, fns, cond_depth, false);
                    if let Some((cs, def)) = comps { (self.vm.comps, self.vm.comp_default) = (cs, def); }
                    self.restore_state(state);
                    // A subshell keeps its status and drops its own pipe entry.
                    if shell { self.vm.bc.run.pipes.pop(); return Ok(false); }
                    // A substitution stage hands its status to the parent, not to PIPESTATUS.
                    let sub = self.vm.bc.run.parent.is_some() && self.vm.bc.run.pipes.len() == 1;
                    if !sub { self.bc_record_stage(exit)?; }
                    if has_next {
                        let buf = self.vm.pipes.pop().ok_or(Invalid)?;
                        self.vm.bc.run.pipes.last_mut().ok_or(Invalid)?.input = Some(buf);
                        self.last_exit = if sub { exit } else { prev_exit };
                    }
                    self.vm.bc.run.started = false;
                    return Ok(false);
                };
                let Some((name, _)) = self.env.entry(pos) else { return Err(Invalid.into()); };
                stage.left = Self::name_work(name.bytes().len(), self.env.len(), 1);
            }
            self.charge_work(1)?;
            stage.left = stage.left.saturating_sub(BYTE_CHUNK);
            if stage.left == 0 { drop(self.env.pop()); }
        }
        self.vm.bc.run.pipes.last_mut().ok_or(Invalid)?.stage = Some(stage);
        Ok(true)
    }

    // A piece fetches its value once, then copies one block per tick into the
    // open field. An empty unquoted literal opens a word that splits and globs.
    fn bc_piece(&mut self, i: &Insn) -> Result<bool, Fail> {
        // A list span caches its elements at its first element, charging one unit per element.
        {
            let m = &self.vm.bc;
            if m.run.off == 0 && m.run.held.is_none() && matches!(i.op, VAR | QVAR) {
                if let Some(name) = m.pool.slice(i.a as usize, i.b as usize) {
                    if name.first() != Some(&b'#') {
                        if let Some((base, _)) = arr_list(name) {
                            if self.vm.bc.run.param == 0 || self.vm.bc.run.elems.is_none() {
                                let elems = self.array_values(base)?;
                                if elems.len() as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Elements); }
                                self.vm.bc.run.elems = Some(elems);
                            }
                        }
                    }
                }
            }
        }
        let r = &mut self.vm.bc.run;
        let at = r.param;
        let split = r.split;
        if r.off == 0 && r.held.is_none() {
            // Coverage follows words: the command name counts the command and an
            // assignment value (an empty quote after its sign) records nothing.
            if !r.open {
                (r.open, r.start) = (true, r.values.len());
                let prev = if i.op == QUOTED && i.a == i.b && i.a > 0 && i.a as usize != self.vm.bc.pool.src_len { self.vm.bc.pool.byte(i.a as usize - 1) } else { None };
r.word_kind = match r.arr {
                    Some(a) if a.plain && !a.assoc => 0,
                    Some(_) => 1,
                    None => match prev { Some(b'=') => 1, Some(b'>' | b'<' | b'&' | b'|') => 2, _ => 0 },
                };
                let nx = self.vm.bc.chunk.as_ref().and_then(|c| c.at(i.next).ok());
                let imp_for = i.op == LIT && i.a == i.b && i.a as usize >= self.vm.bc.pool.src_len
                    && nx.as_ref().is_some_and(|n| n.op == VAR && self.vm.bc.pool.slice(n.a as usize, n.b as usize) == Some(b"@"));
                let skip_wg = r.dflags == arrays::F_WG_ONLY;
                if skip_wg { r.dflags = 0; }
                let decl_stub = skip_wg || (r.dflags != 0 && i.op == QUOTED && i.a == i.b);
                // A bare assignment status follows only substitutions of its own command.
                if !r.started {
                    let r = &mut self.vm.bc.run;
                    (r.started, r.subst, r.cmd_base, r.cov_mark) = (true, false, r.start, self.coverage.len());
                    r.cov_bounds.clear();
                    if self.bc_alias_pre_cmd() {
                        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
                        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
                        self.work.cmds.set(count);
                    } else {
                        self.bc_count("bash:cmd:SimpleCommand")?;
                    }
                } else if r.word_kind == 0 && !r.cond && !imp_for && !decl_stub
                    && !(r.calls.is_empty() && r.parent.is_none() && i.a >= self.vm.bc.own_end)
                {
                    self.hit_coverage("bash:expansion:word_glob")?;
                }
                if self.vm.bc.run.word_kind == 2 {
                    let r = &self.vm.bc.run;
                    let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
                    if r.values.len() > r.cmd_base {
                        let len = ((r.values.len() - r.cmd_base - 1) as u64).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
                        if len > cap { return Err(Fail::Arguments); }
                    }
                    if cap == 0 { return Err(Fail::Elements); }
                }
                if i.op == LIT && i.a == i.b {
                    // An associative literal word is neither split nor globbed.
                    if self.vm.bc.run.arr.is_some_and(|a| a.assoc) { return Ok(false); }
                    self.vm.bc.run.split = true;
                    let skip_ws = nx.is_some_and(|nx| {
                        (nx.op == CHILD && nx.a & 6 != 0)
                            || (matches!(nx.op, VAR | QVAR) && self.vm.bc.pool.slice(nx.a as usize, nx.b as usize)
                                .is_some_and(|n| matches!(n, b"@" | b"*" | b"$@" | b"$*") || (n.first() != Some(&b'#') && arr_list(n).is_some())))
                    });
                    if !self.vm.bc.run.cond && !skip_ws && self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty()) { self.hit_coverage("bash:expansion:word_split")?; }
                    return Ok(false);
                }
            }
            if self.vm.bc.run.esc == M_BRACE {
                let mut slot = self.vm.bc.run.brace.take();
                let mut out = KVec::new_in(&self.live);
                let pool = core::mem::replace(&mut self.vm.bc.pool, Pool::new(&self.live));
                let res = pool.slice(i.a as usize, i.b as usize).ok_or(Invalid.into()).and_then(|w| self.bc_step(|f| f.bc_brace(w, &mut slot, &mut out)));
                self.vm.bc.pool = pool;
                match res {
                    Err(f @ Fail::BraceSeq(_)) => return self.bc_abort(f),
                    Ok(false) => { self.vm.bc.run.brace = slot; return Ok(true); }
                    Ok(true) => {
                        self.vm.glob_cache.clear();
                        let r = &mut self.vm.bc.run;
                        for f in out.as_mut_slice() { r.values.try_push(core::mem::replace(f, KBytes::new_in(&self.live)))?; }
                        return Ok(false);
                    }
                    Err(e) => { self.vm.glob_cache.clear(); return Err(e); }
                }
            }
            let m = &mut self.vm.bc;
            let name = m.pool.slice(i.a as usize, i.b as usize).ok_or(Invalid)?;
            // `$@`/`$*` (quoted) and `name[@]`/`name[*]` expand element-wise; a `*` or a
            // non-argument context joins with the first IFS byte instead.
            let list = if name.first() == Some(&b'#') {
                None
            } else {
                match name {
                    b"@" | b"*" if i.op == QVAR => Some((false, name == b"*")),
                    _ if matches!(i.op, VAR | QVAR) => arr_list(name).map(|(_, s)| (true, s)),
                    _ => None,
                }
            };
            if let Some((is_arr, star0)) = list {
                let per = if is_arr { i.op == QVAR || split } else { name == b"@" };
                // An unquoted `*` list splits per element, like `@`.
                let star = (star0 && !split) || !per || m.run.arr.is_some_and(|a| a.assoc);
                let v = if is_arr {
                    self.vm.bc.run.elems.as_ref().and_then(|e| e.get(at)).map(|v| v.as_slice())
                } else {
                    self.params.get(at).map(|v| v.as_slice())
                };
                let Some(v) = v else {
                    if !star { return Ok(false); }
                    let r = &mut self.vm.bc.run;
                    if r.split { r.segs.try_push(Seg { kind: Kind::Quoted, bytes: KBytes::new_in(&self.live) })?; }
                    else { r.present = true; }
                    return Ok(false);
                };
                let mut held = KBytes::new_in(&self.live);
                if at > 0 && star { held.try_extend_from_slice(if star0 { self.ifs_sep() } else { b" " })?; }
                held.try_extend_from_slice(v)?;
                let r = &mut self.vm.bc.run;
                if at > 0 && !star && r.split { r.segs.try_push(Seg { kind: Kind::Break, bytes: KBytes::new_in(&self.live) })?; }
                if at > 0 && !star && !r.split { r.values.try_push(core::mem::replace(&mut r.field, KBytes::new_in(&self.live)))?; }
                r.held = Some(held);
            } else if i.op == VAR && name == b"@" {
                // The implicit `for` list: each parameter splits on its own and never globs, so an empty one drops.
                let r = &mut self.vm.bc.run;
                if let Some(v) = self.params.get(at) {
                    if at > 0 { r.segs.try_push(Seg { kind: Kind::Break, bytes: KBytes::new_in(&self.live) })?; }
                    let mut bytes = KBytes::new_in(&self.live);
                    bytes.try_extend_from_slice(v)?;
                    r.segs.try_push(Seg { kind: Kind::Split, bytes })?;
                    r.param = at + 1;
                    if r.param < self.params.len() { return Ok(true); }
                }
                r.param = 0;
                return Ok(false);
            } else if matches!(i.op, VAR | QVAR) {
                let pool = core::mem::replace(&mut m.pool, Pool::new(&self.live));
                // A quoted argument word takes a list's fields too, like `"$@"`.
                let r = &self.vm.bc.run;
                let (split, pat) = (r.split || (i.op == QVAR && r.word_kind == 0 && !r.cond), r.esc == M_PAT && i.op == VAR);
                let v = pool.slice(i.a as usize, i.b as usize).ok_or(Invalid.into()).and_then(|n| match n.first() {
                    Some(b'$') => self.bc_step(|f| f.bc_pexp(n, i.op == QVAR, split, pat)),
                    _ if self.vm.bc.run.arr.and_then(|a| pool.slice(a.ns as usize, a.ne as usize)) == Some(n) => self.arr_view(n, i.op == VAR).map(Ok),
                    _ => self.bc_value(n).map(Ok),
                });
                self.vm.bc.pool = pool;
                let r = &mut self.vm.bc.run;
                match v {
                    Err(f @ (Fail::Arith(_) | Fail::BadSubstitution(_))) => return self.bc_abort(f),
                    Ok(Err(mut segs)) => {
                        for s in segs.as_mut_slice() {
                            let bytes = core::mem::replace(&mut s.bytes, KBytes::new_in(&self.live));
                            if !r.split {
                                if s.kind == Kind::Break { r.values.try_push(core::mem::replace(&mut r.field, KBytes::new_in(&self.live)))?; }
                                else { r.field.try_extend_from_slice(&bytes)?; r.present = true; }
                                continue;
                            }
                            r.meta |= s.kind != Kind::Quoted && bytes.iter().any(|c| b"*?[(".contains(c));
                            r.segs.try_push(Seg { kind: s.kind, bytes })?;
                        }
                        return Ok(false);
                    }
                    Ok(Ok(v)) => { r.present |= !split && i.op == VAR; r.held = Some(v); }
                    Err(e) => return Err(e),
                }
            }
            let m = &mut self.vm.bc;
            let len = m.run.held.as_ref().map_or(i.b - i.a, |v| v.len() as u32) as usize;
            if m.run.split {
                let kind = match i.op { LIT => Kind::Text, VAR => Kind::Split, _ => Kind::Quoted };
                m.run.segs.try_push(Seg { kind, bytes: KBytes::new_in(&self.live) })?;
            } else {
                m.run.present |= matches!(i.op, QUOTED | QVAR);
                // UTF-16 units never exceed bytes: count them only past the byte limit.
                // Escapes added to pattern and regex pieces are not counted.
                let (lim, ex) = (self.shell.lim.vals[I_STRING_LENGTH], m.run.extra);
                if m.run.esc != M_ARITH && m.run.field.len().saturating_sub(ex).saturating_add(len) as u64 > lim {
                    let piece = match &m.run.held { Some(v) => v.as_slice(), None => m.pool.slice(i.a as usize, i.b as usize).ok_or(Invalid)? };
                    if syntax::utf16_len(&m.run.field).saturating_sub(ex as u64).saturating_add(syntax::utf16_len(piece)) > lim { return Err(Fail::StringLength); }
                }
            }
        }
        let m = &mut self.vm.bc;
        let r = &mut m.run;
        let src = match &r.held { Some(v) => v.as_slice(), None => m.pool.slice(i.a as usize, i.b as usize).ok_or(Invalid)? };
        let off = r.off;
        let end = off.saturating_add(BYTE_CHUNK).min(src.len());
        let part = src.get(off..end).ok_or(Invalid)?;
        let out = if r.split { &mut r.segs.last_mut().ok_or(Invalid)?.bytes } else { &mut r.field };
        let n = out.len() + part.len();
        match r.esc {
            // The shared pattern and regex word escapes.
            M_PAT if matches!(i.op, QUOTED | QVAR) => push_escaped(out, part, b"*?[]\\()|!^-@+")?,
            M_RELIT => push_escaped(out, part, b"\\^$.*+?()[]{}|")?,
            _ => out.try_extend_from_slice(part)?,
        }
        if !r.split { r.extra += out.len().saturating_sub(n); }
        r.meta |= r.split && matches!(i.op, LIT | VAR) && part.iter().any(|c| b"*?[(".contains(c));
        if end < src.len() { r.off = end; return Ok(true); }
        (r.off, r.held) = (0, None);
        // A positional or array list span resumes for its next element.
        let cont = match m.pool.slice(i.a as usize, i.b as usize) {
            Some(b"@" | b"*") => i.op == QVAR,
            Some(n) => matches!(i.op, VAR | QVAR) && n.first() != Some(&b'#') && arr_list(n).is_some(),
            None => false,
        };
        if cont {
            let is_arr = match m.pool.slice(i.a as usize, i.b as usize) {
                Some(n) if !matches!(n, b"@" | b"*") => n.first() != Some(&b'#') && arr_list(n).is_some(),
                _ => false,
            };
            let count = if is_arr { r.elems.as_ref().map_or(0, |e| e.len()) } else { self.params.len() };
            r.param = at + 1;
            if r.param < count { return Ok(true); }
            r.param = 0;
        }
        Ok(false)
    }

    // A name, `((a+b))` or `name:-word`, the only spans the compiler emits.
    pub(super) fn bc_value(&mut self, span: &[u8]) -> Result<KBytes, Fail> {
        if let Some(e) = span.strip_prefix(b"((").and_then(|e| e.strip_suffix(b"))")) {
            return self.bc_step(|f| f.eval_arith_text(e));
        }
        if matches!(span.first(), Some(b'(' | b'`')) { return Ok(self.vm.bc.run.cap.take().ok_or(Invalid)?); }
        if let Some(name) = span.strip_prefix(b"<") { return self.bc_shorthand(name.trim_ascii_start()); }
        // `${#name}` is a length; a bare `$#` stays the positional count via `scalar`.
        if let Some(rest) = span.strip_prefix(b"#") {
            if !rest.is_empty() {
                self.hit_coverage("bash:expansion:length")?;
                return self.bc_step(|f| super::arrays::bc_length(f, rest));
            }
        }
        let (name, word) = match span.iter().position(|&c| c == b':') {
            Some(p) => (span.get(..p).ok_or(Invalid)?, span.get(p + 2..)),
            None => (span, None),
        };
        if word.is_some() { self.hit_coverage("bash:expansion:default_value")?; }
        let v = self.scalar(name)?;
        if v.is_none() && word.is_none() && self.opts.nounset { return Err(Fail::Nounset(bytes_in(name, &self.live)?)); }
        let v = v.filter(|v| word.is_none() || !v.is_empty());
        Ok(match (v, word) { (Some(v), _) => v, (None, Some(w)) => bytes_in(w, &self.live)?, _ => KBytes::new_in(&self.live) })
    }

    // An arithmetic error drops the open command: its words are skipped up to
    // its invocation or assignment status, which ends with status 1.
    fn bc_abort(&mut self, fail: Fail) -> Result<bool, Fail> {
        self.bc_restore_fds();
        // An open literal leaves its target unchanged.
        if let Some(a) = self.vm.bc.run.arr {
            let name = self.bc_name(a.ns, a.ne)?;
            self.arr_finish(&name, &a, false)?;
        }
        match fail {
            Fail::BadSubstitution(t) => self.write_error(&t, b"bad substitution")?,
            Fail::Arith(m) => self.bc_arith_error(&m, false)?,
            Fail::BraceSeq(t) => self.write_error(&t, b"invalid sequence")?,
            f => return Err(f),
        }
        self.bc_clear_redir_io();
        let r = &mut self.vm.bc.run;
        r.values.truncate(r.start);
        r.segs.clear();
        r.field.clear();
        // Every per-word register restarts: the skipped END_WORD never clears them.
        (r.held, r.asm, r.rd, r.rs, r.abort, r.arr, r.elems, r.brace) = (None, None, None, None, true, None, None, None);
        (r.esc, r.extra) = (0, 0);
        (r.off, r.param, r.split, r.present, r.open, r.meta, r.fd0, r.fd0_dup, r.redir_err, r.dflags) = (0, 0, false, false, false, false, false, false, false, 0);
        Ok(false)
    }

    // A subscript arithmetic error in an assignment is a status-1 command error; a
    // readonly violation ends only its stage, with status 1 (`true`: resume at its end).
    fn bc_cmd_fail(&mut self, res: Result<(), Fail>) -> Result<bool, Fail> {
        match res {
            Err(f @ Fail::Arith(_)) => self.bc_abort(f),
            Err(Fail::Readonly(n)) if self.vm.bc.run.pipes.last().is_some_and(|p| p.stage.is_some()) => {
                self.bc_end_io();
                self.write_error(&n, b"readonly variable")?;
                self.last_exit = 1;
                Ok(self.bc_stage_unwind())
            }
            r => r.map(|()| false),
        }
    }

    fn bc_end_lease(&mut self) {
        if let Some(lease) = self.vm.bc.run.lease.take() {
            let BcLease { prior, pos, fd0 } = KBox::into_inner(lease);
            if let Some((f, loaded)) = pos { f.pos.set(f.pos.get().saturating_add(loaded.saturating_sub(self.stdin.len()))); }
            (self.stdin, self.fds.std[0]) = (prior, fd0);
        }
    }

    pub(super) fn bc_end_io(&mut self) {
        self.bc_end_lease();
        self.bc_restore_fds();
        self.bc_proc_end();
    }

    pub(super) fn bc_restore_fds(&mut self) {
        if let Some(undo) = self.vm.bc.run.undo.take() { self.fds.restore(undo); }
    }

    fn bc_prep_stdin(&mut self, mut prep: KBox<StdinPrep>) -> Result<Option<(KBox<Call>, vm::BcReady)>, Fail> {
        let (FdEntry::Input(f) | FdEntry::ReadWrite(f)) = self.fds.std[0].clone() else { let StdinPrep { call, ready, .. } = KBox::into_inner(prep); return Ok(Some((call, ready))); };
        if f.device { let StdinPrep { call, ready, .. } = KBox::into_inner(prep); return Ok(Some((call, ready))); }
        let (total, mut scratch) = (f.buf.borrow().len(), [0u8; BYTE_CHUNK]);
        while prep.at < total {
            if self.bc_spent() { self.vm.bc.run.phase = Phase::PrepStdin(prep); return Ok(None); }
            self.charge_work(1)?;
            let n = f.buf.borrow().read_at(prep.at, &mut scratch);
            if n == 0 { break; }
            prep.buf.try_append(scratch.get(..n).ok_or(Invalid)?)?;
            prep.at += n as u64;
        }
        let StdinPrep { call, ready, buf, .. } = KBox::into_inner(prep);
        let loaded = buf.len();
        let (prior, fd0) = (core::mem::replace(&mut self.stdin, buf), core::mem::replace(&mut self.fds.std[0], FdEntry::Stdin));
        let pos = (!self.fds.grouped()).then_some((f, loaded));
        self.vm.bc.run.lease = Some(KBox::try_new_in(BcLease { prior, pos, fd0 }, &self.live).map_err(|(_, e)| e)?);
        Ok(Some((call, ready)))
    }

    pub(super) fn bc_open_fail(&mut self, path: &[u8], code: Code, fd: u32) -> Result<Option<Step>, Fail> {
        let msg: &[u8] = match code {
            Code::IsDirectory => b": Is a directory\n", Code::NotDirectory => b": Not a directory\n",
            Code::NotFound => b": No such file or directory\n", Code::ReadOnly if fd < 3 => b": Read-only file system\n",
            _ if fd >= 3 => b": cannot open redirect target\n", _ => b": cannot write file\n",
        };
        let mut out = bytes_in(b"bash: ", &self.live)?;
        out.try_extend_from_slice(path)?; out.try_extend_from_slice(msg)?;
        let w = self.write_out(Chan::Stderr, &out); self.bc_restore_fds(); w?;
        (self.vm.bc.run.abort, self.vm.bc.run.redir_err) = (true, true); Ok(None)
    }

    fn bc_install_fd(&mut self, fd: u32, entry: FdEntry) -> Result<(), Fail> {
        let undo = self.vm.bc.run.undo.get_or_insert_with(|| FdUndo::new_in(&self.live, None));
        self.fds.set(fd, entry, false, undo)?;
        if fd == 0 {
            if undo.prior_stdin.is_none() { undo.prior_stdin = Some((self.fds.input, None)); }
            (self.fds.input, self.vm.bc.run.fd0, self.vm.bc.run.fd0_dup) = (StdinMode::Descriptor, true, false);
        }
        Ok(())
    }

    fn bc_redirect(&mut self, i: &Insn) -> Result<Option<Step>, Fail> {
        if let Some(rd) = self.vm.bc.run.rd.take() { return self.bc_read_redir(rd); }
        if self.vm.bc.run.rs.is_some() { return self.bc_redir2(0, 0, KBytes::new_in(&self.live), None); }
        let (mode, fd) = (i.a >> 4, i.a & 15);
        if mode > 12 { return Err(Invalid.into()); }
        let r = &mut self.vm.bc.run;
        let base = *r.marks.get(i.b as usize).ok_or(Invalid)?;
        if r.marks.len() != i.b as usize + 1 || r.values.len() != base + 1 { return Err(Invalid.into()); }
        r.marks.pop();
        let mut target = r.values.pop().ok_or(Invalid)?;
        // A here-string gains a newline, a `<<-` body loses its leading tabs; both become input.
        if mode > 9 { return self.bc_redir2(mode, fd, target, None); }
        if (3..=5).contains(&mode) {
            if mode == 3 { target.try_push(b'\n')?; }
            if mode == 5 { target = self.bc_strip_tabs(&target)?; }
            self.bc_step(|f| f.charge_work(target.len() as u64 / BYTE_CHUNK as u64 + 1))?;
            if target.len() as u64 > self.shell.lim.vals[crate::limits::I_INPUT_BYTES] { return Err(Fail::Input); }
            self.fds.check_cap(fd, false, false, self.shell.lim.vals[array::I_FILE_DESC])?;
            let mut buf = KChunks::new_in(&self.live);
            buf.try_append(&target)?;
            self.bc_install_fd(fd, FdEntry::Input(OpenFile::input_in(buf, false, &self.live)?))?;
            return Ok(None);
        }
        if target.len() > 1024 { return Err(Fail::TargetLength); }
        if target.contains(&0) {
            let mut c = KBytes::with_capacity_in(target.len(), &self.live)?;
            for &b in &target { if b != 0 { c.try_push(b)?; } }
            return self.bc_open_fail(&c, Code::NotFound, 0);
        }
        let cwd_len = if target.starts_with(b"/") { 1 } else { self.cwd.len() };
        // Resolving the target is a one-shot step, like a shared call.
        self.bc_step(|f| f.charge_work((cwd_len + target.len()) as u64 / BYTE_CHUNK as u64 + 1))?;
        let cwd = if target.starts_with(b"/") { b"/".as_slice() } else { &self.cwd };
        let Ok(path) = self.shell.root.resolve(cwd, &target) else { return self.bc_open_fail(&target, Code::NotFound, 0); };
        // Devices, host mounts, noclobber and the newer operators take the shared services.
        if mode > 5 || path.starts_with(b"/dev/") || self.shell.root.resolve_host_mount(&path).is_some() || (self.opts.noclobber && mode == 0) {
            return self.bc_redir2(mode, fd, target, Some(path));
        }
        self.fds.check_cap(fd, false, false, self.shell.lim.vals[array::I_FILE_DESC])?;
        if mode == 2 {
            let size = match self.shell.root.op(Op::Stat(&path)) {
                Ok(Ok_::Info(st)) if st.kind == FsKind::File => st.size,
                Ok(_) => return self.bc_open_fail(&target, Code::NotFound, fd),
                Err(code) => return self.bc_open_fail(&target, code, fd),
            };
            if size > self.shell.lim.vals[crate::limits::I_INPUT_BYTES] { return Err(Fail::Input); }
            let rd = KBox::try_new_in(RedirRead { path, target, fd, size, off: 0, buf: KChunks::new_in(&self.live) }, &self.live).map_err(|(_, e)| e)?;
            return self.bc_read_redir(rd);
        }
        match self.shell.root.op(Op::WriteFile { path: &path, data: b"", offset: None, truncate: mode == 0, mode: None, mtime_ms: None }) {
            Ok(_) => self.bc_install_fd(fd, FdEntry::Output(OpenFile::new_in(path, KChunks::new_in(&self.live), mode == 1, false, false, false, &self.live)?))?,
            Err(code) => return self.bc_open_fail(&target, code, fd),
        }
        Ok(None)
    }

    // A shared redirection is one measured step; the command keeps its undo or parks the setup.
    // Mode 0 with a parked setup resumes it.
    #[inline(never)]
    fn bc_redir2(&mut self, mode: u32, fd: u32, target: KBytes, path: Option<KBytes>) -> Result<Option<Step>, Fail> {
        use vm::bc_redir::BcRedirStep::{Abort, Done, Park};
        let (parked, undo) = (self.vm.bc.run.rs.take(), self.vm.bc.run.undo.take());
        let step = self.bc_step(|f| match parked {
            Some(st) => { f.vm.bc.run.undo = undo; f.bc_redir_resume(st) }
            None => f.bc_redir_op(undo, mode, fd, target, path),
        })?;
        let r = &mut self.vm.bc.run;
        match step {
            Done(undo, fd0, fd0_dup) => {
                (r.undo, r.fd0) = (Some(undo), r.fd0 | fd0);
                if fd0 { r.fd0_dup = fd0_dup; }
                Ok(None)
            }
            Park(st, step) => { r.rs = Some(st); Ok(Some(step)) }
            Abort => { (r.abort, r.redir_err) = (true, true); Ok(None) }
        }
    }

    fn bc_read_redir(&mut self, mut rd: KBox<RedirRead>) -> Result<Option<Step>, Fail> {
        while rd.off < rd.size {
            if self.bc_spent() { self.vm.bc.run.rd = Some(rd); return Ok(Some(Step::OutOfFuel)); }
            let len = (rd.size - rd.off).min(BYTE_CHUNK as u64) as u32;
            self.charge_work(1)?;
            match self.shell.root.op(Op::ReadFile { path: &rd.path, offset: rd.off, len }) {
                Ok(Ok_::Data(d)) => { rd.buf.try_append(&d)?; rd.off += d.len() as u64; if d.is_empty() { break; } }
                _ => return self.bc_open_fail(&rd.target, Code::Io, rd.fd),
            }
        }
        let RedirRead { fd, buf, .. } = KBox::into_inner(rd);
        self.bc_install_fd(fd, FdEntry::Input(OpenFile::input_in(buf, false, &self.live)?))?;
        Ok(None)
    }

    // A glob candidate uses the shared one-shot expansion and suspends on host
    // mounts. Otherwise fields and IFS delimiters load one chunk per tick.
    fn bc_end_word(&mut self) -> Result<bool, Fail> {
        let r = &mut self.vm.bc.run;
        if r.split {
            let dup_wg = r.arr.is_some_and(|a| a.plain && !a.assoc) && r.segs.iter().any(|s| s.kind == Kind::Quoted) && r.segs.iter().any(|s| s.kind == Kind::Split);
            let segs = core::mem::replace(&mut r.segs, KVec::new_in(&self.live));
            let mut values = core::mem::replace(&mut r.values, KVec::new_in(&self.live));
            let mut asm = r.asm.take();
            if dup_wg { self.hit_coverage("bash:expansion:word_glob")?; }
            let empty = |s: &Seg| s.bytes.is_empty() && s.kind != Kind::Break;
            if self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty())
                && segs.iter().all(empty)
                && segs.iter().any(|s| matches!(s.kind, Kind::Split | Kind::Field))
            {
                self.vm.bc.run.values = values;
            } else if self.vm.bc.run.meta && !self.opts.noglob {
                let (mark, len) = (self.vm.glob_ops, values.len());
                match self.bc_step(|f| f.finish_fields(&Ast::new_in(&f.live), &segs, &mut values, false)) {
                    Err(Fail::GlobHost) => {
                        self.vm.glob_ops = mark;
                        values.truncate(len);
                        let r = &mut self.vm.bc.run;
                        (r.values, r.segs) = (values, segs);
                        return Ok(false);
                    }
                    res => {
                        self.vm.glob_cache.clear();
                        let r = &mut self.vm.bc.run;
                        r.values = values;
                        res?;
                    }
                }
            } else {
                let done = self.bc_assemble(&mut asm, &segs, &mut values);
                let r = &mut self.vm.bc.run;
                r.values = values;
                if !done? { (r.segs, r.asm) = (segs, asm); return Ok(false); }
            }
            let r = &mut self.vm.bc.run;
            (r.split, r.meta) = (false, false);
        } else if r.present || !r.field.is_empty() {
            let word = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
            r.values.try_push(word)?;
        }
        let r = &mut self.vm.bc.run;
        (r.present, r.open, r.esc, r.extra) = (false, false, 0, 0);
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        // A list or command argument obeys the element limit at each completed word, before any redirect.
        if let Some(l) = r.loops.last().filter(|l| l.kind == M_FOR && l.iter == 0) {
            if r.values.len().saturating_sub(l.at) as u64 > cap { return Err(Fail::Arguments); }
        } else if r.word_kind == 0 && !r.cond && r.values.len().saturating_sub(r.cmd_base) > 1
            && (r.values.len() - r.cmd_base - 1) as u64 > cap
        {
            return Err(Fail::Arguments);
        }
        r.marks.try_push(r.start)?;
        r.elems = None;
        Ok(true)
    }

    fn bc_assemble(&self, asm: &mut Option<Asm>, segs: &[Seg], values: &mut KVec<KBytes>) -> Result<bool, Fail> {
        let ast = Ast::new_in(&self.live);
        let ex = Expander { fiber: self, ast: &ast };
        let a = match asm {
            Some(a) => a,
            None => {
                let split = self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty());
                let mut fields = Fields::new(&ex, split);
                fields.begin(values);
                asm.insert(Asm { fields, delims: Delimiters::new(), ready: false, split, seg: 0, off: 0 })
            }
        };
        // One delimiter chunk per tick: a one-tick credit makes the shared loader stop after a single chunk.
        if !a.ready {
            let saved = (self.fuel.replace(0), self.fuel_credit.replace(1));
            let done = a.delims.prepare(&ex);
            (self.fuel.set(saved.0), self.fuel_credit.set(saved.1));
            a.ready = done?;
            if !a.ready { return Ok(false); }
        }
        let Some(seg) = segs.get(a.seg) else {
            a.fields.finish(&ex, values)?;
            return Ok(true);
        };
        let piece = Piece {
            bytes: seg.bytes.get(a.off..).ok_or(Invalid)?, quoted: seg.kind == Kind::Quoted,
            split: a.split && matches!(seg.kind, Kind::Split | Kind::Field), separate: seg.kind == Kind::Break, start: a.off == 0 && seg.kind != Kind::Field,
        };
        a.off += a.fields.add(&ex, values, &a.delims, piece)?;
        if a.off >= seg.bytes.len() { (a.seg, a.off) = (a.seg + 1, 0); }
        Ok(false)
    }
}

#[cfg(feature = "test-commands")]
impl Fiber {
    fn bc_test_flow(&mut self, flow: Option<Flow>) -> Option<Step> {
        match flow {
            Some(Flow::Yield) if matches!(self.state, State::Done) => Some(self.done_step()),
            Some(Flow::Spin) => { self.state = State::Spin; Some(Step::OutOfFuel) }
            _ => None,
        }
    }
}

