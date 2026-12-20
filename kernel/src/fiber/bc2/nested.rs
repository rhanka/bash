//! Candidate bridge to the shared nested-argv, timeout and nested-script execution frames.
use super::*;

impl Fiber {
    /// Steps the top parked nested frame (`Frame::Nested` or `Frame::SourceLoad`)
    /// without entering the legacy AST frame loop.
    #[inline(never)]
    pub(in crate::fiber) fn bc_nested(&mut self) -> Result<Option<Step>, Fail> {
        let Some(frame) = self.vm.frames.pop() else { return Ok(None); };
        match frame {
            Frame::SourceLoad(st) => self.step_source_load(st),
            Frame::SetLastArg(arg) => { self.last_arg = arg; Ok(None) }
            Frame::FdRestore(u) => { self.fds.restore(KBox::into_inner(u)); Ok(None) }
            Frame::Nested {
                frame: req_frame,
                mut argv,
                name,
                io,
                empty,
                mut depth,
                cmd_hit,
                script,
                phase: N_INIT,
                timeout,
            } if script != 0 => {
                // Enter nested script bodies (`bash -c`, `sh -c`, `awk` pipe) in bc2
                // rather than pushing legacy AST `StmtList` frames.
                let lim = self.shell.lim.vals;
                if !depth {
                    if self.exec_depth.saturating_add(1) > lim[I_EXEC_DEPTH] {
                        return Err(Fail::ExecDepth);
                    }
                    self.exec_depth = self.exec_depth.saturating_add(1);
                    depth = true;
                    for arg in argv.iter() {
                        self.charge_work(1 + (arg.len() / BYTE_CHUNK) as u64)?;
                    }
                }
                let timed = matches!(timeout, NestedTimeout::Active(_));
                if timed || matches!(timeout, NestedTimeout::Capture) {
                    self.vm.pipes.try_reserve(2)?;
                }
                self.script_mode = 0;
                let Some(src) = self.script.take() else {
                    let file = bytes_in(&name, &self.scratch)?;
                    self.park_marker(
                        req_frame, argv, name, PathSearch::default(), None, None,
                        io, empty, depth, cmd_hit, script, N_INIT, timeout,
                    )?;
                    self.push_script_load(&file, script)?;
                    return Ok(None);
                };
                let cap = lim[I_SOURCE_BYTES];
                if src.len() as u64 > cap || utf16_len(&src) > cap {
                    return Err(Fail::SourceBytes(cap));
                }
                let args = core::mem::replace(&mut argv, KVec::new_in(&self.live));
                let env = Some(self.enter_nested_script(if empty { b"bash" } else { &name }, args)?);
                let stdin = if empty {
                    let s = Some(core::mem::replace(&mut self.stdin, KChunks::new_in(&self.live)));
                    self.fds.std[0] = FdEntry::Stdin;
                    self.capture_nested_output()?;
                    s
                } else {
                    None
                };
                self.park_marker(
                    req_frame, argv, name, PathSearch::default(), env, stdin,
                    io, empty, depth, cmd_hit, script, N_DISPATCH, timeout,
                )?;
                let floor = self.vm.frames.len();
                match self.bc_push_precompiled(&src, floor)? {
                    Some(true) => {}
                    Some(false) => self.last_exit = 0,
                    None if empty => self.bc_push_script(src, floor)?,
                    None => return Err(Fail::Unsupported("nested: script")),
                }
                Ok(None)
            }
            Frame::Nested { .. } => self.step_nested(frame),
            other => {
                let _ = self.vm.frames.try_push(other);
                Err(Fail::Unsupported("nested: frame"))
            }
        }
    }
}
