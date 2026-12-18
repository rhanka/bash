//! JSON and raw rendering (L15a-1 §5.2): one writer for both modes, staged in `KChunks` so a caller
//! flushes between yields, with the observation and `-S` key views of §4.1. Values are written from an
//! explicit walk and in bounded pieces, so no input depth or payload length reaches the Rust stack.
use super::value::{Value, Values};
use super::walk::{Step, Walk};
use super::{emit, text, Meter, Next, QueryFail};
use crate::mem::{Budget, KChunks, KString};

/// Staged bytes that make a poll yield so the caller can flush (§4.1, §7).
const STAGE: u64 = 8_192;

/// The rendering options of §5.1: `-c`, `--tab`, `-S`, `-r` and `-j`.
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Style {
    pub(crate) compact: bool,
    pub(crate) tab: bool,
    pub(crate) sort: bool,
    pub(crate) raw: bool,
    pub(crate) join: bool,
}

/// The rendering of one result at a time: the containers around the value being written, the value the
/// walk gave up, and the buffers a bounded append needs.
pub(crate) struct Writer {
    style: Style,
    walk: Walk,
    pending: Option<Value>,
    colon: bool,
    started: bool,
    text: text::Text,
    indent: emit::Indent,
    number: KString,
    budget: Budget,
}

impl Writer {
    pub(crate) fn new(style: Style, budget: &Budget) -> Writer {
        Writer {
            style,
            walk: Walk::new(budget),
            pending: None,
            colon: false,
            started: false,
            text: text::Text::new(budget),
            indent: emit::Indent::new(style.tab, budget),
            number: KString::new_in(budget),
            budget: budget.clone(),
        }
    }

    /// Renders one result: `Next::Item(())` means `out` holds a staged piece to flush and the call resumes
    /// the same result, `Next::End` that the result and its terminator are written.
    pub(crate) fn poll(&mut self, value: Value, values: &Values, meter: &mut Meter, out: &mut KChunks) -> Result<Next<()>, QueryFail> {
        if !self.started {
            self.started = true;
            self.pending = Some(value);
        }
        let mark = out.len();
        loop {
            if self.text.pending() {
                self.text.step(values, out, meter)?;
            } else if self.colon {
                self.colon = false;
                emit::put(out, meter, if self.style.compact { b":" } else { b": " })?;
            } else if self.pending.is_some() {
                self.open(values, meter, out)?;
            } else if !self.advance(values, meter, out)? {
                break;
            }
            if out.len().saturating_sub(mark) >= STAGE {
                return Ok(Next::Item(()));
            }
        }
        if !self.style.join {
            emit::put(out, meter, b"\n")?;
        }
        self.started = false;
        Ok(Next::End)
    }

    /// Writes the value `pending` gave up: a scalar, or the head of a nonempty container, which becomes a
    /// frame of the walk.
    fn open(&mut self, values: &Values, meter: &mut Meter, out: &mut KChunks) -> Result<(), QueryFail> {
        let Some(value) = self.pending.take() else { return Ok(()) };
        match value {
            Value::Missing | Value::Null => emit::put(out, meter, b"null"),
            Value::Bool(true) => emit::put(out, meter, b"true"),
            Value::Bool(false) => emit::put(out, meter, b"false"),
            Value::Num(num) => emit::number(num, out, meter, &mut self.number),
            // `-r` writes the bytes of a string only when no container surrounds it (§5.2).
            Value::Text(id) => {
                let quoted = !(self.style.raw && self.walk.is_root());
                self.text.start(id, quoted, values, out, meter)
            }
            Value::Array(id) => {
                if values.array(id).is_empty() {
                    return emit::put(out, meter, b"[]");
                }
                emit::put(out, meter, b"[")?;
                self.walk.push_array(id, meter)?;
                Ok(())
            }
            Value::Object(id) => {
                if values.object_len(id) == 0 {
                    return emit::put(out, meter, b"{}");
                }
                emit::put(out, meter, b"{")?;
                self.walk.push_object(id, values, self.style.sort, &self.budget, meter)?;
                Ok(())
            }
        }
    }

    /// Writes what the walk gives next: a member, whose separator, indent and key come before its value,
    /// or the bracket closing the innermost container. `false` when the result is complete.
    fn advance(&mut self, values: &Values, meter: &mut Meter, out: &mut KChunks) -> Result<bool, QueryFail> {
        match self.walk.step(values) {
            None => Ok(false),
            Some(Step::Close { depth, bracket }) => {
                if !self.style.compact {
                    emit::put(out, meter, b"\n")?;
                    self.indent.write(depth.saturating_sub(1), out, meter)?;
                }
                emit::put(out, meter, &[bracket])?;
                Ok(true)
            }
            Some(Step::Member { depth, first, key, value }) => {
                if !first {
                    emit::put(out, meter, b",")?;
                }
                if !self.style.compact {
                    emit::put(out, meter, b"\n")?;
                    self.indent.write(depth, out, meter)?;
                }
                self.pending = Some(value);
                if let Some(key) = key {
                    // The key drains one bounded piece per poll, so a long key yields at STAGE like a
                    // value payload does; the separator follows it in `poll` (§4.1, §7).
                    self.text.start(key, true, values, out, meter)?;
                    self.colon = true;
                }
                Ok(true)
            }
        }
    }
}
