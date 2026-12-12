//! `sed` script parser (spec L13 §5.2): commands, addresses, ranges and substitutions.
use super::{Addr, Cmd, Op, Point, Program, Sub};
use crate::mem::{Budget, KBytes, KVec, MemError};

const COMMAND_EXPECTED: &str = "command expected";
const CONTEXT_ADDRESS: &str = "expected context address";
const INVALID_COMMAND: &str = "invalid command: ";
const UNTERMINATED: &str = "invalid command: unterminated substitution pattern";
const UNKNOWN_BRACE: &str = "unknown command: '}'";
const UNMATCHED_BRACE: &str = "unmatched brace in grouped commands";
const NUMERIC_RANGE: &str = "numeric argument out of range";

/// A diagnostic of §5.2: a fixed text followed by the offending bytes.
pub(crate) struct Diag {
    pub(crate) text: &'static str,
    pub(crate) arg: KBytes,
}

pub(crate) enum ParseFail {
    Diag(Diag),
    /// More script tokens than `maxArrayElements` allows; the caller makes it fatal.
    Tokens,
    Mem(MemError),
}

/// Parses one script. `max_tokens` bounds commands, addresses, `{`, `}` and separators.
pub(crate) fn run(s: &[u8], b: &Budget, max_tokens: u64) -> Result<Program, ParseFail> {
    let parser = Parser {
        s,
        pos: 0,
        b,
        tokens: 0,
        max: max_tokens,
        open: KVec::new_in(b),
        prog: Program {
            cmds: KVec::new_in(b),
            pats: KVec::new_in(b),
            icase: KVec::new_in(b),
            slots: 0,
            needs_empty: false,
            quiet: false,
        },
    };
    parser.run()
}

struct Parser<'a> {
    s: &'a [u8],
    pos: usize,
    b: &'a Budget,
    tokens: u64,
    max: u64,
    /// Indices of the open `{` commands.
    open: KVec<u32>,
    prog: Program,
}

impl Parser<'_> {
    fn run(mut self) -> Result<Program, ParseFail> {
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
        Ok(self.prog)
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
        Ok(())
    }

    fn diag(&self, text: &'static str, arg: &[u8]) -> ParseFail {
        let mut bytes = KBytes::new_in(self.b);
        if bytes.try_extend_from_slice(arg).is_err() {
            return ParseFail::Mem(MemError::Ceiling);
        }
        ParseFail::Diag(Diag { text, arg: bytes })
    }
