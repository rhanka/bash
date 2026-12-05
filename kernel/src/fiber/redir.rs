//! Redirections (L4-3): targets expand after the command words (`ambiguous redirect`, `failglob`,
//! substitutions), then each redirection applies in order. Undo frames go below the command's
//! continuation frame so they run once it ends. Any form not listed here fails closed.
use super::*;

/// `targets` slots naming the shell's own stdout and stderr (for `2>&1` without a pipe).
pub(crate) const OUT_SLOT: usize = usize::MAX;
pub(crate) const ERR_SLOT: usize = usize::MAX - 1;

pub(super) struct RedirSetup {
    redirs: Span,
    idx: usize,
    ev: Option<KBox<WordEval>>,
    /// An output file whose host-mount open is in flight: path and redirected fds.
    opening: Option<(KBytes, [bool; 2])>,
}

impl RedirSetup {
    pub(super) fn new(redirs: Span) -> Self {
        Self { redirs, idx: 0, ev: None, opening: None }
    }
}

enum Fail2 {
    Fatal(Fail),
    Message(KBytes),
}

impl From<Fail> for Fail2 {
    fn from(f: Fail) -> Self {
        Self::Fatal(f)
    }
}

impl From<MemError> for Fail2 {
    fn from(e: MemError) -> Self {
        Self::Fatal(e.into())
    }
}

impl Fiber {
    /// Inserts an undo frame below the continuation (the top frame).
    fn push_undo(&mut self, frame: Frame) -> Result<(), Fail> {
        let at = self.vm.frames.len().saturating_sub(1);
        Ok(self.vm.frames.try_insert(at, frame)?)
    }

    pub(super) fn step_redirs(&mut self, ast: &Ast, mut st: KBox<RedirSetup>) -> Result<Option<Step>, Fail> {
        loop {
            match self.redir_one(ast, &mut st) {
                Ok(Some(true)) => st.idx += 1,
                Ok(Some(false)) => return Ok(None),
                Ok(None) => {
                    let req = self.vm.subst_req.take();
                    let host = self.vm.host_req.take();
                    self.vm.frames.try_push(Frame::RedirSetup(st))?;
                    if let Some(part) = req {
                        self.start_subst(ast, part, 2)?;
                        return Ok(None);
                    }
                    let req = host.expect("redirection waits on a host call");
                    return Ok(Some(self.host(Pending::Redirect, req)));
                }
                Err(Fail2::Fatal(f)) => return Err(f),
                Err(Fail2::Message(msg)) => {
                    self.vm.frames.pop();
                    self.write_out(Chan::Stderr, &msg)?;
                    self.last_exit = 1;
                    return Ok(None);
                }
            }
        }
    }

    /// Applies redirection `st.idx`: `Some(true)` done, `Some(false)` no more, `None` suspended.
}
