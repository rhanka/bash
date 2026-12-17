//! YAML block collections, document boundaries and anchor resolution.
use super::y_block::{Alias, Anchors, Binding, Block, Node};
use super::y_flow::{Flow, Problem};
use super::y_format::Doc;
use crate::cmd::jq_core::{ArrayId, Caps, ObjectId, QueryFail, TextId, Value};
use crate::fiber::BYTE_CHUNK;
use crate::mem::{KMap, KVec, MemError};
use crate::num::next_utf8_recovery;

type Read<T> = Result<T, QueryFail>;

struct Frame {
    node: Node,
    indent: usize,
    binding: Option<Binding>,
    key: Option<TextId>,
    pending: bool,
    flow: bool,
}

impl Frame {
    fn list(&self) -> bool { matches!(self.node.value, Value::Array(_)) }
}

#[derive(Clone, Copy, PartialEq)]
enum Gap { Line, Value, After, Item, Comma }

enum Phase {
    Probe,
    Gap(Gap),
    Name(bool, u64),
    Alias(Alias),
    Header(usize),
    Block(Block),
    Delimit,
    Token(Flow, usize),
    Parsed(Value),
    Error(Problem),
    Done,
}

pub(crate) struct YamlReader {
    frames: KVec<Frame>,
    anchors: Anchors,
    caps: Caps,
    binding: Option<Binding>,
    typed: KMap<(ObjectId, TextId), bool>,
    root: Option<Value>,
    stream: Option<ArrayId>,
    started: bool,
    ended: bool,
    links: bool,
    phase: Phase,
    comment: bool,
    line: usize,
    at: usize,
    start: usize,
}

impl YamlReader {
    pub(crate) fn new(doc: &Doc<'_>, caps: Caps) -> Self {
        let budget = doc.values.budget();
        Self {
            frames: KVec::new_in(budget), anchors: Anchors::new(budget, caps), caps,
            binding: None, typed: KMap::new_in(budget), root: None, stream: None,
            started: false, ended: false, links: false, phase: Phase::Probe,
            comment: false, line: 0, at: 0, start: 0,
        }
    }

    fn error(&mut self, detail: &'static [u8], at: usize) {
        self.phase = Phase::Error(Problem::new(detail, at));
    }

    fn depth(&self) -> u64 {
        self.frames.len() as u64 + u64::from(self.stream.is_some())
    }

    fn open(&mut self, list: bool, flow: bool, doc: &mut Doc<'_>) -> Read<()> {
        doc.meter.depth(self.depth() + 1)?;
        let value = if list { Value::Array(doc.values.try_array()?) }
            else { Value::Object(doc.values.try_object()?) };
        self.frames.try_push(Frame {
            node: Node::new(value), indent: self.start.saturating_sub(self.line),
            binding: self.binding.take(), key: None, pending: false, flow,
        })?;
        Ok(())
    }

    fn attach(&mut self, node: Node, doc: &mut Doc<'_>) -> Read<()> {
        if let Some(binding) = self.binding.take() {
            self.anchors.finish(binding, node, doc.meter)?;
        }
        let Some(parent) = self.frames.last_mut() else {
            self.root = Some(node.value);
            return Ok(());
        };
        match parent.node.value {
            Value::Array(id) => {
                parent.node.member(node, doc.values.array(id).len(), doc.meter)?;
                doc.values.try_push(id, node.value)?;
            }
            Value::Object(id) => {
                let key = parent.key.take().ok_or(MemError::Overflow)?;
                parent.node.member(node, doc.values.object_len(id), doc.meter)?;
                doc.values.try_set(id, key, node.value)?;
            }
            _ => return Err(MemError::Overflow.into()),
        }
        parent.pending = false;
        Ok(())
    }

    fn close(&mut self, doc: &mut Doc<'_>) -> Read<()> {
        let frame = self.frames.pop().ok_or(MemError::Overflow)?;
        self.binding = frame.binding;
        self.attach(frame.node, doc)
    }

    fn after(&mut self) {
        let flow = self.frames.last().is_some_and(|f| f.flow);
        self.phase = Phase::Gap(if flow { Gap::Comma } else { Gap::After });
    }
}
