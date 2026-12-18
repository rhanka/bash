//! Per-fiber file-descriptor table and pre-reserved zero-allocation undo (L5-3a, §4.4).
use super::Fail;
use crate::mem::{Budget, KBytes, KChunks, KRc, KVec, MemResult};
use core::cell::{Cell, RefCell};

/// Shared open-file description for `<`, `>`, `>>`, `<>` (§4.4, `Q-R1c` Variant B / V20).
/// `buf` allocates nothing for output-only opens; `path` allocates nothing for input-only opens.
pub(crate) struct OpenFile {
    pub path: KBytes,
    pub buf: RefCell<KChunks>,
    pub pos: Cell<u64>,
    /// The current <&N body shares this cursor across stage and substitution tables.
    pub group_pos: Cell<u64>,
    pub append: bool,
    pub host_mount: bool,
    pub explicit_offset: Cell<bool>,
    pub device: bool,
}

impl OpenFile {
    #[inline(never)]
    pub(crate) fn new_in(
        path: KBytes, buf: KChunks, append: bool, host_mount: bool, explicit_offset: bool, device: bool, live: &Budget,
    ) -> Result<KRc<Self>, Fail> {
        KRc::try_new_in(Self {
            path, buf: RefCell::new(buf), pos: Cell::new(0), group_pos: Cell::new(0),
            append, host_mount, explicit_offset: Cell::new(explicit_offset), device,
        }, live).map_err(|(_, e)| e.into())
    }
    pub(crate) fn input_in(chunks: KChunks, device: bool, live: &Budget) -> Result<KRc<Self>, Fail> {
        Self::new_in(KBytes::new_in(live), chunks, false, false, false, device, live)
    }
}

#[derive(Clone)]
pub(crate) enum FdEntry {
    Stdout,
    Stderr,
    Stdin,
    /// A downstream command reads bytes from this pipe.
    Pipeline(usize),
    /// Command substitution and other text capture buffers (`vm.pipes[idx]`).
    Pipe(usize),
    /// `<`, `<<`, `<<-`, `<<<`: open-time snapshot charged to `Fiber.live`; `pos` shared on `dup`.
    Input(KRc<OpenFile>),
    /// `>`, `>|`, `>>`, `&>`, `&>>`: truncated once at open time when `!append`.
    Output(KRc<OpenFile>),
    /// `<>`: coherent read-write description sharing `buf` and `pos` across `dup` and subshells.
    ReadWrite(KRc<OpenFile>),
    /// `/dev/null` sink; never touches the filesystem.
    Null,
    /// Descriptor closed (`n>&-` / `n<&-`).
    Closed,
}

impl FdEntry {
    pub(crate) fn is_readable(&self) -> bool {
        matches!(self, Self::Stdin | Self::Input(_) | Self::ReadWrite(_) | Self::Null)
    }
    pub(crate) fn is_writable(&self) -> bool {
        matches!(self, Self::Stdout | Self::Stderr | Self::Pipe(_) | Self::Pipeline(_) | Self::Output(_) | Self::ReadWrite(_) | Self::Null)
    }
}

/// Pre-reserved undo record restoring `FdTable` with zero heap allocation (§4.4).
pub(crate) struct FdUndo {
    prior: KVec<(u32, bool, Option<FdEntry>)>,
    prior_persistent_std: Option<u8>,
    pub(super) prior_stdin: Option<(StdinMode, Option<u64>)>,
    /// Pre-reserved undo slot count for every `(fd >= 3, Some(_))` recorded in `prior`.
    saved_user: usize,
}

impl FdUndo {
    pub(crate) fn new_in(live: &Budget, persistent_std: Option<u8>) -> Self {
        Self { prior: KVec::new_in(live), prior_persistent_std: persistent_std, prior_stdin: None, saved_user: 0 }
    }
    pub(crate) fn is_empty(&self) -> bool { self.prior.is_empty() }
    fn has(&self, fd: u32) -> bool { self.prior.iter().any(|&(n, _, _)| n == fd) }
    fn record(&mut self, fd: u32, is_var: bool, prev: Option<FdEntry>) {
        if !self.has(fd) { let _ = self.prior.try_push((fd, is_var, prev)); }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum StdinMode {
    Stream,
    Descriptor,
    /// Simple command with a user fd redirect, possibly a function call.
    Dup,
    Group,
    /// A function redirect advances only its local cursor.
    Local,
}

pub(crate) struct FdTable {
    pub std: [FdEntry; 3],
    pub user: KVec<(u32, FdEntry)>,
    pub next_var_fd: u32,
    pub persistent_std: u8,
    pub(super) input: StdinMode,
    undo_slots: usize,
}

impl FdTable {
    pub(crate) fn new_in(live: &Budget) -> Self {
        Self {
            std: [FdEntry::Stdin, FdEntry::Stdout, FdEntry::Stderr],
            user: KVec::new_in(live), next_var_fd: 10, persistent_std: 0, input: StdinMode::Stream, undo_slots: 0,
        }
    }
    pub(crate) fn stdin_descriptor(&self) -> bool {
        matches!(self.input, StdinMode::Descriptor | StdinMode::Dup)
    }
    pub(super) fn grouped(&self) -> bool {
        matches!(self.input, StdinMode::Group | StdinMode::Local)
    }
    pub(super) fn group_cursor(&self) -> Option<&Cell<u64>> {
        if let FdEntry::Input(f) = &self.std[0] { Some(&f.group_pos) } else { None }
    }
    pub(super) fn restore_cursor(&self, pos: Option<u64>) {
        if let (Some(at), Some(cursor)) = (pos, self.group_cursor()) { cursor.set(at); }
    }
    pub(crate) fn get(&self, fd: u32) -> Option<&FdEntry> {
        if fd < 3 { Some(&self.std[fd as usize]) }
        else { self.user.binary_search_by_key(&fd, |&(n, _)| n).ok().map(|i| &self.user[i].1) }
    }
    pub(crate) fn register_proc(&mut self, fd: u32, entry: FdEntry) -> Result<(), Fail> {
        let Err(i) = self.user.binary_search_by_key(&fd, |&(n, _)| n) else { return Ok(()); };
        self.user.try_reserve(1 + self.undo_slots)?;
        Ok(self.user.try_insert(i, (fd, entry))?)
    }

    pub(crate) fn unregister_proc(&mut self, fd: u32) {
        if let Ok(i) = self.user.binary_search_by_key(&fd, |&(n, _)| n) {
            self.user.remove(i);
        }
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
    /// Allocates the next free `{var}` descriptor in `max(next_var_fd, 10)..=u32::MAX - 1` (§5.10.4).
    pub(crate) fn alloc_var_fd(&self, move_from_user: bool, cap: u64) -> Result<u32, Fail> {
        let adds = usize::from(!move_from_user);
        if (self.open_count() + adds) as u64 > cap {
            return Err(Fail::FdLimit(cap));
        }
        let mut fd = self.next_var_fd.max(10);
        while fd < u32::MAX {
            if !self.has_user(fd) {
                return Ok(fd);
            }
            fd += 1;
        }
        Err(Fail::FdLimit(cap))
    }
    pub(crate) fn advance_var_fd(&mut self, fd: u32) {
        self.next_var_fd = fd.saturating_add(1).min(u32::MAX - 1);
    }
    fn reserve_user_undo(&mut self, fd: u32, undo: &mut FdUndo) -> Result<(), Fail> {
        if !undo.has(fd) {
            self.user.try_reserve(1 + self.undo_slots)?;
            self.undo_slots += 1;
            undo.saved_user += 1;
        }
        Ok(())
    }
    pub(crate) fn set(&mut self, fd: u32, entry: FdEntry, persistent: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        self.apply(fd, Some(entry), persistent, false, undo)
    }
    pub(crate) fn set_tagged(&mut self, fd: u32, entry: FdEntry, persistent: bool, is_var: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        self.apply(fd, Some(entry), persistent, is_var, undo)
    }
    pub(crate) fn close(&mut self, fd: u32, persistent: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        self.apply(fd, None, persistent, false, undo)
    }
    pub(crate) fn close_tagged(&mut self, fd: u32, persistent: bool, is_var: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        self.apply(fd, None, persistent, is_var, undo)
    }
    #[inline(never)]
    fn apply(&mut self, fd: u32, entry: Option<FdEntry>, persistent: bool, is_var: bool, undo: &mut FdUndo) -> Result<(), Fail> {
        undo.prior.try_reserve(1)?;
        if fd < 3 {
            let set = entry.is_some();
            let prev = core::mem::replace(&mut self.std[fd as usize], entry.unwrap_or(FdEntry::Closed));
            undo.record(fd, is_var, Some(prev));
            if persistent {
                if set { self.persistent_std |= 1 << fd; } else { self.persistent_std &= !(1 << fd); }
            }
            return Ok(());
        }
        match (self.user.binary_search_by_key(&fd, |&(n, _)| n), entry) {
            (Ok(i), Some(e)) => {
                self.reserve_user_undo(fd, undo)?;
                let prev = core::mem::replace(&mut self.user.as_mut_slice()[i].1, e);
                undo.record(fd, is_var, Some(prev));
            }
            (Ok(i), None) => {
                self.reserve_user_undo(fd, undo)?;
                let (_, prev) = self.user.remove(i);
                undo.record(fd, is_var, Some(prev));
            }
            (Err(i), Some(e)) => {
                self.user.try_reserve(1 + self.undo_slots)?;
                self.user.try_insert(i, (fd, e))?;
                undo.record(fd, is_var, None);
            }
            (Err(_), None) => {}
        }
        Ok(())
    }
    /// Drops `{var}` entries from `undo` so they persist after a scoped command (§5.10.5).
    #[inline(never)]
    pub(crate) fn commit_vars(&mut self, undo: &mut FdUndo) {
        let mut i = 0;
        while i < undo.prior.len() {
            if undo.prior[i].1 {
                let last = undo.prior.len() - 1;
                undo.prior.as_mut_slice().swap(i, last);
                if let Some((fd, _, prev)) = undo.prior.pop() {
                    if fd >= 3 && prev.is_some() {
                        undo.saved_user = undo.saved_user.saturating_sub(1);
                        self.undo_slots = self.undo_slots.saturating_sub(1);
                    }
                }
            } else {
                i += 1;
            }
        }
    }
    pub(crate) fn commit_persistent(&mut self, undo: FdUndo) {
        self.undo_slots = self.undo_slots.saturating_sub(undo.saved_user);
    }
    #[inline(never)]
    pub(crate) fn restore(&mut self, mut undo: FdUndo) {
        self.undo_slots = self.undo_slots.saturating_sub(undo.saved_user);
        if let Some((input, pos)) = undo.prior_stdin {
            self.input = input;
            self.restore_cursor(pos);
        }
        if let Some(bits) = undo.prior_persistent_std { self.persistent_std = bits; }
        while let Some((fd, _, prev)) = undo.prior.pop() {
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
            if let FdEntry::Output(out) | FdEntry::ReadWrite(out) = entry {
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
        Ok(Self { std: self.std.clone(), user, next_var_fd: self.next_var_fd, persistent_std: self.persistent_std, input: self.input, undo_slots: self.undo_slots })
    }
}
