//! R3 selects candidates without reading their contents. R5 handles stdin before
//! starting a walk and owns binary detection, --files delimiters and status.
use super::rg_args::Options;
use super::rg_ignore::{Cursor, Rules, Source, Work};
use crate::cmd::{cmd_ls::name_cmp, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind, Stat};
use crate::limits::{id_of_index, I_INPUT_BYTES, I_TRAVERSAL_DEPTH, I_TRAVERSAL_ENTRIES};
use crate::mem::{Budget, KBytes, KChunks, KMap, KVec, MemError};
use crate::util::bytes_in;
use core::ops::ControlFlow;
use core::task::Poll;

pub struct Candidate {
    pub display: KBytes,
    pub read: KBytes,
    pub explicit: bool,
}

pub enum Next {
    Pending(CmdPoll),
    File(Candidate),
    End,
}

// Bound a synchronous path operation and an R7 rule to one short byte string.
const BLOCK: usize = 4096;

fn join(parent: &[u8], name: &[u8], budget: &Budget) -> Result<KBytes, Fail> {
    let slash = !parent.is_empty() && !parent.ends_with(b"/");
    if parent.len() + name.len() + usize::from(slash) > BLOCK {
        return Err(Fail::Work);
    }
    let mut path = bytes_in(parent, budget)?;
    if slash { path.try_push(b'/')?; }
    path.try_extend_from_slice(name)?;
    Ok(path)
}

type Entries = KVec<(KBytes, Kind)>;

struct Directory {
    path: Candidate,
    cutoff: usize,
    entries: Entries,
    // Heapify backwards, then remove one minimum at a time. Each call does
    // at most two name comparisons, including for reverse-ordered mounts.
    build: usize,
    sift: Option<usize>,
    rules: u8,
}

impl Directory {
    fn order(&mut self) -> Result<bool, Fail> {
        let Some(parent) = self.sift.take() else {
            if self.build == 0 { return Ok(true); }
            self.build -= 1;
            self.sift = Some(self.build);
            return Ok(false);
        };
        let left = parent * 2 + 1;
        let Some((a, _)) = self.entries.get(left) else { return Ok(false) };
        let right_first = self.entries.get(left + 1).is_some_and(|(b, _)| name_cmp(b, a).is_lt());
        let child = left + usize::from(right_first);
        let (key, _) = self.entries.get(child).ok_or(Fail::Work)?;
        let (top, _) = self.entries.get(parent).ok_or(Fail::Work)?;
        if name_cmp(key, top).is_lt() {
            self.entries.swap(parent, child);
            self.sift = Some(child);
        }
        Ok(false)
    }

    fn pop(&mut self) -> Option<(KBytes, Kind)> {
        let last = self.entries.pop()?;
        let Some(top) = self.entries.first_mut() else { return Some(last) };
        self.sift = Some(0);
        Some(core::mem::replace(top, last))
    }

    fn add(&mut self, name: &[u8], kind: Kind, opts: &Options) -> Result<(), Fail> {
        if name.len() > BLOCK { return Err(Fail::Work); }
        if matches!(name, b"" | b"." | b"..") || name.contains(&b'/') || name.contains(&0) {
            return Ok(());
        }
        if kind == Kind::Symlink && !opts.flags.follow { return Ok(()); }
        if !opts.flags.no_ignore && kind != Kind::Dir {
            self.rules |= match name {
                b".gitignore" => 1,
                b".ignore" => 2,
                _ => 0,
            };
        }
        if opts.flags.hidden || !name.starts_with(b".") {
            self.entries.try_push((bytes_in(name, self.entries.budget())?, kind))?;
        }
        Ok(())
    }
}
