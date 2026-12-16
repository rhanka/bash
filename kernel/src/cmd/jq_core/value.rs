//! jq values (L15a-1 §4.1): budgeted pools reached through IDs, so releasing a deep value walks no
//! Rust recursion and one payload exists per distinct text.
use crate::mem::{Budget, KMap, KBytes, KVec, MemError, MemResult, TryClone};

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

/// One jq value: the scalar kinds inline (§4.1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Value {
    Null,
    Bool(bool),
    Num(f64),
    Text(TextId),
}

/// The pools of one evaluation owner: interned texts in insertion order.
pub(crate) struct Values {
    texts: KVec<KBytes>,
    units: KVec<u32>,
    intern: KMap<KBytes, TextId>,
    budget: Budget,
}

impl Values {
    pub(crate) fn new_in(budget: &Budget) -> Values {
        Values {
            texts: KVec::new_in(budget),
            units: KVec::new_in(budget),
            intern: KMap::new_in(budget),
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
}
