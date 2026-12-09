//! The input a `grep` run searches: the bytes the host copied into the shared arena.
//!
//! The host writes one input into a block it allocated with `k.alloc` and reports the block's address and
//! length in the run tuple, so the family maps those bytes in place (the memory is shared) and reads them
//! chunk by chunk. A line that spans two chunks is assembled in the scan's own buffer; every other line is
//! decided straight from the shared memory, so a run copies no input.

use crate::mem::{Budget, KBytes, KChunks};

use crate::layout;

/// The chunk size of the kernel's byte chunks: one host-to-family copy, and the scan's unit.
const READ_CHUNK: usize = 8192;

/// The input of one run.
pub struct Input<'a> {
    bytes: &'a [u8],
    read: usize,
    chunk: KChunks,
}

impl<'a> Input<'a> {
    /// The input block the host reported. `None` when the block leaves the shared memory, which the caller
    /// reports as a usage error.
    pub fn new(ptr: u32, len: u32, b: &Budget) -> Option<Self> {
        let bytes = layout::arena(ptr, len)?;
        Some(Self { bytes, read: 0, chunk: KChunks::new_in(b) })
    }

    /// Reads the next chunk of the input into the scan window, or reports the end of the input.
    fn fill(&mut self) -> Result<bool, ()> {
        if self.read >= self.bytes.len() {
            return Ok(false);
        }
        let end = (self.read + READ_CHUNK).min(self.bytes.len());
        let Some(slice) = self.bytes.get(self.read..end) else { return Ok(false) };
        self.chunk.try_append(slice).map_err(|_| ())?;
        self.read = end;
        Ok(true)
    }
}

/// Splits the input into lines and hands each one to `f`, with its number in the input, 1-based. The bytes of
/// a line are only valid for the duration of the call; `f` returns false to stop the scan. `Err(())` when the
/// budget refused a chunk.
pub fn lines<F>(input: &mut Input<'_>, b: &Budget, mut f: F) -> Result<(), ()>
where
    F: FnMut(&[u8], u64) -> bool,
{
    let mut carry = KBytes::new_in(b);
    let mut number = 1u64;
    loop {
        if !input.fill()? {
            break;
        }
        let mut keep = true;
        for slice in input.chunk.chunks() {
            let mut rest = slice;
            while keep {
                let Some(at) = rest.iter().position(|&c| c == b'\n') else {
                    if carry.try_extend_from_slice(rest).is_err() {
                        return Err(());
                    }
                    break;
                };
                let Some(head) = rest.get(..at) else { break };
                if carry.is_empty() {
                    keep = f(head, number);
                } else {
                    if carry.try_extend_from_slice(head).is_err() {
                        return Err(());
                    }
                    keep = f(carry.as_slice(), number);
                    carry.clear();
                }
                number += 1;
                rest = rest.get(at + 1..).unwrap_or(b"");
            }
            if !keep {
                return Ok(());
            }
        }
        input.chunk.clear();
    }
    if !carry.is_empty() {
        f(carry.as_slice(), number);
    }
    Ok(())
}
