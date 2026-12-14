//! `sed` script parser (spec L13 §5.2): commands, addresses, ranges and substitutions.
use super::{Addr, Cmd, Op, Point, Program, Sub, Translit};
use crate::cmd::support::utf8::next_char_len;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes, KVec, MemError};

const COMMAND_EXPECTED: &str = "command expected";
const CONTEXT_ADDRESS: &str = "expected context address";
const INVALID_COMMAND: &str = "invalid command: ";
const UNTERMINATED: &str = "invalid command: unterminated substitution pattern";
const UNKNOWN_BRACE: &str = "unknown command: '}'";
const UNMATCHED_BRACE: &str = "unmatched brace in grouped commands";
const NUMERIC_RANGE: &str = "numeric argument out of range";
const UNEQUAL_SETS: &str = "transliteration sets must have same length";
const EXTRA_TRANSFORM: &str = "invalid command: extra text at the end of a transform command";
const UNTERMINATED_SET: &str = "invalid command: unterminated transliteration ";
const UNDEFINED_LABEL: &str = "undefined label '";
const SANDBOX_E: &str = "e command (shell execution) is not supported in sandboxed environment";

/// A diagnostic of §5.2: a fixed text, the offending bytes and an optional closing text.
pub(crate) struct Diag {
    pub(crate) text: &'static str,
    pub(crate) arg: KBytes,
    pub(crate) suffix: &'static str,
}

pub(crate) enum ParseFail {
    Diag(Diag),
    /// More script tokens than `maxArrayElements` allows; the caller makes it fatal.
    Tokens,
    Mem(MemError),
    /// The script scan, its tokens or a pattern comparison ran out of work (§4.3.1).
    Work,
}

/// Parses one script into `prog`. `max_tokens` bounds commands, addresses, `{`, `}` and separators.
pub(crate) fn run(
    s: &[u8],
    b: &Budget,
    max_tokens: u64,
    work: &mut impl FnMut(u64) -> Result<(), Fail>,
    prog: &mut Program,
) -> Result<(), ParseFail> {
    let parser = Parser {
        s,
        pos: 0,
        b,
        work,
        tokens: 0,
        max: max_tokens,
        open: KVec::new_in(b),
        labels: KVec::new_in(b),
        branch_at: KVec::new_in(b),
        branch_label: KVec::new_in(b),
        prog,
    };
    parser.run()
}

struct Parser<'a, W: FnMut(u64) -> Result<(), Fail>> {
    s: &'a [u8],
    pos: usize,
    b: &'a Budget,
    work: &'a mut W,
    tokens: u64,
    max: u64,
    /// Indices of the open `{` commands.
    open: KVec<u32>,
    /// `:label` definitions in script order; the first one wins (§5.2). Each entry is the range
    /// of the name in the program arena, then the command index it starts at.
    labels: KVec<(u32, u32, u32)>,
    /// `b`, `t` and `T` waiting for label resolution: their command index, then the range of
    /// their label name (empty for the end of the script).
    branch_at: KVec<u32>,
    branch_label: KVec<(u32, u32)>,
    prog: &'a mut Program,
}

impl<W: FnMut(u64) -> Result<(), Fail>> Parser<'_, W> {
    /// The command loop: it stays out of its caller so the parser is not inlined whole (`R6`).
    fn run(mut self) -> Result<(), ParseFail> {
        // One work unit per scanned byte chunk, charged once for the whole script (§4.3.1).
        self.charge((self.s.len() as u64).div_ceil(BYTE_CHUNK as u64))?;
        loop {
            self.blanks();
            let Some(&c) = self.s.get(self.pos) else { break };
            match c {
                b'\n' | b';' => {
                    self.pos += 1;
                    self.token()?;
                    continue;
                }
                b'#' => {
                    while self.s.get(self.pos).is_some_and(|&d| d != b'\n') {
                        self.pos += 1;
                    }
                    continue;
                }
                _ => {}
            }
            let addr = self.addr()?;
            self.blanks();
            let mut negate = false;
            if self.s.get(self.pos) == Some(&b'!') {
                negate = true;
                self.pos += 1;
                self.blanks();
                if self.s.get(self.pos) == Some(&b'!') {
                    return Err(self.diag(COMMAND_EXPECTED, b""));
                }
            }
            self.blanks();
            let Some(&letter) = self.s.get(self.pos) else {
                return Err(self.diag(COMMAND_EXPECTED, b""));
            };
            self.command(addr, negate, letter)?;
        }
        if !self.open.is_empty() {
            return Err(self.diag(UNMATCHED_BRACE, b""));
        }
        self.resolve()?;
        Ok(())
    }

    fn blanks(&mut self) {
        while self.s.get(self.pos).is_some_and(|&c| c == b' ' || c == b'\t') {
            self.pos += 1;
        }
    }

    fn token(&mut self) -> Result<(), ParseFail> {
        self.tokens = self.tokens.saturating_add(1);
        if self.tokens > self.max {
            return Err(ParseFail::Tokens);
        }
        self.charge(1)
    }

    /// One unit of parser work reached the work budget (§4.3.1).
    fn charge(&mut self, units: u64) -> Result<(), ParseFail> {
        let work = &mut *self.work;
        work(units).map_err(|_| ParseFail::Work)
    }

    fn diag(&self, text: &'static str, arg: &[u8]) -> ParseFail {
        self.diag_quoted(text, arg, "")
    }

    fn diag_quoted(&self, text: &'static str, arg: &[u8], suffix: &'static str) -> ParseFail {
        let mut bytes = KBytes::new_in(self.b);
        if bytes.try_extend_from_slice(arg).is_err() {
            return ParseFail::Mem(MemError::Ceiling);
        }
        ParseFail::Diag(Diag { text, arg: bytes, suffix })
    }

    #[inline(never)]
    fn command(&mut self, addr: Addr, negate: bool, letter: u8) -> Result<(), ParseFail> {
        match letter {
            b's' => self.subst(addr, negate),
            b'y' => self.translit(addr, negate),
            b'a' | b'i' | b'c' => self.text(addr, negate, letter),
            b'b' | b't' | b'T' => self.branch(addr, negate, letter),
            b':' => self.label(addr, negate),
            b'p' => self.simple(addr, negate, Op::Print),
            b'P' => self.simple(addr, negate, Op::PrintFirst),
            b'd' => self.simple(addr, negate, Op::Delete),
            b'D' => self.simple(addr, negate, Op::DeleteFirst),
            b'q' | b'Q' => self.simple(addr, negate, Op::Quit { silent: letter == b'Q' }),
            b'x' => self.simple(addr, negate, Op::Exchange),
            b'h' => self.simple(addr, negate, Op::HoldSet),
            b'H' => self.simple(addr, negate, Op::HoldAppend),
            b'g' => self.simple(addr, negate, Op::GetSet),
            b'G' => self.simple(addr, negate, Op::GetAppend),
            b'n' => self.simple(addr, negate, Op::Next),
            b'N' => self.simple(addr, negate, Op::NextAppend),
            b'z' => self.simple(addr, negate, Op::Zap),
            b'=' => self.simple(addr, negate, Op::Number),
            b'l' => self.simple(addr, negate, Op::List),
            b'F' => self.simple(addr, negate, Op::PrintFile),
            b'v' => self.version(addr, negate),
            b'r' | b'R' | b'w' | b'W' => self.file_cmd(addr, negate, letter),
            b'e' => Err(self.diag(SANDBOX_E, b"")),
            b'{' => self.group(addr, negate, true),
            b'}' => self.group(addr, negate, false),
            _ => {
                let rest = self.s.get(self.pos..).unwrap_or(b"");
                let len = next_char_len(rest);
                let arg = rest.get(..len).unwrap_or(rest);
                Err(self.diag(INVALID_COMMAND, arg))
            }
        }
    }

    /// `{` opens a group whose end is patched by `}`, the only unmatched-brace diagnostic (§5.2).
    #[inline(never)]
    fn group(&mut self, addr: Addr, negate: bool, open: bool) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        if open {
            let index = self.prog.cmds.len() as u32;
            self.push(addr, negate, Op::Group { end: 0 })?;
            return self.open.try_push(index).map_err(ParseFail::Mem);
        }
        let Some(index) = self.open.pop() else {
            return Err(self.diag(UNKNOWN_BRACE, b""));
        };
        let end = self.prog.cmds.len();
        if let Some(cmd) = self.prog.cmds.get_mut(index as usize) {
            if let Op::Group { end: slot } = &mut cmd.op {
                *slot = end;
            }
        }
        Ok(())
    }

    fn simple(&mut self, addr: Addr, negate: bool, op: Op) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        self.push(addr, negate, op)
    }

    /// `v [V]`: the rest of the command is its version text, ignored (§5.2).
    fn version(&mut self, addr: Addr, negate: bool) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        while self.s.get(self.pos).is_some_and(|&c| c != b';' && c != b'\n') {
            self.pos += 1;
        }
        self.push(addr, negate, Op::Version)
    }

    /// `r`, `R`, `w`, `W`: the name is the rest of the line, blanks trimmed; an empty name is a
    /// no-op, which `u32::MAX` records (§5.2).
    fn file_cmd(&mut self, addr: Addr, negate: bool, letter: u8) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        let name = self.name()?;
        let file = if name.is_empty() { u32::MAX } else { self.file(name)? };
        let op = match letter {
            b'r' => Op::ReadFile { file, all: true },
            b'R' => Op::ReadFile { file, all: false },
            b'w' => Op::WriteFile { file, first: false },
            _ => Op::WriteFile { file, first: true },
        };
        self.push(addr, negate, op)
    }

    /// Bytes up to `;` or the end of the line, with the leading command blanks and the trailing
    /// blanks of the name removed.
    fn name(&mut self) -> Result<KBytes, ParseFail> {
        let mut out = KBytes::new_in(self.b);
        self.blanks();
        while let Some(&c) = self.s.get(self.pos) {
            if c == b';' || c == b'\n' {
                break;
            }
            out.try_push(c).map_err(ParseFail::Mem)?;
            self.pos += 1;
        }
        while out.last().is_some_and(|&c| c == b' ' || c == b'\t') {
            out.truncate(out.len().saturating_sub(1));
        }
        Ok(out)
    }

    /// Index of `name` in the file table, deduplicated by spelling (§4.2).
    fn file(&mut self, name: KBytes) -> Result<u32, ParseFail> {
        let work = &mut *self.work;
        for (i, known) in self.prog.files.iter().enumerate() {
            work(1).map_err(|_| ParseFail::Work)?;
            if known.as_slice() == name.as_slice() {
                return Ok(i as u32);
            }
        }
        let index = self.prog.files.len() as u32;
        self.prog.files.try_push(name).map_err(ParseFail::Mem)?;
        Ok(index)
    }

    fn push(&mut self, addr: Addr, negate: bool, op: Op) -> Result<(), ParseFail> {
        let slot = if stateful(addr) {
            let slot = self.prog.slots as u32;
            self.prog.slots = self.prog.slots.saturating_add(1);
            slot
        } else {
            u32::MAX
        };
        self.prog.cmds.try_push(Cmd { addr, negate, slot, op }).map_err(ParseFail::Mem)
    }

    fn addr(&mut self) -> Result<Addr, ParseFail> {
        let empty = Addr { first: Point::None, second: Point::None };
        let Some(first) = self.point(false)? else { return Ok(empty) };
        self.token()?;
        self.blanks();
        if self.s.get(self.pos) != Some(&b',') {
            // A lone address `0` is no address: every line.
            let first = if first == Point::Line(0) { Point::None } else { first };
            return Ok(Addr { first, second: Point::None });
        }
        self.pos += 1;
        self.blanks();
        let Some(second) = self.point(true)? else {
            return Err(self.diag(CONTEXT_ADDRESS, b""));
        };
        Ok(Addr { first, second })
    }

    fn point(&mut self, is_end: bool) -> Result<Option<Point>, ParseFail> {
        let Some(&c) = self.s.get(self.pos) else { return Ok(None) };
        match c {
            b'0'..=b'9' => {
                let n = self.number()?;
                if self.s.get(self.pos) != Some(&b'~') {
                    return Ok(Some(Point::Line(n)));
                }
                self.pos += 1;
                Ok(Some(Point::Step(n, self.number()?)))
            }
            b'$' => {
                self.pos += 1;
                Ok(Some(Point::Last))
            }
            b'/' => {
                self.pos += 1;
                let Some(pat) = self.until(b'/', true)? else {
                    return Ok(Some(Point::Re(u32::MAX)));
                };
                Ok(Some(Point::Re(self.pattern(pat, false)?)))
            }
            b'+' if is_end => {
                self.pos += 1;
                Ok(Some(Point::Plus(self.number()?)))
            }
            _ => Ok(None),
        }
    }

    fn number(&mut self) -> Result<u64, ParseFail> {
        let mut value: u64 = 0;
        while let Some(&c) = self.s.get(self.pos) {
            if !c.is_ascii_digit() {
                break;
            }
            value = value
                .checked_mul(10)
                .and_then(|v| v.checked_add(u64::from(c - b'0')))
                .ok_or_else(|| self.diag(NUMERIC_RANGE, b""))?;
            self.pos += 1;
        }
        Ok(value)
    }

    /// Bytes up to the first unescaped `delim`, `None` when the script ends first. `\<delim>` is a
    /// literal `delim`, and with `brackets` a `delim` inside a bracket expression is not a delimiter.
    /// A failed allocation is `Mem`, never a missing delimiter.
    fn until(&mut self, delim: u8, brackets: bool) -> Result<Option<KBytes>, ParseFail> {
        let mut out = KBytes::new_in(self.b);
        let mut class = false;
        let mut leading = false;
        loop {
            let Some(&c) = self.s.get(self.pos) else { return Ok(None) };
            self.pos += 1;
            if c == b'\\' {
                let Some(&next) = self.s.get(self.pos) else { return Ok(None) };
                self.pos += 1;
                if next == delim && !class {
                    out.try_push(delim).map_err(ParseFail::Mem)?;
                } else {
                    out.try_push(b'\\').map_err(ParseFail::Mem)?;
                    out.try_push(next).map_err(ParseFail::Mem)?;
                }
                continue;
            }
            if c == delim && !class {
                return Ok(Some(out));
            }
            if brackets {
                if class {
                    if c == b']' && !leading {
                        class = false;
                    }
                    leading = false;
                } else if c == b'[' {
                    class = true;
                    leading = true;
                }
            }
            out.try_push(c).map_err(ParseFail::Mem)?;
        }
    }

    /// A replacement: `\\` collapses to `\` before the escapes of §5.2 are expanded, so `\\n` is a
    /// backslash then `n` while `\n` is a newline. The bytes land in the program arena and the
    /// returned range is what the command keeps.
    fn replacement(&mut self, delim: u8) -> Result<Option<(u32, u32)>, ParseFail> {
        let Some(rep) = self.until(delim, false)? else { return Ok(None) };
        let start = self.mark();
        let mut i = 0;
        while let Some(&c) = rep.get(i) {
            self.prog.text.try_push(c).map_err(ParseFail::Mem)?;
            i += if c == b'\\' && rep.get(i + 1) == Some(&b'\\') { 2 } else { 1 };
        }
        Ok(Some(self.done(start)))
    }

    /// The position the next arena bytes land at, and the range they form once written.
    fn mark(&self) -> u32 {
        self.prog.text.len() as u32
    }

    fn done(&self, start: u32) -> (u32, u32) {
        (start, (self.prog.text.len() as u32).saturating_sub(start))
    }

    /// Index of `pat` in the pattern table, deduplicated, `u32::MAX` for the empty regex. Each
    /// comparison is parser work (§4.3.1).
    fn pattern(&mut self, pat: KBytes, icase: bool) -> Result<u32, ParseFail> {
        if pat.is_empty() {
            self.prog.needs_empty = true;
            return Ok(u32::MAX);
        }
        let work = &mut *self.work;
        for (i, known) in self.prog.pats.iter().enumerate() {
            work(1).map_err(|_| ParseFail::Work)?;
            let known_icase = self.prog.icase.get(i).copied().unwrap_or(false);
            if known.as_slice() == pat.as_slice() && known_icase == icase {
                return Ok(i as u32);
            }
        }
        let index = self.prog.pats.len() as u32;
        self.prog.pats.try_push(pat).map_err(ParseFail::Mem)?;
        self.prog.icase.try_push(icase).map_err(ParseFail::Mem)?;
        Ok(index)
    }

    #[inline(never)]
    fn subst(&mut self, addr: Addr, negate: bool) -> Result<(), ParseFail> {
        self.pos += 1;
        let Some(&delim) = self.s.get(self.pos) else {
            return Err(self.diag(INVALID_COMMAND, b"s"));
        };
        if matches!(delim, b'\\' | b'\n' | b' ' | b'\t') {
            return Err(self.diag(INVALID_COMMAND, b"s"));
        }
        self.pos += 1;
        let Some(pat) = self.until(delim, true)? else {
            return Err(self.diag(UNTERMINATED, b""));
        };
        let Some(rep) = self.replacement(delim)? else {
            return Err(self.diag(UNTERMINATED, b""));
        };
        let (mut global, mut print, mut nth, mut icase, mut write) = (false, false, None, false, u32::MAX);
        loop {
            let Some(&flag) = self.s.get(self.pos) else { break };
            match flag {
                b'g' => global = true,
                b'p' => print = true,
                b'i' | b'I' => icase = true,
                b'w' => {
                    self.pos += 1;
                    let name = self.name()?;
                    write = if name.is_empty() { u32::MAX } else { self.file(name)? };
                    break;
                }
                b'0'..=b'9' => {
                    // `0` selects nothing, like an absent ordinal.
                    let n = self.number()?;
                    nth = (n != 0).then_some(n);
                    continue;
                }
                _ => break,
            }
            self.pos += 1;
        }
        let re = self.pattern(pat, icase)?;
        self.token()?;
        self.push(addr, negate, Op::Sub(Sub { re, rep, global, nth, print, write }))
    }

    /// `y`: both sets are read with the escapes of §5.2, then compared as character counts.
    #[inline(never)]
    fn translit(&mut self, addr: Addr, negate: bool) -> Result<(), ParseFail> {
        self.pos += 1;
        let Some(&delim) = self.s.get(self.pos) else {
            return Err(self.diag(INVALID_COMMAND, b"y"));
        };
        if matches!(delim, b'\\' | b'\n' | b' ' | b'\t') {
            return Err(self.diag(INVALID_COMMAND, b"y"));
        }
        self.pos += 1;
        let Some(from) = self.escaped(delim)? else {
            return Err(self.diag(UNTERMINATED_SET, b"source"));
        };
        let Some(to) = self.escaped(delim)? else {
            return Err(self.diag(UNTERMINATED_SET, b"dest"));
        };
        if let Some(&next) = self.s.get(self.pos) {
            if !matches!(next, b' ' | b'\t' | b';' | b'\n' | b'}') {
                return Err(self.diag(EXTRA_TRANSFORM, b""));
            }
        }
        if chars(self.prog.slice(from)) != chars(self.prog.slice(to)) {
            return Err(self.diag(UNEQUAL_SETS, b""));
        }
        self.token()?;
        self.push(addr, negate, Op::Translit(Translit { from, to }))
    }

    /// One `y` set: `\\`, `\n`, `\t` and `\<delim>` are escapes, anything else is literal.
    /// A failed allocation is `Mem`, never a missing delimiter.
    fn escaped(&mut self, delim: u8) -> Result<Option<(u32, u32)>, ParseFail> {
        let start = self.mark();
        loop {
            let Some(&c) = self.s.get(self.pos) else { return Ok(None) };
            self.pos += 1;
            if c == b'\\' {
                let Some(&next) = self.s.get(self.pos) else { return Ok(None) };
                self.pos += 1;
                let byte = match next {
                    b'n' => b'\n',
                    b't' => b'\t',
                    other => other,
                };
                self.prog.text.try_push(byte).map_err(ParseFail::Mem)?;
                continue;
            }
            if c == delim {
                return Ok(Some(self.done(start)));
            }
            self.prog.text.try_push(c).map_err(ParseFail::Mem)?;
        }
    }

    /// `a`, `i`, `c`: the three text forms of §5.2, with the escapes of the text applied here.
    #[inline(never)]
    fn text(&mut self, addr: Addr, negate: bool, letter: u8) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        if self.s.get(self.pos) == Some(&b'\\') {
            match self.s.get(self.pos + 1) {
                // `a\<newline>text`: the text starts on the next line.
                Some(&b'\n') => self.pos += 2,
                // `a\ text`: the backslash is a separator, the blanks are kept.
                Some(&b' ') | Some(&b'\t') => self.pos += 1,
                // `a\text` and a trailing `a\`: the backslash starts the text.
                _ => {}
            }
        } else {
            self.blanks();
        }
        let range = self.text_body()?;
        let op = match letter {
            b'a' => Op::Append(range),
            b'i' => Op::Insert(range),
            _ => Op::Change(range),
        };
        self.push(addr, negate, op)
    }

    /// Text up to a newline not escaped by `\`; `;` and `}` are text (§5.2).
    #[inline(never)]
    fn text_body(&mut self) -> Result<(u32, u32), ParseFail> {
        let start = self.mark();
        loop {
            let Some(&c) = self.s.get(self.pos) else { break };
            self.pos += 1;
            if c == b'\n' {
                break;
            }
            if c != b'\\' {
                self.prog.text.try_push(c).map_err(ParseFail::Mem)?;
                continue;
            }
            let Some(&next) = self.s.get(self.pos) else {
                self.prog.text.try_push(b'\\').map_err(ParseFail::Mem)?;
                break;
            };
            self.pos += 1;
            match next {
                b'\n' | b'n' => self.prog.text.try_push(b'\n').map_err(ParseFail::Mem)?,
                b't' => self.prog.text.try_push(b'\t').map_err(ParseFail::Mem)?,
                // `\\` is one backslash (`P-L13-8`); any other escape stays as written.
                b'\\' => self.prog.text.try_push(b'\\').map_err(ParseFail::Mem)?,
                other => {
                    self.prog.text.try_push(b'\\').map_err(ParseFail::Mem)?;
                    self.prog.text.try_push(other).map_err(ParseFail::Mem)?;
                }
            }
        }
        Ok(self.done(start))
    }

    /// `:label`: registered on first definition, the label ends at a blank, `;`, `}` or newline.
    #[inline(never)]
    fn label(&mut self, addr: Addr, negate: bool) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        let (at, len) = self.label_name()?;
        let index = self.prog.cmds.len() as u32;
        let mut known = false;
        for k in 0..self.labels.len() {
            self.charge(1)?;
            let Some(&(known_at, known_len, _)) = self.labels.get(k) else { break };
            if self.prog.slice((known_at, known_len)) == self.prog.slice((at, len)) {
                known = true;
                break;
            }
        }
        if !known {
            self.labels.try_push((at, len, index)).map_err(ParseFail::Mem)?;
        }
        self.push(addr, negate, Op::Label)
    }

    /// `b`, `t`, `T`: the target is resolved once every label is known (§4.2).
    #[inline(never)]
    fn branch(&mut self, addr: Addr, negate: bool, letter: u8) -> Result<(), ParseFail> {
        self.pos += 1;
        self.token()?;
        let name = self.label_name()?;
        let op = match letter {
            b'b' => Op::Branch { target: 0 },
            b't' => Op::BranchSubst { target: 0 },
            _ => Op::BranchNoSubst { target: 0 },
        };
        let index = self.prog.cmds.len() as u32;
        self.push(addr, negate, op)?;
        self.branch_at.try_push(index).map_err(ParseFail::Mem)?;
        self.branch_label.try_push(name).map_err(ParseFail::Mem)
    }

    fn label_name(&mut self) -> Result<(u32, u32), ParseFail> {
        self.blanks();
        let start = self.mark();
        while let Some(&c) = self.s.get(self.pos) {
            if matches!(c, b' ' | b'\t' | b';' | b'\n' | b'}') {
                break;
            }
            self.prog.text.try_push(c).map_err(ParseFail::Mem)?;
            self.pos += 1;
        }
        Ok(self.done(start))
    }

    /// Fills the target of each branch: a label, or the end of the script when there is none.
    fn resolve(&mut self) -> Result<(), ParseFail> {
        let end = self.prog.cmds.len();
        let mut i = 0;
        while i < self.branch_at.len() {
            let Some(&index) = self.branch_at.get(i) else { break };
            let Some(&name) = self.branch_label.get(i) else { break };
            i += 1;
            let target = if name.1 == 0 {
                end
            } else {
                let mut found = None;
                for k in 0..self.labels.len() {
                    self.charge(1)?;
                    let Some(&(at, len, known)) = self.labels.get(k) else { break };
                    if self.prog.slice((at, len)) == self.prog.slice(name) {
                        found = Some(known as usize);
                        break;
                    }
                }
                match found {
                    Some(at) => at,
                    None => return Err(self.diag_quoted(UNDEFINED_LABEL, self.prog.slice(name), "'")),
                }
            };
            if let Some(cmd) = self.prog.cmds.get_mut(index as usize) {
                match &mut cmd.op {
                    Op::Branch { target: slot }
                    | Op::BranchSubst { target: slot }
                    | Op::BranchNoSubst { target: slot } => *slot = target,
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

/// Number of UTF-8 characters in a `y` set.
fn chars(s: &[u8]) -> u64 {
    let mut n: u64 = 0;
    let mut rest = s;
    while let Some(&first) = rest.first() {
        let len = if first < 0x80 { 1 } else { next_char_len(rest) };
        rest = rest.get(len..).unwrap_or(b"");
        n = n.saturating_add(1);
    }
    n
}

/// True when the address keeps a slot: a second point and not the stateless interval form.
fn stateful(addr: Addr) -> bool {
    !matches!(
        (addr.first, addr.second),
        (Point::None, _) | (_, Point::None) | (Point::Line(_) | Point::Step(_, _), Point::Line(_))
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mem::LimitId;

    /// A failed allocation is `Mem`, never the unterminated-pattern diagnostic of §5.2.
    /// The ceiling stays at the suite-wide 1 GiB: it is global, so a small one aborts a parallel run.
    #[test]
    fn allocation_failure_is_memory() {
        crate::mem::testing::reset(1 << 30);
        let mut work = |_: u64| -> Result<(), Fail> { Ok(()) };
        let roomy = Budget::root(LimitId::HEADROOM, 1 << 16).ok().unwrap();
        let mut prog = Program::empty(&roomy);
        assert!(matches!(run(b"s/a/b/", &roomy, 64, &mut work, &mut prog), Ok(_)));
        let cramped = Budget::root(LimitId::HEADROOM, 0).ok().unwrap();
        let mut prog = Program::empty(&cramped);
        assert!(matches!(run(b"s/a/b/", &cramped, 64, &mut work, &mut prog), Err(ParseFail::Mem(_))));
    }
}
