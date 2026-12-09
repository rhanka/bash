//! The family-side heap descriptor: a block table and a free list, taken from `k.alloc` on first use.
//!
//! A block is released only as a whole, when the block table still marks it owned. The free list is
//! walked in table order, so taking and giving back are O(LIST) and O(TABLE); no recursion, no statics.

/// Blocks the heap can track; one entry is one `k.alloc` block.
const TABLE: usize = 256;
/// Entries of the free list.
const LIST: usize = 256;
/// The exclusive end of a block nobody reported better: 128 KiB, the largest single request the
/// staged containers make (a chunk of `KChunks`).
const WINDOW: u32 = 128 * 1024;
/// The alignment every returned block satisfies.
pub const ALIGN: usize = 16;

/// The block table and the free list, together in one arena block. `hint` is the next entry to try.
pub struct Arena {
    base: [u32; TABLE],
    end: [u32; TABLE],
    owned: [bool; TABLE],
    free: [u32; LIST],
    hint: usize,
    used: usize,
}

impl Arena {
    /// Takes the table and the free list from `k.alloc`, or reports that the core arena is exhausted.
    pub fn new() -> Option<Arena> {
        let size = core::mem::size_of::<Arena>();
        let ptr = super::take(size as u32, ALIGN as u32);
        if ptr == 0 {
            return None;
        }
        Some(Arena { base: [0; TABLE], end: [0; TABLE], owned: [false; TABLE], free: [0; LIST], hint: 0, used: 0 })
    }

    /// A block of `len` bytes, or a null pointer when it does not fit. A block larger than `ALIGN` is
    /// handed out whole: the caller that takes it never asks for less than it took before releasing it.
    pub fn alloc(&mut self, len: usize) -> *mut u8 {
        if len == 0 {
            return core::ptr::null_mut();
        }
        let need = (len + ALIGN - 1) & !(ALIGN - 1);
        for k in 0..LIST {
            let i = (self.hint + k) % LIST;
            let base = self.free[i];
            if base == 0 || ((self.top(base) - base) as usize) < need {
                continue;
            }
            let rest = (self.top(base) - base) as usize - need;
            self.free[i] = if rest >= ALIGN { base + need as u32 } else { 0 };
            self.hint = i;
            return base as usize as *mut u8;
        }
        let ptr = super::take(need as u32, ALIGN as u32);
        if ptr == 0 {
            return core::ptr::null_mut();
        }
        if self.used < TABLE {
            let i = self.used;
            self.base[i] = ptr;
            // The segment is exactly the block taken: claiming a wider window would let the free
            // list hand a reused block out over the live blocks bump-allocated after it.
            self.end[i] = ptr.saturating_add(need as u32);
            self.owned[i] = true;
            self.used += 1;
            if need as u32 > WINDOW {
                // The block is bigger than we can claim for a segment: it is never handed back.
                self.owned[i] = false;
            }
        }
        ptr as usize as *mut u8
    }

    /// Marks `block` free again. A block outside the table, or already free, is ignored.
    pub fn free(&mut self, block: *mut u8, len: usize) {
        let base = block as usize as u32;
        let Some(i) = (0..self.used).find(|&i| self.owned[i] && self.base[i] == base
            && base.checked_add(len as u32).is_some_and(|e| e <= self.end[i])) else {
            return;
        };
        for k in 0..LIST {
            let j = (self.hint + k) % LIST;
            if self.free[j] == 0 {
                self.free[j] = base;
                self.hint = j;
                // The block now belongs to the free list, not to a caller.
                self.owned[i] = false;
                return;
            }
        }
    }

    /// The exclusive end of the segment containing `base`, so a free-list entry knows its room.
    /// A split remainder starts inside its segment, not at its base: the containing segment's end
    /// is its top (before this, remainders reported no room and every split leaked its tail).
    fn top(&self, base: u32) -> u32 {
        match (0..self.used).find(|&i| base >= self.base[i] && base < self.end[i]) {
            Some(i) => self.end[i],
            None => base,
        }
    }
}
