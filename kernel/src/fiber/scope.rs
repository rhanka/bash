//! Function frames and the dynamic-scope cell stack (L5 §4.2, §5.1, §5.2).
use super::*;

/// One function call on `Vm.frames`; popping it restores the caller's view.
pub(super) struct FuncFrame {
    /// Positionals restored on return.
    prior_params: KVec<KBytes>,
    /// Which positional env mirrors (`1`..`9`, `#`, `@`, `*`) existed at entry; absent ones are
    /// removed again on return so the caller's env is restored exactly.
    pos_env: u16,
    /// `FUNCNAME[0]` while the body runs.
    name: KBytes,
    /// `BASH_LINENO[0]`.
    call_line: u32,
    /// Caller's `source` trailing args saved if a function ran mid-`source` (§4.4).
    prior_source_tail: KVec<KBytes>,
    /// The program active at the call site (§4.3).
    prior_prog: KRc<Program>,
    /// Locals declared in this frame, in declaration order, indexed by name for O(log N) lookup.
    pub(super) cells: OrderedNames<SavedCell>,
}

/// Positional env mirrors in bit order (`1`..`9`, `#`, `@`, `*`), shared by frame entry and exit.
const POS_KEYS: [&[u8]; 12] = [b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9", b"#", b"@", b"*"];

/// Worst-case `KMap` node layout mirror (`kernel/src/mem/map.rs` is read-only) for `restore_credit`.
const MAP_CAP: usize = 16;
const MAP_MAX_HEIGHT: u64 = 20;

/// Conservative `KMap` split node bound `h_max + 2` for `n_max` entries (`MIN = 8`, §4.2 `B8`).
pub(super) fn kmap_restore_nodes_for_n(n_max: u64) -> u64 {
    let mut h = 0u64;
    let mut pow8 = 1u64;
    while h < MAP_MAX_HEIGHT {
        let Some(next) = pow8.checked_mul(8) else { break };
        let Some(min_entries) = next.checked_mul(2).and_then(|v| v.checked_sub(1)) else { break };
        if min_entries > n_max {
            break;
        }
        pow8 = next;
        h += 1;
    }
    h + 2
}

/// Worst-case `KMap` split node count reachable under `max_live_bytes` (§4.2 `B8`).
#[cfg(test)]
pub(super) fn kmap_restore_nodes<K, V>(max_live_bytes: u64) -> u64 {
    let entry_bytes = (core::mem::size_of::<K>() + core::mem::size_of::<V>()).max(1) as u64;
    kmap_restore_nodes_for_n(max_live_bytes / entry_bytes)
}
#[repr(C)]
struct MapLeaf<K, V> {
    _len: u16,
    _keys: [core::mem::MaybeUninit<K>; MAP_CAP],
    _values: [core::mem::MaybeUninit<V>; MAP_CAP],
}
#[repr(C)]
struct MapInternal<K, V> {
    _leaf: MapLeaf<K, V>,
    _edges: [core::mem::MaybeUninit<core::ptr::NonNull<MapLeaf<K, V>>>; MAP_CAP + 1],
}

/// Pre-charged bytes in `Fiber.live` released automatically on drop unless taken or released.
pub(super) struct Credit {
    bytes: u64,
    budget: Budget,
}

impl Credit {
    pub(super) fn new(budget: &Budget) -> Self {
        Self { bytes: 0, budget: budget.clone() }
    }

    pub(super) fn charge(&mut self, bytes: u64) -> Result<(), MemError> {
        if bytes > 0 {
            self.budget.charge(bytes)?;
            self.bytes = self.bytes.saturating_add(bytes);
        }
        Ok(())
    }

    pub(super) fn take(&mut self) -> Self {
        Self { bytes: core::mem::take(&mut self.bytes), budget: self.budget.clone() }
    }

    pub(super) fn release_all(&mut self) {
        let bytes = core::mem::take(&mut self.bytes);
        if bytes > 0 {
            self.budget.release(bytes);
        }
    }
}

impl Drop for Credit {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// The visible binding of one name before a `local` of this frame shadowed it (L6a §4.1).
pub(super) struct SavedCell {
    pub(super) scalar: Option<EnvValue>,
    pub(super) array: Option<ShellArray>,
    pub(super) restore_credit: Credit,
    /// Prior `VarAttrs::EXPORTED` bit before this local scope.
    pub(super) was_exported: bool,
    /// Prior `VarAttrs::DECLARED` bit before this local scope.
    pub(super) was_global_declared: bool,
    /// The prefix temp-env binding of this name was materialised before the `local` (L6a §4.1):
    /// a same-frame `unset` then reveals that binding instead of wiping the value (§5.5.1 item 3).
    pub(super) temp_env_revealed: bool,
    /// A declaration of this frame then gave the local its own value (`local name=value`). A
    /// same-frame `unset` reveals the call prefix once a read or a write materialised that value.
    pub(super) local_valued: Cell<bool>,
    /// Non-restoring tombstone left by a cross-frame `unset` (L6a §4.1 item 5).
    pub(super) fully_unset: bool,
}

impl Fiber {
    /// Worst-case byte bound to reinsert one saved `OrderedNames` scalar and/or `KMap` array (§4.2).
    pub(super) fn restore_credit_bytes(&self, has_scalar: bool, has_array: bool) -> u64 {
        let max_live = self.shell.lim.vals[I_LIVE_BYTES];
        let mut bytes = 0u64;
        if has_scalar {
            let entries = (self.env.len() + 2) * core::mem::size_of::<(usize, crate::util::Name, EnvValue)>();
            let n = max_live / (core::mem::size_of::<crate::util::Name>() + core::mem::size_of::<usize>()) as u64;
            bytes = bytes.saturating_add(entries as u64).saturating_add(
                kmap_restore_nodes_for_n(n).saturating_mul(core::mem::size_of::<MapInternal<crate::util::Name, usize>>() as u64),
            );
        }
        if has_array {
            let n = max_live / (core::mem::size_of::<KBytes>() + core::mem::size_of::<ShellArray>()) as u64;
            bytes = bytes.saturating_add(
                kmap_restore_nodes_for_n(n).saturating_mul(core::mem::size_of::<MapInternal<KBytes, ShellArray>>() as u64),
            );
        }
        bytes
    }

    /// Looks up `name` in `vm.functions`, enforces `maxCallDepth`, and enters the call (§5.1).
    #[inline(never)]
    pub(super) fn try_call_function(&mut self, name: &[u8], args: &mut KVec<KBytes>, last_arg: &mut KBytes) -> Result<Option<Flow>, Fail> {
        let Some(func) = self.vm.functions.get(name).cloned() else { return Ok(None); };
        if self.vm.call_depth >= self.shell.lim.vals[I_CALL_DEPTH] {
            let f = core::str::from_utf8(name).unwrap_or("?");
            return Err(Fail::CallDepth(bytes_in(f[..f.floor_char_boundary(f.len().min(128))].as_bytes(), &self.live)?));
        }
        // Check the redirect before finish_dispatch pushes SetLastArg.
        // A redirected function call lends its input to the whole body.
        if matches!(self.vm.frames.last(), Some(Frame::FdRestore(u)) if u.prior_stdin.is_some()) {
            self.fds.input = if self.fds.input == StdinMode::Dup { StdinMode::Local } else { StdinMode::Stream };
        }
        let args = self.finish_dispatch(args, last_arg)?;
        self.call_function(name, args, func)?;
        Ok(Some(Flow::Next))
    }

    /// Enters `body`: checks `maxCallDepth`, swaps the positionals and the program, and schedules
    /// the body command with its definition redirections (§5.1, §5.10.6).
    #[inline(never)]
    pub(super) fn call_function(&mut self, name: &[u8], args: KVec<KBytes>, func: FuncBody) -> Result<(), Fail> {
        self.vm.frames.try_reserve(2)?;
        let in_cond = self.cur_in_cond();
        let prog = func.prog.clone();
        let mut pos_env: u16 = 0;
        for (bit, key) in POS_KEYS.iter().enumerate() {
            if self.env.get(key).is_some() {
                pos_env |= 1u16 << bit;
            }
        }
        let prior_source_tail = if self.vm.source_tail.is_empty() {
            KVec::new_in(&self.live)
        } else {
            core::mem::replace(&mut self.vm.source_tail, KVec::new_in(&self.live))
        };
        let frame = FuncFrame {
            prior_params: core::mem::replace(&mut self.params, args),
            pos_env,
            name: bytes_in(name, &self.live)?,
            call_line: self.vm.call_line,
            prior_source_tail,
            prior_prog: self.switch_program(func.prog),
            cells: OrderedNames::new_in(&self.live),
        };
        let boxed = KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?;
        self.vm.call_depth += 1;
        self.vm.frames.try_push(Frame::Func(boxed))?;
        if !func.redirs.is_empty() {
            self.vm.frames.try_push(Frame::ExecCmd { cmd: func.body, in_cond })?;
            self.push_redir_setup(func.redirs, RedirPolicy::Scoped, false)?;
        } else {
            self.schedule_cmd(&prog, func.body, in_cond)?;
        }
        Ok(())
    }

    /// Leaves a function frame: locals (in reverse declaration order), positionals, program and
    /// call depth return to the caller's. Restores every cell before reporting any budget excess.
    pub(super) fn return_function(&mut self, frame: KBox<FuncFrame>) -> Result<(), Fail> {
        self.restore_frame(frame, true)
    }

    pub(super) fn restore_env_slot(&mut self, name: &crate::util::Name, prev: Option<EnvValue>, err: &mut Option<MemError>) {
        match (self.env.position(name.bytes()), prev) {
            (Some(pos), Some(v)) => { self.env.replace_at(pos, v); }
            (Some(pos), None) => { self.env.remove_at(pos); }
            (None, Some(v)) => if let Err(e) = self.env.insert_shared(name, v) { err.get_or_insert(e); },
            (None, None) => {}
        }
    }

    /// Applies one saved cell: scalar, array and declared/exported bits return to `name`.
    pub(super) fn restore_cell(&mut self, name: &crate::util::Name, mut cell: SavedCell, check_budget: bool, err: &mut Option<MemError>) {
        cell.restore_credit.release_all();
        match cell.scalar {
            Some(v) => self.restore_env_slot(name, Some(v), err),
            None => if let Some(pos) = self.env.position(name.bytes()) { drop(self.env.remove_at(pos)); },
        }
        if check_budget {
            match cell.array {
                Some(a) => if let Some(s) = self.arrays.arrays.get_mut(name.bytes()) { *s = a; }
                    else if let Err(e) = bytes_in(name.bytes(), &self.live).and_then(|k| self.arrays.arrays.try_insert(k, a)) { err.get_or_insert(e); },
                None => drop(self.arrays.arrays.remove(name.bytes())),
            }
            for (was, bit) in [(cell.was_global_declared, VarAttrs::DECLARED), (cell.was_exported, VarAttrs::EXPORTED)] {
                if was {
                    if let Err(e) = self.arrays.set_attr(name.bytes(), bit, &self.live) { err.get_or_insert(e); }
                } else {
                    self.arrays.clear_attr(name.bytes(), bit);
                }
            }
        }
    }

    #[inline(never)]
    fn restore_frame(&mut self, frame: KBox<FuncFrame>, check_budget: bool) -> Result<(), Fail> {
        let FuncFrame { prior_params, pos_env, name, prior_source_tail, prior_prog, mut cells, .. } =
            KBox::into_inner(frame);
        let old_params = core::mem::replace(&mut self.params, prior_params).len();
        self.switch_program(prior_prog);
        self.vm.call_depth -= 1;
        self.traps.clamp_err_depth(self.vm.call_depth);
        if !prior_source_tail.is_empty() {
            self.vm.source_tail = prior_source_tail;
        }
        drop(name);
        let mut err = None;
        reserve_scope(|| {
            while let Some((name, cell)) = cells.pop() {
                if !cell.fully_unset {
                    self.restore_cell(&name, cell, check_budget, &mut err);
                }
            }
        });
        drop(cells);
        if let Some(e) = err {
            return Err(Fail::Mem(e));
        }
        if self.env.get(b"#").is_some() || self.env.get(b"@").is_some() || self.env.get(b"1").is_some() {
            let res = self.sync_positional_env(old_params, false);
            if check_budget {
                res?;
            }
        }
        for (bit, key) in POS_KEYS.iter().enumerate() {
            if pos_env & (1u16 << bit) == 0 {
                if let Some(pos) = self.env.position(key) {
                    drop(self.env.remove_at(pos));
                }
            }
        }
        Ok(())
    }

    /// Locals of the innermost function frame. A subshell, pipeline stage or substitution restores
    /// this count on exit, so a local it declared never restores the caller's value twice (§4.2).
    pub(super) fn frame_cells(&self) -> usize {
        match self.vm.frames.iter().rev().find(|f| matches!(f, Frame::Func(_))) {
            Some(Frame::Func(f)) if self.vm.call_depth > 0 => f.cells.len(),
            _ => 0,
        }
    }

    pub(super) fn truncate_cells(&mut self, len: usize) {
        if self.vm.call_depth > 0 {
            if let Some(Frame::Func(f)) = self.vm.frames.iter_mut().rev().find(|f| matches!(f, Frame::Func(_))) {
                while f.cells.len() > len {
                    f.cells.pop();
                }
            }
        }
    }

    pub(super) fn restore_undo(&mut self, mut undo: OrderedNames<Option<EnvValue>>) {
        while let Some((name, prev)) = undo.pop() {
            self.restore_env_slot(&name, prev, &mut None);
        }
    }

    fn unwind_one_frame(&mut self, frame: Frame, full: bool) -> bool {
        let saved = match frame {
            Frame::Func(f) => { let _ = self.restore_frame(f, false); return false; }
            Frame::AliasPop => { self.alias_cov_finish(); drop(self.vm.alias_active.pop()); return false; }
            Frame::ScriptEnd(e) => { self.restore_script(e); return true; }
            Frame::ProgEnd(pe) => { let _ = self.end_program(pe, false); return false; }
            Frame::Restore { undo, mut credit, .. } => {
                credit.release_all();
                self.restore_undo(undo);
                return false;
            }
            Frame::SimpleResume(_, s) => {
                let mut s = KBox::into_inner(s);
                s.undo_credit.release_all();
                self.restore_undo(s.undo);
                return false;
            }
            Frame::SubshellEnd(e) => {
                let SubshellEnd { env, state, comps, comp_default, .. } = KBox::into_inner(e);
                if full {
                    self.vm.comps = comps;
                    self.vm.comp_default = comp_default;
                }
                (env, state)
            }
            Frame::StageEnd(e) => {
                let StageEnd { env, state, next_stage, .. } = KBox::into_inner(e);
                if full && next_stage.is_some() { let _ = self.vm.pipes.pop(); }
                (env, state)
            }
            Frame::SubstEnd(e) => {
                let SubstEnd { env, state, kind } = KBox::into_inner(e);
                if full && !matches!(kind, super::subst::SubstKind::Consumer(..)) {
                    let _ = self.vm.pipes.pop();
                    self.vm.subst_depth = self.vm.subst_depth.saturating_sub(1);
                }
                (env, state)
            }
            Frame::Nested { io, phase, depth, script, timeout, .. } => {
                // A loader that never entered and a flush that already restored its child
                // have no save here. The top of nested_state then belongs to the caller.
                let (env, stdin) = if nested_has_scope(phase) {
                    match self.vm.nested_state.last_mut() {
                        Some(top) => (top.nested_env.take(), top.nested_stdin.take()),
                        None => (None, None),
                    }
                } else {
                    if matches!(phase, N_INIT | N_UNENTERED) {
                        self.nested_env = None;
                        if script != 0 {
                            self.script = None;
                            self.script_mode = 0;
                        }
                    }
                    (None, None)
                };
                let swapped = env.is_some();
                self.restore_nested(depth, env, stdin, io);
                // The capture's caller is discarded too. Release its restored
                // buffer before the next enclosing scope changes stdin.
                if matches!(timeout, NestedTimeout::Capture) { self.unmount_stdin(); }
                if timeout.captures(phase) { let _ = self.vm.pipes.pop(); let _ = self.vm.pipes.pop(); }
                return swapped;
            }
            Frame::FdRestore(u) => { self.fds.restore(KBox::into_inner(u)); return false; }
            Frame::BareFdEnd(st) | Frame::RedirSetup(st) if full => {
                self.restore_redir_setup(KBox::into_inner(st));
                return false;
            }
            Frame::Xtrace(st) if full => {
                self.switch_program(st.prior_prog.clone());
                return false;
            }
            Frame::PipelineEnd { pipe_kind: 2, .. } if full => {
                if let Some(start) = self.vm.opt.pipe_starts.pop() {
                    self.vm.opt.pipe_vals.truncate(start as usize);
                }
                return false;
            }
            Frame::ProcCleanup { fd, path, .. } if full => {
                let _ = self.shell.root.op(crate::fs::Op::Remove { path: &path, recursive: false, force: true });
                if self.vm.proc_fds == 1u64 << fd {
                    let _ = self.shell.root.op(crate::fs::Op::Remove { path: b"/dev/fd", recursive: false, force: true });
                }
                self.vm.proc_fds &= !(1u64 << fd);
                self.fd_enter();
                return false;
            }
            _ => return false,
        };
        self.env = saved.0;
        self.restore_state(saved.1);
        true
    }

    #[inline(never)]
    pub(in super::super) fn expire_timeout(&mut self, owner_idx: usize) {
        reserve_scope(|| {
            while self.vm.frames.len() > owner_idx + 1 {
                if let Some(frame) = self.vm.frames.pop() {
                    self.unwind_one_frame(frame, true);
                }
            }
            if let Some(Frame::Nested { timeout, phase, .. }) = self.vm.frames.as_mut_slice().get_mut(owner_idx) {
                if timeout.captures(*phase) {
                    let _ = self.vm.pipes.pop();
                    let _ = self.vm.pipes.pop();
                }
                *timeout = NestedTimeout::None;
                *phase = N_EXPIRED;
            }
            self.vm.exit_script = false;
            self.vm.early_exit = false;
        });
    }

    /// Pops every frame innermost first, restoring function scopes, subshells, stages,
    /// substitutions and prefix assignments so a fatal end leaves no leaked variable.
    #[inline(never)]
    pub(in super::super) fn unwind_scopes(&mut self, exit: i32) {
        let mut swapped = false;
        reserve_scope(|| {
            // A fatal end can interrupt a child with its own redirected input.
            if self.vm.io.stdin_lease.is_some() { self.unmount_stdin(); }
            if let Some(mut simple) = self.vm.simple.take() {
                simple.undo_credit.release_all();
                self.restore_undo(simple.undo);
            }
            while let Some(frame) = self.vm.frames.pop() {
                if self.unwind_one_frame(frame, false) {
                    swapped = true;
                }
            }
            if swapped { self.last_exit = exit; let _ = self.update_status(); }
        });
    }

    /// `local name` in the innermost frame (§4.2): the first declaration of `name` there saves
    /// its visible binding and unsets it, unless a prefix assignment of the call binds it.
    #[inline(never)]
    pub(super) fn declare_local(&mut self, name: &[u8]) -> Result<(), Fail> {
        let Some(at) = self.vm.frames.iter().rposition(|f| matches!(f, Frame::Func(_))) else {
            return Ok(());
        };
        let prefixed = self.vm.frames[..at]
            .iter()
            .rev()
            .take_while(|f| matches!(
                f,
                Frame::SetLastArg(_) | Frame::Restore { .. } | Frame::FdRestore(_) | Frame::ProcCleanup { .. }
            ))
            .any(|f| matches!(f, Frame::Restore { undo, .. } if undo.position(name).is_some()));
        let (exists, cells) = match &self.vm.frames[at] {
            Frame::Func(frame) => (frame.cells.get(name).is_some_and(|c| !c.fully_unset), frame.cells.len()),
            _ => (false, 0),
        };
        if exists {
            return Ok(());
        }
        if let Frame::Func(f) = &mut self.vm.frames[at] {
            if let Some(p) = f.cells.position(name) { drop(f.cells.remove_at(p)); }
        }
        self.charge_work((1 + Self::name_work(name.len(), cells, 3) + 2 * Self::name_work(name.len(), self.env.len(), 3)) as u64)?;
        let pos = self.env.position(name);
        let existing_name = pos.and_then(|p| self.env.entry(p).map(|(n, _)| n.clone()));
        let has_array = self.arrays.arrays.contains_key(name);
        let mut restore_credit = Credit::new(&self.live);
        let extra_key = if has_array { name.len() as u64 } else { 0 };
        restore_credit.charge(self.restore_credit_bytes(pos.is_some(), has_array) + extra_key)?;
        let was_exported = self.arrays.has_attr(name, VarAttrs::EXPORTED);
        let was_global_declared = self.arrays.has_attr(name, VarAttrs::DECLARED);
        let temp_env_revealed = prefixed && pos.and_then(|p| self.env.entry(p)).is_some_and(|(_, v)| v.materialized.get());
        let Frame::Func(frame) = &mut self.vm.frames[at] else { return Ok(()) };
        let slot = frame.cells.len();
        let placeholder = SavedCell { scalar: None, array: None, restore_credit: Credit::new(&self.live), was_exported: false, was_global_declared: false, temp_env_revealed: false, local_valued: Cell::new(false), fully_unset: false };
        match &existing_name {
            Some(shared) => { frame.cells.insert_shared(shared, placeholder)?; }
            None => { frame.cells.insert(name, placeholder)?; }
        }
        let scalar = match pos {
            Some(pos) if prefixed => self.env.entry(pos).map(|(_, v)| v.clone()),
            Some(pos) => Some(self.env.remove_at(pos).1),
            None => None,
        };
        let array = self.arrays.arrays.remove(name);
        let Frame::Func(frame) = &mut self.vm.frames[at] else { return Ok(()) };
        drop(frame.cells.replace_at(slot, SavedCell { scalar, array, restore_credit, was_exported, was_global_declared, temp_env_revealed, local_valued: Cell::new(false), fully_unset: false }));
        Ok(())
    }

    /// Records that a declaration of this frame gave the local `name` its own value
    /// (`local name=value`, §5.5.1 item 3): a same-frame `unset` then reveals the call prefix
    /// again once a read or a write materialised that value.
    pub(super) fn mark_local_valued(&self, name: &[u8]) {
        if let Some(Frame::Func(fr)) = self.vm.frames.iter().rev().find(|f| matches!(f, Frame::Func(_))) {
            if let Some(c) = fr.cells.get(name) { c.local_valued.set(true); }
        }
    }

    /// True when the innermost function frame already holds a cell for `name`.
    pub(super) fn innermost_has_cell(&self, name: &[u8]) -> bool {
        matches!(self.vm.frames.iter().rev().find(|f| matches!(f, Frame::Func(_))), Some(Frame::Func(fr)) if fr.cells.get(name).is_some_and(|c| !c.fully_unset))
    }

    /// `local` with no operand: the innermost frame's set scalar locals as sorted `name=value`.
    pub(super) fn print_locals(&mut self) -> Result<(), Fail> {
        let Some(Frame::Func(frame)) = self.vm.frames.iter().rev().find(|f| matches!(f, Frame::Func(_))) else {
            return Ok(());
        };
        let mut names: KVec<KBytes> = KVec::new_in(&self.scratch);
        for (name, _) in frame.cells.iter() {
            if self.env.get(name.bytes()).is_some() {
                names.try_push(bytes_in(name.bytes(), &self.scratch)?)?;
            }
        }
        self.charge_work(1 + (names.len() as u64 * (1 + u64::from((names.len().max(1) as u64).ilog2()))) / 16)?;
        Self::sort_kbytes(names.as_mut_slice());
        let mut lines: KVec<KBytes> = KVec::new_in(&self.scratch);
        for name in names.iter() {
            if let Some(v) = self.env.get(name) {
                let mut line = bytes_in(name, &self.scratch)?;
                for part in [b"=".as_slice(), &v.value, b"\n"] {
                    line.try_extend_from_slice(part)?;
                }
                lines.try_push(line)?;
            }
        }
        for line in lines.iter() {
            self.write_out(Chan::Stdout, line)?;
        }
        Ok(())
    }

    /// Makes `prog` current, returning the prior program; `run_vm` re-enters on a change.
    pub(super) fn switch_program(&mut self, prog: KRc<Program>) -> KRc<Program> {
        let prior = self.vm.cur.replace(prog).expect("running program");
        if !KRc::ptr_eq(&prior, self.vm.cur.as_ref().expect("just set")) {
            self.vm.switched = true;
        }
        prior
    }
}

/// Names whose value is a view of the call stack (§5.1 item 3).
pub(in super::super) fn is_call_var(name: &[u8]) -> bool {
    matches!(name, b"FUNCNAME" | b"BASH_LINENO" | b"BASH_SOURCE")
}

impl Fiber {
    /// `FUNCNAME`, `BASH_LINENO` or `BASH_SOURCE`, innermost call first and with no trailing
    /// `main` entry; `None` outside any function or for another name.
    #[inline(never)]
    pub(in super::super) fn call_stack(&self, var: &[u8]) -> Result<Option<KVec<KBytes>>, Fail> {
        if self.vm.call_depth == 0 || !is_call_var(var) {
            return Ok(None);
        }
        if self.vm.call_depth > self.shell.lim.vals[I_ARRAY_ELEMENTS] {
            return Err(Fail::Elements);
        }
        self.charge_work(1 + self.vm.frames.len() as u64 / 64)?;
        let mut out = KVec::with_capacity_in(self.vm.call_depth as usize, &self.live)?;
        let mut prog = self.vm.cur.as_deref();
        for frame in self.vm.frames.iter().rev() {
            match frame {
                Frame::ScriptEnd(_) => break,
                Frame::ProgEnd(pe) => prog = Some(&pe.prior),
                Frame::Xtrace(st) => prog = Some(&st.prior_prog),
                Frame::Func(f) => {
                    let line = super::super::expand::number(i64::from(f.call_line));
                    let item: &[u8] = match var {
                        b"FUNCNAME" => &f.name,
                        b"BASH_LINENO" => line.bytes(),
                        _ => prog.and_then(|p| p.source_name.as_deref()).map_or(b"main".as_slice(), KBytes::as_slice),
                    };
                    out.try_push(self.copy_charged(item)?)?;
                    prog = Some(&f.prior_prog);
                }
                Frame::Nested { script: 1.., .. } => break,
                _ => {}
            }
        }
        Ok(Some(out))
    }
}

impl Fiber {
    /// Writes `bash: ` and `parts` as one stderr line and sets the status (§8.2 rule 1).
    #[inline(never)]
    pub(in crate::fiber) fn diag(&mut self, parts: &[&[u8]], code: i32) -> Result<(), Fail> {
        let len = 7 + parts.iter().map(|p| p.len()).sum::<usize>();
        if !self.out_len_ok(len as u64) {
            return Err(Fail::Output);
        }
        self.write_out(Chan::Stderr, b"bash: ")?;
        for part in parts {
            self.write_out(Chan::Stderr, part)?;
        }
        self.write_out(Chan::Stderr, b"\n")?;
        self.last_exit = code;
        Ok(())
    }

    /// `local` outside a function fails; with no operand it lists the frame's locals. `false`:
    /// the builtin is done.
    pub(super) fn local_prelude(&mut self, flags: &DeclareFlags, operands: bool) -> Result<bool, Fail> {
        if !flags.is_local {
            return Ok(true);
        }
        if self.vm.call_depth == 0 {
            self.diag(&[b"local: can only be used in a function"], 1)?;
            return Ok(false);
        }
        if !operands {
            self.last_exit = 0;
            self.print_locals()?;
        }
        Ok(operands)
    }
}

/// Links followed through `declare -n` references before a chain counts as circular (§5.5).
const NAMEREF_MAX_CHAIN: usize = 100;

impl Fiber {
    /// The end of the nameref chain from `name`: the first name that is not a reference or whose
    /// target is empty; `None` when the chain is circular or longer than `NAMEREF_MAX_CHAIN`.
    #[inline(never)]
    pub(in super::super) fn ref_chain(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let mut cur = bytes_in(name, &self.live)?;
        for _ in 0..=NAMEREF_MAX_CHAIN {
            if !identifier(&cur) || !self.arrays.has_attr(&cur, VarAttrs::NAMEREF) || self.arrays.has_attr(&cur, VarAttrs::INERT_NAMEREF) {
                return Ok(Some(cur));
            }
            match self.env.get(&cur) {
                Some(e) if !e.value.is_empty() => cur = self.copy_charged(&e.value)?,
                _ => return Ok(Some(cur)),
            }
        }
        Ok(None)
    }

    /// `name=value` through the nameref `name` (§5.5): the chain's end receives the value (an
    /// element for an `a[i]` target); a circular chain fails with status 1; an empty target is
    /// re-targeted only to the name of an existing variable, otherwise nothing happens.
    pub(super) fn assign_ref(&mut self, name: &[u8], mut value: KBytes, append: bool) -> Result<(), Fail> {
        let Some(end) = self.ref_chain(name)? else {
            self.diag(&[name, b": circular name reference"], 1)?;
            self.vm.last_subst_exit = Some(1);
            return Ok(());
        };
        if !self.arrays.has_attr(&end, VarAttrs::NAMEREF) {
            if append {
                if let Some(mut prev) = self.scalar(&end)? {
                    self.charge_work(1 + ((prev.len() + value.len()) / BYTE_CHUNK) as u64)?;
                    prev.try_extend_from_slice(&value)?;
                    value = prev;
                }
            }
            return self.assign_param(&end, value).map(drop);
        }
        if identifier(&value) && (self.env.get(&value).is_some() || self.arrays.arrays.contains_key(value.as_slice())) {
            let exported = self.opts.allexport
                || self.arrays.has_attr(&end, VarAttrs::EXPORTED)
                || self.env.get(&end).is_some_and(|e| e.exported);
            self.env.set(&end, &value, exported)?;
        }
        Ok(())
    }

    /// Stores formatted bytes for `printf -v`, returning false for a circular nameref.
    pub(crate) fn assign_from_command(&mut self, name: &[u8], value: &[u8]) -> Result<bool, Fail> {
        let Some(target) = self.ref_chain(name)? else { return Ok(false); };
        let subscript = param::split_sub(&target);
        let base = subscript.map_or(target.as_slice(), |(base, _)| base);
        if self.is_readonly(base) {
            return Err(Fail::Readonly(bytes_in(base, &self.live)?));
        }
        if let Some((_, subscript)) = subscript {
            self.assign_subscript(base, subscript, value, false)?;
        } else if self.arrays.has_attr(base, VarAttrs::NAMEREF)
            && !self.arrays.has_attr(base, VarAttrs::INERT_NAMEREF)
        {
            self.assign_ref(base, bytes_in(value, &self.live)?, false)?;
        } else {
            let exported = self.env.get(base).is_some_and(|entry| entry.exported);
            self.env.set(base, value, exported)?;
        }
        Ok(true)
    }
}

/// Parses a leading signed base-10 integer matching JS `parseInt(arg, 10)` when `>= 1`.
pub(super) fn parse_loop_count(mut s: &[u8]) -> Option<usize> {
    while let Some((_, r)) = s.split_first().filter(|(b, _)| b.is_ascii_whitespace() || **b == 0x0b) { s = r; }
    let neg = s.first() == Some(&b'-');
    if matches!(s.first(), Some(b'-' | b'+')) { s = &s[1..]; }
    let (mut digits, mut nz, mut acc) = (0usize, false, 0usize);
    for &b in s.iter().take_while(|b| b.is_ascii_digit()) {
        digits += 1;
        nz |= b != b'0';
        acc = acc.saturating_mul(10).saturating_add(usize::from(b - b'0'));
    }
    (digits > 0 && !neg && nz).then_some(acc)
}

/// POSIX special builtins: a function of that name is fatal in posix mode (§5.1 item 1).
pub(super) fn is_special_builtin(name: &[u8]) -> bool {
    super::builtins::is_posix_special(name)
}

impl Fiber {
    /// Saves `$1..$9`, `$#`, `$@` for `source f.sh a1 ...`, leaving `${10}+` and `$*` untouched (§5.9.2).
    pub(super) fn enter_source_params(&mut self, args: KVec<KBytes>) -> Result<super::program::SavedSourceParams, Fail> {
        let mut next_tail = KVec::new_in(&self.live);
        let tail_src = self.params.get(9..).unwrap_or(self.vm.source_tail.as_slice());
        next_tail.try_reserve_exact(tail_src.len())?;
        for p in tail_src { next_tail.try_push(bytes_in(p, &self.live)?)?; }
        let prior_tail = core::mem::replace(&mut self.vm.source_tail, next_tail);
        let prior_params = core::mem::replace(&mut self.params, args);
        let saved = super::program::SavedSourceParams { prior_params, prior_tail };
        if let Err(error) = self.sync_source_pos_env() {
            let _ = reserve_scope(|| self.exit_source_params(saved));
            return Err(error);
        }
        Ok(saved)
    }

    pub(super) fn exit_source_params(&mut self, sp: super::program::SavedSourceParams) -> Result<(), Fail> {
        self.params = sp.prior_params;
        self.vm.source_tail = sp.prior_tail;
        self.sync_source_pos_env()
    }

    fn sync_source_pos_env(&mut self) -> Result<(), Fail> {
        if self.env.get(b"#").is_none() && self.env.get(b"@").is_none() && self.env.get(b"1").is_none() {
            return Ok(());
        }
        for i in 1..=9usize {
            let key = super::super::expand::number(i as i64);
            if let Some(p) = self.params.get(i - 1) { self.env.set(key.bytes(), p, false)?; }
            else if let Some(pos) = self.env.position(key.bytes()) { drop(self.env.remove_at(pos)); }
        }
        let mut all = KBytes::new_in(&self.live);
        for (i, p) in self.params.iter().enumerate() {
            if i > 0 { all.try_push(b' ')?; }
            all.try_extend_from_slice(p)?;
        }
        self.env.set(b"#", super::super::expand::number(self.params.len() as i64).bytes(), false)?;
        Ok(self.env.set(b"@", &all, false)?)
    }
}

impl Fiber {
    /// Ends the enclosing subshell/stage/substitution or script: ``bash: line N: `NAME': is a special builtin``, status 2.
    #[inline(never)]
    pub(super) fn special_name_def(&mut self, ast: &Ast, name: Span) -> Result<Option<Step>, Fail> {
        let line = super::super::expand::number(i64::from(self.current_line.max(1)));
        self.diag(&[b"line ", line.bytes(), b": `", ast.bytes(name), b"': is a special builtin"], 2)?;
        if matches!(self.unwind_scope_exit()?, Flow::Exit) {
            self.vm.exit_script = true;
        }
        Ok(None)
    }
}
