//! Per-fiber trap table using compact `[sig, action...]` `KVec<KBytes>` (L5-7, §4.5, §5.8.5).
use super::expand::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::util::bytes_in;

#[path = "trap_sig.rs"]
pub(crate) mod sig;
pub(crate) use sig::{parse_sig, sig_name, SIG_ERR, SIG_EXIT, SIG_SLOTS};

pub(crate) const RUN_EXIT: u8 = 1;
pub(crate) const RUN_ERR: u8 = 2;
pub(crate) const ERR_FIRED: u8 = 4;
const HAS_EXIT: u8 = 8;
const HAS_ERR: u8 = 16;
const INHERITED: u8 = 32;

/// Per-fiber trap state (zero heap allocation until `trap` stores an entry).
pub(crate) struct Traps {
    slots: KVec<KBytes>,
    flags: u8,
    err_depth: u32,
}

impl Traps {
    pub(crate) fn new_in(live: &Budget) -> Self {
        Self { slots: KVec::new_in(live), flags: 0, err_depth: 0 }
    }

    pub(crate) fn can_fire_exit(&self) -> bool {
        self.flags & (HAS_EXIT | RUN_EXIT) == HAS_EXIT
    }

    pub(crate) fn can_fire_err(&self, call_depth: u64) -> bool {
        self.flags & (HAS_ERR | RUN_ERR | ERR_FIRED) == HAS_ERR && call_depth <= u64::from(self.err_depth)
    }

    pub(crate) fn clear_err_fired(&mut self) {
        if self.flags & RUN_ERR == 0 { self.flags &= !ERR_FIRED; }
    }

    pub(crate) fn clamp_err_depth(&mut self, call_depth: u64) {
        if u64::from(self.err_depth) > call_depth { self.err_depth = call_depth as u32; }
    }

    #[inline(never)]
    pub(crate) fn state_cost(&self) -> u64 {
        let mut cost = 0u64;
        for e in &self.slots {
            cost = cost.wrapping_add(1 + (e.len().wrapping_sub(1) / BYTE_CHUNK) as u64);
        }
        cost
    }

    fn find(&self, sig: u8) -> Option<usize> {
        let mut i = 0;
        while let Some(e) = self.slots.get(i) {
            if e.first() == Some(&sig) { return Some(i); }
            i = i.wrapping_add(1);
        }
        None
    }

    fn remove_at(&mut self, i: usize) {
        if let Some(last) = self.slots.pop() {
            if let Some(slot) = self.slots.get_mut(i) { *slot = last; }
        }
    }

    pub(crate) fn display_get(&self, sig: u8) -> Option<&[u8]> {
        self.slots.get(self.find(sig)?)?.get(1..)
    }

    #[inline(never)]
    pub(crate) fn enter_subshell(&mut self, live: &Budget) -> Result<Traps, MemError> {
        let mut slots = KVec::new_in(live);
        for entry in self.slots.iter() { slots.try_push(bytes_in(entry, live)?)?; }
        let flags = if slots.is_empty() { 0 } else { INHERITED };
        Ok(core::mem::replace(self, Self { slots, flags, err_depth: 0 }))
    }

    #[inline(never)]
    pub(crate) fn set_trap(&mut self, sig: u8, action: Option<&[u8]>, call_depth: u64, live: &Budget) -> Result<(), MemError> {
        if self.flags & INHERITED != 0 {
            let mut i = self.slots.len();
            while i > 0 {
                i -= 1;
                if !self.slots.get(i).is_some_and(|e| e.len() == 1 && matches!(e.first(), Some(1..=31))) {
                    self.remove_at(i);
                }
            }
            self.flags &= !INHERITED;
        }
        if sig == SIG_ERR {
            self.err_depth = if action.is_some() { call_depth.min(u64::from(u32::MAX)) as u32 } else { 0 };
        }
        let pos = self.find(sig);
        let non_empty = match action {
            Some(bytes) => {
                let mut entry = KBytes::new_in(live);
                entry.try_push(sig)?;
                entry.try_extend_from_slice(bytes)?;
                match pos.and_then(|i| self.slots.get_mut(i)) {
                    Some(slot) => *slot = entry,
                    None => self.slots.try_push(entry)?,
                }
                !bytes.is_empty()
            }
            None => {
                if let Some(i) = pos { self.remove_at(i); }
                false
            }
        };
        let fbit = if sig == SIG_EXIT { HAS_EXIT } else if sig == SIG_ERR { HAS_ERR } else { 0 };
        if fbit != 0 { self.flags = (self.flags & !fbit) | if non_empty { fbit } else { 0 }; }
        Ok(())
    }

    pub(crate) fn take_fire(&mut self, sig: u8, bit: u8, live: &Budget) -> Result<Option<KBytes>, MemError> {
        let Some(src) = self.display_get(sig) else { return Ok(None); };
        if src.is_empty() { return Ok(None); }
        let out = bytes_in(src, live)?;
        self.flags |= bit;
        Ok(Some(out))
    }

    pub(crate) fn clear_bit(&mut self, bit: u8) { self.flags &= !bit; }
}
