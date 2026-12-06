//! Per-fiber file-descriptor table and pre-reserved zero-allocation undo (L5-3a, §4.4).
use super::Fail;
use crate::mem::{Budget, KBytes, KChunks, KRc, KVec, MemResult};
use core::cell::Cell;

/// Open output file description shared across `dup` aliases; separate opens hold independent `pos`
/// starting at `0` after open-time truncation (`Q-R1c` Variant B / V20).
pub(crate) struct OutFile {
    pub path: KBytes,
    pub pos: Cell<u64>,
    pub append: bool,
    pub host_mount: bool,
    pub explicit_offset: Cell<bool>,
}

#[derive(Clone)]
pub(crate) enum FdEntry {
    Stdout,
    Stderr,
    Stdin,
    /// Pipeline or command-substitution capture buffer (`vm.pipes[idx]`).
    Pipe(usize),
    /// `<`, `<<`, `<<-`, `<<<`: open-time snapshot charged to `Fiber.live`; `pos` shared on `dup`.
    Input { data: KRc<KChunks>, pos: KRc<Cell<u64>>, #[allow(dead_code)] device: bool },
    /// `>`, `>|`, `>>`, `&>`, `&>>`: truncated once at open time when `!append`.
    Output(KRc<OutFile>),
    /// `/dev/null` sink; never touches the filesystem.
    Null,
    /// Descriptor closed (`n>&-` / `n<&-`).
    Closed,
}

impl FdEntry {
    pub(crate) fn is_readable(&self) -> bool { matches!(self, Self::Stdin | Self::Input { .. } | Self::Null) }
    pub(crate) fn is_writable(&self) -> bool { matches!(self, Self::Stdout | Self::Stderr | Self::Pipe(_) | Self::Output(_) | Self::Null) }
}

/// Pre-reserved undo record restoring `FdTable` with zero heap allocation (§4.4).
pub(crate) struct FdUndo {
    prior: KVec<(u32, Option<FdEntry>)>,
    prior_persistent_std: Option<u8>,
    /// Pre-reserved undo slot count for every `(fd >= 3, Some(_))` recorded in `prior`.
    saved_user: usize,
}

impl FdUndo {
    pub(crate) fn new_in(live: &Budget, persistent_std: Option<u8>) -> Self {
        Self { prior: KVec::new_in(live), prior_persistent_std: persistent_std, saved_user: 0 }
    }
    pub(crate) fn is_empty(&self) -> bool { self.prior.is_empty() }
    fn has(&self, fd: u32) -> bool { self.prior.iter().any(|&(n, _)| n == fd) }
    fn record(&mut self, fd: u32, prev: Option<FdEntry>) { if !self.has(fd) { let _ = self.prior.try_push((fd, prev)); } }
}

pub(crate) struct FdTable {
    pub std: [FdEntry; 3],
    pub user: KVec<(u32, FdEntry)>,
    #[allow(dead_code)]
    pub next_var_fd: u32,
    pub persistent_std: u8,
    undo_slots: usize,
}

impl FdTable {
    pub(crate) fn new_in(live: &Budget) -> Self {
        Self {
            std: [FdEntry::Stdin, FdEntry::Stdout, FdEntry::Stderr],
            user: KVec::new_in(live), next_var_fd: 10, persistent_std: 0, undo_slots: 0,
        }
    }
    pub(crate) fn get(&self, fd: u32) -> Option<&FdEntry> {
        if fd < 3 { Some(&self.std[fd as usize]) }
        else { self.user.binary_search_by_key(&fd, |&(n, _)| n).ok().map(|i| &self.user[i].1) }
    }
    pub(crate) fn has_user(&self, fd: u32) -> bool {
        fd >= 3 && self.user.binary_search_by_key(&fd, |&(n, _)| n).is_ok()
    }
    pub(crate) fn open_count(&self) -> usize {
        self.user.len() + self.persistent_std.count_ones() as usize
    }
    /// Enforces `maxFileDescriptors` before opening/creating any target file (§4.4).
    pub(crate) fn check_cap(&self, fd: u32, move_from_user: bool, persistent: bool, cap: u64) -> Result<(), Fail> {
        let adds = if fd >= 3 { usize::from(!self.has_user(fd) && !move_from_user) }
            else if persistent { usize::from((self.persistent_std & (1 << fd)) == 0) }
            else { 0 };
        if (self.open_count() + adds) as u64 > cap { Err(Fail::FdLimit(cap)) } else { Ok(()) }
    }
    fn reserve_user_undo(&mut self, fd: u32, undo: &mut FdUndo) -> Result<(), Fail> {
        if !undo.has(fd) {
            self.user.try_reserve(1 + self.undo_slots)?;
            self.undo_slots += 1;
            undo.saved_user += 1;
        }
        Ok(())
    }
    #[inline(never)]
    pub(crate) fn set(&mut self, fd: u32, entry: FdEntry, persistent: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        undo.prior.try_reserve(1)?;
        if fd < 3 {
            let prev = core::mem::replace(&mut self.std[fd as usize], entry);
            undo.record(fd, Some(prev));
            if persistent { self.persistent_std |= 1 << fd; }
            return Ok(());
        }
        match self.user.binary_search_by_key(&fd, |&(n, _)| n) {
            Ok(i) => {
                self.reserve_user_undo(fd, undo)?;
                let prev = core::mem::replace(&mut self.user.as_mut_slice()[i].1, entry);
                undo.record(fd, Some(prev));
            }
            Err(i) => { self.user.try_reserve(1 + self.undo_slots)?; self.user.try_insert(i, (fd, entry))?; undo.record(fd, None); }
        }
        Ok(())
    }
    #[inline(never)]
    pub(crate) fn close(&mut self, fd: u32, persistent: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        undo.prior.try_reserve(1)?;
        if fd < 3 {
            let prev = core::mem::replace(&mut self.std[fd as usize], FdEntry::Closed);
            undo.record(fd, Some(prev));
            if persistent { self.persistent_std &= !(1 << fd); }
            return Ok(());
        }
        if let Ok(i) = self.user.binary_search_by_key(&fd, |&(n, _)| n) {
            self.reserve_user_undo(fd, undo)?;
            let (_, prev) = self.user.remove(i);
            undo.record(fd, Some(prev));
        }
        Ok(())
    }
    pub(crate) fn commit_persistent(&mut self, undo: FdUndo) {
        self.undo_slots = self.undo_slots.saturating_sub(undo.saved_user);
    }
    #[inline(never)]
    pub(crate) fn restore(&mut self, mut undo: FdUndo) {
        self.undo_slots = self.undo_slots.saturating_sub(undo.saved_user);
        if let Some(bits) = undo.prior_persistent_std { self.persistent_std = bits; }
        while let Some((fd, prev)) = undo.prior.pop() {
            if fd < 3 {
                self.std[fd as usize] = prev.unwrap_or(FdEntry::Closed);
            } else {
                match (self.user.binary_search_by_key(&fd, |&(n, _)| n), prev) {
                    (Ok(i), Some(entry)) => self.user.as_mut_slice()[i].1 = entry,
                    (Ok(i), None) => { self.user.remove(i); }
                    (Err(i), Some(entry)) => {
                        let res = self.user.try_insert(i, (fd, entry));
                        debug_assert!(res.is_ok(), "pre-reserved FdTable undo slot missing");
                    }
                    (Err(_), None) => {}
                }
            }
        }
    }
    #[inline(never)]
    pub(crate) fn mark_shared_output(&self, path: &[u8]) -> bool {
        let mut found = false;
        for entry in self.std.iter().chain(self.user.iter().map(|(_, e)| e)) {
            if let FdEntry::Output(out) = entry {
                if out.path.as_slice() == path {
                    out.explicit_offset.set(true);
                    found = true;
                }
            }
        }
        found
    }
    #[inline(never)]
    pub(crate) fn try_clone_in(&self, live: &Budget) -> MemResult<Self> {
        let mut user = KVec::with_capacity_in(self.user.len() + self.undo_slots, live)?;
        for (fd, entry) in self.user.iter() { user.try_push((*fd, entry.clone()))?; }
        Ok(Self { std: self.std.clone(), user, next_var_fd: self.next_var_fd, persistent_std: self.persistent_std, undo_slots: self.undo_slots })
    }
}
