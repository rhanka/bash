//! Query evaluation (L15a-1 §5.4): one continuation stack over the node arena. A selector materialises
//! the base stream it needs in its own frame, so no filter or value depth reaches the Rust stack and
//! every result stays a value ID of the one pool. S3a evaluates the selectors that take no key of their
//! own; S3b adds the index and the slice, whose key and bounds are streams.
use super::json::build;
use super::query::{Node, Program};
use super::render::{Style, Writer};
use super::value::{TextId, Value, Values};
use super::{Meter, Next, QueryFail};
use crate::mem::{Budget, KChunks, KVec};

/// The phase of a frame whose value is complete.
const DONE: u8 = 255;

/// One node being evaluated: its input, the child stream it collected, and the values it builds.
struct Frame {
    node: u32,
    input: Value,
    phase: u8,
    lists: KVec<KVec<Value>>,
    acc: KVec<Value>,
}

impl Frame {
    fn new(node: u32, input: Value, budget: &Budget) -> Frame {
        Frame { node, input, phase: 0, lists: KVec::new_in(budget), acc: KVec::new_in(budget) }
    }
}

/// The evaluator of one invocation: the open frames and the buffers one selector reuses.
pub(crate) struct Eval {
    current: Frame,
    stack: KVec<Frame>,
    budget: Budget,
    items: KVec<Value>,
    keys: KVec<TextId>,
    chunks: KChunks,
}

/// The jq kind name a diagnostic spells.
fn kind(value: Value) -> &'static [u8] {
    match value {
        Value::Null => b"null",
        Value::Bool(_) => b"boolean",
        Value::Num(_) => b"number",
        Value::Text(_) => b"string",
        Value::Array(_) => b"array",
        Value::Object(_) => b"object",
    }
}

impl Eval {
    pub(crate) fn new(budget: &Budget) -> Eval {
        Eval {
            current: Frame::new(0, Value::Null, budget),
            stack: KVec::new_in(budget),
            budget: budget.clone(),
            items: KVec::new_in(budget),
            keys: KVec::new_in(budget),
            chunks: KChunks::new_in(budget),
        }
    }

    fn len(&self, which: usize) -> usize {
        self.current.lists.as_slice().get(which).map_or(0, KVec::len)
    }

    fn get(&self, which: usize, at: usize) -> Option<Value> {
        self.current.lists.as_slice().get(which).and_then(|l| l.as_slice().get(at)).copied()
    }

    fn acc(&mut self, value: Value) -> Result<(), QueryFail> {
        self.current.acc.try_push(value)?;
        Ok(())
    }

    fn phase(&mut self, phase: u8) {
        self.current.phase = phase;
    }

    fn emit(&mut self, value: Value) -> Result<(), QueryFail> {
        self.acc(value)?;
        self.phase(DONE);
        Ok(())
    }

    /// Pushes the frame of `node` on `input` and moves this one to the phase that reads its stream.
    fn spawn(&mut self, node: u32, input: Value) -> Result<(), QueryFail> {
        self.current.phase = self.current.phase.saturating_add(1);
        let child = Frame::new(node, input, &self.budget);
        let parent = core::mem::replace(&mut self.current, child);
        self.stack.try_push(parent)?;
        Ok(())
    }
}
