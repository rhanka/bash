//! `KRc`: single-threaded reference-counted pointer on a budget (spec 5.6). No weak references;
//! reference cycles are a bug of the caller.
use super::budget::{alloc_charged, free_charged, Budget};
use super::error::{MemError, MemResult};
use super::alloc::alloc::Layout;
use core::cell::Cell;
use core::mem::{align_of, size_of, ManuallyDrop};
use core::ops::Deref;
use core::ptr::{self, NonNull};

struct RcInner<T: ?Sized> {
    strong: Cell<usize>,
    budget: Budget,
    value: T,
}

/// Shared pointer. The allocation (count, budget handle and value) is charged once, to the budget it was
/// created with. Cloning is a handle copy: it never fails and allocates nothing. Not `Send`.
pub struct KRc<T: ?Sized> {
    ptr: NonNull<RcInner<T>>,
}

impl<T> KRc<T> {
    /// Moves `value` to the heap. On failure the value is returned with the error (`Limit(id)` or `Ceiling`).
    pub fn try_new_in(value: T, budget: &Budget) -> Result<KRc<T>, (T, MemError)> {
        // `RcInner` holds a `usize`, so its size is non-zero and the layout is valid.
        let size = size_of::<RcInner<T>>();
        match alloc_charged(size, align_of::<RcInner<T>>(), budget) {
            Ok(raw) => {
                let raw = raw as *mut RcInner<T>;
                // SAFETY: `raw` is a fresh allocation for one `RcInner<T>`.
                unsafe { raw.write(RcInner { strong: Cell::new(1), budget: budget.clone(), value }) };
                // SAFETY: `alloc_charged` returns only a checked non-null block.
                let ptr = unsafe { NonNull::new_unchecked(raw) };
                Ok(KRc { ptr })
            }
            Err(e) => Err((value, e)),
        }
    }

    /// Takes the value out when this is the only handle; otherwise gives the handle back.
    pub fn try_unwrap(this: KRc<T>) -> Result<T, KRc<T>> {
        if KRc::strong_count(&this) != 1 {
            return Err(this);
        }
        let this = ManuallyDrop::new(this);
        // SAFETY: the count is 1, so this handle owns the block; the value and the budget handle are each
        // read exactly once and the handle is never dropped.
        let (value, budget) = unsafe {
            let inner = this.ptr.as_ptr();
            (ptr::read(&(*inner).value), ptr::read(&(*inner).budget))
        };
        let layout = Layout::new::<RcInner<T>>();
        // SAFETY: the block was allocated in `try_new_in` with this layout.
        free_charged(this.ptr.as_ptr() as *mut u8, layout.size(), layout.align(), &budget);
        Ok(value)
    }
}

impl<T: ?Sized> KRc<T> {
    fn inner(&self) -> &RcInner<T> {
        // SAFETY: the block is live while a handle exists.
        unsafe { self.ptr.as_ref() }
    }

    /// Number of handles to the value.
    pub fn strong_count(this: &KRc<T>) -> usize {
        this.inner().strong.get()
    }

    /// True when both handles point to the same allocation.
    pub fn ptr_eq(a: &KRc<T>, b: &KRc<T>) -> bool {
        core::ptr::addr_eq(a.ptr.as_ptr(), b.ptr.as_ptr())
    }

    /// Mutable access, only when this is the only handle.
    pub fn get_mut(this: &mut KRc<T>) -> Option<&mut T> {
        if KRc::strong_count(this) == 1 {
            // SAFETY: the count is 1 and `this` is borrowed mutably, so access is exclusive.
            Some(unsafe { &mut this.ptr.as_mut().value })
        } else {
            None
        }
    }
}

impl<T: ?Sized> Clone for KRc<T> {
    /// A handle copy: never fails, allocates nothing. The count traps on overflow.
    fn clone(&self) -> KRc<T> {
        let strong = &self.inner().strong;
        match strong.get().checked_add(1) {
            Some(n) => strong.set(n),
            None => panic!("KRc count overflow"),
        }
        KRc { ptr: self.ptr }
    }
}

impl<T: ?Sized> Drop for KRc<T> {
    fn drop(&mut self) {
        let inner = self.ptr.as_ptr();
        // SAFETY: the block is live while a handle exists; the count is only touched on this thread.
        let left = unsafe { (*inner).strong.get() } - 1;
        // SAFETY: as above.
        unsafe { (*inner).strong.set(left) };
        if left != 0 {
            return;
        }
        // SAFETY: this was the last handle, so the value is dropped exactly once and the budget handle is
        // read exactly once; the layout is read before the block is freed.
        unsafe {
            let layout = Layout::for_value(&*inner);
            ptr::drop_in_place(ptr::addr_of_mut!((*inner).value));
            let budget = ptr::read(ptr::addr_of!((*inner).budget));
            free_charged(inner as *mut u8, layout.size(), layout.align(), &budget);
        }
    }
}

impl<T: ?Sized> Deref for KRc<T> {
    type Target = T;
    fn deref(&self) -> &T {
        &self.inner().value
    }
}

impl<T: ?Sized + core::fmt::Debug> core::fmt::Debug for KRc<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        core::fmt::Debug::fmt(&**self, f)
    }
}

impl<T: ?Sized> super::TryClone for KRc<T> {
    fn try_clone(&self) -> MemResult<Self> {
        Ok(self.clone())
    }
}
