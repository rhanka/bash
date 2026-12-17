//! YAML block scalars and per-document anchor bindings (L15b-1 §4.2).
use crate::cmd::jq_core::{Caps, Meter, QueryFail, TextId, Value, Values};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::mem::{Budget, KBytes, KMap, MemError};

/// The parent charges the slot containing this value. Only descendants count here.
#[derive(Clone, Copy)]
pub(crate) struct Node {
    pub value: Value,
    members: u64,
    depth: u64,
}

impl Node {
    pub(crate) fn new(value: Value) -> Self {
        let container = matches!(value, Value::Array(_) | Value::Object(_));
        Self { value, members: 0, depth: u64::from(container) }
    }

    /// Call before inserting a child into a fresh array or mapping, including an alias.
    pub(crate) fn member(&mut self, child: Self, len: usize, meter: &mut Meter) -> Result<(), QueryFail> {
        let depth = self.depth.max(child.depth.saturating_add(1));
        meter.depth(depth)?;
        meter.member(matches!(self.value, Value::Array(_)), len)?;
        self.depth = depth;
        self.members = self.members.saturating_add(1).saturating_add(child.members);
        Ok(())
    }
}

/// An anchor can be shadowed while its own value is still being parsed.
#[derive(Clone, Copy)]
pub(crate) struct Binding(TextId, u64);

pub(crate) struct Anchors {
    names: KMap<TextId, (u64, Option<Node>)>,
    serial: u64,
    limit: u64,
}

impl Anchors {
    pub(crate) fn new(budget: &Budget, caps: Caps) -> Self {
        Self { names: KMap::new_in(budget), serial: 0, limit: caps.elements }
    }

    /// Y3 interns the spelling without '&' or '*' in the invocation arena.
    pub(crate) fn begin(&mut self, name: TextId, meter: &mut Meter) -> Result<Binding, QueryFail> {
        meter.charge(1)?;
        self.serial = self.serial.checked_add(1).ok_or(MemError::Overflow)?;
        self.names.try_insert(name, (self.serial, None))?;
        Ok(Binding(name, self.serial))
    }

    pub(crate) fn finish(&mut self, Binding(name, serial): Binding, node: Node,
        meter: &mut Meter) -> Result<(), QueryFail> {
        meter.charge(1)?;
        if let Some((current, slot)) = self.names.get_mut(&name) {
            if *current == serial { *slot = Some(node); }
        }
        Ok(())
    }

    pub(crate) fn alias(&self, name: TextId, parents: u64, values: &Values,
        meter: &mut Meter) -> Result<Alias, QueryFail> {
        meter.charge(1)?;
        match self.names.get(&name) {
            Some((_, Some(node))) => {
                meter.depth(parents.saturating_add(node.depth))?;
                Ok(Alias::Reuse(*node, node.members))
            }
            // A back edge to an unfinished value has infinite expanded weight.
            Some((_, None)) => Err(QueryFail::Fail(support::build_limit(values.budget(), b"yq",
                b"query input element", self.limit, false, "maxQueryElements", false))),
            None => {
                let prefix = b"Unresolved alias (the anchor must be set before the alias): ";
                meter.string(prefix.len() as u64 + values.units(name) as u64)?;
                meter.charge(prefix.len() as u64)?;
                let mut detail = KBytes::new_in(values.budget());
                detail.try_extend_from_slice(prefix)?;
                Ok(Alias::Missing(name, 0, detail))
            }
        }
    }
}

pub(crate) enum Alias {
    Reuse(Node, u64),
    Missing(TextId, usize, KBytes),
}

impl Alias {
    /// Yield before exposing the shared value until its entire weight is reserved.
    pub(crate) fn poll(&mut self, values: &Values, meter: &mut Meter,
        mut should_yield: impl FnMut() -> bool) -> Result<Option<Node>, QueryFail> {
        for _ in 0..BYTE_CHUNK {
            if should_yield() { return Ok(None); }
            match self {
                Self::Reuse(node, 0) => return Ok(Some(*node)),
                Self::Reuse(_, remaining) => {
                    // Array lengths were checked on construction. Reuse adds no array slots.
                    meter.member(false, 0)?;
                    *remaining -= 1;
                }
                Self::Missing(name, at, detail) => {
                    let text = values.text(*name);
                    let end = at.saturating_add(BYTE_CHUNK).min(text.len());
                    if let Some(bytes) = text.get(*at..end) {
                        meter.charge(bytes.len() as u64)?;
                        detail.try_extend_from_slice(bytes)?;
                    }
                    *at = end;
                    if end == text.len() {
                        let empty = KBytes::new_in(values.budget());
                        return Err(QueryFail::Parse(core::mem::replace(detail, empty)));
                    }
                    return Ok(None);
                }
            }
        }
        Ok(None)
    }
}
