//! jq values (L15a-1 §4.1): budgeted pools reached through IDs, so releasing a deep value walks no
//! Rust recursion and one payload exists per distinct text.
use super::{Meter, QueryFail};
use crate::mem::{Budget, KMap, KBytes, KVec, MemError, MemResult, TryClone};
use core::cmp::Ordering;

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

/// Six JSON kinds plus an internal marker for absent slots and empty folds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Value {
    // Never decoded from JSON. Case 24e observes this before rendering.
    Missing,
    Null,
    Bool(bool),
    Num(f64),
    Text(TextId),
    Array(ArrayId),
    Object(ObjectId),
}

// Like KInsertMap, keep two trees. Rank integer keys before insertion slots so a
// suspended walk can resume in observation order without sorting or borrowing.
struct Object {
    fields: KMap<TextId, Value>,
    order: KMap<u64, TextId>,
}

/// The pools of one evaluation owner: interned texts, arrays, and ordered objects.
pub(crate) struct Values {
    texts: KVec<KBytes>,
    units: KVec<u32>,
    intern: KMap<KBytes, TextId>,
    arrays: KVec<KVec<Value>>,
    objects: KVec<Object>,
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

    pub(crate) fn try_set_at(&mut self, id: ArrayId, at: usize, value: Value) -> MemResult<()> {
        let items = self.arrays.as_mut_slice().get_mut(id.0 as usize).ok_or(MemError::Overflow)?;
        while items.len() <= at { items.try_push(Value::Null)?; }
        if let Some(slot) = items.as_mut_slice().get_mut(at) { *slot = value; }
        Ok(())
    }

    pub(crate) fn try_object(&mut self) -> MemResult<ObjectId> {
        let id = ObjectId(u32::try_from(self.objects.len()).map_err(|_| MemError::Overflow)?);
        self.objects.try_push(Object {
            fields: KMap::new_in(&self.budget),
            order: KMap::new_in(&self.budget),
        })?;
        Ok(id)
    }

    pub(crate) fn object_get(&self, id: ObjectId, key: TextId) -> Option<Value> {
        self.objects.as_slice().get(id.0 as usize)?.fields.get(&key).copied()
    }

    pub(crate) fn object_len(&self, id: ObjectId) -> usize {
        self.objects.as_slice().get(id.0 as usize).map_or(0, |o| o.fields.len())
    }

    pub(crate) fn next_key(&self, id: ObjectId, from: u64) -> Option<(TextId, u64)> {
        let map = self.objects.as_slice().get(id.0 as usize)?;
        let (&rank, &key) = map.order.iter_from(Some(&from)).next()?;
        Some((key, rank.checked_add(1)?))
    }

    /// Sets `key`, keeping the position of an existing entry (§5.4 later duplicates win in place).
    pub(crate) fn try_set(&mut self, id: ObjectId, key: TextId, value: Value) -> MemResult<()> {
        let index = self.index_key(key);
        let map = self.objects.as_mut_slice().get_mut(id.0 as usize).ok_or(MemError::Overflow)?;
        let rank = index.map_or((1u64 << 32).saturating_add(map.fields.len() as u64), u64::from);
        if map.fields.try_insert(key, value)?.is_none() {
            if let Err(e) = map.order.try_insert(rank, key) {
                map.fields.remove(&key);
                return Err(e);
            }
        }
        Ok(())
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

    /// The keys of `id` in observation order (§4.1).
    pub(crate) fn keys_in_order(
        &self,
        id: ObjectId,
        out: &mut KVec<TextId>,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        out.clear();
        let Some(map) = self.objects.as_slice().get(id.0 as usize) else { return Ok(()) };
        for key in map.order.values() {
            meter.charge(1)?;
            out.try_push(*key)?;
        }
        Ok(())
    }

    /// The keys of `id` in rendering order: `keys_in_order`, or the `-S` lexicographic UTF-16 view.
    pub(crate) fn keys_view(
        &self,
        id: ObjectId,
        sorted: bool,
        out: &mut KVec<TextId>,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        if sorted {
            self.keys_sorted(id, out, meter)
        } else {
            self.keys_in_order(id, out, meter)
        }
    }

    /// The keys of `id` ordered by UTF-16 units (§4.1 `-S`), whatever their shape: one in-place sort of
    /// the collected keys compares `n log n` times, moves nothing but a swap, and reserves its work
    /// before it starts, so a crafted object meets `maxWorkUnits` instead of running unmetered (§7).
    fn keys_sorted(&self, id: ObjectId, out: &mut KVec<TextId>, meter: &mut Meter) -> Result<(), QueryFail> {
        out.clear();
        let Some(map) = self.objects.as_slice().get(id.0 as usize) else { return Ok(()) };
        for key in map.fields.keys() {
            out.try_push(*key)?;
        }
        meter.sort(out.len())?;
        let keys = out.as_mut_slice();
        for root in (0..keys.len() / 2).rev() {
            self.sift_key(keys, root);
        }
        for end in (1..keys.len()).rev() {
            keys.swap(0, end);
            self.sift_key(&mut keys[..end], 0);
        }
        Ok(())
    }

    // Keep the greatest UTF-16 key at the root. Only internal nodes have children.
    fn sift_key(&self, keys: &mut [TextId], mut root: usize) {
        let less = |a, b| text_cmp(self.text(a), self.text(b)).is_lt();
        while root < keys.len() / 2 {
            let mut child = root * 2 + 1;
            if child + 1 < keys.len() && less(keys[child], keys[child + 1]) {
                child += 1;
            }
            if !less(keys[root], keys[child]) { break }
            keys.swap(root, child);
            root = child;
        }
    }
}

/// One code point of a WTF-8 payload at `i` and the bytes it occupies. An isolated surrogate comes
/// back as its own unit value, so `0xD800..0xE000` identifies one (§4.1); a truncated sequence
/// reports the replacement scalar.
pub(crate) fn scalar(bytes: &[u8], i: usize) -> (u32, usize) {
    let b = bytes.get(i).copied().unwrap_or(0xFF);
    let len = match b {
        0x00..=0x7F => 1,
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        _ => return (0xFFFD, 1),
    };
    let Some(tail) = bytes.get(i + 1..i + len) else { return (0xFFFD, 1) };
    let cp = match len {
        1 => u32::from(b),
        2 => (u32::from(b & 0x1F) << 6) | u32::from(tail[0] & 0x3F),
        3 => (u32::from(b & 0x0F) << 12) | (u32::from(tail[0] & 0x3F) << 6) | u32::from(tail[1] & 0x3F),
        _ => {
            (u32::from(b & 0x07) << 18)
                | (u32::from(tail[0] & 0x3F) << 12)
                | (u32::from(tail[1] & 0x3F) << 6)
                | u32::from(tail[2] & 0x3F)
        }
    };
    (cp, len)
}

/// The code unit at `index` of the scalar `cp` (one unit, or half of a pair).
pub(super) fn unit_of(cp: u32, index: usize) -> u32 {
    if cp < 0x10000 {
        return cp;
    }
    if index == 0 {
        0xD800 + ((cp - 0x10000) >> 10)
    } else {
        0xDC00 + ((cp - 0x10000) & 0x3FF)
    }
}

/// A position in a text by UTF-16 unit (§5.4): the byte offset of the scalar it names, and whether it
/// names that scalar's low half, so a separator can cut a pair in half.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Cursor {
    pub(super) at: usize,
    pub(super) low: bool,
}

impl Cursor {
    /// The first unit of a text.
    pub(super) fn start() -> Cursor {
        Cursor { at: 0, low: false }
    }

    /// One past the last unit of a text.
    pub(super) fn end(bytes: &[u8]) -> Cursor {
        Cursor { at: bytes.len(), low: false }
    }

    /// The unit this position names and the position after it, `None` past the end.
    pub(super) fn next(self, bytes: &[u8]) -> Option<(u32, Cursor)> {
        if self.at >= bytes.len() {
            return None;
        }
        let (cp, len) = scalar(bytes, self.at);
        if self.low {
            return Some((unit_of(cp, 1), Cursor { at: self.at.saturating_add(len), low: false }));
        }
        match cp {
            0x10000.. => Some((unit_of(cp, 0), Cursor { at: self.at, low: true })),
            _ => Some((cp, Cursor { at: self.at.saturating_add(len), low: false })),
        }
    }
}

/// Compare the same units that string slicing and splitting observe.
pub(crate) fn text_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let (mut left, mut right) = (Cursor::start(), Cursor::start());
    loop {
        match (left.next(a), right.next(b)) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some((x, l)), Some((y, r))) if x == y => (left, right) = (l, r),
            (Some((x, _)), Some((y, _))) => return x.cmp(&y),
        }
    }
}
