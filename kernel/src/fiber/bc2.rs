//! Private engine entry. Both paths use the fiber's syntax checks, FD leases,
//! host epochs and finalization. No candidate call enters the frame loop.
use super::*;
use syntax::{Command, WordPart};

mod code;
mod dispatch;
use code::{Check, Chunk, Emitter, END_WORD, EXIT, INVOKE, LIT, RETURN, ROOT};

// One bounded input block until the incremental front end replaces Ast::parse.
pub(super) const WINDOW: usize = 256;

pub(super) struct Machine {
    next: usize,
    run: dispatch::Run,
    end: u64,
    fs_len: usize,
    writing: Option<Emitter>,
    checking: Option<Check>,
    chunk: Option<Chunk>,
}

impl Machine {
    pub(super) fn new(live: &Budget) -> Self {
        Self { run: dispatch::Run::new(live), end: 0, fs_len: 0, next: 0, writing: Some(Emitter::new(live)), checking: None, chunk: None }
    }
}

impl Fiber {
    pub(super) fn begin_slice(&mut self, fuel: u64) -> Option<Step> {
        match self.state {
            State::Done => Some(self.done_step()),
            State::Ready if fuel != 0 => {
                if self.work.get() == u64::MAX { return Some(self.end_fail(Fail::Work)); }
                self.vm.bc.end = self.work.get().saturating_add(fuel.saturating_mul(16));
                None
            }
            _ => Some(Step::OutOfFuel),
        }
    }

    pub(super) fn arm_request(&mut self, request: &HostReq) -> Result<(), Fail> {
        if self.epoch == u64::MAX { return Err(Fail::Work); }
        self.charge_work(1)?;
        if let HostReq::FsBatch { ops, .. } = request { self.vm.bc.fs_len = ops.len(); }
        Ok(())
    }

    // The shared work account survives suspension. Only an actual run on a
    // ready fiber may grant a new slice, never a pending run or a reply.
    pub(crate) fn bc_spent(&self) -> bool {
        self.work.get() >= self.vm.bc.end || self.should_yield_observability()
            || self.shell.root.link_exhausted()
    }

    fn bc_credit(&self) -> Result<bool, Fail> {
        if self.work.get() == u64::MAX { return Err(Fail::Work); }
        Ok(!self.bc_spent())
    }

    pub(super) fn check_reply(&self, pending: Pending, outcome: &Outcome<'_>) -> Result<(), CallError> {
        if matches!(pending, Pending::Kernel | Pending::ResolveStat) {
            match outcome {
                Outcome::Fs(list) if list.len() == self.vm.bc.fs_len => {
                    let slot = list.len().checked_sub(1).ok_or(CallError::BadState)?;
                    match (pending, list.at(slot)) {
                        (_, Some(Err(_))) | (Pending::ResolveStat, Some(Ok(BatchOk::Info(_)))) => {}
                        (Pending::Kernel, Some(Ok(BatchOk::Data(bytes)))) if bytes.len() <= BYTE_CHUNK => {}
                        _ => return Err(CallError::BadState),
                    }
                }
                Outcome::Denied | Outcome::LimitExceeded(_) => {}
                _ => return Err(CallError::BadState),
            }
        }
        if matches!(pending, Pending::Custom) && !matches!(outcome, Outcome::CommandExit(_)
            | Outcome::Denied | Outcome::Failed(_) | Outcome::LimitExceeded(_)) {
            return Err(CallError::BadState);
        }
        Ok(())
    }

    pub(super) fn unsupported(&mut self) -> Step {
        self.finish_msg(2, Status::Completed, None, true, &[b"sh2: unsupported\n"]);
        self.done_step()
    }

    fn bare_call(&self, ast: &Ast, index: usize) -> Option<syntax::Span> {
        let id = ast.stmt_lists.get(ast.root.range())?.get(index)?;
        let stmt = ast.stmts.get(id.0 as usize)?;
        let [pipe] = ast.pipelines.get(stmt.pipelines.range())? else { return None };
        if stmt.background || stmt.deferred_error.is_some() || pipe.has_negation || pipe.timed {
            return None;
        }
        let [cmd] = ast.cmd_lists.get(pipe.commands.range())? else { return None };
        let Command::Simple(simple) = ast.commands.get(cmd.0 as usize)? else { return None };
        if !simple.assigns.is_empty() || !simple.args.is_empty() || !simple.redirs.is_empty() {
            return None;
        }
        let word = ast.words.get(simple.name?.0 as usize)?;
        let [WordPart::Literal(span)] = ast.parts.get(word.parts.range())? else { return None };
        let name = ast.bytes.get(span.range())?;
        (self.shell.is_custom(name) && self.bypass.as_ref().is_none_or(|s| s.as_str().as_bytes() != name))
            .then_some(*span)
    }

    // Admit the entire list before the first call. Each poll emits one bare
    // command or visits one instruction, including the terminal return.
    fn prepare_chunk(&mut self, ast: &Ast) -> Result<Option<Step>, Fail> {
        while self.vm.bc.chunk.is_none() {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            self.charge_work(1)?;
            if let Some(check) = self.vm.bc.checking.as_mut() {
                if check.step(&[])? {
                    let m = &mut self.vm.bc;
                    let done = m.checking.take().ok_or(code::Fault::Invalid)?;
                    m.chunk = Some(done.finish()?);
                    m.next = 0;
                }
                continue;
            }
            let index = self.vm.bc.next;
            if index < ast.root.len() {
                let Some(name) = self.bare_call(ast, index) else { return Ok(Some(self.unsupported())) };
                let m = &mut self.vm.bc;
                let code = m.writing.as_mut().ok_or(code::Fault::Invalid)?;
                code.emit(LIT, &[name.start, name.end])?;
                code.emit(END_WORD, &[])?;
                code.emit(INVOKE, &[0, 1])?;
                m.next = index.checked_add(1).ok_or(code::Fault::Invalid)?;
            } else {
                let m = &mut self.vm.bc;
                let mut code = m.writing.take().ok_or(code::Fault::Invalid)?;
                code.emit(RETURN, &[EXIT])?;
                m.checking = Some(Check::begin(code, ROOT, ast.bytes.len())?);
            }
        }
        Ok(None)
    }

    pub(super) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        let program = self.vm.cur.clone().ok_or(code::Fault::Invalid)?;
        let ast = &program.ast;
        if let Some(step) = self.prepare_chunk(ast)? { return Ok(Some(step)); }
        loop {
            let i = self.vm.bc.next;
            if i < ast.root.len() && !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            if i != 0 { self.update_status()?; }
            if i == ast.root.len() { return Ok(None); }
            let Some(name) = self.bare_call(ast, i) else { return Ok(Some(self.unsupported())) };
            let count = self.work.cmds.get();
            if count >= self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
            self.charge_work(1)?;
            self.work.cmds.set(count + 1);
            self.hit_coverage("bash:cmd:SimpleCommand")?;
            self.vm.bc.next = i.checked_add(1).ok_or(Fail::Work)?;
            match self.custom_call(ast.bytes(name), KVec::new_in(&self.live))? {
                Flow::Host(pending, req) => return Ok(Some(self.host(pending, req))),
                Flow::Next => {}
                _ => return Err(Fail::Work),
            }
        }
    }
}
