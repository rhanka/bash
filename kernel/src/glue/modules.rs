//! Private module carrier. Each instance owns these slots in its unshared linear memory.
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};

static MODULES_READY: AtomicU32 = AtomicU32::new(0);
static MODULE_REQ_MASK: AtomicU32 = AtomicU32::new(0);
static MODULE_REQ_EPOCH: AtomicU64 = AtomicU64::new(0);

pub(crate) fn ready_mask() -> u32 {
    MODULES_READY.load(Relaxed)
}

pub(crate) fn publish(mask: u32, epoch: u64) {
    if mask == 0
        || mask & !crate::cmd::MODULE_BITS != 0
        || epoch == 0
        || MODULE_REQ_MASK.load(Relaxed) != 0
        || MODULE_REQ_EPOCH.load(Relaxed) != 0
    {
        core::arch::wasm32::unreachable();
    }
    MODULE_REQ_MASK.store(mask, Relaxed);
    MODULE_REQ_EPOCH.store(epoch, Relaxed);
}

// SAFETY: this symbol has a unique name in the private core ABI.
#[unsafe(no_mangle)]
pub extern "C" fn __take_module_mask() -> i32 {
    MODULE_REQ_MASK.swap(0, Relaxed) as i32
}

// SAFETY: this symbol has a unique name in the private core ABI.
#[unsafe(no_mangle)]
pub extern "C" fn __take_module_epoch() -> i64 {
    MODULE_REQ_EPOCH.swap(0, Relaxed) as i64
}

// SAFETY: this symbol has a unique name in the private core ABI.
#[unsafe(no_mangle)]
pub extern "C" fn __modules_installed(mask: i32) {
    let mask = mask as u32;
    if mask & !crate::cmd::MODULE_BITS != 0 {
        core::arch::wasm32::unreachable();
    }
    MODULES_READY.fetch_or(mask, Relaxed);
}
