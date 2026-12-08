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
    }
    pub fn try_reserve_exact(&mut self, add: usize) -> MemResult<()> {
        let need=self.len.checked_add(add).ok_or(MemError::Overflow)?; self.grow_to(need)
    }
    pub fn try_push(&mut self, v: T) -> MemResult<()> {
        if self.len == self.capacity() { self.try_reserve(1)?; }
        unsafe { self.ptr.as_ptr().add(self.len).write(v); }
        self.len+=1; Ok(())
    }
    pub fn try_insert(&mut self, idx: usize, v: T) -> MemResult<()> {
        assert!(idx<=self.len);
        if self.len==self.capacity(){ self.try_reserve(1)?; }
        unsafe { let p=self.ptr.as_ptr().add(idx); ptr::copy(p,p.add(1),self.len-idx); p.write(v); }
        self.len+=1; Ok(())
    }
    pub fn try_extend_from_slice(&mut self, items: &[T]) -> MemResult<()> where T: Copy {
        self.try_reserve(items.len())?;
        unsafe { ptr::copy_nonoverlapping(items.as_ptr(), self.ptr.as_ptr().add(self.len), items.len()); }
        self.len+=items.len(); Ok(())
    }
    pub fn try_resize(&mut self, new_len: usize, v: T) -> MemResult<()> where T: Copy {
        if new_len <= self.len { self.truncate(new_len); return Ok(()); }
        self.try_reserve(new_len - self.len)?;
        while self.len < new_len { unsafe{ self.ptr.as_ptr().add(self.len).write(v); } self.len+=1; }
        Ok(())
    }
    pub fn pop(&mut self) -> Option<T> { if self.len==0{return None;} self.len-=1; Some(unsafe{ self.ptr.as_ptr().add(self.len).read() }) }
    pub fn remove(&mut self, idx: usize) -> T { assert!(idx<self.len); unsafe{ let p=self.ptr.as_ptr().add(idx); let out=p.read(); ptr::copy(p.add(1),p,self.len-idx-1); self.len-=1; out } }
    pub fn swap_remove(&mut self, idx: usize) -> T { assert!(idx<self.len); let last=self.len-1; self.as_mut_slice().swap(idx,last); self.pop().expect("non-empty") }
    pub fn truncate(&mut self, len: usize) { if len>=self.len{return;} let tail=self.len-len; self.len=len; unsafe{ ptr::drop_in_place(ptr::slice_from_raw_parts_mut(self.ptr.as_ptr().add(len), tail)); } }
    pub fn clear(&mut self){ self.truncate(0); }
    pub fn shrink_to_fit(&mut self){ if Self::ZST||self.cap==self.len{return;} if self.len==0{ dealloc_bytes(self.ptr.as_ptr() as *mut u8, self.cap*size_of::<T>(), align_of::<T>()); self.ptr=NonNull::dangling(); } else { let mut tmp=ManuallyDrop::new(KVec::with_capacity_in(self.len, self.budget()).unwrap()); unsafe{ ptr::copy_nonoverlapping(self.ptr.as_ptr(), tmp.ptr.as_ptr(), self.len); } dealloc_bytes(self.ptr.as_ptr() as *mut u8, self.cap*size_of::<T>(), align_of::<T>()); let ptr=tmp.ptr; let cap=tmp.cap; let len=tmp.len; let budget=tmp.budget.clone(); core::mem::forget(tmp); self.ptr=ptr; self.cap=cap; self.len=len; self.budget=budget; return; } self.cap=0; }
    pub fn len(&self)->usize{ self.len }
    pub fn is_empty(&self)->bool{ self.len==0 }
    pub fn capacity(&self)->usize{ if Self::ZST{usize::MAX}else{self.cap} }
    pub fn as_slice(&self)->&[T]{ unsafe{ if self.len==0{ &[] } else { core::slice::from_raw_parts(self.ptr.as_ptr(), self.len) } } }
    pub fn as_mut_slice(&mut self)->&mut [T]{ unsafe{ if self.len==0{ &mut [] } else { core::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) } } }
    pub fn budget(&self)->&Budget{ &self.budget }
}
impl<T> Deref for KVec<T>{ type Target=[T]; fn deref(&self)->&[T]{ self.as_slice() } }
impl<T> DerefMut for KVec<T>{ fn deref_mut(&mut self)->&mut [T]{ self.as_mut_slice() } }
impl<T> Drop for KVec<T>{ fn drop(&mut self){ self.clear(); if !Self::ZST && self.cap!=0 { dealloc_bytes(self.ptr.as_ptr() as *mut u8, self.cap*size_of::<T>(), align_of::<T>()); } } }
impl<T: core::fmt::Debug> core::fmt::Debug for KVec<T>{ fn fmt(&self,f:&mut core::fmt::Formatter<'_>)->core::fmt::Result{ f.debug_list().entries(self.as_slice()).finish() } }
impl<'a,T> IntoIterator for &'a KVec<T>{ type Item=&'a T; type IntoIter=core::slice::Iter<'a,T>; fn into_iter(self)->Self::IntoIter{ self.as_slice().iter() } }
impl<'a,T> IntoIterator for &'a mut KVec<T>{ type Item=&'a mut T; type IntoIter=core::slice::IterMut<'a,T>; fn into_iter(self)->Self::IntoIter{ self.as_mut_slice().iter_mut() } }
impl<T> core::borrow::Borrow<[T]> for KVec<T>{ fn borrow(&self)->&[T]{ self.as_slice() } }
impl<T: PartialEq> PartialEq for KVec<T>{ fn eq(&self,o:&Self)->bool{ self.as_slice()==o.as_slice() } }
impl<T: Eq> Eq for KVec<T>{}
impl<T: PartialOrd> PartialOrd for KVec<T>{ fn partial_cmp(&self,o:&Self)->Option<core::cmp::Ordering>{ self.as_slice().partial_cmp(o.as_slice()) } }
impl<T: Ord> Ord for KVec<T>{ fn cmp(&self,o:&Self)->core::cmp::Ordering{ self.as_slice().cmp(o.as_slice()) } }
impl<T: core::hash::Hash> core::hash::Hash for KVec<T>{ fn hash<H: core::hash::Hasher>(&self, s:&mut H){ self.as_slice().hash(s); } }

// KMap over sorted KVec
pub struct KMap<K: Ord, V> { entries: KVec<(K,V)>, budget: Budget, _owns: PhantomData<(K,V)> }
impl<K: Ord, V> KMap<K,V>{
    pub fn new_in(b: &Budget)->KMap<K,V>{ KMap{entries: KVec::new_in(b), budget: b.clone(), _owns: PhantomData} }
    pub fn len(&self)->usize{ self.entries.len() }
    pub fn is_empty(&self)->bool{ self.entries.is_empty() }
    pub fn clear(&mut self){ self.entries.clear(); }
    pub fn get<Q: Ord + ?Sized>(&self, key: &Q)->Option<&V> where K: core::borrow::Borrow<Q>, Q: Ord { self.entries.as_slice().binary_search_by(|(k,_)| k.borrow().cmp(key)).ok().map(|i| &self.entries.as_slice()[i].1) }
    pub fn get_mut<Q: Ord + ?Sized>(&mut self, key: &Q)->Option<&mut V> where K: core::borrow::Borrow<Q>, Q: Ord { self.entries.as_mut_slice().binary_search_by(|(k,_)| k.borrow().cmp(key)).ok().map(|i| &mut self.entries.as_mut_slice()[i].1) }
    pub fn try_insert(&mut self, key: K, value: V)->MemResult<Option<V>>{
        match self.entries.as_slice().binary_search_by(|(k,_)| k.cmp(&key)){
            Ok(i)=>{ let old=core::mem::replace(&mut self.entries.as_mut_slice()[i].1, value); Ok(Some(old)) }
            Err(i)=>{ self.entries.try_insert(i, (key,value))?; Ok(None) }
        }
    }
    pub fn remove<Q: Ord + ?Sized>(&mut self, key: &Q)->Option<V> where K: core::borrow::Borrow<Q>, Q: Ord { self.entries.as_slice().binary_search_by(|(k,_)| k.borrow().cmp(key)).ok().map(|i| self.entries.remove(i).1) }
    pub fn iter(&self)->core::slice::Iter<'_, (K,V)>{ self.entries.as_slice().iter() }
    pub fn iter_from(&self, from: Option<&K>)->core::slice::Iter<'_, (K,V)>{
        let start = from.map(|k| self.entries.as_slice().binary_search_by(|(kk,_)| kk.cmp(k)).unwrap_or(self.entries.len())).unwrap_or(0);
        self.entries.as_slice()[start..].iter()
    }
    pub fn budget(&self)->&Budget{ &self.budget }
}
impl<K: Ord+TryClone, V: TryClone> TryClone for KMap<K,V>{ fn try_clone(&self)->MemResult<Self>{ let mut out=KMap::new_in(self.budget()); for (k,v) in self.iter(){ out.try_insert(k.try_clone()?, v.try_clone()?)?; } Ok(out) } }

pub struct KString { bytes: KBytes }
impl KString {
    pub fn new_in(b: &Budget)->KString{ KString{bytes: KBytes::new_in(b)} }
    pub fn try_from_str_in(s: &str, b: &Budget)->MemResult<KString>{ let mut v=KString::new_in(b); v.bytes.try_extend_from_slice(s.as_bytes())?; Ok(v) }
    pub fn as_str(&self)->&str{ core::str::from_utf8(self.bytes.as_slice()).unwrap_or("") }
    pub fn as_bytes(&self)->&[u8]{ self.bytes.as_slice() }
    pub fn budget(&self)->&Budget{ self.bytes.budget() }
}
impl TryClone for KString{ fn try_clone(&self)->MemResult<Self>{ let mut out=KString::new_in(self.budget()); out.bytes.try_extend_from_slice(self.as_bytes())?; Ok(out) } }
