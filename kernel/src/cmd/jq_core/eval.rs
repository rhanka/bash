//! Query evaluation (L15a-1 §5.4): one continuation stack over the node arena. A selector materialises
//! the child streams it needs in its own frame, so no filter or value depth reaches the Rust stack and
//! every result stays a value ID of the one pool.
use super::json::build;
use super::query::{Node, Op, Program, NONE};
use super::render::{Style, Writer};
use super::value::{scalar, text_cmp, ArrayId, ObjectId, TextId, Value, Values};
use super::{Meter, Next, QueryFail};
use crate::mem::{Budget, KChunks, KVec};

mod update;

/// The phase of a frame whose value is complete.
const DONE: u8 = 255;

/// One node being evaluated: its input, the child streams it collected, and the value it builds.
struct Frame {
    node: u32,
    // Nearest visible definition or parameter frame on the continuation stack.
    scope: usize,
    calls: u64,
    input: Value,
    phase: u8,
    cur: Value,
    start: f64,
    i: usize,
    j: usize,
    mark: usize,
    out: usize,
    lists: KVec<KVec<Value>>,
    acc: KVec<Value>,
    path: KVec<update::Step>,
    pending: KVec<u32>,
}

impl Frame {
    fn new(node: u32, input: Value, budget: &Budget) -> Frame {
        let lists = KVec::new_in(budget);
        Frame { node, input, scope: usize::MAX, calls: 0, phase: 0, cur: Value::Null, start: 0.0,
            pending: KVec::new_in(budget),
            i: 0, j: 0, mark: 0, out: 0, lists, acc: KVec::new_in(budget), path: KVec::new_in(budget) }
    }
}

/// The evaluator of one invocation: the open frames and the buffers one selector reuses.
pub(crate) struct Eval {
    current: Frame,
    unwind: Option<(QueryFail, Value, Option<TextId>)>,
    depth: u64,
    stack: KVec<Frame>,
    budget: Budget,
    items: KVec<Value>,
    keys: KVec<TextId>,
    text: KVec<u8>,
    chunks: KChunks,
    dims: KVec<u32>,
    merges: KVec<(ObjectId, ObjectId, ObjectId)>,
    /// The pairs a structural comparison still owes, and the two key lists of the object pair it is
    /// comparing (§5.4).
    pairs: KVec<(Value, Value)>,
    order: KVec<TextId>,
    other: KVec<TextId>,
    // Populated by the caller when argument and environment roots are available.
    pub(crate) args: Option<ObjectId>,
    pub(crate) env: Option<ObjectId>,
    locals: KVec<(TextId, Value)>,
    // Computed keys see the outer scope until every part of a pattern succeeds.
    staged: KVec<(TextId, Value)>,
    key_arrays: KVec<(ArrayId, usize)>,
}

/// `BASE[INDEX]` on a value (§5.4): own keys, truncation towards zero, and null for everything the
/// base cannot carry.
fn get(values: &Values, base: Value, index: Value) -> Value {
    match (base, index) {
        (Value::Object(id), Value::Text(key)) => values.object_get(id, key).unwrap_or(Value::Null),
        (Value::Array(id), Value::Num(num)) => element(values.array(id), num).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// The element `num` names, negatives from the end, past either end nothing.
fn element(items: &[Value], num: f64) -> Option<Value> {
    let at = crate::num::f64_trunc(num);
    let len = items.len() as f64;
    let at = if at < 0.0 { at + len } else { at };
    if !at.is_finite() || at < 0.0 || at >= len {
        return None;
    }
    items.get(at as usize).copied()
}

/// An explicit slice bound as a number: null and false are 0, true is 1, a numeric string is its value
/// and anything else has no offset (§5.4).
fn bound(values: &Values, value: Value) -> f64 {
    match value {
        Value::Num(num) if !num.is_nan() => num,
        Value::Bool(true) => 1.0,
        Value::Text(id) => crate::num::parse_f64_strict(values.text(id)).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// The half-open window `[start, end)` of `len` units: a negative start gains the length before it is
/// floored, a negative stop never does, the stop is ceiled and both clamp into the collection (§5.4).
fn span(start: f64, end: f64, len: usize) -> (usize, usize) {
    let full = len as f64;
    let low = crate::num::f64_floor(start);
    let low = if low < 0.0 { low + full } else { low };
    let high = -crate::num::f64_floor(-end);
    let high = if high < 0.0 { high + full } else { high };
    let from = clamp(low, full);
    (from, clamp(high, full).max(from))
}

fn clamp(at: f64, len: f64) -> usize {
    if at.is_nan() || at <= 0.0 {
        0
    } else if at >= len {
        len as usize
    } else {
        at as usize
    }
}

/// The value a comparison sees: a nonfinite number reads as null (§5.4).
fn comparable(value: Value) -> Value {
    match value {
        Value::Num(num) if !num.is_finite() => Value::Null,
        other => other,
    }
}

/// The jq truth of a value: only `null` and `false` are falsey (§5.4).
fn truthy(value: Value) -> bool {
    !matches!(value, Value::Null | Value::Bool(false))
}

// Only synthesized members are filtered. Decoded own keys remain readable.
fn writable(values: &Values, name: TextId) -> bool {
    !matches!(values.text(name), b"__proto__" | b"constructor" | b"prototype")
}

/// The jq kind name a diagnostic spells.
fn kind(value: Value) -> &'static [u8] {
    match value {
        Value::Missing => b"undefined",
        Value::Null => b"null",
        Value::Bool(_) => b"boolean",
        Value::Num(_) => b"number",
        Value::Text(_) => b"string",
        Value::Array(_) => b"array",
        Value::Object(_) => b"object",
    }
}

/// The code unit at `index` of the scalar `cp` (one unit, or half of a pair).
fn unit_of(cp: u32, index: usize) -> u32 {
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
struct Cursor {
    at: usize,
    low: bool,
}

impl Cursor {
    /// The first unit of a text.
    fn start() -> Cursor {
        Cursor { at: 0, low: false }
    }

    /// One past the last unit of a text.
    fn end(bytes: &[u8]) -> Cursor {
        Cursor { at: bytes.len(), low: false }
    }

    /// The unit this position names and the position after it, `None` past the end.
    fn next(self, bytes: &[u8]) -> Option<(u32, Cursor)> {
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

/// Where the units of `needle` end when they start at `pos`, `None` when they differ or `hay` runs
/// out of units first (§5.4).
fn units_at(hay: &[u8], pos: Cursor, needle: &[u8]) -> Option<Cursor> {
    let (mut at, mut want) = (pos, Cursor::start());
    while let Some((unit, after)) = want.next(needle) {
        let (got, next) = at.next(hay)?;
        if got != unit {
            return None;
        }
        (at, want) = (next, after);
    }
    Some(at)
}

/// The first occurrence of `needle` in `hay` at or after `from`, with the position just past it: the
/// split compares UTF-16 units, so a lone surrogate cuts the pair it belongs to (§5.4). Every
/// candidate position is charged by the bytes it compares (§7).
fn find(
    hay: &[u8],
    needle: &[u8],
    from: Cursor,
    meter: &mut Meter,
) -> Result<Option<(Cursor, Cursor)>, QueryFail> {
    let mut pos = from;
    while pos.at < hay.len() {
        meter.charge(needle.len() as u64)?;
        if let Some(end) = units_at(hay, pos, needle) {
            return Ok(Some((pos, end)));
        }
        let Some((_, after)) = pos.next(hay) else { break };
        pos = after;
    }
    Ok(None)
}

/// Appends the units of `hay` from `from` up to `to`: a scalar the cut leaves whole keeps its bytes,
/// and a half it leaves alone is written as WTF-8 (§4.1, §5.4).
fn piece(hay: &[u8], from: Cursor, to: Cursor, out: &mut KVec<u8>) -> Result<(), QueryFail> {
    if from == to {
        return Ok(());
    }
    let mut at = from.at;
    if from.low {
        let (cp, len) = scalar(hay, at);
        put_unit(unit_of(cp, 1), out)?;
        at = at.saturating_add(len);
    }
    out.try_extend_from_slice(hay.get(at..to.at).unwrap_or(&[]))?;
    if to.low {
        let (cp, _) = scalar(hay, to.at);
        put_unit(unit_of(cp, 0), out)?;
    }
    Ok(())
}

/// The UTF-16 length of UTF-8 or WTF-8 bytes, which is what an interpolation contributes (§5.3).
fn count_units(bytes: &[u8]) -> usize {
    let mut units = 0;
    let mut at = 0;
    while at < bytes.len() {
        let (cp, len) = scalar(bytes, at);
        units += if cp >= 0x10000 { 2 } else { 1 };
        at = at.saturating_add(len);
    }
    units
}

/// One code unit appended in WTF-8, so an isolated surrogate survives a slice (§4.1).
fn put_unit(unit: u32, out: &mut KVec<u8>) -> Result<(), QueryFail> {
    let bytes = if unit < 0x80 {
        [unit as u8, 0, 0]
    } else if unit < 0x800 {
        [0xC0 | (unit >> 6) as u8, 0x80 | (unit & 0x3F) as u8, 0]
    } else {
        [0xE0 | (unit >> 12) as u8, 0x80 | ((unit >> 6) & 0x3F) as u8, 0x80 | (unit & 0x3F) as u8]
    };
    let len = if unit < 0x80 {
        1
    } else if unit < 0x800 {
        2
    } else {
        3
    };
    out.try_extend_from_slice(bytes.get(..len).unwrap_or_default())?;
    Ok(())
}

impl Eval {
    pub(crate) fn new(budget: &Budget) -> Eval {
        Eval {
            current: Frame::new(0, Value::Null, budget),
            unwind: None,
            depth: 0,
            stack: KVec::new_in(budget),
            budget: budget.clone(),
            items: KVec::new_in(budget),
            keys: KVec::new_in(budget),
            text: KVec::new_in(budget),
            chunks: KChunks::new_in(budget),
            dims: KVec::new_in(budget),
            merges: KVec::new_in(budget),
            pairs: KVec::new_in(budget),
            order: KVec::new_in(budget),
            other: KVec::new_in(budget),
            args: None,
            env: None,
            locals: KVec::new_in(budget),
            staged: KVec::new_in(budget),
            key_arrays: KVec::new_in(budget),
        }
    }


    fn len(&self, which: usize) -> usize {
        self.current.lists.as_slice().get(which).map_or(0, KVec::len)
    }

    fn get(&self, which: usize, at: usize) -> Option<Value> {
        self.current.lists.as_slice().get(which).and_then(|l| l.as_slice().get(at)).copied()
    }

    fn last_len(&self) -> usize {
        self.current.lists.as_slice().last().map_or(0, KVec::len)
    }

    fn last(&self, at: usize) -> Option<Value> {
        self.current.lists.as_slice().last().and_then(|l| l.as_slice().get(at)).copied()
    }

    fn acc(&mut self, value: Value) -> Result<(), QueryFail> {
        self.current.acc.try_push(value)?;
        Ok(())
    }

    fn phase(&mut self, phase: u8) {
        self.current.phase = phase;
    }

    fn cut(&mut self, keep: usize) {
        self.current.lists.truncate(keep);
    }

    fn emit(&mut self, value: Value) -> Result<(), QueryFail> {
        self.acc(value)?;
        self.phase(DONE);
        Ok(())
    }

    /// Moves the child stream just completed into the accumulating result.
    fn absorb(&mut self) -> Result<(), QueryFail> {
        if let Some(list) = self.current.lists.pop() {
            self.current.acc.try_extend_from_slice(list.as_slice())?;
        }
        Ok(())
    }

    /// Pushes the frame of `node` on `input` and moves this one to the phase that reads its stream.
    fn spawn(&mut self, node: u32, input: Value) -> Result<(), QueryFail> {
        if self.stack.len() as u64 >= self.depth {
            return Err(QueryFail::Fail(crate::cmd::support::build_limit(
                &self.budget, b"jq", b"query depth", self.depth, false, "maxQueryDepth", false,
            )));
        }
        self.current.phase = self.current.phase.saturating_add(1);
        let parent = core::mem::replace(&mut self.current, Frame::new(node, input, &self.budget));
        self.current.scope = parent.scope;
        self.current.calls = parent.calls;
        self.stack.try_push(parent)?;
        Ok(())
    }

    /// `..`: the input, then every descendant in preorder, from an explicit stack (§5.4).
    #[inline(never)]
    fn recurse(&mut self, input: Value, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        self.items.clear();
        self.items.try_push(input)?;
        while let Some(value) = self.items.pop() {
            meter.iteration()?;
            self.acc(value)?;
            match value {
                Value::Array(id) => {
                    for item in values.array(id).iter().rev() {
                        self.items.try_push(*item)?;
                    }
                }
                Value::Object(id) => {
                    values.keys_in_order(id, &mut self.keys, meter)?;
                    for at in (0..self.keys.len()).rev() {
                        let Some(key) = self.keys.as_slice().get(at).copied() else { break };
                        if let Some(item) = values.object_get(id, key) { self.items.try_push(item)?; }
                    }
                }
                _ => {}
            }
        }
        self.phase(DONE);
        Ok(())
    }

    /// `.[]`: the elements of an array in order, the values of an object by key order (§5.4).
    #[inline(never)]
    fn members(&mut self, base: Value, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        match base {
            Value::Array(id) => {
                for item in values.array(id).iter() {
                    meter.iteration()?;
                    self.acc(*item)?;
                }
            }
            Value::Object(id) => {
                values.keys_in_order(id, &mut self.keys, meter)?;
                for at in 0..self.keys.len() {
                    meter.iteration()?;
                    let key = self.keys.as_slice().get(at).copied();
                    if let Some(item) = key.and_then(|key| values.object_get(id, key)) {
                        self.acc(item)?;
                    }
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

    /// `BASE[START:END]` on arrays and text (§5.4): unit offsets, clamping and the scalar failure.
    #[inline(never)]
    fn slice(&mut self, values: &mut Values, base: Value, start: f64, end: f64, meter: &mut Meter) -> Result<Value, QueryFail> {
        match base {
            Value::Null => Ok(Value::Null),
            Value::Array(id) => {
                let (a, b) = span(start, end, values.array(id).len());
                self.items.clear();
                self.items.try_extend_from_slice(values.array(id).get(a..b).unwrap_or(&[]))?;
                let out = values.try_array()?;
                let mut at = 0;
                while at < self.items.len() {
                    meter.iteration()?;
                    if let Some(item) = self.items.as_slice().get(at) {
                        values.try_push(out, *item)?;
                    }
                    at += 1;
                }
                Ok(Value::Array(out))
            }
            Value::Text(id) => {
                let (a, b) = span(start, end, values.units(id));
                meter.charge((b - a) as u64)?;
                self.text.clear();
                let (mut unit, mut at) = (0, 0);
                let bytes = values.text(id);
                while at < bytes.len() && unit < b {
                    let (cp, len) = scalar(bytes, at);
                    let width = if cp >= 0x10000 { 2 } else { 1 };
                    let (from, to) = (unit, unit + width);
                    let piece = bytes.get(at..at.saturating_add(len)).unwrap_or(&[]);
                    at = at.saturating_add(len);
                    unit = to;
                    if to <= a {
                        continue;
                    }
                    if from >= b {
                        break;
                    }
                    if from >= a && to <= b {
                        self.text.try_extend_from_slice(piece)?;
                        continue;
                    }
                    let mut index = from.max(a);
                    while index < to.min(b) {
                        put_unit(unit_of(cp, index - from), &mut self.text)?;
                        index += 1;
                    }
                }
                Ok(Value::Text(values.try_text(self.text.as_slice(), (b - a) as u32)?))
            }
            other => Err(self.slice_error(values, other, meter)),
        }
    }

    /// `Cannot slice <kind> (<compact value>)`.
    fn slice_error(&mut self, values: &Values, base: Value, meter: &mut Meter) -> QueryFail {
        let shown = match self.compact(values, base, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Cannot slice ")?;
            p.bytes(kind(base))?;
            p.bytes(b" (")?;
            p.bytes(shown.as_slice())?;
            p.bytes(b")")
        })
    }

    /// `string ("a") cannot be negated` (§5.4): a sign refuses a string operand and no other kind.
    fn neg_error(&mut self, values: &Values, value: Value, meter: &mut Meter) -> QueryFail {
        let shown = match self.compact(values, value, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        build(values.budget(), |p| {
            p.bytes(kind(value))?;
            p.bytes(b" (")?;
            p.bytes(shown.as_slice())?;
            p.bytes(b") cannot be negated")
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
            if got == 0 { break }
            out.try_extend_from_slice(piece.get(..got).unwrap_or_default())?;
            at = at.saturating_add(got as u64);
        }
        Ok(out)
    }
    /// The index the odometer of a builder product holds on stream `at`.
    fn dim(&self, at: usize) -> usize {
        self.dims.as_slice().get(at).map_or(0, |d| *d as usize)
    }

    /// Advances a builder odometer, the last stream fastest; false when every combination ran (§5.4).
    fn next_dim(&mut self) -> bool {
        let mut at = self.dims.len();
        while at > 0 {
            at -= 1;
            let total = self.len(at);
            let next = self.dims.as_slice().get(at).copied().unwrap_or(0).saturating_add(1);
            if (next as usize) < total {
                if let Some(slot) = self.dims.as_mut_slice().get_mut(at) {
                    *slot = next;
                }
                return true;
            }
            if let Some(slot) = self.dims.as_mut_slice().get_mut(at) {
                *slot = 0;
            }
        }
        false
    }

    /// The objects one builder produces: the left-to-right product of its entry streams, the last
    /// stream fastest, each entry inserted in source order so a repeated key replaces in place (§5.4).
    #[inline(never)]
    fn product(&mut self, len: u32, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let pairs = (len as usize).saturating_mul(2);
        self.dims.clear();
        let mut stop = None;
        let mut at = 0;
        while at < pairs {
            if stop.is_none() && self.len(at) == 0 {
                stop = Some(at);
            }
            self.dims.try_push(0)?;
            at += 1;
        }
        // The reference validates every key of the entries it reached before an empty stream ends the
        // product, so `{("a",2):empty}` reports its key while `{a:empty,(2):3}` says nothing (§5.4).
        let reached = stop.map_or(len as usize, |at| (at + 1) / 2);
        for i in 0..reached {
            for at in 0..self.len(2 * i) {
                let key = self.get(2 * i, at).unwrap_or(Value::Null);
                let Value::Text(_) = key else { return Err(self.key_error(values, key, meter)) };
            }
        }
        if stop.is_some() {
            return Ok(());
        }
        loop {
            let out = values.try_object()?;
            let mut i = 0;
            while i < len as usize {
                let key = self.get(2 * i, self.dim(2 * i)).unwrap_or(Value::Null);
                let Value::Text(name) = key else { return Err(self.key_error(values, key, meter)) };
                if !writable(values, name) {
                    i += 1;
                    continue;
                }
                meter.member(false, 0)?;
                let value = self.get(2 * i + 1, self.dim(2 * i + 1)).unwrap_or(Value::Null);
                values.try_set(out, name, value)?;
                i += 1;
            }
            self.acc(Value::Object(out))?;
            if !self.next_dim() {
                return Ok(());
            }
        }
    }

    /// `Cannot use <kind> (<compact value>) as object key` (§5.4).
    fn key_error(&mut self, values: &Values, key: Value, meter: &mut Meter) -> QueryFail {
        let shown = match self.compact(values, key, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Cannot use ")?;
            p.bytes(kind(key))?;
            p.bytes(b" (")?;
            p.bytes(shown.as_slice())?;
            p.bytes(b") as object key")
        })
    }

    /// One interpolation contribution: raw string content or compact JSON for the other kinds (§5.3).
    fn piece(&mut self, values: &Values, value: Value, meter: &mut Meter) -> Result<(), QueryFail> {
        let units = match value {
            Value::Text(id) => {
                let bytes = values.text(id);
                meter.charge(bytes.len() as u64)?;
                self.append(bytes)?;
                values.units(id)
            }
            other => {
                let bytes = self.compact(values, other, meter)?;
                self.text.try_extend_from_slice(bytes.as_slice())?;
                count_units(bytes.as_slice())
            }
        };
        self.current.i = self.current.i.saturating_add(units);
        Ok(())
    }

    /// Appends one text payload, joining the trail surrogate it starts with to the lead surrogate the
    /// buffer already ends with: the reference keeps a split pair as one scalar (§5.3).
    fn append(&mut self, bytes: &[u8]) -> Result<(), QueryFail> {
        let end = self.text.len();
        let head = self.text.as_slice().get(end.saturating_sub(3)..end).unwrap_or_default();
        let (hi, _) = scalar(head, 0);
        let (trail, len) = scalar(bytes, 0);
        if (0xD800..0xDC00).contains(&hi) && (0xDC00..0xE000).contains(&trail) {
            let cp = 0x10000 + ((hi - 0xD800) << 10) + (trail - 0xDC00);
            self.text.truncate(end - 3);
            let joined = [
                0xF0 | (cp >> 18) as u8,
                0x80 | ((cp >> 12) & 0x3F) as u8,
                0x80 | ((cp >> 6) & 0x3F) as u8,
                0x80 | (cp & 0x3F) as u8,
            ];
            self.text.try_extend_from_slice(&joined)?;
            self.text.try_extend_from_slice(bytes.get(len..).unwrap_or_default())?;
            return Ok(());
        }
        self.text.try_extend_from_slice(bytes)?;
        Ok(())
    }

    /// Two interpolation concatenands side by side, as `Join` renders them (§5.3).
    fn concat(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        self.text.clear();
        self.current.i = 0;
        self.piece(values, left, meter)?;
        self.piece(values, right, meter)?;
        let units = u32::try_from(self.current.i).unwrap_or(u32::MAX);
        self.current.i = 0;
        meter.string(u64::from(units))?;
        Ok(Value::Text(values.try_text(self.text.as_slice(), units)?))
    }

    /// The values one binary node produces: every left result against every right result, left-major,
    /// so `(1,2) + (10,20)` answers 11, 21, 12, 22 (§5.4).
    #[inline(never)]
    fn binary(&mut self, op: Op, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let (lefts, rights) = (self.len(0), self.len(1));
        for i in 0..lefts {
            let Some(left) = self.get(0, i) else { break };
            for j in 0..rights {
                let Some(right) = self.get(1, j) else { break };
                meter.iteration()?;
                let value = self.arith(values, op, left, right, meter)?;
                self.acc(value)?;
            }
        }
        Ok(())
    }

    /// `and` and `or` (§5.4): the left results are answered one by one, and the right side runs on the
    /// input of the node for every left result that does not settle the answer.
    #[inline(never)]
    fn logic(&mut self, op: Op, input: Value, right: u32, meter: &mut Meter) -> Result<(), QueryFail> {
        let settled = matches!(op, Op::Or);
        if self.current.j != 0 {
            self.current.j = 0;
            if let Some(list) = self.current.lists.pop() {
                for value in list.as_slice() {
                    meter.iteration()?;
                    self.acc(Value::Bool(truthy(*value)))?;
                }
            }
        }
        let at = self.current.i;
        self.current.i = at.saturating_add(1);
        let Some(left) = self.get(0, at) else {
            self.phase(DONE);
            return Ok(());
        };
        if truthy(left) == settled {
            self.acc(Value::Bool(settled))?;
            return Ok(());
        }
        self.current.j = 1;
        self.phase(1);
        self.spawn(right, input)
    }

    fn return_stream(&mut self, meter: &Meter) -> Result<(), QueryFail> {
        meter.over(self.last_len() as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
        if let Some(stream) = self.current.lists.pop() { self.current.acc = stream }
        self.phase(if self.current.lists.len() == 0 { DONE } else { 7 });
        Ok(())
    }

    // The stack itself owns each closure. A Def links to its enclosing scope,
    // a Call links to the Def it resolved (mark), skipping later definitions.
    #[inline(never)]
    fn user_call(&mut self, name: TextId, args: super::query::Args, prog: &Program,
        values: &Values, meter: &Meter) -> Result<(), QueryFail> {
        let definition = |index| {
            let frame: &Frame = self.stack.as_slice().get(index)?;
            prog.nodes.as_slice().get(frame.node as usize).copied()
        };
        let at = self.current.mark;
        match self.current.phase {
            0 => {
                self.current.mark = self.current.scope;
                self.phase(1);
            }
            1 => {
                let Some(frame) = self.stack.as_slice().get(at) else {
                    return Err(self.unknown(name, values));
                };
                match definition(at) {
                    Some(Node::Def { name: key, params, .. }) if key == name && params.len == args.len => {
                        self.current.j = args.first as usize;
                        self.phase(4);
                    }
                    Some(Node::Call { .. }) if args.len == 0 => {
                        if let Some(Node::Def { params, .. }) = definition(frame.mark) {
                            self.current.j = params.first as usize;
                            self.phase(2);
                        } else {
                            return Err(self.unknown(name, values));
                        }
                    }
                    Some(Node::Call { .. }) => self.current.mark = frame.mark,
                    _ => self.current.mark = frame.scope,
                }
            }
            2 => {
                if let Some(param) = prog.entries.as_slice().get(self.current.j) {
                    if param.key == name.0 {
                        self.current.j = param.value as usize;
                        self.phase(3);
                    } else {
                        self.current.j = param.link as usize;
                    }
                } else if let Some(frame) = self.stack.as_slice().get(at) {
                    self.current.mark = frame.mark;
                    self.phase(1);
                }
            }
            3 => {
                let value = self.stack.as_slice().get(at)
                    .and_then(|call| call.lists.as_slice().get(self.current.j))
                    .and_then(|list| list.as_slice().get(self.current.i)).copied();
                if let Some(value) = value {
                    self.acc(value)?;
                    self.current.i = self.current.i.saturating_add(1);
                } else {
                    self.phase(DONE);
                }
            }
            4 | 5 => {
                // Eager evaluation uses caller scope. Retain each complete
                // stream in this frame for parameter reads on other inputs.
                self.current.out = self.current.out.saturating_add(self.last_len());
                meter.over(self.current.out as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
                if let Some(arg) = prog.entries.as_slice().get(self.current.j) {
                    self.current.j = arg.link as usize;
                    self.phase(4);
                    self.spawn(arg.value, self.current.input)?;
                } else if let Some(Node::Def { body, .. }) = definition(at) {
                    let calls = self.current.calls.saturating_add(1);
                    meter.over(calls, meter.caps.calls, b"query call depth", false, "maxCallDepth")?;
                    let scope = if args.len == 0 { at } else { self.stack.len() };
                    self.phase(5);
                    self.spawn(body, self.current.input)?;
                    self.current.scope = scope;
                    self.current.calls = calls;
                } else {
                    return Err(self.unknown(name, values));
                }
            }
            6 => self.return_stream(meter)?,
            _ => {
                // Release one argument per turn, including empty streams.
                self.current.lists.pop();
                if self.current.lists.len() == 0 { self.phase(DONE) }
            }
        }
        Ok(())
    }

    // A builtin may request a filter on any input via spawn, then inspect its
    // whole stream or first result on the next turn. Keep node IDs for replay.
    #[inline(never)]
    fn resume_builtin(&mut self, name: TextId, args: super::query::Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        if self.current.phase == 1 {
            meter.over(self.last_len() as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
        }
        let first = prog.entries.as_slice().get(args.first as usize).map(|e| e.value);
        match values.text(name) {
            b"setpath" => return self.set_path(args, prog, values, meter),
            b"path" => return self.extract(first, prog, values, meter),
            b"del" => return self.delete(first, prog, values, meter),
            b"delpaths" => return self.delete_paths(first, values, meter),
            b"getpath" => return self.get_path(first, values, meter),
            b"empty" => self.phase(DONE),
            b"env" => {
                let id = match self.env {
                    Some(id) => id,
                    None => { let id = values.try_object()?; self.env = Some(id); id }
                };
                self.emit(Value::Object(id))?;
            }
            b"select" | b"error" if self.current.phase == 0 && first.is_some() => {
                if let Some(node) = first { self.spawn(node, input)? }
            }
            b"error" => {
                if first.is_none() { return Err(self.raise(values, input, meter)?) }
                let Some(value) = self.last(0) else { return Err(self.raise_empty()) };
                return Err(self.raise(values, value, meter)?);
            }
            b"select" => match self.last(self.current.i) {
                _ if first.is_none() => self.emit(input)?,
                Some(value) if truthy(value) => self.emit(input)?,
                Some(_) => self.current.i = self.current.i.saturating_add(1),
                None => self.phase(DONE),
            },
            _ => return self.user_call(name, args, prog, values, meter),
        }
        Ok(())
    }

    /// `Unknown function: <name>` (§5.5): a call the library does not carry.
    fn unknown(&self, name: TextId, values: &Values) -> QueryFail {
        let budget = values.budget().clone();
        build(&budget, |p| {
            p.bytes(b"Unknown function: ")?;
            p.bytes(values.text(name))
        })
    }

    /// The failure a raised value reports: the text its diagnostic spells, which is a text's own bytes
    /// and the compact form of anything else, plus the value a `catch` will receive (§5.5).
    fn raise(&mut self, values: &mut Values, value: Value, meter: &mut Meter) -> Result<QueryFail, QueryFail> {
        let text = match value {
            Value::Text(id) => {
                let mut out = KVec::new_in(values.budget());
                out.try_extend_from_slice(values.text(id))?;
                out
            }
            other => self.compact(values, other, meter)?,
        };
        Ok(QueryFail::Raise(text, value))
    }

    /// The failure an empty argument stream raises: a null payload and no diagnostic detail (§5.5).
    fn raise_empty(&self) -> QueryFail {
        QueryFail::Raise(KVec::new_in(&self.budget), Value::Null)
    }

    /// `//` (§5.4): every truthy left result, or the right side run once on the input when there is
    /// none; the left results it discards are never answered.
    #[inline(never)]
    fn alternative(&mut self, input: Value, right: u32, meter: &mut Meter) -> Result<(), QueryFail> {
        let mut any = false;
        for at in 0..self.len(0) {
            let Some(value) = self.get(0, at) else { break };
            if value != Value::Missing && truthy(value) {
                meter.iteration()?;
                any = true;
                self.acc(value)?;
            }
        }
        self.cut(0);
        if any {
            self.phase(DONE);
            return Ok(());
        }
        self.phase(1);
        self.spawn(right, input)
    }

    /// One operator applied to one pair of values (§5.4).
    fn arith(
        &mut self,
        values: &mut Values,
        op: Op,
        left: Value,
        right: Value,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        match op {
            Op::Add => self.add(values, left, right, meter),
            Op::Sub => self.sub(values, left, right, meter),
            Op::Mul => self.mul(values, left, right, meter),
            Op::Div => self.div(values, left, right, meter),
            Op::Rem => self.rem(values, left, right, meter),
            // Equality is the compact JSON equality of §5.4, which the metered comparison already is.
            Op::Eq => Ok(Value::Bool(self.equal(values, left, right, meter)?)),
            Op::Ne => Ok(Value::Bool(!self.equal(values, left, right, meter)?)),
            // `and`, `or` and `//` answer their own streams and never pair two values (§5.4).
            Op::And | Op::Or | Op::Alt => Ok(Value::Bool(false)),
            Op::Lt | Op::Le | Op::Gt | Op::Ge => Ok(Value::Bool(self.ordinal(values, left, right, op, meter)?)),
        }
    }

    /// One ordered comparison of §5.4: numbers compare by the sign of their difference, so a NaN gap
    /// (two infinities of one sign, or a NaN operand) has no order and answers false, texts compare by
    /// UTF-16 unit, and every other pair acts as equal.
    fn ordinal(
        &mut self,
        values: &Values,
        left: Value,
        right: Value,
        op: Op,
        meter: &mut Meter,
    ) -> Result<bool, QueryFail> {
        let order = match (left, right) {
            (Value::Num(a), Value::Num(b)) => Some((a - b).partial_cmp(&0.0)),
            (Value::Text(a), Value::Text(b)) => {
                let (x, y) = (values.text(a), values.text(b));
                meter.charge(x.len() as u64 + y.len() as u64)?;
                Some(Some(text_cmp(x, y)))
            }
            _ => None,
        };
        let Some(order) = order else { return Ok(matches!(op, Op::Le | Op::Ge)) };
        let Some(order) = order else { return Ok(false) };
        Ok(match op {
            Op::Lt => order.is_lt(),
            Op::Le => order.is_le(),
            Op::Gt => order.is_gt(),
            Op::Ge => order.is_ge(),
            _ => false,
        })
    }

    /// `+`: null is the identity, numbers add, texts and arrays concatenate, objects merge one level.
    fn add(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match (left, right) {
            (Value::Null, other) | (other, Value::Null) => Ok(other),
            (Value::Num(a), Value::Num(b)) => Ok(Value::Num(a + b)),
            (Value::Text(a), Value::Text(b)) => self.join_text(values, a, b, meter),
            (Value::Array(a), Value::Array(b)) => self.concat_array(values, a, b, meter),
            (Value::Object(a), Value::Object(b)) => self.merge(values, a, b, false, meter),
            _ => Ok(Value::Null),
        }
    }

    /// `-`: numbers subtract, arrays drop every item equal to one of the right side, texts refuse.
    #[inline(never)]
    fn sub(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match (left, right) {
            (Value::Num(a), Value::Num(b)) => Ok(Value::Num(a - b)),
            (Value::Array(a), Value::Array(b)) => self.without(values, a, b, meter),
            (Value::Text(a), Value::Text(b)) => {
                Err(self.sub_error(values, Value::Text(a), Value::Text(b), meter))
            }
            _ => Ok(Value::Null),
        }
    }

    /// The concatenation of two texts: the trail surrogate one starts with joins the lead surrogate the
    /// other ends with, as an interpolation does, and the copy is charged by its bytes (§5.4, §7).
    fn join_text(
        &mut self,
        values: &mut Values,
        left: TextId,
        right: TextId,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let units = {
            let (a, b) = (values.text(left), values.text(right));
            meter.charge(a.len() as u64 + b.len() as u64)?;
            self.text.clear();
            self.append(a)?;
            self.append(b)?;
            count_units(self.text.as_slice())
        };
        let units = u32::try_from(units).unwrap_or(u32::MAX);
        Ok(Value::Text(values.try_text(self.text.as_slice(), units)?))
    }

    /// The concatenation of two arrays, charged element by element (§5.4).
    fn concat_array(
        &mut self,
        values: &mut Values,
        left: ArrayId,
        right: ArrayId,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        self.items.clear();
        self.items.try_extend_from_slice(values.array(left))?;
        self.items.try_extend_from_slice(values.array(right))?;
        let out = values.try_array()?;
        let mut at = 0;
        while at < self.items.len() {
            let Some(item) = self.items.as_slice().get(at).copied() else { break };
            meter.member(true, at)?;
            values.try_push(out, item)?;
            at += 1;
        }
        Ok(Value::Array(out))
    }

    /// `a - b` on arrays: every item of `a` equal to an item of `b` is dropped (§5.4).
    fn without(
        &mut self,
        values: &mut Values,
        left: ArrayId,
        right: ArrayId,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let out = values.try_array()?;
        let (len, others) = (values.array(left).len(), values.array(right).len());
        let mut at = 0;
        while at < len {
            let Some(item) = values.array(left).get(at).copied() else { break };
            let mut keep = true;
            let mut other = 0;
            while other < others {
                let Some(candidate) = values.array(right).get(other).copied() else { break };
                meter.iteration()?;
                if self.equal(values, item, candidate, meter)? {
                    keep = false;
                    break;
                }
                other += 1;
            }
            if keep {
                meter.member(true, values.array(out).len())?;
                values.try_push(out, item)?;
            }
            at += 1;
        }
        Ok(Value::Array(out))
    }

    /// The equality §5.4 asks of two values: one worklist of pairs compared structurally, so a nonfinite
    /// number reads as null, a number compares by value and object keys compare in iteration order.
    /// Nothing is rendered on the way, so the pair costs work rather than staged output (§7).
    fn equal(&mut self, values: &Values, left: Value, right: Value, meter: &mut Meter) -> Result<bool, QueryFail> {
        self.pairs.clear();
        self.pairs.try_push((left, right))?;
        while let Some((a, b)) = self.pairs.pop() {
            meter.charge(1)?;
            match (comparable(a), comparable(b)) {
                (Value::Null, Value::Null) | (Value::Missing, Value::Missing) => {}
                (Value::Bool(x), Value::Bool(y)) if x == y => {}
                (Value::Num(x), Value::Num(y)) if x == y => {}
                (Value::Text(x), Value::Text(y)) => {
                    let (x, y) = (values.text(x), values.text(y));
                    meter.charge(x.len() as u64 + y.len() as u64)?;
                    if x != y {
                        return Ok(false);
                    }
                }
                (Value::Array(x), Value::Array(y)) => {
                    let (x, y) = (values.array(x), values.array(y));
                    if x.len() != y.len() {
                        return Ok(false);
                    }
                    for at in 0..x.len() {
                        let (Some(a), Some(b)) = (x.get(at).copied(), y.get(at).copied()) else { return Ok(false) };
                        self.pairs.try_push((a, b))?;
                    }
                }
                (Value::Object(x), Value::Object(y)) => {
                    values.keys_in_order(x, &mut self.order, meter)?;
                    values.keys_in_order(y, &mut self.other, meter)?;
                    if self.order.len() != self.other.len() {
                        return Ok(false);
                    }
                    for at in 0..self.order.len() {
                        let (Some(kx), Some(ky)) = (self.order.as_slice().get(at).copied(), self.other.as_slice().get(at).copied()) else {
                            return Ok(false);
                        };
                        let (kx_text, ky_text) = (values.text(kx), values.text(ky));
                        meter.charge(kx_text.len() as u64 + ky_text.len() as u64)?;
                        if kx_text != ky_text {
                            return Ok(false);
                        }
                        let (Some(a), Some(b)) = (values.object_get(x, kx), values.object_get(y, ky)) else {
                            return Ok(false);
                        };
                        self.pairs.try_push((a, b))?;
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    /// `string ("a") and string ("b") cannot be subtracted` (§5.4).
    fn sub_error(&mut self, values: &Values, left: Value, right: Value, meter: &mut Meter) -> QueryFail {
        let a = match self.compact(values, left, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        let b = match self.compact(values, right, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        build(values.budget(), |p| {
            p.bytes(kind(left))?;
            p.bytes(b" (")?;
            p.bytes(a.as_slice())?;
            p.bytes(b") and ")?;
            p.bytes(kind(right))?;
            p.bytes(b" (")?;
            p.bytes(b.as_slice())?;
            p.bytes(b") cannot be subtracted")
        })
    }

    /// `*`: numbers multiply, text repeats by a truncated count, objects merge all the way down.
    #[inline(never)]
    fn mul(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match (left, right) {
            (Value::Num(a), Value::Num(b)) => Ok(Value::Num(a * b)),
            (Value::Text(id), Value::Num(count)) => self.repeat(values, id, count, meter),
            (Value::Object(a), Value::Object(b)) => self.merge(values, a, b, true, meter),
            _ => Ok(Value::Null),
        }
    }

    /// `/`: numbers divide, and a zero divisor is the one failure of the operator; texts split.
    #[inline(never)]
    fn div(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match (left, right) {
            (Value::Num(a), Value::Num(b)) => {
                if b == 0.0 {
                    return Err(self.zero_error(values, a, b, false, meter));
                }
                Ok(Value::Num(a / b))
            }
            (Value::Text(a), Value::Text(b)) => self.split(values, a, b, meter),
            _ => Ok(Value::Null),
        }
    }

    /// `%`: the remainder keeps the sign of the dividend, an infinite dividend answers 0 and a NaN one
    /// stays NaN, which renders as null (§5.4).
    fn rem(&mut self, values: &mut Values, left: Value, right: Value, meter: &mut Meter) -> Result<Value, QueryFail> {
        match (left, right) {
            (Value::Num(a), Value::Num(b)) => {
                if b == 0.0 {
                    return Err(self.zero_error(values, a, b, true, meter));
                }
                if a.is_nan() {
                    return Ok(Value::Num(f64::NAN));
                }
                if a.is_infinite() {
                    return Ok(Value::Num(0.0));
                }
                Ok(Value::Num(a % b))
            }
            _ => Ok(Value::Null),
        }
    }

    /// Text repeated `count` times, truncation first: a negative count is null and zero the empty text
    /// (§5.4); a count with no finite value has no length to charge.
    fn repeat(&mut self, values: &mut Values, id: TextId, count: f64, meter: &mut Meter) -> Result<Value, QueryFail> {
        let count = crate::num::f64_trunc(count);
        if !count.is_finite() {
            return Err(self.count_error(values, count, meter));
        }
        if count < 0.0 {
            return Ok(Value::Null);
        }
        let times = if count >= f64::from(u32::MAX) { u32::MAX } else { count as u32 };
        let units = values.units(id).saturating_mul(times as usize);
        meter.string(units as u64)?;
        if values.text(id).is_empty() {
            return Ok(Value::Text(id));
        }
        let bytes = values.text(id);
        meter.charge((bytes.len() as u64).saturating_mul(u64::from(times)))?;
        self.text.clear();
        let mut at = 0;
        while at < times {
            self.append(bytes)?;
            at += 1;
        }
        let units = u32::try_from(units).unwrap_or(u32::MAX);
        Ok(Value::Text(values.try_text(self.text.as_slice(), units)?))
    }

    /// `a / b` on texts: one piece per occurrence of the separator, or one per UTF-16 unit when the
    /// separator is empty, so a pair cut in half stays two halves (§5.4, §8 V-L15a1-1).
    fn split(&mut self, values: &mut Values, id: TextId, separator: TextId, meter: &mut Meter) -> Result<Value, QueryFail> {
        let mut source = KVec::new_in(values.budget());
        let mut sep = KVec::new_in(values.budget());
        source.try_extend_from_slice(values.text(id))?;
        sep.try_extend_from_slice(values.text(separator))?;
        let out = values.try_array()?;
        let mut count = 0;
        if sep.is_empty() {
            let mut at = 0;
            while at < source.len() {
                let (cp, len) = scalar(source.as_slice(), at);
                let width = if cp >= 0x10000 { 2 } else { 1 };
                let mut index = 0;
                while index < width {
                    self.text.clear();
                    put_unit(unit_of(cp, index), &mut self.text)?;
                    meter.member(true, count)?;
                    count = count.saturating_add(1);
                    let text = values.try_text(self.text.as_slice(), 1)?;
                    values.try_push(out, Value::Text(text))?;
                    index += 1;
                }
                at = at.saturating_add(len);
            }
            return Ok(Value::Array(out));
        }
        let mut from = Cursor::start();
        loop {
            let hit = find(source.as_slice(), sep.as_slice(), from, meter)?;
            let stop = hit.map_or(Cursor::end(source.as_slice()), |(start, _)| start);
            self.text.clear();
            piece(source.as_slice(), from, stop, &mut self.text)?;
            let units = u32::try_from(count_units(self.text.as_slice())).unwrap_or(u32::MAX);
            meter.member(true, count)?;
            count = count.saturating_add(1);
            let text = values.try_text(self.text.as_slice(), units)?;
            values.try_push(out, Value::Text(text))?;
            let Some((_, next)) = hit else { return Ok(Value::Array(out)) };
            from = next;
        }
    }

    /// `invalid string repetition count: Infinity` (§5.4).
    fn count_error(&mut self, values: &Values, count: f64, meter: &mut Meter) -> QueryFail {
        let shown = match self.number_text(values, count, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        build(values.budget(), |p| {
            p.bytes(b"invalid string repetition count: ")?;
            p.bytes(shown.as_slice())
        })
    }

    /// `number (1) and number (0) cannot be divided [ (remainder)] because the divisor is zero` (§5.4).
    fn zero_error(&mut self, values: &Values, left: f64, right: f64, remainder: bool, meter: &mut Meter) -> QueryFail {
        let a = match self.number_text(values, left, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        let b = match self.number_text(values, right, meter) {
            Ok(bytes) => bytes,
            Err(fail) => return fail,
        };
        build(values.budget(), |p| {
            p.bytes(b"number (")?;
            p.bytes(a.as_slice())?;
            p.bytes(b") and number (")?;
            p.bytes(b.as_slice())?;
            p.bytes(b") cannot be divided")?;
            if remainder {
                p.bytes(b" (remainder)")?;
            }
            p.bytes(b" because the divisor is zero")
        })
    }

    /// A number as a diagnostic spells it: the compact rendering, or the name a nonfinite one takes.
    fn number_text(&mut self, values: &Values, num: f64, meter: &mut Meter) -> Result<KVec<u8>, QueryFail> {
        if num.is_finite() {
            return self.compact(values, Value::Num(num), meter);
        }
        let name: &[u8] = if num.is_nan() {
            b"NaN"
        } else if num < 0.0 {
            b"-Infinity"
        } else {
            b"Infinity"
        };
        let mut out = KVec::new_in(values.budget());
        out.try_extend_from_slice(name)?;
        Ok(out)
    }

    /// `a + b` merges two objects one level, `a * b` every entry that is an object on both sides. Both
    /// keep the position of a replaced key and walk an explicit list of the pairs still to merge, so no
    /// value depth reaches the Rust stack (§5.4).
    fn merge(
        &mut self,
        values: &mut Values,
        left: ObjectId,
        right: ObjectId,
        deep: bool,
        meter: &mut Meter,
    ) -> Result<Value, QueryFail> {
        let out = values.try_object()?;
        self.merges.clear();
        self.merges.try_push((out, left, right))?;
        while let Some((target, source, over)) = self.merges.pop() {
            values.keys_in_order(source, &mut self.keys, meter)?;
            let mut at = 0;
            while at < self.keys.len() {
                let key = self.keys.as_slice().get(at).copied();
                at += 1;
                let Some(key) = key else { break };
                let value = values.object_get(source, key).unwrap_or(Value::Null);
                let other = values.object_get(over, key);
                self.pair(values, target, key, value, other, deep, meter)?;
            }
            values.keys_in_order(over, &mut self.keys, meter)?;
            let mut at = 0;
            while at < self.keys.len() {
                let key = self.keys.as_slice().get(at).copied();
                at += 1;
                let Some(key) = key else { break };
                if values.object_get(source, key).is_some() {
                    continue;
                }
                let value = values.object_get(over, key).unwrap_or(Value::Null);
                self.pair(values, target, key, value, None, deep, meter)?;
            }
        }
        Ok(Value::Object(out))
    }

    /// One entry of a merge: the right value wins unless both sides are objects and the merge is deep.
    fn pair(
        &mut self,
        values: &mut Values,
        target: ObjectId,
        key: TextId,
        left: Value,
        right: Option<Value>,
        deep: bool,
        meter: &mut Meter,
    ) -> Result<(), QueryFail> {
        if let (true, Value::Object(a), Some(Value::Object(b))) = (deep, left, right) {
            let fresh = values.try_object()?;
            values.try_set(target, key, Value::Object(fresh))?;
            self.merges.try_push((fresh, a, b))?;
            return Ok(());
        }
        meter.member(false, 0)?;
        values.try_set(target, key, right.unwrap_or(left))?;
        Ok(())
    }

    // A matching node returns a single success marker. A mismatch returns an empty stream.
    #[inline(never)]
    fn pattern(&mut self, object: bool, first: u32, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let (input, phase, at) = (self.current.input, self.current.phase, self.current.i);
        if !matches!((object, input), (true, Value::Object(_)) | (false, Value::Array(_))) {
            self.phase(DONE);
            return Ok(());
        }
        if phase == 2 {
            if self.last_len() == 0 {
                self.phase(DONE);
            } else {
                self.current.i = at.saturating_add(1);
                self.cut(0);
                self.phase(0);
            }
            return Ok(());
        }
        let index = if at == 0 { first as usize } else { self.current.mark };
        if index == NONE as usize {
            return self.emit(Value::Bool(true));
        }
        let Some(entry) = prog.entries.as_slice().get(index) else { self.phase(DONE); return Ok(()) };
        let key = if object {
            if phase == 0 {
                return self.spawn(entry.key, input);
            }
            let Some(key) = self.last(0) else { self.phase(DONE); return Ok(()) };
            let Some(id) = self.pattern_key(key, values, meter)? else { return Ok(()) };
            self.cut(0);
            Value::Text(id)
        } else {
            Value::Num(at as f64)
        };
        self.phase(1);
        self.current.mark = entry.link as usize;
        self.spawn(entry.value, get(values, input, key))
    }

    // The first computed result supplies the property name. Array conversion joins its
    // members with commas at each level, with null members contributing empty strings.
    fn pattern_key(&mut self, key: Value, values: &mut Values, meter: &mut Meter) -> Result<Option<TextId>, QueryFail> {
        if self.current.phase == 1 {
            if let Value::Text(id) = key { return Ok(Some(id)) }
            self.text.clear();
            self.key_arrays.clear();
            self.current.j = 0;
            self.current.cur = key;
            self.phase(3);
        }
        if self.current.phase == 4 {
            let Some((array, at)) = self.key_arrays.as_mut_slice().last_mut() else {
                let units = u32::try_from(self.current.j).unwrap_or(u32::MAX);
                meter.charge(self.text.len() as u64)?;
                return Ok(Some(values.try_text(self.text.as_slice(), units)?));
            };
            let Some(item) = values.array(*array).get(*at) else {
                self.key_arrays.pop();
                return Ok(None);
            };
            if *at > 0 {
                self.current.j = self.current.j.saturating_add(1);
                meter.string(self.current.j as u64)?;
                self.text.try_push(b',')?;
            }
            *at = at.saturating_add(1);
            self.current.cur = *item;
            self.phase(3);
        }
        match self.current.cur {
            Value::Object(_) => return Err(build(values.budget(), |p| p.bytes(b"Cannot convert object to primitive value"))),
            Value::Array(id) => {
                meter.depth(self.key_arrays.len() as u64 + 1)?;
                self.key_arrays.try_push((id, 0))?;
            }
            Value::Null if !self.key_arrays.as_slice().is_empty() => {}
            Value::Text(id) => {
                self.current.j = self.current.j.saturating_add(values.units(id));
                meter.string(self.current.j as u64)?;
                meter.charge(values.text(id).len() as u64)?;
                self.append(values.text(id))?;
            }
            value => {
                let bytes = match value {
                    Value::Num(n) => self.number_text(values, n, meter)?,
                    _ => self.compact(values, value, meter)?,
                };
                self.current.j = self.current.j.saturating_add(bytes.len());
                meter.string(self.current.j as u64)?;
                self.text.try_extend_from_slice(bytes.as_slice())?;
            }
        }
        self.phase(4);
        Ok(None)
    }

    fn check_slot(&self, len: usize, meter: &Meter) -> Result<(), QueryFail> {
        meter.over(len as u64 + 1, meter.caps.elements, b"query result element", false, "maxQueryElements")
    }

    // Normal bindings and folds share the generator, pattern staging and
    // scope rollback. Only a fold runs the body on a changing accumulator.
    #[inline(never)]
    fn bind(&mut self, source: u32, pattern: u32, body: u32, fold: Option<super::query::Fold>,
        meter: &Meter) -> Result<(), QueryFail> {
        let (input, at, mark) = (self.current.input, self.current.i, self.current.mark);
        if fold.is_some() {
            meter.over(self.last_len() as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
        }
        match self.current.phase {
            0 => {
                self.current.j = self.locals.len();
                self.current.mark = self.staged.len();
                self.spawn(source, input)?;
            }
            1 | 5 => {
                if self.current.phase == 5 {
                    self.current.cur = self.last(0).unwrap_or(Value::Missing);
                    self.cut(1);
                    self.phase(1);
                } else if at == 0 {
                    if let Some(f) = fold {
                        self.phase(4);
                        return self.spawn(f.init, input);
                    }
                    meter.over(self.len(0) as u64, meter.caps.elements, b"query result element", false, "maxQueryElements")?;
                }
                let Some(item) = self.get(0, at) else {
                    if fold.is_some_and(|f| !f.each) {
                        self.check_slot(0, meter)?;
                        self.acc(self.current.cur)?;
                    }
                    self.phase(DONE);
                    return Ok(());
                };
                self.current.i = at.saturating_add(1);
                self.spawn(pattern, item)?;
            }
            2 if self.last_len() == 0 => {
                self.staged.truncate(mark);
                self.cut(1);
                self.phase(1);
            }
            2 => {
                let added = self.locals.len().saturating_sub(self.current.j);
                if let Some(pair) = self.staged.as_slice().get(mark.saturating_add(added)).copied() {
                    self.check_slot(self.locals.len(), meter)?;
                    self.locals.try_push(pair)?;
                } else {
                    self.staged.truncate(mark);
                    self.cut(1);
                    self.spawn(body, if fold.is_some() { self.current.cur } else { input })?;
                }
            }
            3 if fold.is_some() => {
                self.current.cur = self.last(0).unwrap_or(Value::Missing);
                self.cut(1);
                if let Some(f) = fold.filter(|f| f.each) {
                    if f.extract != NONE {
                        return self.spawn(f.extract, self.current.cur);
                    }
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(self.current.cur)?;
                }
                self.locals.truncate(self.current.j);
                self.phase(1);
            }
            _ => {
                self.locals.truncate(self.current.j);
                if let Some(value) = self.last(self.current.out) {
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(value)?;
                    self.current.out = self.current.out.saturating_add(1);
                } else {
                    self.current.out = 0;
                    self.cut(1);
                    self.phase(1);
                }
            }
        }
        Ok(())
    }

    /// Every result of `root` on `input`, in order, through the explicit stack.
    pub(crate) fn run(
        &mut self,
        prog: &Program,
        root: u32,
        input: Value,
        values: &mut Values,
        meter: &mut Meter,
    ) -> Result<KVec<Value>, QueryFail> {
        self.begin(root, input);
        loop {
            if let Some(results) = self.poll(prog, values, meter, &mut || false)? {
                return Ok(results);
            }
        }
    }

    pub(crate) fn begin(&mut self, root: u32, input: Value) {
        self.unwind = None;
        self.locals.clear();
        self.staged.clear();
        self.stack.clear();
        self.current = Frame::new(root, input, &self.budget);
    }

    // The caller spends fuel at each continuation, including rollback across one frame.
    pub(crate) fn poll(&mut self, prog: &Program, values: &mut Values, meter: &mut Meter,
        should_yield: &mut dyn FnMut() -> bool) -> Result<Option<KVec<Value>>, QueryFail> {
        self.depth = meter.caps.depth;
        loop {
            if self.unwind.is_some() {
                if should_yield() { return Ok(None) }
                meter.charge(1)?;
                self.unwind_one(prog)?;
                continue;
            }
            match self.advance(prog, values, meter, should_yield) {
                Ok(results) => return Ok(results),
                Err(fail) => self.recover(prog, fail, values)?,
            }
        }
    }

    /// Hands a caught failure to the nearest `try`, whose handler then reads the value it carries, and
    /// lets every other failure through to the caller (§5.5).
    #[inline(never)]
    fn recover(&mut self, prog: &Program, fail: QueryFail, values: &mut Values) -> Result<(), QueryFail> {
        // Only the failing break instruction can target a label. Raised text has no target.
        let target = match prog.nodes.as_slice().get(self.current.node as usize) {
            Some(Node::Break(name)) => Some(*name),
            _ => None,
        };
        let payload = match fail {
            // A diagnostic caught here surfaces as its message, the way a raised text does (§5.5).
            QueryFail::Parse(ref text) => {
                let units = u32::try_from(count_units(text.as_slice())).unwrap_or(u32::MAX);
                Value::Text(values.try_text(text.as_slice(), units)?)
            }
            QueryFail::Raise(_, value) => value,
            QueryFail::Fail(_) => return Err(fail),
        };
        self.unwind = Some((fail, payload, target));
        Ok(())
    }

    #[inline(never)]
    fn unwind_one(&mut self, prog: &Program) -> Result<(), QueryFail> {
        // A failed body can leave many memoized arguments in its call frame.
        if let Some(frame) = self.stack.as_mut_slice().last_mut() {
            if frame.lists.len() > 1 && matches!(prog.nodes.as_slice().get(frame.node as usize), Some(Node::Call { .. })) {
                frame.lists.pop();
                return Ok(());
            }
        }
        let Some((fail, payload, target)) = self.unwind.take() else { return Ok(()) };
        if let Some(mut frame) = self.stack.pop() {
            let node = prog.nodes.as_slice().get(frame.node as usize).copied();
            if let Some(Node::Bind { .. }) = node {
                self.locals.truncate(frame.j);
                self.staged.truncate(frame.mark);
            }
            let handler = match node {
                Some(Node::Try { handler, .. }) => handler,
                Some(Node::Label { name, .. }) if Some(name) == target => {
                    // The break frame holds the streams of completed pipe inputs, innermost first.
                    core::mem::swap(&mut frame.lists, &mut self.current.lists);
                    self.current = frame;
                    self.phase(2);
                    return Ok(());
                }
                Some(Node::Pipe { .. }) if target.is_some() && !frame.acc.as_slice().is_empty() => {
                    self.current.lists.try_push(frame.acc)?;
                    self.unwind = Some((fail, payload, target));
                    return Ok(());
                }
                _ => {
                    self.unwind = Some((fail, payload, target));
                    return Ok(());
                }
            };
            self.current = frame;
            self.current.lists.clear();
            self.current.acc.clear();
            (self.current.i, self.current.j) = (0, 0);
            self.current.node = handler;
            self.current.input = payload;
            self.current.phase = if handler == NONE { DONE } else { 0 };
            return Ok(());
        }
        Err(fail)
    }

    #[inline(never)]
    fn resume_slice(&mut self, base: u32, start: u32, end: u32, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(base, input);
        }
        if phase == 1 {
            let at = self.current.i;
            if at >= self.len(0) {
                self.phase(DONE);
                return Ok(());
            }
            let Some(value) = self.get(0, at) else { self.phase(DONE); return Ok(()) };
            self.current.cur = value;
            self.current.i = at.saturating_add(1);
            self.cut(1);
            return self.spawn(start, input);
        }
        if phase == 2 {
            let at = self.current.j;
            if at >= self.len(1) {
                self.current.start = 0.0;
                self.phase(1);
                return Ok(());
            }
            let Some(value) = self.get(1, at) else { self.phase(1); return Ok(()) };
            self.current.start = bound(values, value);
            self.cut(2);
            return self.spawn(end, input);
        }
        let (base, low, at) = (self.current.cur, self.current.start, self.current.j);
        let mut k = 0;
        while k < self.last_len() {
            let high = self.last(k).map_or(0.0, |value| bound(values, value));
            let value = self.slice(values, base, low, high, meter)?;
            self.acc(value)?;
            k += 1;
        }
        self.current.start = low;
        self.current.j = at.saturating_add(1);
        self.cut(2);
        self.phase(2);
        Ok(())
    }

    #[inline(never)]
    fn resume_join(&mut self, inner: u32, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(inner, input);
        }
        self.text.clear();
        self.current.i = 0;
        let mut at = 0;
        while at < self.last_len() {
            let Some(value) = self.last(at) else { break };
            self.piece(values, value, meter)?;
            at += 1;
        }
        let units = u32::try_from(self.current.i).unwrap_or(u32::MAX);
        self.current.i = 0;
        meter.string(u64::from(units))?;
        let text = values.try_text(self.text.as_slice(), units)?;
        self.text.clear();
        self.emit(Value::Text(text))?;
        Ok(())
    }

    #[inline(never)]
    fn resume_cat(&mut self, left: u32, right: u32, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(left, input);
        }
        if phase == 1 {
            self.current.cur = self.get(0, 0).unwrap_or(Value::Null);
            return self.spawn(right, input);
        }
        let first = self.current.cur;
        let second = self.get(1, 0).unwrap_or(Value::Null);
        let joined = self.concat(values, first, second, meter)?;
        self.emit(joined)?;
        Ok(())
    }

    #[inline(never)]
    fn resume_object(&mut self, first: u32, len: u32, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        let pairs = (len as usize).saturating_mul(2);
        if (self.current.j as usize) < pairs {
            let at = (first as usize).saturating_add(self.current.j / 2);
            let Some(entry) = prog.entries.as_slice().get(at).copied() else { self.phase(DONE); return Ok(()) };
            let node = if self.current.j % 2 == 0 { entry.key } else { entry.value };
            self.current.j = self.current.j.saturating_add(1);
            self.phase(0);
            return self.spawn(node, input);
        }
        self.product(len, values, meter)?;
        self.phase(DONE);
        Ok(())
    }

    #[inline(never)]
    fn resume_binary(&mut self, op: Op, left: u32, right: u32, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(left, input);
        }
        match op {
            // `//` keeps the truthy left results, so the right side runs only without one.
            Op::Alt => {
                if phase == 1 {
                    self.alternative(input, right, meter)?;
                    return Ok(());
                }
                self.absorb()?;
                self.phase(DONE);
            }
            // `and` and `or` short-circuit each left result and answer booleans (§5.4).
            Op::And | Op::Or => self.logic(op, input, right, meter)?,
            _ => {
                if phase == 1 {
                    return self.spawn(right, input);
                }
                self.binary(op, values, meter)?;
                self.phase(DONE);
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn resume_neg(&mut self, base: u32, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(base, input);
        }
        for at in 0..self.len(0) {
            let Some(value) = self.get(0, at) else { break };
            match value {
                Value::Num(num) => self.acc(Value::Num(-num))?,
                Value::Text(_) => return Err(self.neg_error(values, value, meter)),
                _ => self.acc(Value::Null)?,
            }
        }
        self.phase(DONE);
        Ok(())
    }

    #[inline(never)]
    fn resume_index(&mut self, base: u32, index: u32, values: &Values) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(base, input);
        }
        if phase == 1 {
            let at = self.current.i;
            if at >= self.len(0) {
                self.phase(DONE);
                return Ok(());
            }
            let Some(value) = self.get(0, at) else { self.phase(DONE); return Ok(()) };
            self.current.cur = value;
            self.current.i = at.saturating_add(1);
            self.cut(1);
            return self.spawn(index, value);
        }
        let base = self.current.cur;
        let mut at = 0;
        while at < self.last_len() {
            if let Some(index) = self.last(at) {
                let value = get(values, base, index);
                self.acc(value)?;
            }
            at += 1;
        }
        self.phase(1);
        Ok(())
    }

    #[inline(never)]
    fn resume_iterate(&mut self, base: u32, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(base, input);
        }
        for at in 0..self.len(0) {
            let Some(value) = self.get(0, at) else { break };
            self.members(value, values, meter)?;
        }
        self.phase(DONE);
        Ok(())
    }

    #[inline(never)]
    fn resume_field(&mut self, base: u32, name: TextId, values: &Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let phase = self.current.phase;
        let input = self.current.input;
        if phase == 0 {
            return self.spawn(base, input);
        }
        for at in 0..self.len(0) {
            let Some(value) = self.get(0, at) else { break };
            let field = self.field_of(values, value, name, meter)?;
            self.acc(field)?;
        }
        self.phase(DONE);
        Ok(())
    }

    /// The machine itself: the current frame, the child streams it waits for, and the results of a
    /// completed root, with no `try` in sight (§5.4).
    #[inline(never)]
    fn advance(&mut self, prog: &Program, values: &mut Values, meter: &mut Meter,
        should_yield: &mut dyn FnMut() -> bool) -> Result<Option<KVec<Value>>, QueryFail> {
        loop {
            if should_yield() { return Ok(None) }
            let (node, phase, input) = (self.current.node, self.current.phase, self.current.input);
            if phase == DONE {
                let mut done = Frame::new(0, Value::Null, &self.budget);
                core::mem::swap(&mut done, &mut self.current);
                let Some(parent) = self.stack.pop() else { return Ok(Some(done.acc)) };
                self.current = parent;
                self.current.lists.try_push(done.acc)?;
                continue;
            }
            let node = prog.nodes.as_slice().get(node as usize).copied().unwrap_or(Node::Identity);
            meter.iteration()?;
            meter.charge(1)?;
            match node {
                Node::Variable(name) if matches!(values.text(name), b"$ARGS" | b"$ENV") => {
                    let args = values.text(name) == b"$ARGS";
                    let slot = if args { &mut self.args } else { &mut self.env };
                    let id = match *slot {
                        Some(id) => id,
                        None => {
                            let id = values.try_object()?;
                            if args {
                                meter.member(true, 0)?;
                                let positional = values.try_text(b"positional", 10)?;
                                let array = values.try_array()?;
                                values.try_set(id, positional, Value::Array(array))?;
                                meter.member(true, 1)?;
                                let named = values.try_text(b"named", 5)?;
                                let map = values.try_object()?;
                                values.try_set(id, named, Value::Object(map))?;
                            }
                            *slot = Some(id);
                            id
                        }
                    };
                    self.emit(Value::Object(id))?;
                }
                Node::Variable(name) => {
                    let at = self.locals.len().checked_sub(self.current.i.saturating_add(1));
                    match at.and_then(|i| self.locals.as_slice().get(i)).copied() {
                        Some((key, value)) if key == name => self.emit(value)?,
                        Some(_) => self.current.i = self.current.i.saturating_add(1),
                        None => self.emit(Value::Null)?,
                    }
                }
                Node::Pattern { object, first } => self.pattern(object, first, prog, values, meter)?,
                Node::Choice { left, right } => match phase {
                    0 => {
                        self.current.mark = self.staged.len();
                        self.spawn(left, input)?;
                    }
                    1 if self.last_len() == 0 => {
                        self.staged.truncate(self.current.mark);
                        self.cut(0);
                        self.spawn(right, input)?;
                    }
                    _ => {
                        self.absorb()?;
                        self.phase(DONE);
                    }
                },
                Node::Capture { name, nested } => {
                    if phase == 0 {
                        self.check_slot(self.staged.len(), meter)?;
                        self.staged.try_push((name, input))?;
                        if nested != NONE {
                            self.spawn(nested, input)?;
                            continue;
                        }
                    }
                    if phase == 0 || self.last_len() != 0 {
                        self.emit(Value::Bool(true))?;
                    } else {
                        self.phase(DONE);
                    }
                }
                Node::Bind { source, pattern, body, fold } => self.bind(source, pattern, body, fold, meter)?,
                Node::Identity => self.emit(input)?,
                Node::Group(inner) => self.current.node = inner,
                Node::Update { op, left, right } => self.update(op, left, right, prog, values, meter)?,
                Node::Literal(value) => self.emit(value)?,
                Node::Recurse => self.recurse(input, values, meter)?,
                Node::Empty => self.phase(DONE),
                Node::Comma { left, right } => {
                    if phase == 0 {
                        self.spawn(left, input)?;
                        continue;
                    }
                    self.absorb()?;
                    if phase == 1 {
                        self.spawn(right, input)?;
                        continue;
                    }
                    self.phase(DONE);
                }
                Node::Pipe { left, right } => {
                    if phase == 0 {
                        self.spawn(left, input)?;
                        continue;
                    }
                    if phase == 1 {
                        let at = self.current.i;
                        if at >= self.len(0) {
                            self.phase(DONE);
                            continue;
                        }
                        let Some(value) = self.get(0, at) else { self.phase(DONE); continue };
                        self.current.i = at.saturating_add(1);
                        self.cut(1);
                        self.spawn(right, value)?;
                        continue;
                    }
                    self.absorb()?;
                    self.phase(1);
                }
                Node::Field { base, name } => self.resume_field(base, name, values, meter)?,
                Node::Neg { base } => self.resume_neg(base, values, meter)?,
                Node::Binary { op, left, right } => self.resume_binary(op, left, right, values, meter)?,
                Node::Def { rest, .. } if phase == 0 => {
                    let scope = self.stack.len();
                    self.spawn(rest, input)?;
                    self.current.scope = scope;
                }
                Node::Def { .. } => self.return_stream(meter)?,
                Node::Call { name, args } => {
                    self.resume_builtin(name, args.unwrap_or(super::query::NO_ARGS), prog, values, meter)?;
                }
                // `not` negates the truth of its input (§5.4).
                Node::Not => self.emit(Value::Bool(!truthy(input)))?,
                // One branch per condition result, and a group without `else` answers the input for a
                // falsey condition, so `if empty …` answers nothing at all (§5.4).
                Node::If { cond, then, alt } => {
                    if phase == 0 {
                        self.spawn(cond, input)?;
                        continue;
                    }
                    if phase == 2 {
                        self.absorb()?;
                        self.phase(1);
                    }
                    let at = self.current.i;
                    let Some(value) = self.get(0, at) else { self.phase(DONE); continue };
                    self.current.i = at.saturating_add(1);
                    let branch = if truthy(value) { then } else { alt };
                    if branch == NONE {
                        self.acc(input)?;
                        continue;
                    }
                    self.cut(1);
                    self.spawn(branch, input)?;
                }
                // A `try` answers its body's stream; a failure unwinds to it and runs its handler, so
                // reaching this frame with a phase means the body completed (§5.5).
                Node::Break(name) => {
                    meter.string((values.units(name) as u64).saturating_add(6))?;
                    meter.charge(values.text(name).len() as u64)?;
                    return Err(build(values.budget(), |p| {
                        p.bytes(b"break ")?;
                        p.bytes(values.text(name))
                    }));
                }
                Node::Label { body, .. } => {
                    if phase == 0 {
                        self.spawn(body, input)?;
                    } else if phase == 2 {
                        // Only a matching label publishes this prefix. A try discards it.
                        if let Some(value) = self.last(self.current.i) {
                            self.check_slot(self.current.acc.len(), meter)?;
                            self.acc(value)?;
                            self.current.i = self.current.i.saturating_add(1);
                        } else if self.current.lists.pop().is_some() {
                            self.current.i = 0;
                        } else {
                            self.phase(DONE);
                        }
                    } else {
                        if let Some(stream) = self.current.lists.pop() {
                            self.current.acc = stream;
                        }
                        self.phase(DONE);
                    }
                }
                Node::Try { body, .. } => {
                    if phase == 0 {
                        self.spawn(body, input)?;
                        continue;
                    }
                    self.absorb()?;
                    self.phase(DONE);
                }
                // A section the parser folded into an `if`; the root never names one (§5.4).
                Node::Branch { .. } => self.phase(DONE),
                Node::Iterate { base } => self.resume_iterate(base, values, meter)?,
                Node::Index { base, index } => self.resume_index(base, index, values)?,
                Node::Array { inner } => {
                    if phase == 0 && inner != NONE {
                        self.spawn(inner, input)?;
                        continue;
                    }
                    let out = values.try_array()?;
                    let mut at = 0;
                    while at < self.last_len() {
                        let Some(value) = self.last(at) else { break };
                        meter.member(true, at)?;
                        values.try_push(out, value)?;
                        at += 1;
                    }
                    self.emit(Value::Array(out))?;
                }
                Node::Object { first, len } => self.resume_object(first, len, prog, values, meter)?,
                Node::Join { inner } => self.resume_join(inner, values, meter)?,
                Node::Cat { left, right } => self.resume_cat(left, right, values, meter)?,
                Node::Slice { base, start, end } => self.resume_slice(base, start, end, values, meter)?,
            }
        }
    }
}

