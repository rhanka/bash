//! The input a `grep` run searches: the bytes the host pointed the family at.
//!
//! The host reports one contiguous block in shared memory (a staged file, a copied multi-chunk
//! stdin, or its single stdin chunk lent in place), so the family maps those bytes directly and
//! scans lines straight from them: a run copies no input, whatever its size.

use crate::layout;
use crate::mem::Budget;

/// The input of one run.
pub struct Input<'a> {
    bytes: &'a [u8],
}

impl<'a> Input<'a> {
    /// The input block the host reported. `None` when the block leaves the shared memory, which the caller
    /// reports as a usage error.
    pub fn new(ptr: u32, len: u32, _b: &Budget) -> Option<Self> {
        let bytes = layout::arena(ptr, len)?;
        Some(Self { bytes })
    }
}

/// Splits the input into lines and hands each one to `f`, with its number in the input, 1-based. The bytes of
/// a line are only valid for the duration of the call; `f` returns false to stop the scan. A final line
/// without a newline is handed over last; an input ending in a newline has no trailing empty line.
pub fn lines<F>(input: &mut Input<'_>, _b: &Budget, mut f: F) -> Result<(), ()>
where
    F: FnMut(&[u8], u64) -> bool,
{
    let mut number = 1u64;
    let mut rest = input.bytes;
    loop {
        match rest.iter().position(|&c| c == b'\n') {
            Some(at) => {
                let Some(head) = rest.get(..at) else { break };
                if !f(head, number) {
                    return Ok(());
                }
                number += 1;
                rest = rest.get(at + 1..).unwrap_or(b"");
            }
            None => {
                if !rest.is_empty() {
                    f(rest, number);
                }
                break;
            }
        }
    }
    Ok(())
}
