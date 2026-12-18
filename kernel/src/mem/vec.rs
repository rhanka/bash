//! `KVec`: a growable array whose every growth is fallible and charged to a budget (spec 5.4, 5.6).
use super::budget::Budget;
use super::error::{MemError, MemResult};
use super::alloc::alloc::{alloc, dealloc, realloc, Layout};
use core::marker::PhantomData;
use core::mem::{align_of, size_of, ManuallyDrop};
use core::ops::{Deref, DerefMut};
use core::ptr::{self, NonNull};

/// Minimum capacity of an amortized growth, in elements.
pub const MIN_GROWTH: usize = 4;

/// Growable array. Charges `capacity * size_of::<T>()` to its budget (zero-sized elements charge
/// nothing), charges the difference before growing, releases on shrink and on drop. Not `Send`.
pub struct KVec<T> {
    storage: Storage,
    _owns: PhantomData<T>,
}

// Counts are in elements. Even an empty vector keeps a pointer aligned for T.
struct Storage {
    ptr: NonNull<u8>,
    cap: usize,
    len: usize,
    budget: ManuallyDrop<Budget>,
}

/// Byte buffers are the kernel's native data type.
pub type KBytes = KVec<u8>;

/// Non-generic inner of the grow paths: charges the delta to `budget`, then reallocates the block at
/// `ptr` from `cap` to `new_cap` elements of `elem_size` bytes at `align` alignment, returning the
/// new non-null block. On allocation failure the charge is released and the error is `Ceiling`.
/// Callers guarantee `new_cap > cap` and a non-zero `elem_size`. Byte blocks (`KChunks`) reuse it
/// with an element size and alignment of 1, where the counts are byte counts.
#[inline(never)]
pub(super) fn grow_raw(ptr: *mut u8, cap: usize, new_cap: usize, elem_size: usize, align: usize, budget: &Budget) -> MemResult<*mut u8> {
    let bytes = new_cap.checked_mul(elem_size).ok_or(MemError::Overflow)?;
    let layout = Layout::from_size_align(bytes, align).map_err(|_| MemError::Overflow)?;
    let delta = (bytes - cap * elem_size) as u64;
    budget.charge(delta)?;
    let raw = if cap == 0 {
        // SAFETY: `layout` has a non-zero size (`new_cap > cap >= 0` and `elem_size` is non-zero).
        unsafe { alloc(layout) }
    } else {
        // SAFETY: `ptr` is the live block allocated with layout (`cap * elem_size`, `align`); the new
        // size is non-zero and the layout was checked above to be valid for it.
        unsafe { realloc(ptr, Layout::from_size_align_unchecked(cap * elem_size, align), bytes) }
    };
    match NonNull::new(raw) {
        Some(_) => Ok(raw),
        None => {
            budget.release(delta);
            Err(MemError::Ceiling)
        }
    }
}

impl Storage {
    // Share capacity checks, budget fallback and pointer updates across element types.
    #[inline(never)]
    fn reserve(&mut self, additional: usize, elem: Layout, exact: bool) -> MemResult<()> {
        let need = self.len.checked_add(additional).ok_or(MemError::Overflow)?;
        if elem.size() == 0 || need <= self.cap {
            return Ok(());
        }
        let mut cap = if exact {
            need
        } else {
            need.max(self.cap.saturating_add(self.cap.div_ceil(2))).max(MIN_GROWTH)
        };
        let grow = |n| grow_raw(self.ptr.as_ptr(), self.cap, n, elem.size(), elem.align(), &self.budget);
        let raw = match grow(cap) {
            Err(MemError::Limit(_) | MemError::Overflow) if cap != need => {
                cap = need;
                grow(need)?
            }
            other => other?,
        };
        // SAFETY: grow_raw returns only a checked non-null block aligned for the element.
        self.ptr = unsafe { NonNull::new_unchecked(raw) };
        self.cap = cap;
        Ok(())
    }

    #[inline(never)]
    fn shrink_to_fit(&mut self, elem: Layout) {
        if elem.size() == 0 || self.cap == self.len {
            return;
        }
        let old_bytes = self.cap * elem.size();
        let new_bytes = self.len * elem.size();
        if self.len == 0 {
            // SAFETY: the block was allocated with exactly this layout.
            unsafe { dealloc(self.ptr.as_ptr(), Layout::from_size_align_unchecked(old_bytes, elem.align())) };
            self.ptr = elem.dangling_ptr();
        } else {
            // SAFETY: the block was allocated with the old layout; `new_bytes` is non-zero and smaller.
            let raw = unsafe { realloc(self.ptr.as_ptr(), Layout::from_size_align_unchecked(old_bytes, elem.align()), new_bytes) };
            match NonNull::new(raw) {
                Some(p) => self.ptr = p,
                None => return,
            }
        }
        self.cap = self.len;
        self.budget.release((old_bytes - new_bytes) as u64);
    }
}

impl<T> KVec<T> {
    const ZST: bool = size_of::<T>() == 0;

    /// An empty vector on `budget`. Allocates nothing.
    pub fn new_in(budget: &Budget) -> KVec<T> {
        let storage = Storage { ptr: NonNull::<T>::dangling().cast(), cap: 0, len: 0, budget: ManuallyDrop::new(budget.clone()) };
        KVec { storage, _owns: PhantomData }
    }

    fn data(&self) -> *mut T {
        self.storage.ptr.cast().as_ptr()
    }

    /// A vector with room for exactly `capacity` elements. Fails with `Overflow`, `Limit(id)` or `Ceiling`.
    pub fn with_capacity_in(capacity: usize, budget: &Budget) -> MemResult<KVec<T>> {
        let mut v = KVec::new_in(budget);
        v.try_reserve_exact(capacity)?;
        Ok(v)
    }

    /// Makes room for `additional` more elements, growing by max(need, 1.5 x capacity, 4); when the budget
    /// cannot cover that, the exact need is tried. Fails with `Overflow`, `Limit(id)` or `Ceiling`; the
    /// vector is unchanged on failure.
    #[inline(always)]
    pub fn try_reserve(&mut self, additional: usize) -> MemResult<()> {
        self.storage.reserve(additional, Layout::new::<T>(), false)
    }

    /// Makes room for exactly `additional` more elements. Fails like `try_reserve`.
    #[inline(always)]
    pub fn try_reserve_exact(&mut self, additional: usize) -> MemResult<()> {
        self.storage.reserve(additional, Layout::new::<T>(), true)
    }

    /// Appends a value. On failure the value is dropped and the vector is unchanged.
    pub fn try_push(&mut self, value: T) -> MemResult<()> {
        if self.storage.len == self.capacity() {
            self.try_reserve(1)?;
        }
        // SAFETY: `len < capacity`, so the slot is inside the allocation and unoccupied.
        unsafe { self.data().add(self.storage.len).write(value) };
        self.storage.len += 1;
        Ok(())
    }

    /// Inserts at `index`, shifting the tail. Panics if `index > len`. On failure the value is dropped.
    pub fn try_insert(&mut self, index: usize, value: T) -> MemResult<()> {
        assert!(index <= self.storage.len, "insertion index out of bounds");
        if self.storage.len == self.capacity() {
            self.try_reserve(1)?;
        }
        // SAFETY: `len < capacity` and `index <= len`: shifting `len - index` elements one slot up stays
        // inside the allocation, and the freed slot at `index` is then written.
        unsafe {
            let p = self.data().add(index);
            ptr::copy(p, p.add(1), self.storage.len - index);
            p.write(value);
        }
        self.storage.len += 1;
        Ok(())
    }

    /// Appends a copy of `items`. Fails like `try_reserve`; the vector is unchanged on failure.
    pub fn try_extend_from_slice(&mut self, items: &[T]) -> MemResult<()>
    where
        T: Copy,
    {
        self.try_reserve(items.len())?;
        // SAFETY: room for `items.len()` more elements was reserved, and `items` cannot alias the
        // vector's spare capacity (it is a shared slice of initialised memory).
        unsafe { ptr::copy_nonoverlapping(items.as_ptr(), self.data().add(self.storage.len), items.len()) };
        self.storage.len += items.len();
        Ok(())
    }

    /// Resizes to `new_len`, filling with copies of `value`. Fails like `try_reserve` when growing.
    pub fn try_resize(&mut self, new_len: usize, value: T) -> MemResult<()>
    where
        T: Copy,
    {
        if new_len <= self.storage.len {
            self.truncate(new_len);
            return Ok(());
        }
        self.try_reserve(new_len - self.storage.len)?;
        while self.storage.len < new_len {
            // SAFETY: `len < new_len <= capacity` after the reservation.
            unsafe { self.data().add(self.storage.len).write(value) };
            self.storage.len += 1;
        }
        Ok(())
    }

    /// Removes and returns the last element.
    pub fn pop(&mut self) -> Option<T> {
        if self.storage.len == 0 {
            return None;
        }
        self.storage.len -= 1;
        // SAFETY: the element at the old `len - 1` is initialised and no longer counted.
        Some(unsafe { self.data().add(self.storage.len).read() })
    }

    /// Removes the element at `index`, shifting the tail. Panics if out of bounds.
    pub fn remove(&mut self, index: usize) -> T {
        assert!(index < self.storage.len, "removal index out of bounds");
        // SAFETY: `index < len`: the element is initialised; the tail moves down over its slot.
        unsafe {
            let p = self.data().add(index);
            let out = p.read();
            ptr::copy(p.add(1), p, self.storage.len - index - 1);
            self.storage.len -= 1;
            out
        }
    }

    /// Removes the element at `index`, replacing it with the last one. Panics if out of bounds.
    pub fn swap_remove(&mut self, index: usize) -> T {
        assert!(index < self.storage.len, "removal index out of bounds");
        let last = self.storage.len - 1;
        self.as_mut_slice().swap(index, last);
        self.storage.len = last;
        // SAFETY: the element at `last` is initialised and no longer counted (as in `pop`).
        unsafe { self.data().add(last).read() }
    }

    /// Shortens to `len` elements, dropping the rest. No effect if `len >= self.len()`.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.storage.len {
            return;
        }
        let tail = self.storage.len - len;
        self.storage.len = len;
        // SAFETY: elements `len..len + tail` are initialised and no longer counted by the vector.
        unsafe { ptr::drop_in_place(ptr::slice_from_raw_parts_mut(self.data().add(len), tail)) };
    }

    /// Drops every element; the capacity stays.
    pub fn clear(&mut self) {
        self.truncate(0);
    }

    /// Gives back unused capacity. Best effort, never fails.
    pub fn shrink_to_fit(&mut self) {
        self.storage.shrink_to_fit(Layout::new::<T>());
    }

    /// Free all storage and leave an empty vector on the transfer account for
    /// frames that release their state by hand before forgetting it.
    pub(crate) fn release(&mut self) {
        *self = KVec::new_in(&super::headroom());
    }

    /// Number of elements.
    pub fn len(&self) -> usize {
        self.storage.len
    }

    /// True when there is no element.
    pub fn is_empty(&self) -> bool {
        self.storage.len == 0
    }

    /// Capacity in elements (`usize::MAX` for zero-sized elements).
    pub fn capacity(&self) -> usize {
        if Self::ZST {
            usize::MAX
        } else {
            self.storage.cap
        }
    }

    /// The elements as a slice.
    pub fn as_slice(&self) -> &[T] {
        // SAFETY: `ptr` is non-null and aligned, and the first `len` elements are initialised.
        unsafe { core::slice::from_raw_parts(self.data(), self.storage.len) }
    }

    /// The elements as a mutable slice.
    pub fn as_mut_slice(&mut self) -> &mut [T] {
        // SAFETY: as `as_slice`, and `&mut self` guarantees exclusive access.
        unsafe { core::slice::from_raw_parts_mut(self.data(), self.storage.len) }
    }

    /// The budget this vector charges.
    pub fn budget(&self) -> &Budget {
        &self.storage.budget
    }
}

impl<T> Drop for KVec<T> {
    // Release the storage and its account in one destructor per element type.
    #[inline(never)]
    fn drop(&mut self) {
        self.clear();
        // free_charged already handles an empty allocation and zero-sized elements.
        let bytes = self.storage.cap * size_of::<T>();
        super::budget::free_charged(self.storage.ptr.as_ptr(), bytes, align_of::<T>(), &self.storage.budget);
        // SAFETY: new_in initializes the handle. This is its only drop, after
        // all elements and storage have been released. No field is used later.
        unsafe { ManuallyDrop::drop(&mut self.storage.budget) };
    }
}

impl<T> Deref for KVec<T> {
    type Target = [T];
    fn deref(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T> DerefMut for KVec<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        self.as_mut_slice()
    }
}

impl<T: core::fmt::Debug> core::fmt::Debug for KVec<T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_list().entries(self.as_slice()).finish()
    }
}

impl<'a, T> IntoIterator for &'a KVec<T> {
    type Item = &'a T;
    type IntoIter = core::slice::Iter<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_slice().iter()
    }
}

impl<'a, T> IntoIterator for &'a mut KVec<T> {
    type Item = &'a mut T;
    type IntoIter = core::slice::IterMut<'a, T>;
    fn into_iter(self) -> Self::IntoIter {
        self.as_mut_slice().iter_mut()
    }
}

impl<T> core::borrow::Borrow<[T]> for KVec<T> {
    fn borrow(&self) -> &[T] {
        self.as_slice()
    }
}

impl<T: PartialEq> PartialEq for KVec<T> {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl<T: Eq> Eq for KVec<T> {}

impl<T: PartialOrd> PartialOrd for KVec<T> {
    fn partial_cmp(&self, other: &Self) -> Option<core::cmp::Ordering> {
        self.as_slice().partial_cmp(other.as_slice())
    }
}

impl<T: Ord> Ord for KVec<T> {
    fn cmp(&self, other: &Self) -> core::cmp::Ordering {
        self.as_slice().cmp(other.as_slice())
    }
}

#[cfg(test)]
#[test]
fn nested_vectors_return_storage_and_handles() -> Result<(), &'static str> {
    let budget = Budget::root(super::LimitId(42), 1024).map_err(|_| "budget")?;
    for explicit in [false, true] {
        let mut outer = KVec::new_in(&budget);
        let inner = KBytes::with_capacity_in(32, &budget).map_err(|_| "inner")?;
        outer.try_push(inner).map_err(|_| "outer")?;
        if budget.ref_count() != 3 || budget.used() <= 32 {
            return Err("missing storage or handle");
        }
        if explicit {
            outer.release();
            if budget.ref_count() != 1 || budget.used() != 0 {
                return Err("release retained a handle or storage");
            }
            outer.release();
        }
        drop(outer);
        if budget.ref_count() != 1 || budget.used() != 0 {
            return Err("drop retained a handle or storage");
        }
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn reservation_preserves_element_alignment_and_limits() -> Result<(), &'static str> {
    #[repr(align(64))]
    struct Aligned(u8);
    #[repr(align(64))]
    struct Empty;

    let id = super::LimitId(43);
    let budget = Budget::root(id, 128).map_err(|_| "budget")?;
    let mut v = KVec::<Aligned>::new_in(&budget);
    if !v.data().is_aligned() {
        return Err("empty pointer");
    }
    v.try_reserve_exact(1).map_err(|_| "exact")?;
    v.try_push(Aligned(7)).map_err(|_| "first")?;
    v.try_push(Aligned(9)).map_err(|_| "fallback")?;
    if !v.data().is_aligned() || v.capacity() != 2 || budget.used() != 128 {
        return Err("reallocation");
    }
    if v.try_reserve(1) != Err(MemError::Limit(id)) || !matches!(v.as_slice(), [Aligned(7), Aligned(9)]) {
        return Err("refusal");
    }
    v.clear();
    v.shrink_to_fit();
    if !v.data().is_aligned() || budget.used() != 0 {
        return Err("released storage");
    }

    let mut z = KVec::new_in(&budget);
    z.try_push(Empty).map_err(|_| "zero-sized push")?;
    if !z.data().is_aligned() || z.try_reserve(usize::MAX) != Err(MemError::Overflow) || budget.used() != 0 {
        return Err("zero-sized reservation");
    }
    Ok(())
}
