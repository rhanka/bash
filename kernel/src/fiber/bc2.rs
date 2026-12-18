//! Private engine entry. Both paths use the fiber's syntax checks, FD leases,
//! host epochs and finalization. No candidate call enters the frame loop.
use super::*;
use syntax::{Command, WordPart};

mod code;

// One bounded input block until the incremental front end replaces Ast::parse.
pub(super) const WINDOW: usize = 256;

pub(super) struct Machine {
    next: usize,
}

impl Machine {
    pub(super) fn new(_: &Budget) -> Self {
        Self { next: 0 }
    }
}

impl Fiber {
    pub(super) fn begin_slice(&mut self, fuel: u64) -> Option<Step> {
        match self.state {
            State::Done => Some(self.done_step()),
            State::Ready if fuel != 0 => None,
            _ => Some(Step::OutOfFuel),
        }
    }

    pub(super) fn check_reply(&self, pending: Pending, outcome: &Outcome<'_>) -> Result<(), CallError> {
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

    // The S0 entry admits only bare custom calls. Validate the entire list before
    // publishing the first epoch. S1 replaces this cursor with the instruction PC.
    fn bare_call<'a>(&self, ast: &'a Ast, index: usize) -> Option<&'a [u8]> {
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
            .then_some(name)
    }

    pub(super) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        let program = self.vm.cur.clone().ok_or(Fail::Work)?;
        let ast = &program.ast;
        if self.vm.bc.next == 0 {
            for i in 0..ast.root.len() {
                if self.bare_call(ast, i).is_none() { return Ok(Some(self.unsupported())); }
            }
        }
        loop {
            let i = self.vm.bc.next;
            if i < ast.root.len() && !self.take_fuel() { return Ok(Some(Step::OutOfFuel)); }
            if i != 0 { self.update_status()?; }
            if i == ast.root.len() { return Ok(None); }
            let Some(name) = self.bare_call(ast, i) else { return Ok(Some(self.unsupported())) };
            let count = self.work.cmds.get();
            if count >= self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
            self.charge_work(1)?;
            self.work.cmds.set(count + 1);
            self.hit_coverage("bash:cmd:SimpleCommand")?;
            self.vm.bc.next = i.checked_add(1).ok_or(Fail::Work)?;
            match self.custom_call(name, KVec::new_in(&self.live))? {
                Flow::Host(pending, req) => return Ok(Some(self.host(pending, req))),
                Flow::Next => {}
                _ => return Err(Fail::Work),
            }
        }
    }
}
