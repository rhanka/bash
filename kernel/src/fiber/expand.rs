//! Expansion over L3 flat-arena `WordId` / `WordPart`, keeping literal bytes sticky,
//! fuel-sliced, and offering IFS splitting only to unquoted parameter/arithmetic values.
use super::array::I_BRACE_RESULTS;
use super::brace::{
    apply_post_brace_tilde, expand_brace_word, expand_tilde_user, reconstruct_brace_literal,
    BracePiece,
};
use super::syntax::{
    identifier, utf16_len, Ast, ParamOp, Span, WordId, WordPart,
};
use super::param::{push_escaped, Src};
use super::{Diagnostic, Fail, Fiber};
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::mem::{KBytes, KVec};
use crate::util::{bytes_in, parse_u64};
use core::fmt::Write;

pub(super) struct Expander<'a> {
    pub fiber: &'a Fiber,
    pub ast: &'a Ast,
}

#[derive(Clone, Copy)]
enum Value {
    Text(&'static [u8]),
    DashFlags,
    LastArg,
    Env(usize),
    Arg(usize),
    Number(i64),
    Positional(bool),
    Temp,
}

impl<'a> Expander<'a> {
    fn value(&self, name: &[u8]) -> Result<Value, Fail> {
        let f = self.fiber;
        let info = f.shell.process_info;
        let value = match name {
            b"?" => Value::Number(f.last_exit as i64),
            b"#" => Value::Number(f.params.len() as i64),
            b"$" => Value::Number(info.pid as i64),
            b"LINENO" => Value::Number(i64::from(f.current_line)),
            b"BASHPID" => Value::Number(f.bash_pid as i64),
            b"PPID" => Value::Number(info.ppid as i64),
            b"UID" | b"EUID" => Value::Number(info.uid as i64),
            b"RANDOM" | b"SECONDS" => Value::Number(f.dynamic_special(name).unwrap_or(0)),
            b"!" => Value::Text(b"0"),
            b"-" => Value::DashFlags,
            b"_" => Value::LastArg,
            b"BASH_VERSION" => Value::Text(b"5.1.0(1)-release"),
            b"@" => Value::Positional(true),
            b"*" => Value::Positional(false),
            b"" => Value::Text(b""),
            _ if identifier(name) => f
                .env
                .position(name)
                .map_or(Value::Text(b""), |i| {
                    // §4.1: an expansion materialises this binding, which is what tells `local`
                    // that the prefix temp-env value beneath it was read (Case 61, Case 63).
                    if let Some((_, e)) = f.env.entry(i) {
                        e.materialized.set(true);
                    }
                    Value::Env(i)
                }),
            _ => {
                if !name[0].is_ascii_alphanumeric() && !b"_?$!#@*-".contains(&name[0]) {
                    return Err(Fail::BadSubstitution(bytes_in(name, &f.live)?));
                }
                match parse_u64(name) {
                    Some(0) => f.env.position(b"0").map_or(Value::Text(b"bash"), Value::Env),
                    Some(n) if f.positional_arg(n).is_some() => Value::Arg(n as usize - 1),
                    _ => Value::Text(b""),
                }
            }
        };
        Ok(value)
    }

    fn is_set_and_nonempty(&self, name: &[u8], check_empty: bool) -> bool {
        let f = self.fiber;
        match name {
            b"?" | b"#" | b"$" | b"BASHPID" | b"PPID" | b"UID" | b"EUID" | b"!" | b"-"
            | b"BASH_VERSION" | b"RANDOM" | b"SECONDS" | b"LINENO" => true,
            b"_" => f.last_arg.as_deref().is_some_and(|v| !check_empty || !v.is_empty()),
            b"@" | b"*" => !f.params.is_empty(),
            b"" => false,
            _ if identifier(name) => f
                .env
                .get(name)
                .is_some_and(|e| {
                    e.materialized.set(true);
                    !check_empty || !e.value.is_empty()
                }),
            _ => match parse_u64(name) {
                Some(0) => f.env.get(b"0").map_or(true, |e| !check_empty || !e.value.is_empty()),
                Some(n) => f.positional_arg(n).is_some_and(|v| !check_empty || !v.is_empty()),
                _ => false,
            },
        }
    }

    fn value_len(&self, name: &[u8]) -> Result<i64, Fail> {
        let f = self.fiber;
        if matches!(name, b"@" | b"*") {
            return Ok(f.params.len() as i64);
        }
        let val = self.value(name)?;
        let len = match val {
            Value::Text(b) => utf16_len(b),
            Value::DashFlags => {
                let mut tmp = KBytes::new_in(&f.scratch);
                f.opts.format_dash(&mut tmp)?;
                tmp.len() as u64
            }
            Value::LastArg => f.last_arg.as_deref().map_or(0, |v| utf16_len(v)),
            Value::Env(i) => f.env.entry(i).map_or(0, |e| utf16_len(&e.1.value)),
            Value::Arg(i) => utf16_len(f.positional_arg(i as u64 + 1).unwrap_or_default()),
            Value::Number(n) => number(n).bytes().len() as u64,
            Value::Positional(_) => f.params.len() as u64,
            Value::Temp => 0,
        };
        Ok(len as i64)
    }

    /// Eagerly expands a short default word (e.g. `${x:-default}`) into `KBytes`.
    fn expand_word_eager(&self, word: WordId, depth: u32) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(&self.fiber.live);
        if depth > 16 {
            return Ok(out);
        }
        let cap = self.fiber.shell.lim.vals[I_STRING_LENGTH];
        let parts = &self.ast.parts[self.ast.words[word.0 as usize].parts.range()];
        for &part in parts {
            self.append_part_eager(part, &mut out, cap, depth)?;
        }
        Ok(out)
    }

    fn append_part_eager(
        &self,
        part: WordPart,
        out: &mut KBytes,
        cap: u64,
        depth: u32,
    ) -> Result<(), Fail> {
        let push_checked = |out: &mut KBytes, bytes: &[u8]| -> Result<(), Fail> {
            out.try_extend_from_slice(bytes)?;
            if utf16_len(out) > cap {
                return Err(Fail::StringLength);
            }
            Ok(())
        };
        match part {
            WordPart::Literal(s)
            | WordPart::SingleQuoted(s)
            | WordPart::AnsiCQuoted(s)
            | WordPart::Escaped(s)
            | WordPart::Glob { pattern: s } => push_checked(out, self.ast.bytes(s))?,
            WordPart::DoubleQuoted(inner) => {
                for &p in &self.ast.parts[inner.range()] {
                    self.append_part_eager(p, out, cap, depth + 1)?;
                }
            }
            WordPart::TildeExpand { user } => {
                push_checked(out, b"~")?;
                if let Some(u) = user {
                    push_checked(out, self.ast.bytes(u))?;
                }
            }
            WordPart::ArithExpand { .. } => {}
            WordPart::ParamExpand(idx) => {
                let pe = self.ast.param_expands[idx as usize];
                let name = self.ast.bytes(pe.parameter);
                match pe.op {
                    Some(ParamOp::BadSubstitution { text }) => {
                        return Err(Fail::BadSubstitution(bytes_in(
                            self.ast.bytes(text),
                            &self.fiber.live,
                        )?));
                    }
                    Some(ParamOp::LengthSliceError) => {
                        return Err(Fail::BadSubstitution(bytes_in(name, &self.fiber.live)?));
                    }
                    Some(ParamOp::Length) => {
                        let n = self.value_len(name)?;
                        push_checked(out, number(n).bytes())?;
                    }
                    Some(ParamOp::DefaultValue { word, check_empty }) => {
                        if !self.is_set_and_nonempty(name, check_empty) {
                            let val = self.expand_word_eager(word, depth + 1)?;
                            push_checked(out, &val)?;
                        } else {
                            self.append_value_eager(self.value(name)?, out, cap)?;
                        }
                    }
                    _ => self.append_value_eager(self.value(name)?, out, cap)?,
                }
            }
            WordPart::BraceExpand(_)
            | WordPart::CommandSubst { .. }
            | WordPart::ProcessSubst { .. } => {}
        }
        Ok(())
    }

    fn append_value_eager(&self, val: Value, out: &mut KBytes, cap: u64) -> Result<(), Fail> {
        let slice = match val {
            Value::Text(b) => b,
            Value::DashFlags => {
                let mut tmp = KBytes::new_in(&self.fiber.scratch);
                self.fiber.opts.format_dash(&mut tmp)?;
                out.try_extend_from_slice(&tmp)?;
                if utf16_len(out) > cap {
                    return Err(Fail::StringLength);
                }
                return Ok(());
            }
            Value::LastArg => self
                .fiber
                .last_arg
                .as_deref()
                .map_or(b"".as_slice(), KBytes::as_slice),
            Value::Env(i) => self
                .fiber
                .env
                .entry(i)
                .map_or(b"".as_slice(), |e| e.1.value.as_slice()),
            Value::Arg(i) => self.fiber.positional_arg(i as u64 + 1).unwrap_or_default(),
            Value::Number(n) => {
                let d = number(n);
                out.try_extend_from_slice(d.bytes())?;
                if utf16_len(out) > cap {
                    return Err(Fail::StringLength);
                }
                return Ok(());
            }
            Value::Positional(at) => {
                let joiner = self.joiner(at);
                for (i, p) in self.fiber.params.iter().enumerate() {
                    if i > 0 {
                        out.try_extend_from_slice(joiner)?;
                    }
                    out.try_extend_from_slice(p)?;
                    if utf16_len(out) > cap {
                        return Err(Fail::StringLength);
                    }
                }
                return Ok(());
            }
            Value::Temp => b"",
        };
        out.try_extend_from_slice(slice)?;
        if utf16_len(out) > cap {
            return Err(Fail::StringLength);
        }
        Ok(())
    }

    fn ifs(&self) -> &'a [u8] {
        self.fiber
            .env
            .get(b"IFS")
            .map_or(b" \t\n".as_slice(), |e| &e.value)
    }

    fn joiner(&self, at: bool) -> &'a [u8] {
        if at {
            return b" ";
        }
        let ifs = self.ifs();
        let size = ifs[..ifs.len().min(4)].utf8_chunks().next().map_or(0, |p| {
            p.valid()
                .chars()
                .next()
                .map_or_else(|| usize::from(!p.invalid().is_empty()), char::len_utf8)
        });
        &ifs[..size]
    }

    pub fn splitting(&self, word: WordId) -> (bool, bool) {
        let parts = &self.ast.parts[self.ast.words[word.0 as usize].parts.range()];
        let unquoted = parts
            .iter()
            .any(|p| matches!(p, WordPart::ParamExpand(_) | WordPart::ArithExpand { .. }));
        let positional = match parts {
            [WordPart::ParamExpand(idx)] => {
                let pe = self.ast.param_expands[*idx as usize];
                pe.op.is_none() && matches!(self.ast.bytes(pe.parameter), b"@" | b"*")
            }
            [WordPart::DoubleQuoted(inner)] => {
                let ip = &self.ast.parts[inner.range()];
                matches!(ip, [WordPart::ParamExpand(idx)] if {
                    let pe = self.ast.param_expands[*idx as usize];
                    pe.op.is_none() && matches!(self.ast.bytes(pe.parameter), b"@" | b"*")
                })
            }
            _ => false,
        };
        (!self.ifs().is_empty() && unquoted, positional)
    }

    pub fn has_quoted_part(&self, word: WordId) -> bool {
        let parts = &self.ast.parts[self.ast.words[word.0 as usize].parts.range()];
        parts.iter().any(|p| {
            matches!(
                p,
                WordPart::SingleQuoted(_)
                    | WordPart::AnsiCQuoted(_)
                    | WordPart::DoubleQuoted(_)
                    | WordPart::Escaped(_)
            )
        })
    }

    pub fn is_all_unquoted_param(&self, word: WordId) -> bool {
        let parts = &self.ast.parts[self.ast.words[word.0 as usize].parts.range()];
        !parts.is_empty()
            && parts.iter().all(|p| matches!(p, WordPart::ParamExpand(_) | WordPart::CommandSubst { .. } | WordPart::ArithExpand { .. }))
    }
}

pub(super) fn number(n: i64) -> Diagnostic {
    let mut text = Diagnostic::new();
    let _ = write!(text, "{n}");
    text
}

pub(crate) const BYTE_CHUNK: usize = 256;

fn chunk_end(bytes: &[u8]) -> usize {
    if bytes.len() <= BYTE_CHUNK {
        return bytes.len();
    }
    let mut end = BYTE_CHUNK;
    while end > BYTE_CHUNK - 4 && bytes[end] & 0xc0 == 0x80 {
        end -= 1;
    }
    if end == BYTE_CHUNK - 4 {
        BYTE_CHUNK
    } else {
        end
    }
}

pub(super) struct Piece<'a> {
    pub bytes: &'a [u8],
    pub quoted: bool,
    pub split: bool,
    pub separate: bool,
    /// The first chunk of an expansion value (its leading `IFS` whitespace is pending).
    pub start: bool,
}

#[derive(Default)]
struct Cursor {
    part: usize,
    dq: Option<(Span, usize)>,
    param: usize,
    offset: usize,
    join: bool,
    prefix_done: bool,
    value: Option<Value>,
    temp: Option<KBytes>,
    lookup_left: Option<usize>,
}

impl Cursor {
    fn next(
        &mut self,
        ex: &Expander<'_>,
        word: WordId,
        prefix: &[u8],
        fields: bool,
        split: bool,
        mut visit: impl FnMut(Piece<'_>) -> Result<usize, Fail>,
    ) -> Result<bool, Fail> {
        let outer_parts = &ex.ast.parts[ex.ast.words[word.0 as usize].parts.range()];
        loop {
            if !self.prefix_done {
                self.prefix_done = self.visit(prefix, false, false, false, &mut visit)?;
                return Ok(true);
            }

            let (part, quoted) = if let Some((span, idx)) = self.dq {
                let inner = &ex.ast.parts[span.range()];
                if let Some(&p) = inner.get(idx) {
                    (p, true)
                } else {
                    self.dq = None;
                    self.part += 1;
                    continue;
                }
            } else if let Some(&p) = outer_parts.get(self.part) {
                (p, false)
            } else {
                return Ok(false);
            };

            let eligible = split && !quoted;
            let mut complete_part = true;

            let done = match part {
                WordPart::DoubleQuoted(inner) => {
                    if inner.is_empty() {
                        self.visit(b"", true, false, false, &mut visit)?
                    } else {
                        self.dq = Some((inner, 0));
                        continue;
                    }
                }
                WordPart::Literal(s) | WordPart::Glob { pattern: s } => {
                    self.visit(ex.ast.bytes(s), quoted, false, false, &mut visit)?
                }
                WordPart::SingleQuoted(s)
                | WordPart::AnsiCQuoted(s)
                | WordPart::Escaped(s) => {
                    self.visit(ex.ast.bytes(s), true, false, false, &mut visit)?
                }
                WordPart::TildeExpand { .. }
                | WordPart::ArithExpand { .. }
                | WordPart::ParamExpand(_) => {
                    match self.next_expand(ex, part, quoted, eligible, fields, &mut complete_part, &mut visit)? {
                        0 => false,
                        1 => true,
                        2 => return Ok(true),
                        _ => continue,
                    }
                }
                WordPart::BraceExpand(_)
                | WordPart::CommandSubst { .. }
                | WordPart::ProcessSubst { .. } => true,
            };

            if complete_part && done {
                self.advance_part();
                self.value = None;
                self.temp = None;
            }
            return Ok(true);
        }
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn next_expand(
        &mut self,
        ex: &Expander<'_>,
        part: WordPart,
        quoted: bool,
        eligible: bool,
        fields: bool,
        complete_part: &mut bool,
        visit: &mut dyn FnMut(Piece<'_>) -> Result<usize, Fail>,
    ) -> Result<u8, Fail> {
        let done = match part {
                WordPart::TildeExpand { user } => {
                    if self.temp.is_none() {
                        let mut buf = KBytes::new_in(&ex.fiber.live);
                        buf.try_push(b'~')?;
                        if let Some(u) = user {
                            buf.try_extend_from_slice(ex.ast.bytes(u))?;
                        }
                        self.temp = Some(buf);
                    }
                    let Some(temp) = self.temp.take() else { return Ok(2) };
                    let ok = self.visit_dyn(&temp, quoted, false, false, visit)?;
                    if !ok {
                        self.temp = Some(temp);
                    }
                    ok
                }
                WordPart::ArithExpand { .. } => true,
                WordPart::ParamExpand(idx) => {
                    let pe = ex.ast.param_expands[idx as usize];
                    let name = ex.ast.bytes(pe.parameter);
                    let resolved = match self.value {
                        Some(v) => v,
                        None => {
                            let left = self.lookup_left.get_or_insert_with(|| {
                                Fiber::name_work(name.len(), ex.fiber.env.len(), 1)
                            });
                            if !ex.fiber.pay_bytes(left) {
                                return Ok(2);
                            }
                            self.lookup_left = None;
                            let val = match pe.op {
                                Some(ParamOp::BadSubstitution { text }) => {
                                    return Err(Fail::BadSubstitution(bytes_in(
                                        ex.ast.bytes(text),
                                        &ex.fiber.live,
                                    )?));
                                }
                                Some(ParamOp::LengthSliceError) => {
                                    return Err(Fail::BadSubstitution(bytes_in(
                                        name,
                                        &ex.fiber.live,
                                    )?));
                                }
                                Some(ParamOp::Length) => Value::Number(ex.value_len(name)?),
                                Some(ParamOp::DefaultValue { word: dw, check_empty }) => {
                                    if !ex.is_set_and_nonempty(name, check_empty) {
                                        self.temp = Some(ex.expand_word_eager(dw, 0)?);
                                        Value::Temp
                                    } else {
                                        ex.value(name)?
                                    }
                                }
                                _ => ex.value(name)?,
                            };
                            *self.value.insert(val)
                        }
                    };

                    match resolved {
                        Value::Text(bytes) => {
                            self.visit_dyn(bytes, quoted, eligible, false, visit)?
                        }
                        Value::DashFlags => {
                            if self.temp.is_none() {
                                let mut buf = KBytes::new_in(&ex.fiber.live);
                                ex.fiber.opts.format_dash(&mut buf)?;
                                self.temp = Some(buf);
                            }
                            let Some(temp) = self.temp.take() else { return Ok(2) };
                            let ok = self.visit_dyn(&temp, quoted, eligible, false, visit)?;
                            if !ok {
                                self.temp = Some(temp);
                            }
                            ok
                        }
                        Value::Temp => {
                            let Some(temp) = self.temp.take() else { return Ok(2) };
                            let ok = self.visit_dyn(&temp, quoted, eligible, false, visit)?;
                            if !ok {
                                self.temp = Some(temp);
                            }
                            ok
                        }
                        Value::LastArg => {
                            let last_arg = ex
                                .fiber
                                .last_arg
                                .as_deref()
                                .map_or(b"".as_slice(), KBytes::as_slice);
                            self.visit_dyn(last_arg, quoted, eligible, false, visit)?
                        }
                        Value::Env(i) => {
                            let value = ex
                                .fiber
                                .env
                                .entry(i)
                                .map_or(b"".as_slice(), |e| e.1.value.as_slice());
                            self.visit_dyn(value, quoted, eligible, false, visit)?
                        }
                        Value::Arg(i) => {
                            self.visit_dyn(ex.fiber.positional_arg(i as u64 + 1).unwrap_or_default(), quoted, eligible, false, visit)?
                        }
                        Value::Number(n) => {
                            self.visit_dyn(number(n).bytes(), quoted, eligible, false, visit)?
                        }
                        Value::Positional(at) => {
                            let separate = fields && (at || eligible);
                            let Some(arg) = ex.fiber.params.get(self.param) else {
                                let keep_empty = fields && !separate && self.param == 0 && quoted;
                                self.advance_part();
                                self.value = None;
                                self.param = 0;
                                self.join = false;
                                if keep_empty {
                                    self.visit_dyn(b"", true, false, false, visit)?;
                                    return Ok(2);
                                }
                                return Ok(3);
                            };
                            *complete_part = false;
                            if self.join && !separate {
                                if self.visit_dyn(ex.joiner(at), false, false, false, visit)? {
                                    self.join = false;
                                }
                            } else if self.visit_dyn(
                                arg,
                                quoted,
                                eligible,
                                separate && self.param > 0,
                                visit,
                            )? {
                                self.param += 1;
                                self.join = true;
                            }
                            true
                        }
                    }
                }
                _ => unreachable!(),
        };
        Ok(u8::from(done))
    }

    fn visit_dyn(
        &mut self,
        bytes: &[u8],
        quoted: bool,
        split: bool,
        separate: bool,
        visit: &mut dyn FnMut(Piece<'_>) -> Result<usize, Fail>,
    ) -> Result<bool, Fail> {
        let rest = &bytes[self.offset..];
        self.offset += visit(Piece {
            bytes: rest,
            quoted,
            split,
            separate: separate && self.offset == 0,
            start: self.offset == 0,
        })?;
        let done = self.offset == bytes.len();
        if done {
            self.offset = 0;
        }
        Ok(done)
    }

    fn advance_part(&mut self) {
        if let Some((_, idx)) = &mut self.dq {
            *idx += 1;
        } else {
            self.part += 1;
        }
    }

    fn visit(
        &mut self,
        bytes: &[u8],
        quoted: bool,
        split: bool,
        separate: bool,
        visit: &mut impl FnMut(Piece<'_>) -> Result<usize, Fail>,
    ) -> Result<bool, Fail> {
        let rest = &bytes[self.offset..];
        self.offset += visit(Piece {
            bytes: rest,
            quoted,
            split,
            separate: separate && self.offset == 0,
            start: self.offset == 0,
        })?;
        let done = self.offset == bytes.len();
        if done {
            self.offset = 0;
        }
        Ok(done)
    }
}

pub(super) struct Scalar {
    cursor: Cursor,
    phase: ScalarPhase,
    bytes: usize,
    units: u64,
    out: KBytes,
}

#[derive(PartialEq, Eq)]
enum ScalarPhase {
    Size,
    Check,
    Copy,
}

impl Scalar {
    pub fn new(ex: &Expander<'_>) -> Self {
        Self {
            cursor: Cursor::default(),
            phase: ScalarPhase::Size,
            bytes: 0,
            units: 0,
            out: KBytes::new_in(&ex.fiber.live),
        }
    }

    pub fn run(
        &mut self,
        ex: &Expander<'_>,
        word: WordId,
        prefix: &[u8],
    ) -> Result<Option<KBytes>, Fail> {
        let cap = ex.fiber.shell.lim.vals[I_STRING_LENGTH];
        while ex.fiber.tick() {
            if self
                .cursor
                .next(ex, word, prefix, false, false, |piece| {
                    if self.phase == ScalarPhase::Size {
                        self.bytes = self
                            .bytes
                            .checked_add(piece.bytes.len())
                            .ok_or(Fail::StringLength)?;
                        return Ok(piece.bytes.len());
                    }
                    let chunk = &piece.bytes[..chunk_end(piece.bytes)];
                    if self.phase == ScalarPhase::Check {
                        self.units += utf16_len(chunk);
                        if self.units > cap {
                            return Err(Fail::StringLength);
                        }
                    } else {
                        self.out.try_extend_from_slice(chunk)?;
                    }
                    Ok(chunk.len())
                })?
            {
                continue;
            }
            if self.phase == ScalarPhase::Copy {
                return Ok(Some(core::mem::replace(
                    &mut self.out,
                    KBytes::new_in(&ex.fiber.live),
                )));
            }
            self.cursor = Cursor::default();
            if self.phase == ScalarPhase::Size && self.bytes as u64 > cap {
                self.phase = ScalarPhase::Check;
            } else {
                self.phase = ScalarPhase::Copy;
                self.out.try_reserve_exact(self.bytes)?;
            }
        }
        Ok(None)
    }
}

pub(super) struct Delimiters {
    ascii: [bool; 128],
    small_unicode: [char; 8],
    small_len: usize,
    unicode: Option<KBytes>,
    offset: usize,
}

impl Delimiters {
    pub fn new() -> Self {
        Self {
            ascii: [false; 128],
            small_unicode: ['\0'; 8],
            small_len: 0,
            unicode: None,
            offset: 0,
        }
    }

    pub fn prepare(&mut self, ex: &Expander<'_>) -> Result<bool, Fail> {
        self.load(ex, true)
    }

    /// Loads every `IFS` character at once, charging work instead of yielding.
    pub(super) fn fill(&mut self, ex: &Expander<'_>) -> Result<(), Fail> {
        self.load(ex, false).map(drop)
    }

    fn load(&mut self, ex: &Expander<'_>, ticking: bool) -> Result<bool, Fail> {
        let ifs = ex.ifs();
        while self.offset < ifs.len() {
            if ticking && !ex.fiber.tick() {
                return Ok(false);
            }
            if !ticking {
                ex.fiber.charge_work(1)?;
            }
            let rest = &ifs[self.offset..];
            let chunk = &rest[..chunk_end(rest)];
            for c in chunk.utf8_chunks().flat_map(|p| p.valid().chars()) {
                let cp = c as usize;
                if c.is_ascii() {
                    self.ascii[cp] = true;
                } else {
                    if self.unicode.is_none() {
                        if self.small_unicode[..self.small_len].contains(&c) {
                            continue;
                        }
                        if let Some(slot) = self.small_unicode.get_mut(self.small_len) {
                            *slot = c;
                            self.small_len += 1;
                            continue;
                        }
                    }
                    let bits = match &mut self.unicode {
                        Some(bits) => bits,
                        slot @ None => {
                            let mut bits =
                                KBytes::with_capacity_in(0x110000 / 8, &ex.fiber.live)?;
                            bits.try_resize(0x110000 / 8, 0)?;
                            for &scalar in &self.small_unicode {
                                let cp = scalar as usize;
                                bits[cp / 8] |= 1 << (cp % 8);
                            }
                            slot.insert(bits)
                        }
                    };
                    bits[cp / 8] |= 1 << (cp % 8);
                }
            }
            self.offset += chunk.len();
        }
        Ok(true)
    }

    pub fn contains(&self, c: char) -> bool {
        let cp = c as usize;
        if c.is_ascii() {
            self.ascii[cp]
        } else if let Some(bits) = &self.unicode {
            bits[cp / 8] & (1 << (cp % 8)) != 0
        } else {
            self.small_unicode[..self.small_len].contains(&c)
        }
    }
}

pub(super) enum Argument {
    Scalar(Scalar),
    Fields(Fields),
}

impl Argument {
    pub fn new(ex: &Expander<'_>, word: WordId, split: bool) -> Self {
        let parts = &ex.ast.parts[ex.ast.words[word.0 as usize].parts.range()];
        let is_param_at_or_star = |idx: u32, quoted: bool| -> bool {
            let pe = ex.ast.param_expands[idx as usize];
            if pe.op.is_some() {
                return false;
            }
            let name = ex.ast.bytes(pe.parameter);
            name == b"@" || (!quoted && split && name == b"*")
        };
        let separate = parts.iter().any(|p| match *p {
            WordPart::ParamExpand(idx) => is_param_at_or_star(idx, false),
            WordPart::DoubleQuoted(inner) => ex.ast.parts[inner.range()]
                .iter()
                .any(|ip| matches!(*ip, WordPart::ParamExpand(idx) if is_param_at_or_star(idx, true))),
            _ => false,
        });
        if split || separate {
            Self::Fields(Fields::new(ex, split))
        } else {
            Self::Scalar(Scalar::new(ex))
        }
    }

    pub fn run(
        &mut self,
        ex: &Expander<'_>,
        word: WordId,
        delims: &mut Delimiters,
        args: &mut KVec<KBytes>,
    ) -> Result<bool, Fail> {
        let cap = ex.fiber.shell.lim.vals[I_ARRAY_ELEMENTS];
        match self {
            Self::Scalar(scalar) => {
                let Some(value) = scalar.run(ex, word, b"")? else {
                    return Ok(false);
                };
                if !value.is_empty() || ex.has_quoted_part(word) {
                    if args.len() as u64 >= cap {
                        return Err(Fail::Arguments);
                    }
                    args.try_push(value)?;
                }
                Ok(true)
            }
            Self::Fields(fields) => Self::run_fields(fields, ex, word, delims, args, cap),
        }
    }

    #[inline(never)]
    fn run_fields(
        fields: &mut Fields,
        ex: &Expander<'_>,
        word: WordId,
        delims: &mut Delimiters,
        args: &mut KVec<KBytes>,
        cap: u64,
    ) -> Result<bool, Fail> {
                if fields.split && !delims.prepare(ex)? {
                    return Ok(false);
                }
                fields.start.get_or_insert(args.len());
                while ex.fiber.tick() {
                    let mut cursor = core::mem::take(&mut fields.cursor);
                    let more = cursor.next(ex, word, b"", true, fields.split, |piece| {
                        fields.add(ex, args, delims, piece)
                    })?;
                    fields.cursor = cursor;
                    if !more {
                        if fields.present {
                            fields.flush(ex, args)?;
                        }
                        if args.len() as u64 > cap {
                            return Err(Fail::Arguments);
                        }
                        return Ok(true);
                    }
                }
                Ok(false)
    }
}

pub(super) struct Fields {
    cursor: Cursor,
    value: KBytes,
    present: bool,
    pending: bool,
    non_ws: bool,
    start: Option<usize>,
    split: bool,
    units: u64,
    lead: bool,
    lead_ws: bool,
}

impl Fields {
    pub fn new(ex: &Expander<'_>, split: bool) -> Self {
        Self {
            cursor: Cursor::default(),
            value: KBytes::new_in(&ex.fiber.live),
            present: false,
            pending: false,
            non_ws: false,
            start: None,
            split,
            units: 0,
            lead: false,
            lead_ws: false,
        }
    }

    pub(super) fn begin(&mut self, args: &KVec<KBytes>) {
        self.start.get_or_insert(args.len());
    }

    pub(super) fn finish(&mut self, ex: &Expander<'_>, args: &mut KVec<KBytes>) -> Result<(), Fail> {
        if self.present {
            self.flush(ex, args)?;
        }
        Ok(())
    }

    /// Expands positional parameters (`$@`) with IFS splitting (matching `just-bash@3.6.0`
    /// bare `for p; do ...; done`).
    pub fn expand_positional(
        &mut self,
        ex: &Expander<'_>,
        delims: &mut Delimiters,
        items: &mut KVec<KBytes>,
    ) -> Result<bool, Fail> {
        let cap = ex.fiber.shell.lim.vals[I_ARRAY_ELEMENTS];
        let do_split = !ex.ifs().is_empty();
        self.split = do_split;
        if do_split && !delims.prepare(ex)? {
            return Ok(false);
        }
        self.start.get_or_insert(items.len());
        while ex.fiber.tick() {
            let Some(arg) = ex.fiber.params.get(self.cursor.param) else {
                if self.present {
                    self.flush(ex, items)?;
                }
                if items.len() as u64 > cap {
                    return Err(Fail::Elements);
                }
                return Ok(true);
            };
            let rest = &arg[self.cursor.offset..];
            let separate = self.cursor.param > 0 && self.cursor.offset == 0;
            let consumed = self.add(
                ex,
                items,
                delims,
                Piece {
                    bytes: rest,
                    quoted: false,
                    split: do_split,
                    separate,
                    start: self.cursor.offset == 0,
                },
            )?;
            self.cursor.offset += consumed;
            if self.cursor.offset >= arg.len() {
                self.cursor.offset = 0;
                self.cursor.param += 1;
            }
        }
        Ok(false)
    }

    fn flush(&mut self, ex: &Expander<'_>, args: &mut KVec<KBytes>) -> Result<(), Fail> {
        if (args.len() - self.start.unwrap_or(args.len())) as u64
            >= ex.fiber.shell.lim.vals[I_ARRAY_ELEMENTS]
        {
            return Err(Fail::Elements);
        }
        if !self.split && self.units > ex.fiber.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        args.try_push(core::mem::replace(
            &mut self.value,
            KBytes::new_in(&ex.fiber.live),
        ))?;
        self.units = 0;
        self.present = false;
        self.pending = false;
        Ok(())
    }

    fn sticky(
        &mut self,
        ex: &Expander<'_>,
        args: &mut KVec<KBytes>,
        bytes: &[u8],
        quoted: bool,
    ) -> Result<(), Fail> {
        if bytes.is_empty() && !quoted {
            return Ok(());
        }
        if self.pending && self.present {
            self.flush(ex, args)?;
        }
        self.pending = false;
        self.non_ws = false;
        self.value.try_extend_from_slice(bytes)?;
        if !self.split {
            self.units += utf16_len(bytes);
        }
        self.present = true;
        Ok(())
    }

    /// Adds a piece. Leading `IFS` whitespace of an expansion does not end the word before it
    /// unless the whole value is whitespace (`-$x-` with `x='  a  b  '` gives `-a b -`).
    pub(super) fn add(
        &mut self,
        ex: &Expander<'_>,
        args: &mut KVec<KBytes>,
        delims: &Delimiters,
        piece: Piece<'_>,
    ) -> Result<usize, Fail> {
        if self.lead && (!piece.split || piece.start || piece.separate) {
            if self.lead_ws {
                self.pending = self.present && !self.non_ws;
            }
            self.lead = false;
            self.lead_ws = false;
        }
        if piece.separate {
            if self.present {
                self.flush(ex, args)?;
            }
            self.pending = false;
            self.non_ws = false;
        }
        let bytes = &piece.bytes[..chunk_end(piece.bytes)];
        if !piece.split {
            self.sticky(ex, args, bytes, piece.quoted)?;
            return Ok(bytes.len());
        }
        if piece.start {
            self.lead = true;
        }
        let mut offset = 0;
        for chunk in bytes.utf8_chunks() {
            if let Some((i, c)) = chunk
                .valid()
                .char_indices()
                .find(|&(_, c)| delims.contains(c))
            {
                self.lead &= offset + i == 0;
                self.sticky(ex, args, &bytes[..offset + i], false)?;
                if !matches!(c, ' ' | '\t' | '\n') {
                    self.lead = false;
                    self.flush(ex, args)?;
                    self.non_ws = true;
                } else if self.lead {
                    self.lead_ws = true;
                } else {
                    self.pending = self.present && !self.non_ws;
                }
                return Ok(offset + i + c.len_utf8());
            }
            offset += chunk.valid().len() + chunk.invalid().len();
        }
        self.lead &= bytes.is_empty();
        self.sticky(ex, args, bytes, false)?;
        Ok(bytes.len())
    }
}

/// Also `true` for a top-level word mixing an unquoted parameter with quoted parts
/// (`''$x`): the segment path drops it when everything expands empty.
fn parts_need_mut(ast: &Ast, parts: &[WordPart], top: bool) -> bool {
    let (mut unq, mut quo) = (false, false);
    for &p in parts {
        match p {
            WordPart::ArithExpand { .. }
            | WordPart::TildeExpand { .. }
            | WordPart::CommandSubst { .. }
            | WordPart::ProcessSubst { .. }
            | WordPart::BraceExpand(_) => return true,
            WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) => quo = true,
            WordPart::DoubleQuoted(inner) => {
                quo = true;
                if parts_need_mut(ast, &ast.parts[inner.range()], false) {
                    return true;
                }
            }
            WordPart::ParamExpand(idx) => {
                let pe = ast.param_expands[idx as usize];
                let name = ast.bytes(pe.parameter);
                if name.contains(&b'[') || pe.op.is_some() || (top && matches!(name, b"@" | b"*")) {
                    return true;
                }
                unq = true;
            }
            _ => {}
        }
    }
    top && unq && quo
}

pub(super) fn word_has_colon_tilde(ast: &Ast, word: WordId) -> bool {
    for &p in &ast.parts[ast.words[word.0 as usize].parts.range()] {
        if let WordPart::Literal(s) = p {
            let b = ast.bytes(s);
            if b.windows(2).any(|w| w == b":~") {
                return true;
            }
        }
    }
    false
}

pub(super) fn strip_key_quotes(raw: &[u8]) -> &[u8] {
    if raw.len() >= 2
        && ((raw[0] == b'\'' && raw[raw.len() - 1] == b'\'')
            || (raw[0] == b'"' && raw[raw.len() - 1] == b'"'))
    {
        &raw[1..raw.len() - 1]
    } else {
        raw
    }
}

impl Fiber {
    /// Words whose parameters read arrays or namerefs, or run under `set -u`, take the
    /// mutating L4 path as well.
    pub(super) fn needs_mut(&self, ast: &Ast, word: WordId) -> bool {
        self.parts_need_mut(ast, &ast.parts[ast.words[word.0 as usize].parts.range()])
    }

    pub(super) fn parts_need_mut(&self, ast: &Ast, parts: &[WordPart]) -> bool {
        if parts_need_mut(ast, parts, true) {
            return true;
        }
        let dynamic = |p: &WordPart| match *p {
            WordPart::ParamExpand(idx) => {
                let name = ast.bytes(ast.param_expands[idx as usize].parameter);
                self.opts.nounset
                    || super::vm::is_call_var(name)
                    || self.arrays.arrays.contains_key(name)
                    || self.arrays.has_attr(name, super::array::VarAttrs::NAMEREF)
            }
            _ => false,
        };
        // An unquoted value holding a glob character takes the globbing path.
        let globs = |p: &WordPart| match *p {
            WordPart::ParamExpand(idx) if !self.opts.noglob => {
                let name = ast.bytes(ast.param_expands[idx as usize].parameter);
                let value = match parse_u64(name) {
                    Some(n) if n >= 1 => self.positional_arg(n),
                    _ => self.env.get(name).map(|e| e.value.as_slice()),
                };
                value.is_some_and(|v| v.iter().any(|c| b"*?[".contains(c)))
            }
            _ => false,
        };
        // An unquoted glob pattern needs pathname expansion (`@(` only under `extglob`).
        let pattern = |p: &WordPart| match *p {
            WordPart::Glob { pattern } if !self.opts.noglob => {
                let meta: &[u8] = if self.shopt.extglob { b"*?[(" } else { b"*?[" };
                ast.bytes(pattern).iter().any(|c| meta.contains(c))
            }
            _ => false,
        };
        parts.iter().any(|p| match *p {
            WordPart::DoubleQuoted(inner) => ast.parts[inner.range()].iter().any(dynamic),
            _ => dynamic(p) || globs(p) || pattern(p),
        })
    }

    /// Expands a word into a single scalar `KBytes` (no field splitting), with optional
    /// colon-tilde and literal brace reconstruction for keyed array values.
    pub(crate) fn expand_word_l4(
        &mut self,
        ast: &Ast,
        word: WordId,
        colon_tilde: bool,
        brace_literal: bool,
    ) -> Result<KBytes, Fail> {
        self.eval_scalar(ast, Src::Word(word), colon_tilde, brace_literal)
    }

    pub(crate) fn expand_part_slice_l4(
        &mut self,
        ast: &Ast,
        parts: &[WordPart],
        colon_tilde: bool,
        brace_literal: bool,
    ) -> Result<KBytes, Fail> {
        self.eval_scalar(ast, Src::Parts(parts), colon_tilde, brace_literal)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn expand_one_part_l4(
        &mut self,
        ast: &Ast,
        part: WordPart,
        in_dq: bool,
        colon_tilde: bool,
        brace_literal: bool,
        at_tilde: &mut bool,
        out: &mut KBytes,
    ) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_STRING_LENGTH];
        match part {
            WordPart::Literal(s) => {
                let bytes = ast.bytes(s);
                if colon_tilde && !in_dq {
                    self.push_colon_tilde_text(bytes, at_tilde, out)?;
                } else {
                    out.try_extend_from_slice(bytes)?;
                    *at_tilde = false;
                }
            }
            WordPart::SingleQuoted(s)
            | WordPart::AnsiCQuoted(s)
            | WordPart::Escaped(s)
            | WordPart::Glob { pattern: s } => {
                out.try_extend_from_slice(ast.bytes(s))?;
                *at_tilde = false;
            }
            WordPart::DoubleQuoted(_) | WordPart::ParamExpand(_) => {
                *at_tilde = false;
                let val = self.eval_scalar(ast, Src::One(part, in_dq), false, brace_literal)?;
                out.try_extend_from_slice(&val)?;
            }
            WordPart::TildeExpand { user } => {
                *at_tilde = true;
                let u = user.map(|s| ast.bytes(s));
                if colon_tilde && !in_dq && u.is_some_and(|b| b.contains(&b':')) {
                    // In an assignment the tilde prefix ends at `:` (`y=~:~`): rescan as text.
                    let mut text = bytes_in(b"~", &self.scratch)?;
                    text.try_extend_from_slice(u.unwrap_or_default())?;
                    self.push_colon_tilde_text(&text, at_tilde, out)?;
                } else if !in_dq {
                    *at_tilde = false;
                    self.hit_coverage("bash:expansion:tilde")?;
                    expand_tilde_user(&self.env, u, out)?;
                } else {
                    *at_tilde = false;
                    out.try_push(b'~')?;
                    if let Some(ub) = u {
                        out.try_extend_from_slice(ub)?;
                    }
                }
            }
            WordPart::ArithExpand { expr, raw } => {
                *at_tilde = false;
                let res = self.eval_arith_expand(ast, expr, raw)?;
                out.try_extend_from_slice(&res)?;
            }
            WordPart::BraceExpand(span) => {
                *at_tilde = false;
                if brace_literal {
                    reconstruct_brace_literal(ast, span, &self.scratch, out)?;
                }
            }
            WordPart::CommandSubst { .. } | WordPart::ProcessSubst { .. } => {
                return Err(Fail::Unsupported("substitution: not supported in this context"));
            }
        }
        if utf16_len(out) > cap {
            return Err(Fail::StringLength);
        }
        Ok(())
    }

    /// Copies assignment text, expanding `~` / `~user` at the start and after every `:`.
    fn push_colon_tilde_text(&mut self, bytes: &[u8], at_tilde: &mut bool, out: &mut KBytes) -> Result<(), Fail> {
        let mut i = 0;
        while i < bytes.len() {
            if *at_tilde && bytes[i] == b'~' {
                let end = bytes[i + 1..].iter().position(|&b| b == b'/' || b == b':').map_or(bytes.len(), |p| i + 1 + p);
                self.hit_coverage("bash:expansion:tilde")?;
                expand_tilde_user(&self.env, (end > i + 1).then(|| &bytes[i + 1..end]), out)?;
                *at_tilde = false;
                i = end;
            } else {
                out.try_push(bytes[i])?;
                *at_tilde = bytes[i] == b':';
                i += 1;
            }
        }
        Ok(())
    }

    /// Expands a brace word into `out` and globs its fields; `false` waits on a host-mount
    /// listing, the fields and patterns parked in `slot` so the retry does not re-expand.
    pub(super) fn brace_job(&mut self, ast: &Ast, word: WordId, slot: &mut Option<(KVec<KBytes>, KVec<KBytes>)>, out: &mut KVec<KBytes>) -> Result<bool, Fail> {
        let len = out.len();
        let (mut fields, pats) = match slot.take() {
            Some(p) => p,
            None => {
                self.vm.glob_cache.clear();
                let (mut f, mut p) = (KVec::new_in(&self.live), KVec::new_in(&self.live));
                self.expand_brace_word_args(ast, word, len, &mut f, &mut p)?;
                (f, p)
            }
        };
        if pats.is_empty() {
            for f in fields.as_mut_slice() {
                out.try_push(core::mem::replace(f, KBytes::new_in(&self.live)))?;
            }
            return Ok(true);
        }
        for f in fields.iter() {
            out.try_push(bytes_in(f, &self.live)?)?;
        }
        let mark = self.vm.glob_ops;
        match self.glob_fields(out, len, &pats) {
            Err(Fail::GlobHost) => {
                self.vm.glob_ops = mark;
                out.truncate(len);
                *slot = Some((fields, pats));
                Ok(false)
            }
            r => r.map(|()| true),
        }
    }

    /// Expands a word containing `BraceExpand` into `out_args` (after `base` earlier fields),
    /// evaluating each branch independently (deferred side effects + post-brace tilde
    /// expansion); a globbing word pushes one pattern per field to `pats`.
    fn expand_brace_word_args(
        &mut self,
        ast: &Ast,
        word: WordId,
        base: usize,
        out_args: &mut KVec<KBytes>,
        pats: &mut KVec<KBytes>,
    ) -> Result<(), Fail> {
        let max_brace = self.shell.lim.vals[I_BRACE_RESULTS];
        let max_str = self.shell.lim.vals[I_STRING_LENGTH];
        let max_elems = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let work_cell = self.work.clone();
        let work_cap = self.shell.lim.vals[crate::limits::I_WORK_UNITS];
        let mut charge = |u: u64| -> Result<(), Fail> {
            let next = work_cell.get().checked_add(u).ok_or(Fail::Work)?;
            if next > work_cap {
                return Err(Fail::Work);
            }
            work_cell.set(next);
            Ok(())
        };
        let branches = expand_brace_word(ast, word, max_brace, max_str, &self.scratch, &mut charge)?;
        // Fields glob unless the word has a quoted part outside its braces (as the reference).
        let globbing = !self.opts.noglob
            && !ast.parts[ast.words[word.0 as usize].parts.range()].iter().any(|p| {
                matches!(p, WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) | WordPart::DoubleQuoted(_))
            });
        for branch in branches.iter() {
            let mut buf = KBytes::new_in(&self.live);
            let mut pat = KBytes::new_in(&self.live);
            let mut quoted = false;
            let mut has_quoted = false;
            let mut had_tilde_part = false;
            let mut unquoted_prefix_len = 0usize;
            let mut in_unquoted_prefix = true;
            let mut at_tilde = false;
            for (pi, piece) in branch.iter().enumerate() {
                let at = buf.len();
                match piece {
                    BracePiece::RangeText(bytes) => {
                        buf.try_extend_from_slice(bytes)?;
                        quoted = false;
                        if in_unquoted_prefix {
                            unquoted_prefix_len = buf.len();
                        }
                    }
                    BracePiece::Part(part) => {
                        match *part {
                            WordPart::SingleQuoted(_)
                            | WordPart::AnsiCQuoted(_)
                            | WordPart::DoubleQuoted(_)
                            | WordPart::Escaped(_) => {
                                has_quoted = true;
                                quoted = true;
                                in_unquoted_prefix = false;
                            }
                            WordPart::TildeExpand { .. } => {
                                if pi == 0 {
                                    had_tilde_part = true;
                                }
                                in_unquoted_prefix = false;
                            }
                            WordPart::Literal(_) | WordPart::Glob { .. } => quoted = false,
                            _ => {
                                in_unquoted_prefix = false;
                                quoted = false;
                            }
                        }
                        self.expand_one_part_l4(ast, *part, false, false, false, &mut at_tilde, &mut buf)?;
                        if in_unquoted_prefix {
                            unquoted_prefix_len = buf.len();
                        }
                    }
                }
                if globbing {
                    let new = &buf[at..];
                    if quoted { push_escaped(&mut pat, new, b"*?[]\\()|")? } else { pat.try_extend_from_slice(new)? }
                }
                if utf16_len(&buf) > max_str {
                    return Err(Fail::StringLength);
                }
            }
            if !had_tilde_part && unquoted_prefix_len > 0 && buf.first() == Some(&b'~') {
                let tail = buf.len() - unquoted_prefix_len;
                apply_post_brace_tilde(self, &mut buf, unquoted_prefix_len)?;
                let mut home = bytes_in(buf.get(..buf.len().saturating_sub(tail)).unwrap_or(&[]), &self.live)?;
                home.try_extend_from_slice(pat.get(unquoted_prefix_len..).unwrap_or(&[]))?;
                pat = home;
                if utf16_len(&buf) > max_str {
                    return Err(Fail::StringLength);
                }
            }
            if !buf.is_empty() || has_quoted {
                if (base + out_args.len()) as u64 >= max_elems {
                    return Err(Fail::Arguments);
                }
                out_args.try_push(buf)?;
                if globbing {
                    pats.try_push(pat)?;
                }
            }
        }
        Ok(())
    }

    /// Expands a single non-brace argument word through the mutating L4 path: parameter
    /// operators, arrays, arithmetic and tilde, then `IFS` splitting and quote removal.
    pub(crate) fn expand_arg_l4(
        &mut self,
        ast: &Ast,
        word: WordId,
        out_args: &mut KVec<KBytes>,
    ) -> Result<(), Fail> {
        self.expand_fields(ast, Src::Word(word), out_args)
    }
}
