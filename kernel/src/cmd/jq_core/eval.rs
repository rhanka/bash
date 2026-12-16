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

    /// `..`: the input, then every descendant in preorder, from an explicit stack (§5.4).
    fn recurse(&mut self, input: Value, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        self.items.clear();
        self.items.try_push(input)?;
        while let Some(value) = self.items.pop() {
            meter.iteration()?;
            self.acc(value)?;
            match value {
                Value::Array(id) => {
                    let items = values.array(id);
                    let mut at = items.len();
                    while at > 0 {
                        at -= 1;
                        self.items.try_push(items[at])?;
                    }
                }
                Value::Object(id) => {
                    values.keys_in_order(id, &mut self.keys)?;
                    let mut at = self.keys.len();
                    while at > 0 {
                        at -= 1;
                        if let Some(key) = self.keys.as_slice().get(at).copied() {
                            if let Some(item) = values.object_get(id, key) {
                                self.items.try_push(item)?;
                            }
                        }
                    }
                }
                _ => {}
            }
        }
        self.phase(DONE);
        Ok(())
    }

    /// `.[]`: the elements of an array in order, the values of an object by key order (§5.4).
    fn members(&mut self, base: Value, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let mut at = 0;
        match base {
            Value::Array(id) => {
                while at < values.array(id).len() {
                    meter.iteration()?;
                    if let Some(item) = values.array(id).get(at) {
                        self.acc(*item)?;
                    }
                    at += 1;
                }
            }
            Value::Object(id) => {
                values.keys_in_order(id, &mut self.keys)?;
                while at < self.keys.len() {
                    meter.iteration()?;
                    let key = self.keys.as_slice().get(at).copied();
                    if let Some(item) = key.and_then(|key| values.object_get(id, key)) {
                        self.acc(item)?;
                    }
                    at += 1;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// `.name`: an own key of an object, null for absent and null bases, a diagnostic for the rest.
    fn field_of(&mut self, values: &Values, base: Value, name: TextId, meter: &mut Meter) -> Result<Value, QueryFail> {
        match base {
            Value::Object(id) => Ok(values.object_get(id, name).unwrap_or(Value::Null)),
            Value::Null => Ok(Value::Null),
            other => Err(self.index_error(values, other, Value::Text(name), meter)),
        }
    }

    /// `Cannot index <kind> with string "<name>"`.
    fn index_error(&mut self, values: &Values, base: Value, index: Value, meter: &mut Meter) -> QueryFail {
        let shown = match self.compact(values, index, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Cannot index ")?;
            p.bytes(kind(base))?;
            p.bytes(b" with string ")?;
            p.bytes(shown.as_slice())
        })
    }

    /// The compact rendering of a value, through the one writer, into a diagnostic part.
    fn compact(&mut self, values: &Values, value: Value, meter: &mut Meter) -> Result<KVec<u8>, QueryFail> {
        self.chunks.clear();
        let style = Style { compact: true, join: true, ..Style::default() };
        let mut writer = Writer::new(style, values.budget());
        while let Next::Item(()) = writer.poll(value, values, meter, &mut self.chunks)? {}
        let mut out = KVec::new_in(values.budget());
        let mut piece = [0u8; 256];
        let mut at = 0;
        while at < self.chunks.len() {
            let got = self.chunks.read_at(at, &mut piece);
            if got == 0 {
                break;
            }
            out.try_extend_from_slice(piece.get(..got).unwrap_or_default())?;
            at = at.saturating_add(got as u64);
        }
        Ok(out)
    }
}
