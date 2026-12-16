//! jq values (L15a-1 §4.1): budgeted pools reached through IDs, so releasing a deep value walks no
//! Rust recursion and one payload exists per distinct text.
use super::{Meter, QueryFail};
use crate::mem::{Budget, KInsertMap, KMap, KBytes, KVec, MemError, MemResult, TryClone};

macro_rules! id {
    ($name:ident) => {
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
        pub(crate) struct $name(pub(crate) u32);
        impl TryClone for $name {
            fn try_clone(&self) -> MemResult<Self> {
                Ok(*self)
            }
        }
    };
}
id!(TextId);
id!(ArrayId);
id!(ObjectId);

/// One jq value: six kinds, scalars inline and containers by ID.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Text(TextId),
    Array(ArrayId),
    Object(ObjectId),
}

/// The pools of one evaluation owner: interned texts, arrays, and objects in insertion order.
pub(crate) struct Values {
    texts: KVec<KBytes>,
    units: KVec<u32>,
    intern: KMap<KBytes, TextId>,
    arrays: KVec<KVec<Value>>,
    objects: KVec<KInsertMap<TextId, Value>>,
    budget: Budget,
}

impl Values {
    pub(crate) fn new_in(budget: &Budget) -> Values {
        Values {
            texts: KVec::new_in(budget),
            units: KVec::new_in(budget),
            intern: KMap::new_in(budget),
            arrays: KVec::new_in(budget),
            objects: KVec::new_in(budget),
            budget: budget.clone(),
        }
    }

    pub(crate) fn budget(&self) -> &Budget {
        &self.budget
    }

    /// The ID of `bytes` in WTF-8 (`units` code units), reusing the payload of an equal text.
    pub(crate) fn try_text(&mut self, bytes: &[u8], units: u32) -> MemResult<TextId> {
        if let Some(&id) = self.intern.get(bytes) {
            return Ok(id);
        }
        let id = TextId(u32::try_from(self.texts.len()).map_err(|_| MemError::Overflow)?);
        let mut payload = KBytes::new_in(&self.budget);
        payload.try_extend_from_slice(bytes)?;
        let key = payload.try_clone()?;
        self.texts.try_push(payload)?;
        if let Err(e) = self.units.try_push(units) {
            self.texts.pop();
            return Err(e);
        }
        if let Err(e) = self.intern.try_insert(key, id) {
            self.texts.pop();
            self.units.pop();
            return Err(e);
        }
        Ok(id)
    }

    /// The WTF-8 payload of `id`, empty for an ID no pool holds.
    pub(crate) fn text(&self, id: TextId) -> &[u8] {
        self.texts.as_slice().get(id.0 as usize).map_or(&[][..], |b| b.as_slice())
    }

    pub(crate) fn units(&self, id: TextId) -> usize {
        self.units.as_slice().get(id.0 as usize).map_or(0, |n| *n as usize)
    }

    pub(crate) fn try_array(&mut self) -> MemResult<ArrayId> {
        let id = ArrayId(u32::try_from(self.arrays.len()).map_err(|_| MemError::Overflow)?);
        self.arrays.try_push(KVec::new_in(&self.budget))?;
        Ok(id)
    }

    pub(crate) fn array(&self, id: ArrayId) -> &[Value] {
        self.arrays.as_slice().get(id.0 as usize).map_or(&[][..], |v| v.as_slice())
    }

    pub(crate) fn try_push(&mut self, id: ArrayId, value: Value) -> MemResult<()> {
        match self.arrays.as_mut_slice().get_mut(id.0 as usize) {
            Some(items) => items.try_push(value),
            None => Err(MemError::Overflow),
        }
    }

    pub(crate) fn try_object(&mut self) -> MemResult<ObjectId> {
        let id = ObjectId(u32::try_from(self.objects.len()).map_err(|_| MemError::Overflow)?);
        self.objects.try_push(KInsertMap::new_in(&self.budget))?;
        Ok(id)
    }

    pub(crate) fn object_get(&self, id: ObjectId, key: TextId) -> Option<Value> {
        self.objects.as_slice().get(id.0 as usize)?.get(&key).copied()
    }

    pub(crate) fn object_len(&self, id: ObjectId) -> usize {
        self.objects.as_slice().get(id.0 as usize).map_or(0, KInsertMap::len)
    }

    /// Sets `key`, keeping the position of an existing entry (§5.4 later duplicates win in place).
    pub(crate) fn try_set(&mut self, id: ObjectId, key: TextId, value: Value) -> MemResult<()> {
        match self.objects.as_mut_slice().get_mut(id.0 as usize) {
            Some(map) => map.try_insert(key, value).map(|_| ()),
            None => Err(MemError::Overflow),
        }
    }

    /// The canonical array-index key of a text (`0` through `4294967294`, no leading zeroes, §4.1).
    pub(crate) fn index_key(&self, id: TextId) -> Option<u32> {
        let bytes = self.text(id);
        if bytes.is_empty() || bytes.len() > 10 || (bytes.len() > 1 && bytes[0] == b'0') {
            return None;
        }
        let mut n: u64 = 0;
        for &b in bytes {
            if !b.is_ascii_digit() {
                return None;
            }
            n = n * 10 + u64::from(b - b'0');
        }
        match n {
            0..=4_294_967_294 => u32::try_from(n).ok(),
            _ => None,
        }
    }

    /// The keys of `id` in observation order: ascending canonical index keys, then the other keys in
    /// insertion order (§4.1). The index view is sorted here only, where it is needed: one rank per key
    /// is computed once, the sort compares and moves only those ranks, and its work is reserved first so
    /// `maxWorkUnits` refuses a crafted object (§7).
    pub(crate) fn keys_in_order(
        &self,
        id: ObjectId,
        out: &mut KVec<TextId>,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        out.clear();
        let Some(map) = self.objects.as_slice().get(id.0 as usize) else { return Ok(()) };
        let mut ranked = KVec::new_in(&self.budget);
        for (at, (key, _)) in map.iter().enumerate() {
            ranked.try_push((self.index_key(*key).map_or((1, at as u32), |n| (0, n)), *key))?;
        }
        meter.sort(ranked.len())?;
        ranked.as_mut_slice().sort_unstable_by_key(|(rank, _)| *rank);
        for (_, key) in ranked.as_slice() {
            out.try_push(*key)?;
        }
        Ok(())
    }
}
