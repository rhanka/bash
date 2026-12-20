//! Private engine entry. Both paths use the fiber's syntax checks, FD leases,
//! host epochs and finalization. No candidate call enters the frame loop.
use super::*;

mod arrays;
mod brace;
mod builtins;
pub(super) use builtins::{is_io_builtin, is_wrapper};
mod code;
mod compile;
mod diag;
mod dispatch;
mod fdsched;
mod lex;
mod pexp;
mod quote;
pub(super) mod sites;
use code::{Check, Chunk, Emitter, END_WORD, EXIT, INVOKE, LIT, RETURN, ROOT};

/// Combined immutable source (`0..src_len`) and appended decoded/continuation bytes (`src_len..`).
pub(super) struct Pool {
    pub(super) src: KBytes,
    pub(super) extra: KBytes,
    pub(super) src_len: usize,
}

impl Pool {
    pub(super) fn new(live: &Budget) -> Self {
        Self { src: KBytes::new_in(live), extra: KBytes::new_in(live), src_len: 0 }
    }
    pub(super) fn len(&self) -> usize { self.src_len + self.extra.len() }
    pub(super) fn byte(&self, pos: usize) -> Option<u8> {
        if pos < self.src_len { self.src.get(pos).copied() }
        else { self.extra.get(pos - self.src_len).copied() }
    }
    pub(super) fn slice(&self, a: usize, b: usize) -> Option<&[u8]> {
        if b <= self.src_len { self.src.get(a..b) }
        else if a >= self.src_len { self.extra.get(a - self.src_len..b - self.src_len) }
        else { None }
    }
}

const REQ_FS: u8 = 1;
const REQ_DONE: u8 = 2;
const REQ_CLOCK: u8 = 3;
const REQ_FETCH: u8 = 4;
const REQ_DATA: u8 = 5;
const REQ_CUSTOM: u8 = 6;

struct BcCapture {
    parent: KBox<Machine>,
    frame: KBox<dyn CmdFrame>,
    env: Env,
    stdin: KChunks,
    io: fdio::ParkedIo,
}

pub(super) struct Machine {
    pool: Pool,
    front: compile::Front,
    run: dispatch::Run,
    end: u64,
    s_last: u64,
    req_kind: u8,
    blank_done: bool,
    fs_ops: KVec<(u8, u32)>,
    writing: Option<Emitter>,
    checking: Option<Check>,
    chunk: Option<Chunk>,
    // Defined functions: name span and body start; compile-time body source spans for `type`.
    fns: KVec<(u32, u32, u32)>,
    cap_nest: Option<KBox<BcCapture>>,
    fn_spans: KVec<(u32, u32, u32)>,
}

impl Machine {
    pub(super) fn new(live: &Budget) -> Self {
        Self {
            pool: Pool::new(live), front: compile::Front::new(live),
            run: dispatch::Run::new(live), end: 0, s_last: 0, req_kind: 0, blank_done: false, fs_ops: KVec::new_in(live),
            writing: Some(Emitter::new(live)), checking: None, chunk: None, fns: KVec::new_in(live),
            cap_nest: None,
            fn_spans: KVec::new_in(live),
        }
    }
}

fn batch_tag(op: &crate::fs::BatchOp) -> (u8, u32) {
    use crate::fs::BatchOp::*;
    match op {
        Stat(_) | Lstat(_) => (1, 0),
        Exists(_) => (2, 0),
        ReadLink(_) | RealPath(_) => (3, 0),
        ReadDir(_) => (4, 0),
        ReadDirPlus(_) | Walk { .. } => (5, 0),
        AllPaths => (6, 0),
        ReadFile { len, .. } => (7, *len),
        _ => (0, 0),
    }
}

fn batch_ok_matches(tag: u8, cap: u32, ok: &BatchOk<'_>) -> bool {
    match (tag, ok) {
        (0, BatchOk::None) | (1, BatchOk::Info(_)) | (2, BatchOk::Flag(_))
        | (3, BatchOk::Path(_)) | (4, BatchOk::Entries(_))
        | (5, BatchOk::EntriesPlus(_)) | (6, BatchOk::Paths(_)) => true,
        (7, BatchOk::Data(bytes)) => bytes.len() <= cap as usize,
        _ => false,
    }
}

impl Fiber {
    pub(super) fn bc_prepare(&mut self, source: KBytes) -> Option<Step> {
        let cap = self.shell.lim.vals[I_SOURCE_BYTES];
        if let Some((units, bytes)) = self.overflow {
            if units > cap || bytes > cap { return Some(self.finish_prepare_err(0, cap, None)); }
            if let Some(fail) = self.take_failure() { return Some(self.end_fail(fail)); }
            return Some(self.finish_prepare_err(1, units, None));
        }
        if source.len() as u64 > cap { return Some(self.finish_prepare_err(0, cap, None)); }
        if let Some(fail) = self.take_failure() { return Some(self.end_fail(fail)); }
        self.vm.bc.pool.src = source;
        None
    }

    pub(super) fn begin_slice(&mut self, fuel: u64) -> Option<Step> {
        match self.state {
            State::Done => Some(self.done_step()),
            State::Ready if fuel != 0 => {
                if self.work.get() == u64::MAX { return Some(self.end_fail(Fail::Work)); }
                self.vm.bc.s_last = 0;
                self.vm.bc.end = self.work.get().saturating_add(fuel.saturating_mul(16));
                None
            }
            _ => Some(Step::OutOfFuel),
        }
    }

    pub(super) fn arm_request(&mut self, request: &HostReq) -> Result<(), Fail> {
        if self.epoch == u64::MAX { return Err(Fail::Work); }
        self.charge_work(1)?;
        self.vm.bc.fs_ops.clear();
        self.vm.bc.req_kind = match request {
            HostReq::FsBatch { ops, .. } => {
                for op in ops.iter() { self.vm.bc.fs_ops.try_push(batch_tag(op))?; }
                REQ_FS
            }
            HostReq::LazyFile(_) | HostReq::Sleep(_) => REQ_DONE,
            HostReq::Clock | HostReq::TraceClock => REQ_CLOCK,
            HostReq::FetchCall { .. } => REQ_FETCH,
            #[cfg(feature = "test-commands")]
            HostReq::Fetch { .. } => REQ_FETCH,
            HostReq::Entropy(_) => REQ_DATA,
            HostReq::Custom { .. } => REQ_CUSTOM,
        };
        Ok(())
    }

    // The shared work account survives suspension. Only an actual run on a
    // ready fiber may grant a new slice, never a pending run or a reply.
    pub(crate) fn bc_spent(&self) -> bool {
        self.work.get() >= self.vm.bc.end || self.should_yield_observability()
            || self.shell.root.link_exhausted()
    }

    // A shared one-shot call (arithmetic, a shell builtin, a glob) starts only with
    // slice credit and runs to completion on the true work account, so hard limits trip
    // at one point for every fuel. It is the one crossing step: a poll spends at most
    // 16 × max(fuel, 16) ticks plus s_last, the largest such call in the poll.
    pub(super) fn bc_step<T>(&mut self, f: impl FnOnce(&mut Self) -> Result<T, Fail>) -> Result<T, Fail> {
        let w = self.work.get();
        let r = f(self);
        let m = &mut self.vm.bc;
        m.s_last = m.s_last.max(self.work.get().saturating_sub(w));
        r
    }

    pub(super) fn bc_credit(&self) -> Result<bool, Fail> {
        if self.work.get() == u64::MAX { return Err(Fail::Work); }
        Ok(!self.bc_spent())
    }

    pub(super) fn check_reply(&self, pending: Pending, outcome: &Outcome<'_>) -> Result<(), CallError> {
        if matches!(outcome, Outcome::Denied | Outcome::LimitExceeded(_)) { return Ok(()); }
        let ok = match (pending, self.vm.bc.req_kind, outcome) {
            (Pending::Kernel | Pending::ResolveStat | Pending::Glob | Pending::Redirect | Pending::RedirRead, REQ_FS, Outcome::Fs(list))
                if list.len() == self.vm.bc.fs_ops.len() =>
            {
                self.vm.bc.fs_ops.iter().enumerate().all(|(idx, &(tag, cap))| match list.at(idx) {
                    Some(Err(_)) => true,
                    Some(Ok(val)) => batch_ok_matches(tag, cap, &val),
                    None => false,
                })
            }
            (Pending::Kernel, REQ_FS, Outcome::Failed(_)) => true,
            // Like shipped, a redirection reads any other reply as an I/O error.
            (Pending::Redirect | Pending::RedirRead, REQ_FS, _) => true,
            (Pending::Kernel, REQ_DONE, Outcome::Completed | Outcome::Failed(_)) => true,
            (Pending::Kernel, REQ_CLOCK, Outcome::Clock { .. } | Outcome::Failed(_)) => true,
            (Pending::Kernel, REQ_FETCH, Outcome::FetchReply(_) | Outcome::FetchError(_)) => true,
            #[cfg(feature = "test-commands")]
            (Pending::Kernel, REQ_FETCH, Outcome::Fetched(_) | Outcome::NetFailed(_)) => true,
            (Pending::Kernel, REQ_DATA, Outcome::Data(_)) => true,
            (Pending::Custom, REQ_CUSTOM, Outcome::CommandExit(_) | Outcome::Failed(_)) => true,
            _ => false,
        };
        if !ok { return Err(CallError::BadState); }
        Ok(())
    }

    pub(super) fn bc_capture_enter(&mut self, frame: Option<KBox<dyn CmdFrame>>, argv: KVec<KBytes>, src: KBytes) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_SOURCE_BYTES];
        if src.len() as u64 > cap || syntax::utf16_len(&src) > cap { return Err(Fail::SourceBytes(cap)); }
        let caller = frame.or_else(|| self.active.take()).ok_or(Fail::Unsupported("nested: missing caller"))?;
        self.vm.nested_state.try_reserve(1)?;
        self.vm.pipes.try_reserve(2)?;
        let io = self.vm.io.park();
        let env = self.enter_nested_script(b"bash", argv)?;
        let stdin = core::mem::replace(&mut self.stdin, KChunks::new_in(&self.live));
        self.fds.std[0] = FdEntry::Stdin;
        self.capture_nested_output()?;
        let (end, s_last) = (self.vm.bc.end, self.vm.bc.s_last);
        let mut child = Machine::new(&self.live);
        (child.end, child.s_last, child.pool.src) = (end, s_last, src);
        let parent = KBox::try_new_in(core::mem::replace(&mut self.vm.bc, child), &self.live).map_err(|(_, e)| e)?;
        let nest = KBox::try_new_in(BcCapture { parent, frame: caller, env, stdin, io }, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.cap_nest = Some(nest);
        Ok(())
    }

    pub(super) fn bc_capture_exit(&mut self) -> Result<Option<Step>, Fail> {
        let Some(nest) = self.vm.bc.cap_nest.take() else { return Ok(None) };
        let (end, s_last) = (self.vm.bc.end, self.vm.bc.s_last);
        let BcCapture { parent, frame, env, stdin, io } = KBox::into_inner(nest);
        self.vm.bc = KBox::into_inner(parent);
        (self.vm.bc.end, self.vm.bc.s_last, self.vm.exit_script) = (end, s_last, false);
        self.restore_nested(false, Some(env), Some(stdin), io);
        self.vm.pipes.pop();
        let mut stdout = self.vm.pipes.pop().ok_or(Fail::Unsupported("nested: missing output"))?;
        self.step_command(frame, Some(Outcome::Captured(&mut stdout)))
    }

    pub(super) fn unsupported(&mut self) -> Step {
        self.finish_msg(2, Status::Completed, None, true, &[b"sh2: unsupported\n"]);
        self.done_step()
    }
    pub(super) fn bc_syntax(&mut self, line: u32, col: u32, parts: &[&[u8]]) -> Step {
        let mut t = Diagnostic::new();
        t.push(b"bash: ");
        if col == u32::MAX { t.push(b"line "); t.push_u64(u64::from(line)); t.push(b": "); }
        else { t.push(b"syntax error: Parse error at "); t.push_u64(u64::from(line)); t.push(b":"); t.push_u64(u64::from(col)); t.push(b": "); }
        for p in parts { t.push(p); }
        t.push(b"\n");
        self.finish_msg(2, Status::Completed, None, true, &[t.bytes()]);
        self.done_step()
    }
}

#[cfg(test)]
mod s4a_tests;
#[cfg(test)]
mod s4b_tests;
#[cfg(test)]
mod s4b2_tests;
#[cfg(test)]
mod s5b_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod s4b3_tests;
#[cfg(test)]
mod s4c_tests;
#[cfg(test)]
mod s7a_tests;
#[cfg(test)]
mod s6a_tests;
#[cfg(test)]
mod s5c_tests;
#[cfg(test)]
mod s5c2_tests;
#[cfg(test)]
mod s5c3_tests;
