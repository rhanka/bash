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
