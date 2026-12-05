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
        };
        self.vm.call_depth += 1;
        self.vm.frames.try_push(Frame::Func(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?))?;
        self.vm.frames.try_push(Frame::ExecCmd { cmd: func.body, in_cond: false })?;
        Ok(())
    }

    /// Leaves a function frame: positionals, program and call depth return to the caller's.
    pub(super) fn return_function(&mut self, frame: KBox<FuncFrame>) {
        let frame = KBox::into_inner(frame);
        self.params = frame.prior_params;
        self.switch_program(frame.prior_prog);
        self.vm.call_depth -= 1;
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
