//! `KBox`: a fallible owning pointer charged to a budget (spec 5.6).
use super::budget::{alloc_charged, free_charged, Budget};
use super::error::{MemError, MemResult};
use super::alloc::alloc::Layout;
use core::mem::{align_of, size_of, ManuallyDrop};
use core::ops::{Deref, DerefMut};
use core::ptr::{self, NonNull};

/// Owning pointer to a heap value. Charges the size of the allocation actually requested
/// (nothing for a zero-sized value). Not `Send`.
pub struct KBox<T: ?Sized> {
    ptr: NonNull<T>,
    budget: ManuallyDrop<Budget>,
}

impl<T> KBox<T> {
    /// Moves `value` to the heap. On failure the value is returned to the caller with the error
    /// (`Limit(id)` or `Ceiling`).
    pub fn try_new_in(value: T, budget: &Budget) -> Result<KBox<T>, (T, MemError)> {
        let size = size_of::<T>();
        if size == 0 {
            let ptr = NonNull::<T>::dangling();
            // SAFETY: a zero-sized value is "written" through a dangling, aligned pointer: no memory is touched.
            unsafe { ptr.as_ptr().write(value) };
            return Ok(KBox { ptr, budget: ManuallyDrop::new(budget.clone()) });
        }
        match alloc_charged(size, align_of::<T>(), budget) {
            Ok(raw) => {
                let raw = raw as *mut T;
                // SAFETY: `raw` is a fresh allocation for one `T`.
                unsafe { raw.write(value) };
                // SAFETY: `alloc_charged` returns only a checked non-null block.
                let ptr = unsafe { NonNull::new_unchecked(raw) };
                Ok(KBox { ptr, budget: ManuallyDrop::new(budget.clone()) })
            }
            Err(e) => Err((value, e)),
        }
    }

    /// Moves the value out and frees the allocation.
    pub fn into_inner(self) -> T {
        let (ptr, budget) = self.into_raw();
        // SAFETY: into_raw transferred the live pointee. Read it once before freeing the block.
        let value = unsafe { ptr.read() };
        // The block was allocated in `try_new_in` with the layout of `T`; `free_charged` is a no-op
        // for a zero-sized `T`, whose pointer is dangling.
        free_charged(ptr.cast(), size_of::<T>(), align_of::<T>(), &budget);
        value
    }
}

impl<T: ?Sized> KBox<T> {
    /// The budget this box charges.
    pub fn budget(&self) -> &Budget {
        &self.budget
    }

    /// Gives up ownership: the caller must give both parts back to `from_raw` (or free them by hand).
    pub fn into_raw(self) -> (*mut T, Budget) {
        let mut this = ManuallyDrop::new(self);
        // SAFETY: `this` is never dropped, so the budget handle is moved out exactly once.
        (this.ptr.as_ptr(), unsafe { ManuallyDrop::take(&mut this.budget) })
    }

    /// Rebuilds a box from the parts of `into_raw`.
    ///
    /// # Safety
    /// `ptr` and `budget` come from `into_raw` of a `KBox` whose pointee layout is unchanged.
    pub unsafe fn from_raw(ptr: *mut T, budget: Budget) -> KBox<T> {
        // SAFETY: the caller guarantees `ptr` is the non-null pointer of a live `KBox`.
        KBox { ptr: unsafe { NonNull::new_unchecked(ptr) }, budget: ManuallyDrop::new(budget) }
    }
}

impl<T: ?Sized> Drop for KBox<T> {
    #[inline(never)]
    fn drop(&mut self) {
        // SAFETY: the pointee is live and owned by this box; its size and layout are read before it is dropped.
        let layout = unsafe { Layout::for_value(self.ptr.as_ref()) };
        // SAFETY: the value is initialised and dropped exactly once.
        unsafe { ptr::drop_in_place(self.ptr.as_ptr()) };
        // SAFETY: the block was allocated with this layout (the layout of the original sized type);
        // `free_charged` is a no-op when that layout has size zero.
        free_charged(self.ptr.as_ptr() as *mut u8, layout.size(), layout.align(), &self.budget);
        // SAFETY: into_raw consumes the box without calling drop. Here the
        // handle is still live and its last use was freeing the block.
        unsafe { ManuallyDrop::drop(&mut self.budget) };
    }
}

impl<T: ?Sized> Deref for KBox<T> {
    type Target = T;
    fn deref(&self) -> &T {
        // SAFETY: the pointer is valid and the value initialised for the life of the box.
        unsafe { self.ptr.as_ref() }
    }
}

impl<T: ?Sized> DerefMut for KBox<T> {
    fn deref_mut(&mut self) -> &mut T {
        // SAFETY: as `deref`, and `&mut self` guarantees exclusive access.
        unsafe { self.ptr.as_mut() }
    }
}

impl<T: ?Sized + core::fmt::Debug> core::fmt::Debug for KBox<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&**self, f)
    }
}

impl<T: super::TryClone> super::TryClone for KBox<T> {
    fn try_clone(&self) -> MemResult<Self> {
        let value = (**self).try_clone()?;
        KBox::try_new_in(value, &self.budget).map_err(|(_, e)| e)
    }
}

#[cfg(test)]
#[test]
fn boxed_values_release_their_account_once() -> Result<(), &'static str> {
    let b = Budget::root(super::LimitId(44), 4096).map_err(|_| "budget")?;
    let empty = KBox::try_new_in((), &b).map_err(|_| "empty")?;
    if b.ref_count() != 2 || b.used() != 0 { return Err("empty box"); }
    drop(empty);

    let mut map = super::KMap::new_in(&b);
    let bytes = KBox::try_new_in([7u8; 3], &b).map_err(|_| "array")?;
    let slice: KBox<[u8]> = crate::kbox_unsize!(bytes, [u8]);
    map.try_insert(1u8, slice).map_err(|_| "insert")?;
    if b.ref_count() != 3 || b.used() <= 3 { return Err("tree and slice"); }
    let boxed = KBox::try_new_in(map, &b).map_err(|_| "tree")?;
    let map = boxed.into_inner();
    if b.ref_count() != 3 || map.get(&1).map(|v| &**v) != Some(&[7u8; 3][..]) {
        return Err("unboxed tree");
    }
    drop(map);
    if b.ref_count() != 1 || b.used() != 0 { return Err("retained storage or handle"); }
    Ok(())
}

/// Converts a `KBox<Concrete>` into a `KBox<dyn Trait>` (or `KBox<[T]>` from an array).
/// Usage: `kbox_unsize!(boxed, dyn Command)`. Expands to `into_raw`, a raw-pointer unsizing cast,
/// and `from_raw`; it allocates nothing and cannot fail. The target must be an unsizing coercion of the
/// source type: the pointer goes through a typed `let`, so a mere reinterpreting cast does not compile.
///
/// ```
/// use sentropic_bash_kernel::mem::{Budget, KBox, LimitId};
/// let budget = Budget::root(LimitId(1), 1 << 20).unwrap();
/// let b = KBox::try_new_in(5u8, &budget).unwrap();
/// let d: KBox<dyn core::fmt::Debug> = sentropic_bash_kernel::kbox_unsize!(b, dyn core::fmt::Debug);
/// assert_eq!(format!("{:?}", &*d), "5");
/// ```
///
/// The target is a single type, so tokens cannot be injected:
///
/// ```compile_fail
/// use sentropic_bash_kernel::mem::{Budget, KBox, LimitId};
/// let budget = Budget::root(LimitId(1), 1 << 20).unwrap();
/// let b = KBox::try_new_in(5u8, &budget).unwrap();
/// let _wrong = sentropic_bash_kernel::kbox_unsize!(b, u64 = core::ptr::null_mut(); let _);
/// ```
///
/// A reinterpreting cast is rejected at compile time:
///
/// ```compile_fail
/// use sentropic_bash_kernel::mem::{Budget, KBox, LimitId};
/// let budget = Budget::root(LimitId(1), 1 << 20).unwrap();
/// let b = KBox::try_new_in(5u8, &budget).unwrap();
/// let _wrong: KBox<u64> = sentropic_bash_kernel::kbox_unsize!(b, u64);
/// ```
///
/// ```compile_fail
/// use sentropic_bash_kernel::mem::{Budget, KBox, LimitId};
/// let budget = Budget::root(LimitId(1), 1 << 20).unwrap();
/// let b = KBox::try_new_in([1u8; 4], &budget).unwrap();
/// let _wrong: KBox<[u64]> = sentropic_bash_kernel::kbox_unsize!(b, [u64]);
/// ```
#[macro_export]
macro_rules! kbox_unsize {
    ($boxed:expr, $target:ty) => {{
        let (raw, budget) = $crate::mem::KBox::into_raw($boxed);
        let coerced: *mut $target = raw;
        // SAFETY: `raw` and `budget` come straight from `into_raw`, and the unsizing coercion keeps the
        // address and the allocation layout (the size is read back with `Layout::for_value`).
        unsafe { $crate::mem::KBox::from_raw(coerced, budget) }
    }};
}
