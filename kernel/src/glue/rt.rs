//! Runtime of the generated glue (EVOL D16): the few items `wit-bindgen` expects from its runtime path,
//! written here so that no crate is needed. Everything goes through the global allocator, which is
//! `kernel::mem`.
use crate::fiber::TRACE_BUF_CAP;
use crate::mem::abi::{alloc, dealloc, Layout};
use crate::mem::{MemError, MemResult};

// `take_trace` lowers up to TRACE_BUF_CAP TraceEvents plus one outer list (257 lists).
const LOWERING_SLOTS: usize = TRACE_BUF_CAP + 1;
static mut LOWERING: [Option<Cleanup>; LOWERING_SLOTS] = [const { None }; LOWERING_SLOTS];

/// True when no lowering slot is held: the quiescence a snapshot capture requires.
pub(crate) fn lowering_clean() -> bool {
    // SAFETY: the Wasm instance is single-threaded; reading the option slots cannot race.
    unsafe { &*(&raw const LOWERING) }.iter().all(Option::is_none)
}

/// Allocate the generated record arrays while the adapter can still report a refusal. Keep the
/// actual blocks until `Cleanup::new` takes them, even if the ordinary heap is fragmented.
pub fn prepare_lowering(lists: &[(usize, usize, usize)]) -> MemResult<()> {
    let mut blocks = [const { None }; LOWERING_SLOTS];
    if lists.len() > LOWERING_SLOTS {
        return Err(MemError::Overflow);
    }
    for (slot, &(count, stride, align)) in blocks.iter_mut().zip(lists) {
        let size = count.checked_mul(stride).ok_or(MemError::Overflow)?;
        let layout = Layout::from_size_align(size, align).map_err(|_| MemError::Overflow)?;
        *slot = Cleanup::try_new(layout)?.1;
    }
    // SAFETY: the Wasm instance is single-threaded and cannot re-enter during result lowering.
    // No reference to the slots escapes this block.
    let slots = unsafe { &mut *(&raw mut LOWERING) };
    // A lowering in flight would be overwritten, so refuse instead of clobbering it.
    if slots.iter().any(Option::is_some) {
        return Err(MemError::Overflow);
    }
    *slots = blocks;
    Ok(())
}

/// Allocate a resource representation fallibly with the layout its generated destructor expects.
pub fn new_resource<T, R>(value: T, register: impl FnOnce(*mut u8) -> R) -> MemResult<R> {
    let (ptr, cleanup) = Cleanup::try_new(Layout::new::<T>())?;
    // SAFETY: the block has exactly the layout of T (or its aligned dangling pointer for a ZST).
    // The generated resource constructor takes ownership. Its destructor drops it as a Box<T>.
    unsafe { ptr.cast::<T>().write(value) };
    if let Some(cleanup) = cleanup {
        cleanup.forget();
    }
    Ok(register(ptr))
}

/// A resource implemented by this component. `Rep` is how the value is stored behind the handle.
pub trait Resource: Sized + 'static {
    type Rep: ResourceRep<Self>;
}

// ------------------------------------------------------------------------- one-call default setup

/// Latch of `__restore_default` (spec L2c 4.6): the store is built by exactly one call, and a
/// refused store fails every later call instead of reporting a second refusal of an empty store.
static mut RESTORE: Restore = Restore::Idle;
/// Registrations performed by `__restore_default`, one per packed value. A fresh store has none.
static mut HELD_HANDLES: u32 = 0;

/// The three states of a store that took the one-call setup.
enum Restore {
    /// Not attempted: the store may still be restored.
    Idle,
    /// Attempting: a call that is between its freshness check and its outcome.
    Running,
    /// Built, or refused for good: every later call returns `0`.
    Settled,
}

/// Claims the one restore of this store: `true` for the first call on a fresh store only.
pub(super) fn restore_begin() -> bool {
    // SAFETY: the Wasm instance is single-threaded; `restore_default` is not re-entrant.
    unsafe {
        if !matches!(*(&raw const RESTORE), Restore::Idle) {
            return false;
        }
        *(&raw mut RESTORE) = Restore::Running;
    }
    true
}

/// Settles a refused store: it stays refused, so a second call cannot rebuild into it.
pub(super) fn restore_refused() {
    // SAFETY: as in `restore_begin`.
    unsafe { *(&raw mut RESTORE) = Restore::Settled };
}

/// Settles a store that the one call built: a second call would otherwise find the handles registered
/// above zero and refuse, which is the same `0` with a misleading reason.
pub(super) fn restore_settled() {
    // SAFETY: as in `restore_begin`.
    unsafe { *(&raw mut RESTORE) = Restore::Settled };
}

/// Number of handles `__restore_default` registered: zero on a store it has not built.
pub(super) fn held_handles() -> u32 {
    // SAFETY: the instance is single-threaded and the value is a plain counter.
    unsafe { *(&raw const HELD_HANDLES) }
}

/// Packs the handles of one restore call: Vfs in the low 32 bits, Shell in the high 32 bits, and `0`
/// when either handle is unusable (the refusal value the facade falls back on).
pub(super) fn repack(vfs: u32, shell: u32) -> i64 {
    if vfs == 0 || shell == 0 || vfs == shell {
        return 0;
    }
    (i64::from(shell) << 32) | i64::from(vfs)
}

/// Declares that `count` handles are now owned by the host through `__restore_default`.
pub(super) fn hold_handles(count: u32) {
    // SAFETY: the instance is single-threaded and the counter is only written here.
    unsafe { HELD_HANDLES += count };
}

/// Frees the lowering slots once a call is done: the configuration a restore lowered is dead as soon
/// as the shell has copied what it keeps.
pub(super) fn release_lowering() {
    // SAFETY: the instance is single-threaded and cannot re-enter during result lowering.
    let slots = unsafe { &mut *(&raw mut LOWERING) };
    for slot in slots.iter_mut() {
        *slot = None;
    }
}

/// Storage of a resource value. The kernel is single-threaded and stores the value itself.
pub trait ResourceRep<T> {
    fn rep_new(val: T) -> Self;
    unsafe fn rep_as_ref<'a>(ptr: *const Self) -> &'a T;
    unsafe fn rep_as_mut<'a>(ptr: *mut Self) -> &'a mut T;
    unsafe fn rep_take(ptr: *mut Self) -> T;
}

impl<T> ResourceRep<T> for T {
    fn rep_new(val: T) -> T {
        val
    }
    unsafe fn rep_as_ref<'a>(ptr: *const T) -> &'a T {
        // SAFETY: the canonical ABI hands back the pointer made by `resource_into_raw_`, live until `dtor`.
        unsafe { &*ptr }
    }
    unsafe fn rep_as_mut<'a>(ptr: *mut T) -> &'a mut T {
        // SAFETY: as above; the kernel is single-threaded and the borrow is not kept across calls.
        unsafe { &mut *ptr }
    }
    unsafe fn rep_take(ptr: *mut T) -> T {
        // SAFETY: as above; the caller consumes the resource.
        unsafe { ptr.read() }
    }
}

/// Memory allocated for lowering that is freed when dropped, unless `forget` is called.
pub struct Cleanup {
    ptr: *mut u8,
    layout: Layout,
}

impl Cleanup {
    pub fn new(layout: Layout) -> (*mut u8, Option<Cleanup>) {
        if layout.size() == 0 {
            return (layout.align() as *mut u8, None);
        }
        // SAFETY: the Wasm instance is single-threaded and cannot re-enter during result lowering.
        // No reference to the slots escapes this block.
        let slots = unsafe { &mut *(&raw mut LOWERING) };
        let block = slots.iter_mut().find(|slot| slot.as_ref().is_some_and(|b| b.layout == layout))
            .and_then(Option::take).expect("result record array was not prepared");
        (block.ptr, Some(block))
    }

    fn try_new(layout: Layout) -> MemResult<(*mut u8, Option<Cleanup>)> {
        if layout.size() == 0 {
            return Ok((layout.align() as *mut u8, None));
        }
        // SAFETY: the layout has a non-zero size.
        let ptr = unsafe { alloc(layout) };
        if ptr.is_null() {
            return Err(MemError::Ceiling);
        }
        Ok((ptr, Some(Cleanup { ptr, layout })))
    }

    pub fn forget(self) {
        core::mem::forget(self);
    }
}

impl Drop for Cleanup {
    fn drop(&mut self) {
        // SAFETY: `ptr` was allocated in `new` with `layout`.
        unsafe { dealloc(self.ptr, self.layout) };
    }
}

pub fn run_ctors_once() {}

pub mod bitflags {
    //! The subset of the `bitflags` macro that the generated code uses.
    macro_rules! bitflags {
        (
            $(#[$outer:meta])*
            $vis:vis struct $Name:ident: $T:ty {
                $( const $Flag:ident = $value:expr; )*
            }
        ) => {
            $(#[$outer])*
            $vis struct $Name($T);
            #[allow(dead_code)]
            impl $Name {
                $( pub const $Flag: $Name = $Name($value); )*
                pub const fn empty() -> $Name { $Name(0) }
                pub const fn bits(&self) -> $T { self.0 }
                pub const fn from_bits_retain(bits: $T) -> $Name { $Name(bits) }
                pub const fn contains(&self, other: $Name) -> bool { self.0 & other.0 == other.0 }
            }
            impl core::ops::BitOr for $Name {
                type Output = $Name;
                fn bitor(self, rhs: $Name) -> $Name { $Name(self.0 | rhs.0) }
            }
        };
    }
    pub(crate) use bitflags;
}
