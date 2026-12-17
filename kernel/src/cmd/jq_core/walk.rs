//! The container walk of the renderer (L15a-1 §4.1, §5.2): the open containers, in the order their
//! members are written, and what the writer must emit next. The stack is explicit, so no input depth
//! reaches the Rust stack.
use super::value::{ArrayId, ObjectId, TextId, Value, Values};
use super::{Meter, QueryFail};
use crate::mem::{Budget, KVec};

/// The next thing to write for one result.
pub(crate) enum Step {
    /// A member of the container opened at `depth`: its key when that container is an object.
    Member { depth: usize, first: bool, key: Option<TextId>, value: Value },
    /// The bracket closing the container opened at `depth`.
    Close { depth: usize, bracket: u8 },
}

/// One container still being written and how many members it has emitted.
enum Frame {
    Array(ArrayId, usize),
    Object(ObjectId, KVec<TextId>, usize),
}

/// The containers around the value being written.
pub(crate) struct Walk {
    stack: KVec<Frame>,
}

impl Walk {
    pub(crate) fn new(budget: &Budget) -> Walk {
        Walk { stack: KVec::new_in(budget) }
    }

    /// Whether the value being written has no container around it, which is what makes `-r` render a
    /// string as its bytes (§5.2).
    pub(crate) fn is_root(&self) -> bool {
        self.stack.is_empty()
    }

    /// Opens the array `id`; the member step that handed it over already counted it in its parent. The
    /// walk is a writer continuation, so `maxQueryDepth` charges its depth before the frame grows (§7).
    pub(crate) fn push_array(&mut self, id: ArrayId, meter: &mut Meter) -> Result<(), QueryFail> {
        meter.depth(self.stack.len() as u64 + 1)?;
        self.stack.try_push(Frame::Array(id, 0))?;
        Ok(())
    }

    /// Opens the object `id`, whose members are written in the order of §4.1: observation order, or the
    /// `-S` order when `sorted`. Its depth is charged, as `push_array` does, before anything grows (§7).
    pub(crate) fn push_object(
        &mut self,
        id: ObjectId,
        values: &Values,
        sorted: bool,
        budget: &Budget,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        meter.depth(self.stack.len() as u64 + 1)?;
        let mut keys = KVec::new_in(budget);
        values.keys_view(id, sorted, &mut keys, meter)?;
        self.stack.try_push(Frame::Object(id, keys, 0))?;
        Ok(())
    }

    /// The next member to write, the bracket closing the innermost container, or `None` when the result
    /// is complete.
    pub(crate) fn step(&mut self, values: &Values) -> Option<Step> {
        let depth = self.stack.len();
        let (is_array, id, next, key) = match self.stack.as_slice().last() {
            Some(Frame::Array(id, next)) => (true, id.0, *next, None),
            Some(Frame::Object(id, keys, next)) => (false, id.0, *next, keys.as_slice().get(*next).copied()),
            None => return None,
        };
        let member = match is_array {
            true => values.array(ArrayId(id)).get(next).copied().map(|item| (None, item)),
            false => key.and_then(|key| values.object_get(ObjectId(id), key).map(|item| (Some(key), item))),
        };
        // A byte literal closing brace does not parse inside the `let`-`else` block: pick it first.
        let bracket = if is_array { b']' } else { b'}' };
        let Some((key, value)) = member else {
            self.stack.pop();
            return Some(Step::Close { depth, bracket });
        };
        self.bump();
        Some(Step::Member { depth, first: next == 0, key, value })
    }

    /// Counts the member the walk just handed over in the container on top of the stack.
    fn bump(&mut self) {
        match self.stack.as_mut_slice().last_mut() {
            Some(Frame::Array(_, next)) | Some(Frame::Object(_, _, next)) => *next += 1,
            None => {}
        }
    }
}
