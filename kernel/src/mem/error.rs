//! Errors of the memory module (spec 5.1).

/// Identifies a named limit of EVOL Annex B. 0 and 1 are reserved here; later lots assign the others.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LimitId(
    #[cfg(not(target_arch = "wasm32"))] pub u16,
    #[cfg(target_arch = "wasm32")] char,
);

// On wasm the unused scalar values of char let Rust encode Ceiling, Overflow and
// Ok(()) in the same i32 as a limit. A tagged pair would require a return slot
// and loads at every fallible buffer operation. Keep the native tuple API.
#[cfg(any(target_arch = "wasm32", test))]
const fn pack_id(id: u16) -> char {
    // U+10000..=U+1FFFF contains exactly 65536 valid scalars, with the id in
    // the low half. The surrogate range is entirely below this interval.
    match char::from_u32(0x10000 | id as u32) {
        Some(code) => code,
        None => '\0',
    }
}

impl LimitId {
    pub const fn new(id: u16) -> Self {
        #[cfg(target_arch = "wasm32")]
        { Self(pack_id(id)) }
        #[cfg(not(target_arch = "wasm32"))]
        { Self(id) }
    }

    pub const fn get(self) -> u16 {
        self.0 as u16
    }

    /// Instance memory ceiling.
    pub const CEILING: LimitId = Self::new(0);
    /// Transfer buffers (accounting completed in L1a-2).
    pub const HEADROOM: LimitId = Self::new(1);
}

/// Why a fallible memory operation failed. A failed operation leaves its container unchanged.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemError {
    /// A budget refused the charge. Carries the limit of the budget that refused
    /// (the nearest refusing ancestor when budgets are nested).
    Limit(LimitId),
    /// The allocator refused: the instance ceiling would be exceeded.
    Ceiling,
    /// A size computation overflowed `usize` (for example capacity * element size).
    Overflow,
}

/// Result of a fallible memory operation.
pub type MemResult<T> = core::result::Result<T, MemError>;

#[test]
fn all_limit_ids_survive_scalar_packing() -> Result<(), &'static str> {
    for id in 0..=u16::MAX {
        if pack_id(id) as u32 != 0x10000 + u32::from(id) || LimitId::new(id).get() != id {
            return Err("limit id did not round-trip");
        }
    }
    Ok(())
}
