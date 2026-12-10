//! The default shell built in one call (`__restore_default`) and the snapshot capture probe.
//!
//! For a validated default configuration the facade takes this entry instead of `configure`,
//! `Vfs.create` and `Shell.create`: the kernel configures the store, creates the volume and creates
//! the shell through the same adapter the ordinary calls use, then registers both resource handles
//! itself. Only the values the facade passes for a default `new Bash()` are baked in here (see
//! `buildShellConfig`, `host/core/limits.js` and `host/core/snapshot.js`), so the result is the same
//! shell without lowering a whole shell configuration through the canonical ABI.
use super::adapt::{self, Kernel};
use super::kernel::exports::sentropic::bash::engine as E;
use super::rt;
use crate::mem;
use E::Guest as _;

/// The explicit default memory ceiling (spec L2c 4.5): the `contain` ceiling.
pub(crate) const DEFAULT_CEILING: u64 = 268_435_456;
/// `maxFileSystemBytes` of the `contain` profile: the cap the default volume is created with.
pub(crate) const DEFAULT_FS_BYTES: u64 = 134_217_728;
/// Footprint of the default setup, with margin: `configure`, the volume and `Shell::create` reach a
/// high-water of 15,847 B on the image build that measured it (pages 17 -> 19), so two pages cover it
/// and the next full page is the margin. The entry grows memory to this once, before any of it runs.
pub(crate) const SETUP_BYTES: u64 = 3 * 65_536;

/// Builds the default volume and shell in one call and packs the two handles like the
/// tool-generated restore did: Vfs in the low 32 bits, Shell in the high 32 bits.
///
/// `0` is a refusal that leaves the store untouched (a second call, or a store that is not fresh:
/// configured, allocated, prepared or holding a registered handle), so the host may take the ordinary
/// path on it. `-1` is a failure after the store was configured (heap growth, volume, shell or handle
/// registration): the store is no longer fresh, so the host must fail, never fall back on it. A store
/// that answered once keeps refusing: its setup cannot be retried.
///
/// # Safety
/// Exported with a stable Wasm name for the facade's restore path. Calling it mutates the single
/// store exactly like the three ordinary calls it replaces.
#[unsafe(export_name = "__restore_default")]
pub extern "C" fn restore_default() -> i64 {
    if !rt::restore_begin() {
        return 0;
    }
    match build() {
        Ok(packed) => {
            rt::restore_settled();
            packed
        }
        Err(configured) => {
            rt::restore_refused();
            if configured { -1 } else { 0 }
        }
    }
}

/// Whether the store is still the untouched one the ordinary path starts from: nothing configured,
/// nothing allocated, no lowering held, a pristine allocator, a closed reserve and no registered
/// handle. The ceiling itself starts at the bootstrap value, so it says nothing about freshness.
/// Reads only: a refusal changes no state.
fn fresh() -> bool {
    mem::is_pristine() && !mem::is_open() && rt::lowering_clean() && rt::held_handles() == 0
}

/// Configures, grows the heap once, creates the volume and the shell, then registers both handles.
/// `Err(false)` when refused before any change, `Err(true)` when a step fails after `configure`.
fn build() -> Result<i64, bool> {
    if !fresh() {
        return Err(false);
    }
    Kernel::configure(DEFAULT_CEILING).map_err(|_| false)?;
    built().ok_or(true)
}

/// The steps after `configure`; `None` when one fails (the store is configured by then).
fn built() -> Option<i64> {
    // One growth for the whole setup: the same pages the image path installed, without the amortized
    // steps in between, each of which copies the linear memory.
    if !mem::grow_for(SETUP_BYTES, DEFAULT_CEILING) {
        return None;
    }
    let volume = adapt::create_volume(DEFAULT_FS_BYTES).ok()?;
    let shell = adapt::create_default_shell(volume.clone()).ok()?;
    // Both handles are registered last, from the representations the store already owns: a
    // registration never leaks a half-built pair.
    let vfs_handle = adapt::register_volume(volume)?;
    let shell_handle = adapt::register_shell(shell)?;
    let packed = rt::repack(vfs_handle, shell_handle);
    if packed != 0 {
        rt::hold_handles(2);
    }
    Some(packed)
}

/// Read-only capture probe for the offline snapshot tool: bit 0 is set when the transfer headroom
/// account is empty, bit 1 when the allocator reserve is closed, bit 2 when no lowering slot is
/// held. A capture requires all three.
///
/// # Safety
/// Exported with a stable Wasm name for the offline capture tool; the signature is plain data.
#[unsafe(export_name = "__snapshot_probe")]
pub extern "C" fn snapshot_probe() -> u64 {
    let mut probe = 0u64;
    if mem::headroom().used() == 0 {
        probe |= 1;
    }
    if !mem::is_open() {
        probe |= 1 << 1;
    }
    if rt::lowering_clean() {
        probe |= 1 << 2;
    }
    probe
}
