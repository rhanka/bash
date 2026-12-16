//! Staged byte emission of the renderers (L15a-1 §5.2, §7): the append that charges its work and checks
//! the output cap, the shortest round-tripping number, and the indent block of a nested value.
use super::{Meter, QueryFail};
use crate::fiber::Fail;
use crate::mem::{Budget, KChunks, KString, KVec};

/// Appends staged bytes, charging their work and checking the output cap (§7). A free function, so a
/// caller can pass a payload buffer and the sink at once.
pub(crate) fn put(out: &mut KChunks, meter: &mut Meter, bytes: &[u8]) -> Result<(), QueryFail> {
    meter.charge(bytes.len() as u64)?;
    // The cap is checked on the length the append would reach, so a refused append stages nothing.
    meter.output(out.len().saturating_add(bytes.len() as u64))?;
    out.try_append(bytes)?;
    Ok(())
}

/// Writes a number with the shortest round-tripping spelling of §5.2; a nonfinite one is `null`.
pub(crate) fn number(
    num: f64,
    out: &mut KChunks,
    meter: &mut Meter,
    scratch: &mut KString,
) -> Result<(), QueryFail> {
    if !num.is_finite() {
        return put(out, meter, b"null");
    }
    scratch.clear();
    match crate::num::fmt_f64_js(num, scratch) {
        Ok(()) => put(out, meter, scratch.as_str().as_bytes()),
        Err(e) => Err(QueryFail::Fail(Fail::Mem(e.into_mem_error()))),
    }
}

/// The one indent unit of the current style, repeated by `levels` from a block grown once, so a deep
/// value costs one append per member instead of one per level.
pub(crate) struct Indent {
    unit: &'static [u8],
    block: KVec<u8>,
}

impl Indent {
    pub(crate) fn new(tab: bool, budget: &Budget) -> Indent {
        Indent {
            unit: if tab { b"\t" } else { b"  " },
            block: KVec::new_in(budget),
        }
    }

    /// Appends `levels` units of the current style.
    pub(crate) fn write(
        &mut self,
        levels: usize,
        out: &mut KChunks,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        let want = levels.saturating_mul(self.unit.len());
        while self.block.len() < want {
            self.block.try_extend_from_slice(self.unit)?;
        }
        put(
            out,
            meter,
            self.block.as_slice().get(..want).unwrap_or_default(),
        )
    }
}
