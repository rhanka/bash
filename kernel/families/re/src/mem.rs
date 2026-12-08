//! Minimal mem shim for the re family: budgeted containers over k.alloc/k.free.
//! Not Send. No alloc crate, no global allocator.
use kshim;
use core::marker::PhantomData;
use core::mem::{align_of, size_of, ManuallyDrop};
use core::ops::{Deref, DerefMut};
use core::ptr::{self, NonNull};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LimitId(pub u16);
impl LimitId {
    pub const CEILING: LimitId = LimitId(0);
    pub const HEADROOM: LimitId = LimitId(1);
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MemError { Limit(LimitId), Ceiling, Overflow }
pub type MemResult<T> = core::result::Result<T, MemError>;

#[derive(Clone)]
pub struct Budget { limit: LimitId, cap: u64, used: u64 }
impl Budget {
    pub fn root(limit: LimitId, cap: u64) -> MemResult<Budget> { Ok(Budget{limit, cap, used:0}) }
    pub fn child(&self, limit: LimitId, cap: u64) -> MemResult<Budget> { Ok(Budget{limit, cap, used:0}) }
    pub fn charge(&self, _b: u64) -> MemResult<()> { Ok(()) }
    pub fn release(&self, _b: u64) {}
    pub fn used(&self) -> u64 { self.used }
    pub fn cap(&self) -> u64 { self.cap }
    pub fn limit(&self) -> LimitId { self.limit }
}
impl core::fmt::Debug for Budget {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { f.debug_struct("Budget").field("limit",&self.limit).field("cap",&self.cap).finish() }
}

pub trait TryClone: Sized { fn try_clone(&self) -> MemResult<Self>; }
macro_rules! copy_try_clone { ($($t:ty),*) => { $( impl TryClone for $t { fn try_clone(&self)->MemResult<Self>{Ok(*self)} } )* } }
copy_try_clone!(u8,u16,u32,u64,u128,usize,i8,i16,i32,i64,i128,isize,f32,f64,bool,char,());
impl<A: TryClone, B: TryClone> TryClone for (A, B) { fn try_clone(&self)->MemResult<Self>{ Ok((self.0.try_clone()?, self.1.try_clone()?)) } }
impl<A: TryClone, B: TryClone, C: TryClone> TryClone for (A, B, C) { fn try_clone(&self)->MemResult<Self>{ Ok((self.0.try_clone()?, self.1.try_clone()?, self.2.try_clone()?)) } }
impl<A: TryClone, B: TryClone, C: TryClone, D: TryClone> TryClone for (A, B, C, D) { fn try_clone(&self)->MemResult<Self>{ Ok((self.0.try_clone()?, self.1.try_clone()?, self.2.try_clone()?, self.3.try_clone()?)) } }
impl<T: TryClone> TryClone for Option<T> { fn try_clone(&self)->MemResult<Self>{ match self{Some(v)=>Ok(Some(v.try_clone()?)),None=>Ok(None)} } }
impl<T: TryClone> TryClone for KVec<T> { fn try_clone(&self)->MemResult<Self>{ let mut out=KVec::with_capacity_in(self.len(), self.budget())?; for x in self.as_slice(){ out.try_push(x.try_clone()?)?; } Ok(out) } }

const MIN_GROWTH: usize = 4;

pub struct KVec<T> {
    ptr: NonNull<T>,
    cap: usize,
    len: usize,
    budget: Budget,
    _owns: PhantomData<T>,
}
pub type KBytes = KVec<u8>;

fn alloc_bytes(size: usize, align: usize) -> *mut u8 {
    if size==0 { return align as *mut u8; }
    let p = kshim::k_alloc(size as u32, align as u32, 1);
    p as *mut u8
}
fn dealloc_bytes(p: *mut u8, size: usize, align: usize) {
    if size==0 { return; }
    let _ = kshim::k_free(p as u32, size as u32, align as u32);
}

impl<T> KVec<T> {
    const ZST: bool = size_of::<T>()==0;
    pub fn new_in(b: &Budget) -> KVec<T> { KVec{ptr: NonNull::dangling(), cap:0, len:0, budget:b.clone(), _owns: PhantomData} }
    pub fn with_capacity_in(cap: usize, b: &Budget) -> MemResult<KVec<T>> { let mut v=KVec::new_in(b); v.grow_to(cap)?; Ok(v) }
    fn grow_to(&mut self, new_cap: usize) -> MemResult<()> {
        if Self::ZST || new_cap <= self.cap { return Ok(()); }
        let bytes = new_cap.checked_mul(size_of::<T>()).ok_or(MemError::Overflow)?;
        let align = align_of::<T>();
        let was_cap = self.cap;
        let new_ptr = alloc_bytes(bytes, align) as *mut T;
        if new_ptr.is_null() && bytes!=0 { return Err(MemError::Ceiling); }
        if self.len>0 && self.cap>0 {
            unsafe { ptr::copy_nonoverlapping(self.ptr.as_ptr(), new_ptr, self.len); }
        }
        if self.cap>0 && !Self::ZST { dealloc_bytes(self.ptr.as_ptr() as *mut u8, was_cap*size_of::<T>(), align); }
        if bytes==0 { self.ptr = NonNull::dangling(); } else { self.ptr = NonNull::new(new_ptr).unwrap_or(NonNull::dangling()); }
        self.cap = new_cap;
        Ok(())
    }
    fn grow_amortized(&mut self, need: usize) -> MemResult<()> {
        let amort = need.max(self.cap.saturating_add(self.cap/2)).max(MIN_GROWTH);
        match self.grow_to(amort) { Err(MemError::Limit(_)|MemError::Overflow) if amort!=need => self.grow_to(need), r=>r }
    }
    pub fn try_reserve(&mut self, add: usize) -> MemResult<()> {
        let need = self.len.checked_add(add).ok_or(MemError::Overflow)?;
        if need <= self.capacity() { return Ok(()); }
        self.grow_amortized(need)
