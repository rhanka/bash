//! Function frames and the dynamic-scope cell stack (L5 §4.2, §5.1, §5.2).
use super::*;

/// One function call on `Vm.frames`; popping it restores the caller's view.
pub(super) struct FuncFrame {
    /// Positionals restored on return.
    prior_params: KVec<KBytes>,
    /// `FUNCNAME[0]` while the body runs.
    name: KBytes,
    /// `BASH_LINENO[0]`.
    call_line: u32,
    /// The program active at the call site (§4.3).
    prior_prog: KRc<Program>,
    /// Locals declared in this frame, in declaration order, indexed by name for O(log N) lookup.
    cells: OrderedNames<SavedCell>,
}

/// The visible binding of one name before a `local` of this frame shadowed it. Attributes are
/// global (§5.2 item 6), so only the values are saved.
pub(super) struct SavedCell {
    scalar: Option<EnvValue>,
    array: Option<ShellArray>,
}

impl Fiber {
    /// Enters `body`: checks `maxCallDepth`, swaps the positionals and the program, and pushes
    /// the frame and the body command.
    pub(super) fn call_function(&mut self, name: &[u8], args: KVec<KBytes>, func: FuncBody) -> Result<(), Fail> {
        let frame = FuncFrame {
            prior_params: core::mem::replace(&mut self.params, args),
            name: bytes_in(name, &self.live)?,
            call_line: self.vm.call_line,
            prior_prog: self.switch_program(func.prog),
            cells: OrderedNames::new_in(&self.live),
        };
        self.vm.call_depth += 1;
        self.vm.frames.try_push(Frame::Func(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?))?;
        self.vm.frames.try_push(Frame::ExecCmd { cmd: func.body, in_cond: false })?;
        Ok(())
    }

    /// Leaves a function frame: locals (in reverse declaration order), positionals, program and
    /// call depth return to the caller's. Restores every cell before reporting any budget excess.
    pub(super) fn return_function(&mut self, frame: KBox<FuncFrame>) -> Result<(), Fail> {
        self.restore_frame(frame, true).map_or(Ok(()), |e| Err(Fail::Mem(e)))
    }

    fn restore_env_slot(&mut self, name: &crate::util::Name, prev: Option<EnvValue>, err: &mut Option<MemError>) {
        match (self.env.position(name.bytes()), prev) {
            (Some(pos), Some(v)) => { self.env.replace_at(pos, v); }
            (Some(pos), None) => { self.env.remove_at(pos); }
            (None, Some(v)) => if let Err(e) = self.env.insert_shared(name, v) { err.get_or_insert(e); },
            (None, None) => {}
        }
    }

    #[inline(never)]
    fn restore_frame(&mut self, frame: KBox<FuncFrame>, check_budget: bool) -> Option<MemError> {
        let FuncFrame { prior_params, name, prior_prog, mut cells, .. } = KBox::into_inner(frame);
        self.params = prior_params;
        self.switch_program(prior_prog);
        self.vm.call_depth -= 1;
        drop(name);
        let (live_cap, shell_cap) = (self.live.cap(), self.shell.live.cap());
        self.live.set_cap(u64::MAX);
        self.shell.live.set_cap(u64::MAX);
        let mut err = None;
        reserve_scope(|| {
            while let Some((name, cell)) = cells.pop() {
                match cell.scalar {
                    Some(v) => self.restore_env_slot(&name, Some(v), &mut err),
                    None => if let Some(pos) = self.env.position(name.bytes()) { drop(self.env.remove_at(pos)); },
                }
                if check_budget {
                    match cell.array {
                        Some(a) => if let Some(s) = self.arrays.arrays.get_mut(name.bytes()) { *s = a; }
                            else if let Err(e) = bytes_in(name.bytes(), &self.live).and_then(|k| self.arrays.arrays.try_insert(k, a)) { err.get_or_insert(e); },
                        None => drop(self.arrays.arrays.remove(name.bytes())),
                    }
                }
            }
        });
        drop(cells);
        self.live.set_cap(live_cap);
        self.shell.live.set_cap(shell_cap);
        if check_budget && err.is_none() && (self.live.used() > live_cap || self.shell.live.used() > shell_cap) {
            err = Some(MemError::Limit(self.live.limit()));
        }
        err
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

    fn restore_undo(&mut self, mut undo: OrderedNames<Option<EnvValue>>) {
        while let Some((name, prev)) = undo.pop() {
            self.restore_env_slot(&name, prev, &mut None);
        }
    }

    /// Pops every frame innermost first, restoring function scopes, subshells, stages,
    /// substitutions and prefix assignments so a fatal end leaves no leaked variable.
    #[inline(never)]
    pub(in super::super) fn unwind_scopes(&mut self, exit: i32) {
        let (live_cap, shell_cap) = (self.live.cap(), self.shell.live.cap());
        self.live.set_cap(u64::MAX);
        self.shell.live.set_cap(u64::MAX);
        let mut swapped = false;
        reserve_scope(|| {
            if let Some(simple) = self.vm.simple.take() { self.restore_undo(simple.undo); }
            while let Some(frame) = self.vm.frames.pop() {
                let saved = match frame {
                    Frame::Func(f) => { self.restore_frame(f, false); continue; }
                    Frame::Restore { undo, .. } => { self.restore_undo(undo); continue; }
                    Frame::SimpleResume(_, s) => { self.restore_undo(KBox::into_inner(s).undo); continue; }
                    Frame::SubshellEnd(e) => { let SubshellEnd { env, state } = KBox::into_inner(e); (env, state) }
                    Frame::StageEnd(e) => { let StageEnd { env, state, .. } = KBox::into_inner(e); (env, state) }
                    Frame::SubstEnd(e) => { let SubstEnd { env, state, .. } = KBox::into_inner(e); (env, state) }
                    _ => continue,
                };
                self.env = saved.0;
                self.restore_state(saved.1);
                swapped = true;
            }
            if swapped { self.last_exit = exit; let _ = self.update_status(); }
        });
        self.live.set_cap(live_cap);
        self.shell.live.set_cap(shell_cap);
    }

    /// `local name` in the innermost frame (§4.2): the first declaration of `name` there saves
    /// its visible binding and unsets it, unless a prefix assignment of the call binds it.
    pub(super) fn declare_local(&mut self, name: &[u8]) -> Result<(), Fail> {
        let Some(at) = self.vm.frames.iter().rposition(|f| matches!(f, Frame::Func(_))) else {
            return Ok(());
        };
        let prefixed = self.vm.frames[..at]
            .iter()
            .rev()
            .take_while(|f| matches!(
                f,
                Frame::SetLastArg(_) | Frame::Restore { .. } | Frame::Targets(_)
                    | Frame::RedirectWrite { .. } | Frame::RestoreStdin(_) | Frame::ProcCleanup { .. }
            ))
            .any(|f| matches!(f, Frame::Restore { undo, .. } if undo.position(name).is_some()));
        let Frame::Func(frame) = &self.vm.frames[at] else { unreachable!() };
        if frame.cells.position(name).is_some() {
            return Ok(());
        }
        let cells = frame.cells.len();
        self.charge_work((1 + Self::name_work(name.len(), cells, 3) + 2 * Self::name_work(name.len(), self.env.len(), 3)) as u64)?;
        let existing_name = self.env.position(name).and_then(|pos| self.env.entry(pos).map(|(n, _)| n.clone()));
        let Frame::Func(frame) = &mut self.vm.frames[at] else { unreachable!() };
        let slot = frame.cells.len();
        let placeholder = SavedCell { scalar: None, array: None };
        match &existing_name {
            Some(shared) => { frame.cells.insert_shared(shared, placeholder)?; }
            None => { frame.cells.insert(name, placeholder)?; }
        }
        let scalar = match self.env.position(name) {
            Some(pos) if prefixed => self.env.entry(pos).map(|(_, v)| v.clone()),
            Some(pos) => Some(self.env.remove_at(pos).1),
            None => None,
        };
        let array = self.arrays.arrays.remove(name);
        let Frame::Func(frame) = &mut self.vm.frames[at] else { unreachable!() };
        frame.cells.replace_at(slot, SavedCell { scalar, array });
        Ok(())
    }

    /// `local` with no operand: the innermost frame's set scalar locals as sorted `name=value`.
    pub(super) fn print_locals(&mut self) -> Result<(), Fail> {
        let Some(Frame::Func(frame)) = self.vm.frames.iter().rev().find(|f| matches!(f, Frame::Func(_))) else {
            return Ok(());
        };
        let mut lines = KVec::new_in(&self.scratch);
        for (name, _) in frame.cells.iter() {
            if let Some(v) = self.env.get(name.bytes()) {
                let mut line = bytes_in(name.bytes(), &self.scratch)?;
                for part in [b"=".as_slice(), &v.value, b"\n"] {
                    line.try_extend_from_slice(part)?;
                }
                lines.try_push(line)?;
            }
        }
        lines.as_mut_slice().sort_unstable_by(|a, b| a.as_slice().cmp(b.as_slice()));
        for line in lines.iter() {
            self.write_out(Chan::Stdout, line)?;
        }
        Ok(())
    }

    /// Makes `prog` current, returning the prior program; `run_vm` re-enters on a change.
    fn switch_program(&mut self, prog: KRc<Program>) -> KRc<Program> {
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
    pub(in super::super) fn call_stack(&self, var: &[u8]) -> Result<Option<KVec<KBytes>>, Fail> {
        if self.vm.call_depth == 0 || !is_call_var(var) {
            return Ok(None);
        }
        self.charge_work(1 + self.vm.frames.len() as u64 / 64)?;
        let mut out = KVec::new_in(&self.live);
        for frame in self.vm.frames.iter().rev() {
            let Frame::Func(f) = frame else { continue };
            let line = super::super::expand::number(i64::from(f.call_line));
            let item: &[u8] = match var {
                b"FUNCNAME" => &f.name,
                b"BASH_LINENO" => line.bytes(),
                _ => b"main",
            };
            out.try_push(bytes_in(item, &self.live)?)?;
        }
        Ok(Some(out))
    }
}

impl Fiber {
    /// Writes `bash: ` and `parts` as one stderr line and sets the status (§8.2 rule 1).
    #[inline(never)]
    pub(super) fn diag(&mut self, parts: &[&[u8]], code: i32) -> Result<(), Fail> {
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
    pub(in super::super) fn ref_chain(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let mut cur = bytes_in(name, &self.live)?;
        for _ in 0..=NAMEREF_MAX_CHAIN {
            if !identifier(&cur) || !self.arrays.has_attr(&cur, VarAttrs::NAMEREF) {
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
            let exported = self.env.get(&end).is_some_and(|e| e.exported);
            self.env.set(&end, &value, exported)?;
        }
        Ok(())
    }
}

/// POSIX special builtins: a function of that name is fatal in posix mode (§5.1 item 1).
pub(super) fn is_special_builtin(name: &[u8]) -> bool {
    matches!(
        name,
        b":" | b"." | b"break" | b"continue" | b"eval" | b"exec" | b"exit" | b"export" | b"readonly" | b"return"
            | b"set" | b"shift" | b"trap" | b"unset"
    )
}

impl Fiber {
    /// Ends the script: ``bash: line N: `NAME': is a special builtin``, status 2.
    #[inline(never)]
    pub(super) fn special_name_def(&mut self, ast: &Ast, name: Span) -> Result<Option<Step>, Fail> {
        let line = super::super::expand::number(i64::from(self.current_line.max(1)));
        self.diag(&[b"line ", line.bytes(), b": `", ast.bytes(name), b"': is a special builtin"], 2)?;
        self.update_status()?;
        self.vm.exit_script = true;
        Ok(None)
    }
}
