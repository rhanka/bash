//! Shared FD scheduling helpers for compound stdin mode and LIFO FD unwinds.
//! Host-mount I/O, write flushing and descriptor redirections reuse `bc2/redir.rs`.
use super::*;
use crate::fiber::fdtab::{FdEntry, StdinMode};

impl Fiber {
    pub(super) fn bc_compound_stdin_mode(&mut self) {
        if !self.vm.bc.run.fd0 { return; }
        let saved = match &self.fds.std[0] { FdEntry::Input(f) if self.vm.bc.run.fd0_dup => Some(f.group_pos.replace(f.pos.get())), _ => None };
        if let Some(Some((_, cur))) = self.vm.bc.run.undo.as_mut().map(|u| &mut u.prior_stdin) { *cur = saved; }
        self.fds.input = if saved.is_some() { StdinMode::Group } else { StdinMode::Stream };
    }

    pub(super) fn bc_pop_cundo(&mut self, to: usize) {
        while self.vm.bc.run.cundo.len() > to { if let Some(Some(u)) = self.vm.bc.run.cundo.pop() { self.fds.restore(u); } }
    }
}
