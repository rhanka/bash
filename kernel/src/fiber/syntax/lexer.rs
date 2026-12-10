//! Full bash lexer with line:col tracking, disambiguation, ANSI-C quoting, and heredoc bodies.
use super::ast::{Pos, Span};
use super::{ident_byte, ident_start, identifier, Error, DEPTH_CAP, TOKEN_CAP};
use crate::mem::{Budget, KBytes, KVec, MemError};

type LRes<T = ()> = Result<T, ()>;

/// The 16 reserved words the lexer classifies by name (hoisted for `compgen -k`, spec 4.5).
pub(crate) const KW_TOKS: &[u8] = b"if\0then\0else\0elif\0fi\0for\0while\0until\0do\0done\0case\0in\0esac\0function\0time\0}";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Eof,
    Newline,
    Semicolon,
    Amp,
    Pipe,
    PipeAmp,
    AndAnd,
    OrOr,
    Bang,
    LParen,
    RParen,
    LBrace,
    RBrace,
    DBrackStart,
    DBrackEnd,
    DParenStart,
    DParenEnd,
    // Reserved words
    If,
    Then,
    Else,
    Elif,
    Fi,
    For,
    While,
    Until,
    Do,
    Done,
    Case,
    In,
    Esac,
    Function,
    Time,
    // Case terminators
    DSemi,
    SemiAnd,
    SemiSemiAnd,
    // Redirections
    Less,
    Great,
    DLess,
    DGreat,
    LessAnd,
    GreatAnd,
    LessGreat,
    DLessDash,
    Clobber,
    TLess,
    AndGreat,
    AndDGreat,
    // Words & special tokens
    FdVariable,
    AssignmentWord,
    Number,
    Name,
    Word,
    HeredocContent,
}

const TOKEN_NAMES: &str = "EOF\0NEWLINE\0SEMICOLON\0AMP\0PIPE\0PIPE_AMP\0AND_AND\0OR_OR\0BANG\0\
LPAREN\0RPAREN\0LBRACE\0RBRACE\0DBRACK_START\0DBRACK_END\0DPAREN_START\0DPAREN_END\0\
IF\0THEN\0ELSE\0ELIF\0FI\0FOR\0WHILE\0UNTIL\0DO\0DONE\0CASE\0IN\0ESAC\0FUNCTION\0TIME\0\
DSEMI\0SEMI_AND\0SEMI_SEMI_AND\0\
LESS\0GREAT\0DLESS\0DGREAT\0LESSAND\0GREATAND\0LESSGREAT\0DLESSDASH\0CLOBBER\0TLESS\0AND_GREAT\0AND_DGREAT\0\
FD_VARIABLE\0ASSIGNMENT_WORD\0NUMBER\0NAME\0WORD\0HEREDOC_CONTENT";

impl TokenKind {
    pub fn display_name(self) -> &'static str {
        TOKEN_NAMES.split('\0').nth(self as usize).unwrap_or("")
    }

    #[inline]
    pub const fn bit(self) -> u64 {
        1u64 << (self as u32)
    }

    #[inline]
    pub const fn in_mask(self, mask: u64) -> bool {
        (mask & self.bit()) != 0
    }

    #[inline]
    pub const fn is_redir_op(self) -> bool {
        const MASK: u64 = TokenKind::Less.bit()
            | TokenKind::Great.bit()
            | TokenKind::DLess.bit()
            | TokenKind::DGreat.bit()
            | TokenKind::LessAnd.bit()
            | TokenKind::GreatAnd.bit()
            | TokenKind::LessGreat.bit()
            | TokenKind::DLessDash.bit()
            | TokenKind::Clobber.bit()
            | TokenKind::TLess.bit()
            | TokenKind::AndGreat.bit()
            | TokenKind::AndDGreat.bit();
        self.in_mask(MASK)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Token {
    pub kind: TokenKind,
    /// Span into `LexOutput::bytes`.
    pub text: Span,
    /// Start byte offset in original source.
    pub src_start: u32,
    /// End byte offset in original source.
    pub src_end: u32,
    /// 1-based line and UTF-16 column of token start.
    pub pos: Pos,
    /// True if any quoting/escaping appeared in the word (or heredoc was quoted).
    pub quoted: bool,
    /// Peak local scanner depth for this token during analysis.
    pub lexical_depth: u8,
}

pub struct LexOutput {
    inline: [Token; 4],
    inline_len: usize,
    heap: KVec<Token>,
    pub bytes: KVec<u8>,
    pub eof_pos: Pos,
    pub src_len: u32,
}

impl LexOutput {
    pub fn empty(budget: &Budget) -> Self {
        Self {
            inline: [EMPTY_TOKEN; 4],
            inline_len: 0,
            heap: KVec::new_in(budget),
            bytes: KVec::new_in(budget),
            eof_pos: Pos { line: 1, col: 1 },
            src_len: 0,
        }
    }

    pub fn len(&self) -> usize {
        if self.heap.is_empty() {
            self.inline_len
        } else {
            self.heap.len()
        }
    }

    pub fn get(&self, idx: usize) -> Option<&Token> {
        if self.heap.is_empty() {
            if idx < self.inline_len { self.inline.get(idx) } else { None }
        } else {
            self.heap.get(idx)
        }
    }

    pub fn at(&self, idx: usize) -> Token {
        self.get(idx).copied().unwrap_or(EMPTY_TOKEN)
    }
}

const EMPTY_TOKEN: Token = Token {
    kind: TokenKind::Eof,
    text: Span::empty(),
    src_start: 0,
    src_end: 0,
    pos: Pos { line: 1, col: 1 },
    quoted: false,
    lexical_depth: 0,
};

struct PendingHeredoc {
    delim: Span, // into `bytes`
    strip_tabs: bool,
    quoted: bool,
}

pub fn lex<'a>(
    src: &'a [u8],
    max_heredoc_size: u64,
    budget: &'a Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
    depth_cap: u32,
) -> Result<LexOutput, Error> {
    let mut lx = Lexer {
        src,
        at: 0,
        line: 1,
        col: 1,
        count: 0,
        inline: [EMPTY_TOKEN; 4],
        inline_len: 0,
        tokens: KVec::new_in(budget),
        bytes: KVec::new_in(budget),
        pending_heredocs: KVec::new_in(budget),
        max_heredoc_size,
        budget,
        work,
        cond_depth: 0,
        dparen_active: false,
        dparen_inner_depth: 0,
        last_kind: None,
        expect_cmd: true,
        after_fn_name: false,
        after_coproc: false,
        depth: 0,
        depth_cap,
        lexical_depth: 0,
        next_checkpoint: 0,
        rparen_stats: None,
        rparens_seen: 0,
        dparen_fail_until: 0,
        rbracket_stats: None,
        rbrackets_seen: 0,
        err: None,
    };
    if lx.run().is_err() {
        return Err(lx.err.take().unwrap_or(Error::Work));
    }
    let total_tokens = lx.count + 1; // include synthetic EOF token per spec §6.1.2
    if total_tokens > TOKEN_CAP {
        if depth_cap < DEPTH_CAP { return Err(Error::Work); }
        return Err(err_token_cap(budget, total_tokens));
    }
    Ok(LexOutput {
        inline: lx.inline,
        inline_len: lx.inline_len,
        heap: lx.tokens,
        bytes: lx.bytes,
        eof_pos: Pos {
            line: lx.line,
            col: lx.col,
        },
        src_len: src.len() as u32,
    })
}

struct Lexer<'a, 'w> {
    src: &'a [u8],
    at: usize,
    line: u32,
    col: u32,
    count: usize,
    inline: [Token; 4],
    inline_len: usize,
    tokens: KVec<Token>,
    bytes: KVec<u8>,
    pending_heredocs: KVec<PendingHeredoc>,
    max_heredoc_size: u64,
    budget: &'a Budget,
    work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    cond_depth: u32,
    dparen_active: bool,
    dparen_inner_depth: u32,
    last_kind: Option<TokenKind>,
    expect_cmd: bool,
    after_fn_name: bool,
    after_coproc: bool,
    depth: u32,
    depth_cap: u32,
    lexical_depth: u8,
    next_checkpoint: usize,
    rparen_stats: Option<(usize, Option<usize>)>,
    rparens_seen: usize,
    dparen_fail_until: usize,
    rbracket_stats: Option<(usize, Option<usize>)>,
    rbrackets_seen: usize,
    err: Option<Error>,
}

impl<'a, 'w> Lexer<'a, 'w> {
    #[cold]
    #[inline(never)]
    fn fail_mem(&mut self, e: MemError) {
        self.err = Some(Error::Memory(e));
    }

    fn pos(&self) -> Pos {
        Pos {
            line: self.line,
            col: self.col,
        }
    }

    fn charge(&mut self) -> LRes {
        (self.work)(1)
    }

    #[inline(never)]
    fn charge_scan(&mut self, i: usize, next_charge_at: &mut usize) -> LRes {
        if i >= *next_charge_at {
            let chunks = (i - *next_charge_at) / 32 + 1;
            (self.work)(chunks as u64)?;
            *next_charge_at += chunks * 32;
        }
        Ok(())
    }

    #[inline(never)]
    fn checkpoint(&mut self) -> LRes {
        if self.depth_cap < DEPTH_CAP && self.at >= self.next_checkpoint {
            self.charge()?;
            self.next_checkpoint = self.at + 32;
        }
        Ok(())
    }

    fn enter_depth(&mut self) -> LRes {
        self.charge()?;
        self.depth += 1;
        if self.depth > self.depth_cap {
            self.depth -= 1;
            if self.depth_cap < DEPTH_CAP { return Err(()); }
            return Err(self.fail_depth_cap());
        }
        if self.depth_cap < DEPTH_CAP {
            self.lexical_depth = self.lexical_depth.max(self.depth as u8);
        }
        Ok(())
    }

    fn enter_inline_depth(&mut self) -> LRes {
        if self.depth_cap < DEPTH_CAP {
            self.enter_depth()?;
        }
        Ok(())
    }

    fn leave_inline_depth(&mut self) {
        self.depth -= u32::from(self.depth_cap < DEPTH_CAP);
    }

    #[cold]
    #[inline(never)]
    fn fail_depth_cap(&mut self) {
        self.err = Some(make_parser_err(
            self.pos(),
            self.budget,
            &[b"Maximum parser nesting depth exceeded (200)"],
        ));
    }

    #[cold]
    #[inline(never)]
    fn fail_eof_lexer(&mut self, open_line: u32, msg: &'static str) {
        self.err = Some(make_lexer_err(open_line, self.budget, &[msg.as_bytes()]));
    }

    #[cold]
    #[inline(never)]
    fn fail_eof_parser(&mut self, pos: Pos, msg: &'static str) {
        self.err = Some(make_parser_err(pos, self.budget, &[msg.as_bytes()]));
    }

    #[cold]
    #[inline(never)]
    fn fail_heredoc_limit(&mut self, line_num: u32) {
        let mut buf = [0u8; 20];
        let num = fmt_u64(self.max_heredoc_size, &mut buf);
        self.err = Some(make_lexer_err(
            line_num,
            self.budget,
            &[b"Heredoc size limit exceeded (", num, b" bytes)"],
        ));
    }

    fn peek(&self) -> Option<u8> {
        self.src.get(self.at).copied()
    }

    fn peek_at(&self, offset: usize) -> Option<u8> {
        self.src.get(self.at + offset).copied()
    }

    /// Advance by one byte or one UTF-8 scalar, updating `line` and `col` (UTF-16 units).
    #[inline(never)]
    fn advance_one(&mut self) -> Option<u8> {
        let b = *self.src.get(self.at)?;
        if b == b'\n' {
            self.at += 1;
            self.line += 1;
            self.col = 1;
            return Some(b);
        }
        if b < 0x80 {
            if b == b')' {
                self.rparens_seen += 1;
            } else if b == b']' {
                self.rbrackets_seen += 1;
            }
            self.at += 1;
            self.col += 1;
            return Some(b);
        }
        // Check at most the next 4 bytes for a valid UTF-8 scalar (O(1), not O(N)).
        let end = (self.at + 4).min(self.src.len());
        let rest = self.src.get(self.at..end).unwrap_or(b"");
        let mut chunk = rest.utf8_chunks();
        if let Some(c) = chunk.next() {
            if let Some(ch) = c.valid().chars().next() {
                self.at += ch.len_utf8();
                self.col += ch.len_utf16() as u32;
                return Some(b);
            }
        }
        self.at += 1;
        self.col += 1;
        Some(b)
    }

    /// Advance one scalar/byte and append all its bytes to `out`.
    fn copy_one(&mut self, out: &mut KVec<u8>) -> LRes<Option<u8>> {
        let start = self.at;
        let Some(b) = self.advance_one() else {
            return Ok(None);
        };
        if self.count < TOKEN_CAP {
            if let Err(e) = out.try_extend_from_slice(self.src.get(start..self.at).unwrap_or(b"")) {
                return Err(self.fail_mem(e));
            }
        }
        Ok(Some(b))
    }

    fn push_bytes(&mut self, slice: &[u8]) -> LRes<Span> {
        let start = self.bytes.len();
        if self.count < TOKEN_CAP {
            if let Err(e) = self.bytes.try_extend_from_slice(slice) {
                return Err(self.fail_mem(e));
            }
        }
        Ok(Span::new(start, self.bytes.len()))
    }

    #[inline(never)]
    fn emit(&mut self, kind: TokenKind, text: Span, src_start: usize, pos: Pos, quoted: bool) -> LRes {
        self.charge()?;
        self.count += 1;
        if self.count <= TOKEN_CAP {
            let tok = Token {
                kind,
                text,
                src_start: src_start as u32,
                src_end: self.at as u32,
                pos,
                quoted,
                lexical_depth: self.lexical_depth,
            };
            if self.tokens.is_empty() && self.inline_len < self.inline.len() {
                if let Some(slot) = self.inline.get_mut(self.inline_len) {
                    *slot = tok;
                }
                self.inline_len += 1;
            } else {
                if self.tokens.is_empty() {
                    if let Err(e) = self.tokens.try_reserve(8) {
                        return Err(self.fail_mem(e));
                    }
                    if let Err(e) = self.tokens.try_extend_from_slice(self.inline.get(..self.inline_len).unwrap_or(&[])) {
                        return Err(self.fail_mem(e));
                    }
                }
                if let Err(e) = self.tokens.try_push(tok) {
                    return Err(self.fail_mem(e));
                }
            }
        }
        self.lexical_depth = 0;
        let prev_kind = self.last_kind;
        self.after_fn_name = prev_kind == Some(TokenKind::Function)
            && matches!(kind, TokenKind::Name | TokenKind::Word)
            && !quoted;
        let is_time_p = prev_kind == Some(TokenKind::Time)
            && !quoted
            && matches!(kind, TokenKind::Word | TokenKind::Name)
            && self.count <= TOKEN_CAP
            && text.get(&self.bytes) == b"-p";
        self.last_kind = Some(kind);
        const EXPECT_CMD_MASK: u64 = TokenKind::Newline.bit()
            | TokenKind::Semicolon.bit()
            | TokenKind::Amp.bit()
            | TokenKind::Pipe.bit()
            | TokenKind::PipeAmp.bit()
            | TokenKind::AndAnd.bit()
            | TokenKind::OrOr.bit()
            | TokenKind::LParen.bit()
            | TokenKind::LBrace.bit()
            | TokenKind::Then.bit()
            | TokenKind::Else.bit()
            | TokenKind::Elif.bit()
            | TokenKind::Do.bit()
            | TokenKind::Bang.bit()
            | TokenKind::Time.bit()
            | TokenKind::DSemi.bit()
            | TokenKind::SemiAnd.bit()
            | TokenKind::SemiSemiAnd.bit()
            | TokenKind::If.bit()
            | TokenKind::While.bit()
            | TokenKind::Until.bit();
        self.expect_cmd = is_time_p
            || kind.in_mask(EXPECT_CMD_MASK)
            || (self.after_coproc && matches!(kind, TokenKind::Name | TokenKind::Word));
        self.after_coproc = !quoted
            && matches!(kind, TokenKind::Name | TokenKind::Word)
            && text.get(&self.bytes) == b"coproc";
        Ok(())
    }

    fn run(&mut self) -> LRes {
        while self.at < self.src.len() {
            self.checkpoint()?;
            // Skip horizontal whitespace and line continuations.
            match self.peek() {
                Some(b' ' | b'\t' | b'\r') => {
                    self.advance_one();
                    continue;
                }
                Some(b'\\') if self.peek_at(1) == Some(b'\n') => {
                    self.advance_one();
                    self.advance_one();
                    continue;
                }
                Some(b'#') if !self.dparen_active => {
                    while let Some(b) = self.peek() {
                        self.checkpoint()?;
                        if b == b'\n' {
                            break;
                        }
                        self.advance_one();
                    }
                    continue;
                }
                _ => {}
            }

            let src_start = self.at;
            let pos = self.pos();
            let Some(b) = self.peek() else { break; };

            // Newline + heredoc body capture
            if b == b'\n' {
                self.advance_one();
                let text = self.push_bytes(b"\n")?;
                self.emit(TokenKind::Newline, text, src_start, pos, false)?;
                if !self.pending_heredocs.is_empty() {
                    self.read_heredocs()?;
                }
                continue;
            }

            // Operators
            if matches!(b, b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>' | b'!')
                && self.try_operator(src_start, pos)?
            {
                continue;
            }

            // Word / reserved word / number / name / assignment / fd_variable
            self.scan_word(src_start, pos)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn try_operator(&mut self, src_start: usize, pos: Pos) -> LRes<bool> {
        const OP_TOKS: &[u8] = b";;&\0;;\0;&\0;\0&&\0&>>\0&>\0&\0||\0|&\0|\0<<<\0<<-\0<<\0<&\0<>\0<\0>>\0>&\0>|\0>";
        const OP_KINDS: [TokenKind; 21] = [
            TokenKind::SemiSemiAnd, TokenKind::DSemi, TokenKind::SemiAnd, TokenKind::Semicolon,
            TokenKind::AndAnd, TokenKind::AndDGreat, TokenKind::AndGreat, TokenKind::Amp,
            TokenKind::OrOr, TokenKind::PipeAmp, TokenKind::Pipe,
            TokenKind::TLess, TokenKind::DLessDash, TokenKind::DLess, TokenKind::LessAnd,
            TokenKind::LessGreat, TokenKind::Less, TokenKind::DGreat, TokenKind::GreatAnd,
            TokenKind::Clobber, TokenKind::Great,
        ];
        let rest = self.src.get(self.at..).unwrap_or(b"");
        let Some(&first) = rest.first() else {
            return Ok(false);
        };
        let (kind, len): (TokenKind, usize) = match first {
            b'(' => {
                if rest.get(1) == Some(&b'(') {
                    let is_dparen = if self.last_kind == Some(TokenKind::For) {
                        true
                    } else if !self.dparen_active && self.cond_depth == 0 && self.can_start_dparen() {
                        self.is_arithmetic_dparen(self.at)?
                    } else {
                        false
                    };
                    if is_dparen {
                        self.dparen_active = true;
                        self.dparen_inner_depth = 0;
                        (TokenKind::DParenStart, 2)
                    } else {
                        if self.dparen_active {
                            self.dparen_inner_depth += 1;
                        }
                        (TokenKind::LParen, 1)
                    }
                } else {
                    if self.dparen_active {
                        self.dparen_inner_depth += 1;
                    }
                    (TokenKind::LParen, 1)
                }
            }
            b')' => {
                if rest.get(1) == Some(&b')') && self.dparen_active && self.dparen_inner_depth == 0 {
                    self.dparen_active = false;
                    (TokenKind::DParenEnd, 2)
                } else {
                    if self.dparen_active && self.dparen_inner_depth > 0 {
                        self.dparen_inner_depth -= 1;
                    }
                    (TokenKind::RParen, 1)
                }
            }
            b'!' if !self.dparen_active && rest.get(1).is_none_or(|&c| is_delimiter(c)) => {
                (TokenKind::Bang, 1)
            }
            b';' | b'&' | b'|' | b'<' | b'>' => {
                if matches!(first, b'<' | b'>') {
                    if self.dparen_active
                        || (self.cond_depth == 0 && rest.get(1) == Some(&b'('))
                    {
                        return Ok(false);
                    }
                }
                let mut found = None;
                for (i, tok) in OP_TOKS.split(|&b| b == 0).enumerate() {
                    if rest.starts_with(tok) {
                        if let Some(&k) = OP_KINDS.get(i) {
                            found = Some((k, tok.len()));
                        }
                        break;
                    }
                }
                let Some(pair) = found else {
                    return Ok(false);
                };
                pair
            }
            _ => return Ok(false),
        };
        let slice = self.src.get(src_start..src_start + len).unwrap_or(b"");
        self.advance_n(len);
        let text = self.push_bytes(slice)?;
        self.emit(kind, text, src_start, pos, false)?;
        if matches!(kind, TokenKind::DLess | TokenKind::DLessDash) {
            self.prescan_heredoc_delim(kind == TokenKind::DLessDash)?;
        }
        Ok(true)
    }

    fn can_start_dparen(&self) -> bool {
        self.expect_cmd
            || self.after_fn_name
            || matches!(
                self.last_kind,
                None | Some(TokenKind::RParen) // e.g. `f() (( x++ ))`
            )
    }

    fn can_start_cond(&self) -> bool {
        self.cond_depth == 0
            && (self.expect_cmd
                || self.after_fn_name
                || matches!(self.last_kind, None | Some(TokenKind::RParen)))
    }

    fn rparen_stats(&mut self) -> LRes<(usize, Option<usize>)> {
        if let Some(stats) = self.rparen_stats {
            return Ok(stats);
        }
        let mut total = 0usize;
        let mut last_dparen = None;
        let bytes = self.src;
        let mut next_charge = 0;
        for (idx, &b) in bytes.iter().enumerate() {
            if self.depth_cap < DEPTH_CAP { self.charge_scan(idx, &mut next_charge)?; }
            if b == b')' {
                total += 1;
                if bytes.get(idx + 1) == Some(&b')') {
                    last_dparen = Some(idx);
                }
            }
        }
        let stats = (total, last_dparen);
        self.rparen_stats = Some(stats);
        Ok(stats)
    }

    fn rbracket_stats(&mut self) -> LRes<(usize, Option<usize>)> {
        if let Some(stats) = self.rbracket_stats {
            return Ok(stats);
        }
        let mut total = 0usize;
        let mut last_assign = None;
        let bytes = self.src;
        let mut next_charge = 0;
        for (idx, &b) in bytes.iter().enumerate() {
            if self.depth_cap < DEPTH_CAP { self.charge_scan(idx, &mut next_charge)?; }
            if b == b']' {
                total += 1;
                if matches!(
                    bytes.get(idx + 1..),
                    Some([b'=', ..]) | Some([b'+', b'=', ..])
                ) {
                    last_assign = Some(idx);
                }
            }
        }
        let stats = (total, last_assign);
        self.rbracket_stats = Some(stats);
        Ok(stats)
    }

    /// Advances `dparen_fail_until` past the first `skip_parens` opening `(` in `start..prefix_end`.
    fn mark_dparen_prefix_fail(&mut self, start: usize, prefix_end: usize, skip_parens: usize) {
        if skip_parens == 0 {
            return;
        }
        let mut seen = 0usize;
        for (off, &b) in self.src.get(start..prefix_end).unwrap_or(b"").iter().enumerate() {
            if b == b'(' {
                seen += 1;
                if seen == skip_parens {
                    self.dparen_fail_until = self.dparen_fail_until.max(start + off + 1);
                    return;
                }
            }
        }
        self.dparen_fail_until = self.dparen_fail_until.max(prefix_end);
    }

    /// Lookahead from `start` pointing at `((` to decide `DPAREN_START` vs two `LPAREN`s.
    /// Bounded via lazy `)` / `))` stats, `DEPTH_CAP` bailout, prefix memoization, and work charging.
    fn is_arithmetic_dparen(&mut self, start: usize) -> LRes<bool> {
        if start < self.dparen_fail_until {
            return Ok(false);
        }
        let (total_rparens, last_dparen) = self.rparen_stats()?;
        let Some(last_close) = last_dparen else {
            return Ok(false);
        };
        if start + 2 > last_close {
            return Ok(false);
        }
        let mut rem_rparens = total_rparens.saturating_sub(self.rparens_seen);
        if rem_rparens < 2 {
            return Ok(false);
        }

        // Consume any leading prefix of `(` and whitespace once; every `((` inside this prefix
        // sees the exact same suffix with depth shifted by its offset.
        let mut i = start + 2;
        let mut depth: i32 = 2;
        while i < self.src.len() {
            match self.src[i] {
                b'(' => {
                    depth += 1;
                    i += 1;
                }
                b' ' | b'\t' | b'\r' | b'\n' => {
                    i += 1;
                }
                _ => break,
            }
        }
        let prefix_end = i;
        let max_valid_depth = (self.depth_cap as i32) + 2;
        let depth_limit = (max_valid_depth as usize).min(rem_rparens);
        if (depth as usize) > depth_limit {
            let skip = (depth as usize).saturating_sub(depth_limit);
            self.mark_dparen_prefix_fail(start, prefix_end, skip);
            return Ok(false);
        }

        let mut min_depth_after_prefix = depth;
        let mut prev_was_word = false;
        let mut had_space_after_word = false;
        let mut next_charge_at = i + 64;

        while i < self.src.len() {
            self.charge_scan(i, &mut next_charge_at)?;
            if i > last_close {
                let skip = (min_depth_after_prefix - 2).max(0) as usize;
                self.mark_dparen_prefix_fail(start, prefix_end, skip);
                return Ok(false);
            }
            if (depth as usize) > rem_rparens {
                let skip = (depth as usize)
                    .saturating_sub(rem_rparens)
                    .min((min_depth_after_prefix - 2).max(0) as usize);
                self.mark_dparen_prefix_fail(start, prefix_end, skip);
                return Ok(false);
            }
            let b = self.src[i];
            match b {
                b'\\' if i + 1 < self.src.len() => {
                    if self.src[i + 1] == b')' {
                        rem_rparens = rem_rparens.saturating_sub(1);
                    }
                    i += 2;
                    continue;
                }
                b'\'' => {
                    i = skip_quoted_counting(self.src, i + 1, b'\'', false, b')', &mut rem_rparens);
                }
                b'"' => {
                    i = skip_quoted_counting(self.src, i + 1, b'"', true, b')', &mut rem_rparens);
                }
                b'`' => {
                    i = skip_quoted_counting(self.src, i + 1, b'`', true, b')', &mut rem_rparens);
                    prev_was_word = false;
                    had_space_after_word = false;
                }
                b'$' if self.src.get(i + 1) == Some(&b'(') => {
                    i += 2;
                    let mut p = 1u32;
                    while i < self.src.len() && p > 0 {
                        match self.src[i] {
                            b'\\' if i + 1 < self.src.len() => {
                                if self.src[i + 1] == b')' {
                                    rem_rparens = rem_rparens.saturating_sub(1);
                                }
                                i += 2;
                            }
                            b'(' => {
                                p += 1;
                                i += 1;
                            }
                            b')' => {
                                p -= 1;
                                rem_rparens = rem_rparens.saturating_sub(1);
                                i += 1;
                            }
                            _ => i += 1,
                        }
                    }
                    prev_was_word = false;
                    had_space_after_word = false;
                }
                b'(' => {
                    depth += 1;
                    if depth > max_valid_depth || (depth as usize) > rem_rparens {
                        let limit = (max_valid_depth as usize).min(rem_rparens);
                        let skip = (depth as usize)
                            .saturating_sub(limit)
                            .min((min_depth_after_prefix - 2).max(0) as usize);
                        self.mark_dparen_prefix_fail(start, prefix_end, skip);
                        return Ok(false);
                    }
                    prev_was_word = false;
                    had_space_after_word = false;
                    i += 1;
                }
                b')' => {
                    if depth == 2 {
                        // Adjacent `))` closes arithmetic command (command-like already returned early).
                        return Ok(self.src.get(i + 1) == Some(&b')'));
                    }
                    depth -= 1;
                    if depth < min_depth_after_prefix {
                        min_depth_after_prefix = depth;
                    }
                    rem_rparens = rem_rparens.saturating_sub(1);
                    prev_was_word = false;
                    had_space_after_word = false;
                    i += 1;
                }
                b' ' | b'\t' | b'\r' | b'\n' => {
                    if prev_was_word {
                        had_space_after_word = true;
                    }
                    i += 1;
                }
                b';' => {
                    // Semicolon inside `((...))` (not after `for`) indicates command list in subshell.
                    let skip = (min_depth_after_prefix - 2).max(0) as usize;
                    self.mark_dparen_prefix_fail(start, prefix_end, skip);
                    return Ok(false);
                }
                _ if ident_byte(b) => {
                    if prev_was_word && had_space_after_word {
                        // Body looks like a command (`echo deep`): can never be arithmetic.
                        let skip = (min_depth_after_prefix - 2).max(0) as usize;
                        self.mark_dparen_prefix_fail(start, prefix_end, skip);
                        return Ok(false);
                    }
                    while i < self.src.len() && ident_byte(self.src[i]) {
                        i += 1;
                    }
                    prev_was_word = true;
                    had_space_after_word = false;
                }
                _ => {
                    prev_was_word = false;
                    had_space_after_word = false;
                    i += 1;
                }
            }
        }
        // Unclosed `((` -> treat as nested subshells `( (` so parser reports Expected RPAREN.
        let skip = (min_depth_after_prefix - 2).max(0) as usize;
        self.mark_dparen_prefix_fail(start, prefix_end, skip);
        Ok(false)
    }

    fn advance_n(&mut self, n: usize) {
        for _ in 0..n {
            self.advance_one();
        }
    }

    fn scan_word(&mut self, src_start: usize, pos: Pos) -> LRes {
        let in_dparen = self.dparen_active;
        // Fast path: plain ASCII identifier/word with no quoting/special chars (zero temp heap alloc).
        if !in_dparen {
            let mut end = self.at;
            let mut next_charge = self.at;
            while let Some(&b) = self.src.get(end) {
                if self.depth_cap < DEPTH_CAP { self.charge_scan(end, &mut next_charge)?; }
                if is_delimiter(b)
                    || matches!(b, b'\\' | b'\'' | b'"' | b'$' | b'`' | b'[' | b']' | b'=' | b'{' | b'}')
                    || b >= 0x80
                {
                    break;
                }
                end += 1;
            }
            if end > self.at
                && self
                    .src
                    .get(end)
                    .is_none_or(|&b| is_delimiter(b) && !(b == b'(' && matches!(self.src.get(end - 1), Some(b'@' | b'*' | b'+' | b'?' | b'!'))))
            {
                let slice = self.src.get(self.at..end).unwrap_or(b"");
                self.col += (end - self.at) as u32;
                self.at = end;
                let kind = self.classify_word(slice, false);
                if kind == TokenKind::DBrackStart {
                    self.cond_depth += 1;
                } else if kind == TokenKind::DBrackEnd && self.cond_depth > 0 {
                    self.cond_depth -= 1;
                }
                let text = self.push_bytes(slice)?;
                self.emit(kind, text, src_start, pos, false)?;
                return Ok(());
            }
        }
        self.scan_word_complex(src_start, pos, in_dparen)
    }

    #[inline(never)]
    fn scan_word_complex(
        &mut self,
        src_start: usize,
        pos: Pos,
        in_dparen: bool,
    ) -> LRes {
        let mut buf = KBytes::new_in(self.budget);
        let mut frames: KVec<ScanFrame> = KVec::new_in(self.budget);
        let mut quoted = false;

        while let Some(b) = self.peek() {
            self.checkpoint()?;
            if in_dparen {
                if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | b'(' | b')' | b';') {
                    break;
                }
            } else if is_delimiter(b) {
                // Extglob: `@(...)`, `*(...)`, `+(...)`, `?(...)`, `<prefix>!(...)`
                if b == b'('
                    && !buf.is_empty()
                    && matches!(buf.last().copied(), Some(b'@' | b'*' | b'+' | b'?' | b'!'))
                {
                    self.scan_nested(&mut frames, &mut buf, ScanPush::BalancedParens)?;
                    continue;
                }
                // Process substitution `<(...)` / `>(...)` inside word
                if matches!(b, b'<' | b'>') && self.peek_at(1) == Some(b'(') && self.cond_depth == 0 {
                    self.copy_one(&mut buf)?;
                    self.scan_nested(&mut frames, &mut buf, ScanPush::ProcOrCmdSubst)?;
                    continue;
                }
                break;
            }

            match b {
                b'\\' => {
                    if self.peek_at(1) != Some(b'\n') {
                        quoted = true;
                    }
                    self.copy_escaped_in_word(&mut buf)?;
                }
                b'\'' => {
                    quoted = true;
                    self.scan_sq(&mut buf, false)?;
                }
                b'"' => {
                    quoted = true;
                    self.scan_nested(&mut frames, &mut buf, ScanPush::DoubleQuote)?;
                }
                b'$' => {
                    if self.peek_at(1) == Some(b'"') {
                        quoted = true;
                        self.copy_one(&mut buf)?; // $
                        self.scan_nested(&mut frames, &mut buf, ScanPush::DoubleQuote)?;
                    } else {
                        if self.peek_at(1) == Some(b'\'') {
                            quoted = true;
                        }
                        if let ScanAction::Push(which) =
                            self.scan_dollar_in_frame(&mut buf, true, true)?
                        {
                            self.scan_nested(&mut frames, &mut buf, which)?;
                        }
                    }
                }
                b'`' => {
                    self.scan_backtick(&mut buf)?;
                }
                b'[' if !in_dparen && !quoted && identifier(&buf) => {
                    // Check if `[...]` is followed by `=` or `+=` (array subscript assignment).
                    if self.peek_subscript_assign(self.at)? {
                        self.scan_nested(&mut frames, &mut buf, ScanPush::BalancedBrackets)?;
                    } else {
                        self.copy_one(&mut buf)?;
                    }
                }
                b'=' if !in_dparen && !quoted && self.peek_at(1) == Some(b'(') && is_assign_lhs(&buf) => {
                    // `name=(...)` or `name+=(...)` or `name[sub]=(...)`: absorb `=(...)` as one token!
                    self.copy_one(&mut buf)?; // '='
                    self.scan_nested(&mut frames, &mut buf, ScanPush::ArrayLiteral)?;
                }
                _ => {
                    self.copy_one(&mut buf)?;
                }
            }
        }

        // Check `{varname}` immediately followed by `<` or `>` -> FD_VARIABLE!
        if !in_dparen
            && !quoted
            && buf.len() >= 3
            && buf[0] == b'{'
            && buf[buf.len() - 1] == b'}'
            && identifier(&buf[1..buf.len() - 1])
            && matches!(self.peek(), Some(b'<' | b'>'))
        {
            let text = self.push_bytes(&buf[1..buf.len() - 1])?;
            self.emit(TokenKind::FdVariable, text, src_start, pos, false)?;
            return Ok(());
        }

        let kind = self.classify_word(&buf, quoted);
        if kind == TokenKind::DBrackStart {
            self.cond_depth += 1;
        } else if kind == TokenKind::DBrackEnd && self.cond_depth > 0 {
            self.cond_depth -= 1;
        }
        let text = self.push_bytes(&buf)?;
        self.emit(kind, text, src_start, pos, quoted)?;
        Ok(())
    }

    #[inline(never)]
    fn classify_word(&self, buf: &[u8], quoted: bool) -> TokenKind {
        const KW_KINDS: [TokenKind; 16] = [
            TokenKind::If, TokenKind::Then, TokenKind::Else, TokenKind::Elif,
            TokenKind::Fi, TokenKind::For, TokenKind::While, TokenKind::Until,
            TokenKind::Do, TokenKind::Done, TokenKind::Case, TokenKind::In,
            TokenKind::Esac, TokenKind::Function, TokenKind::Time, TokenKind::RBrace,
        ];
        if !quoted {
            if !self.dparen_active {
                if buf == b"{" {
                    return if self.peek().is_none_or(|c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')) {
                        TokenKind::LBrace
                    } else {
                        TokenKind::Word
                    };
                }
                if buf == b"[[" && self.can_start_cond() {
                    return TokenKind::DBrackStart;
                }
                if buf == b"]]" && self.cond_depth > 0 {
                    return TokenKind::DBrackEnd;
                }
                for (i, kw) in KW_TOKS.split(|&b| b == 0).enumerate() {
                    if buf == kw {
                        if let Some(&k) = KW_KINDS.get(i) {
                            return k;
                        }
                    }
                }
            }
            if !buf.is_empty() && buf.iter().all(|b| b.is_ascii_digit()) {
                return TokenKind::Number;
            }
            if identifier(buf) {
                return TokenKind::Name;
            }
        }
        if !self.dparen_active && buf.contains(&b'=') && is_assignment_word(buf) {
            return TokenKind::AssignmentWord;
        }
        TokenKind::Word
    }

    fn scan_sq(&mut self, buf: &mut KVec<u8>, allow_escape: bool) -> LRes {
        let open_line = self.line;
        self.copy_one(buf)?; // opening '\''
        while let Some(b) = self.peek() {
            self.checkpoint()?;
            if allow_escape && b == b'\\' {
                self.copy_one(buf)?;
                if self.peek().is_some() {
                    self.copy_one(buf)?;
                }
                continue;
            }
            self.copy_one(buf)?;
            if b == b'\'' {
                return Ok(());
            }
        }
        Err(self.fail_eof_lexer(open_line, "unexpected EOF while looking for matching `''"))
    }

    fn scan_nested(
        &mut self,
        frames: &mut KVec<ScanFrame>,
        buf: &mut KVec<u8>,
        which: ScanPush,
    ) -> LRes {
        self.push_scan_frame(frames, buf, which)?;
        self.drain_scan_frames(frames, buf)
    }

    fn push_scan_frame(
        &mut self,
        frames: &mut KVec<ScanFrame>,
        buf: &mut KVec<u8>,
        which: ScanPush,
    ) -> LRes {
        let outer_depth = self.depth;
        self.enter_depth()?;
        self.copy_one(buf)?;
        let kind = match which {
            ScanPush::DoubleQuote => ScanKind::DoubleQuote { open_line: self.line },
            ScanPush::BraceExpand => {
                ScanKind::Delim { open: b'{', close: b'}', eof: DelimEof::Brace, allow_subst: true, depth: 1 }
            }
            ScanPush::ArithSubst => {
                self.copy_one(buf)?;
                ScanKind::ArithSubst { depth: 2 }
            }
            ScanPush::LegacyArith => {
                ScanKind::Delim { open: b'[', close: b']', eof: DelimEof::Bracket, allow_subst: false, depth: 1 }
            }
            ScanPush::ProcOrCmdSubst => ScanKind::ProcOrCmdSubst {
                paren_depth: 1,
                case_depth: 0,
                in_case_pat: false,
                word_start: true,
                word_buf: [0; 4],
                word_len: 0,
            },
            ScanPush::BalancedParens => {
                ScanKind::Delim { open: b'(', close: b')', eof: DelimEof::None, allow_subst: false, depth: 1 }
            }
            ScanPush::ArrayLiteral => {
                ScanKind::Delim { open: b'(', close: b')', eof: DelimEof::Array, allow_subst: true, depth: 1 }
            }
            ScanPush::BalancedBrackets => {
                ScanKind::Delim { open: b'[', close: b']', eof: DelimEof::None, allow_subst: false, depth: 1 }
            }
        };
        if let Err(e) = frames.try_push(ScanFrame { outer_depth, kind }) {
            return Err(self.fail_mem(e));
        }
        Ok(())
    }

    fn drain_scan_frames(
        &mut self,
        frames: &mut KVec<ScanFrame>,
        buf: &mut KVec<u8>,
    ) -> LRes {
        while !frames.is_empty() {
            let Some(b) = self.peek() else {
                let Some(frame) = frames.pop() else { break; };
                self.depth = frame.outer_depth;
                match frame.kind {
                    ScanKind::DoubleQuote { open_line } => {
                        return Err(self.fail_eof_lexer(
                            open_line,
                            "unexpected EOF while looking for matching `\"'",
                        ));
                    }
                    ScanKind::ArithSubst { .. } | ScanKind::ProcOrCmdSubst { .. } => {
                        let pos = self.pos();
                        return Err(self.fail_eof_parser(
                            pos,
                            "unexpected EOF while looking for matching `)'",
                        ));
                    }
                    ScanKind::Delim { eof, .. } => match eof {
                        DelimEof::Brace => {
                            return Err(self.fail_eof_parser(
                                Pos { line: 0, col: 0 },
                                "unexpected EOF while looking for matching '}'",
                            ));
                        }
                        DelimEof::Bracket => {
                            let pos = self.pos();
                            return Err(self.fail_eof_parser(
                                pos,
                                "unexpected EOF while looking for matching `]'",
                            ));
                        }
                        DelimEof::Array => {
                            let pos = self.pos();
                            return Err(self.fail_eof_parser(pos, "Expected RPAREN, got EOF"));
                        }
                        DelimEof::None => continue,
                    },
                }
            };
            self.checkpoint()?;
            let mut action = ScanAction::None;
            let Some(top_frame) = frames.last_mut() else { break; };
            match &mut top_frame.kind {
                ScanKind::DoubleQuote { .. } => match b {
                    b'"' => {
                        self.copy_one(buf)?;
                        action = ScanAction::Pop;
                    }
                    b'\\' => self.copy_escaped_in_word(buf)?,
                    b'$' => action = self.scan_dollar_in_frame(buf, false, true)?,
                    b'`' => self.scan_backtick(buf)?,
                    _ => {
                        self.copy_one(buf)?;
                    }
                },
                ScanKind::Delim { open, close, allow_subst, depth, .. } => {
                    if b == *close {
                        self.copy_one(buf)?;
                        *depth -= 1;
                        if *depth == 0 {
                            action = ScanAction::Pop;
                        } else {
                            self.leave_inline_depth();
                        }
                    } else if b == *open {
                        self.enter_inline_depth()?;
                        self.copy_one(buf)?;
                        *depth += 1;
                    } else {
                        match b {
                            b'\\' => self.copy_escaped_in_word(buf)?,
                            b'\'' => self.scan_sq(buf, false)?,
                            b'"' => action = ScanAction::Push(ScanPush::DoubleQuote),
                            b'$' if *allow_subst => {
                                if *open == b'{' && self.peek_at(1) == Some(b'{') {
                                    self.enter_inline_depth()?;
                                    self.copy_one(buf)?;
                                    self.copy_one(buf)?;
                                    *depth += 1;
                                } else {
                                    action = self.scan_dollar_in_frame(buf, true, false)?;
                                }
                            }
                            b'`' if *allow_subst => self.scan_backtick(buf)?,
                            _ => {
                                self.copy_one(buf)?;
                            }
                        }
                    }
                }
                ScanKind::ArithSubst { depth } => match b {
                    b'(' => {
                        if *depth >= 2 {
                            self.enter_inline_depth()?;
                        }
                        self.copy_one(buf)?;
                        *depth += 1;
                    }
                    b')' => {
                        if *depth == 2 && self.peek_at(1) == Some(b')') {
                            self.copy_one(buf)?;
                            self.copy_one(buf)?;
                            action = ScanAction::Pop;
                        } else {
                            self.copy_one(buf)?;
                            if *depth > 2 {
                                self.leave_inline_depth();
                            }
                            if *depth > 0 {
                                *depth -= 1;
                            }
                        }
                    }
                    b'\\' => self.copy_escaped_in_word(buf)?,
                    b'\'' => self.scan_sq(buf, false)?,
                    b'"' => action = ScanAction::Push(ScanPush::DoubleQuote),
                    b'$' => action = self.scan_dollar_in_frame(buf, false, false)?,
                    b'`' => self.scan_backtick(buf)?,
                    _ => {
                        self.copy_one(buf)?;
                    }
                },
                ScanKind::ProcOrCmdSubst {
                    paren_depth,
                    case_depth,
                    in_case_pat,
                    word_start,
                    word_buf,
                    word_len,
                } => {
                    if is_delimiter(b) && *word_len > 0 {
                        if let Some(w) = word_buf.get(..*word_len as usize) {
                            if w == b"case" {
                                *case_depth += 1;
                            } else if w == b"in" && *case_depth > 0 {
                                *in_case_pat = true;
                            } else if w == b"esac" && *case_depth > 0 {
                                *case_depth -= 1;
                                *in_case_pat = false;
                            }
                        }
                        *word_len = 0;
                    }
                    match b {
                        b' ' | b'\t' | b'\r' | b'\n' => {
                            self.copy_one(buf)?;
                            *word_start = true;
                        }
                        b'#' if *word_start => {
                            while let Some(c) = self.peek() {
                                self.checkpoint()?;
                                if c == b'\n' {
                                    break;
                                }
                                self.copy_one(buf)?;
                            }
                        }
                        b'\\' => {
                            if self.peek_at(1) == Some(b'\n') {
                                self.advance_n(2);
                            } else {
                                self.copy_escaped_in_word(buf)?;
                                *word_start = false;
                                *word_len = 0;
                            }
                        }
                        b'\'' => {
                            self.scan_sq(buf, false)?;
                            *word_start = false;
                            *word_len = 0;
                        }
                        b'"' => {
                            *word_start = false;
                            *word_len = 0;
                            action = ScanAction::Push(ScanPush::DoubleQuote);
                        }
                        b'$' => {
                            *word_start = false;
                            *word_len = 0;
                            action = self.scan_dollar_in_frame(buf, true, true)?;
                        }
                        b'`' => {
                            self.scan_backtick(buf)?;
                            *word_start = false;
                            *word_len = 0;
                        }
                        b';' => {
                            if *case_depth > 0 && self.peek_at(1) == Some(b';') {
                                self.copy_one(buf)?;
                                self.copy_one(buf)?;
                                if self.peek() == Some(b'&') {
                                    self.copy_one(buf)?;
                                }
                                *in_case_pat = true;
                            } else if *case_depth > 0 && self.peek_at(1) == Some(b'&') {
                                self.copy_one(buf)?;
                                self.copy_one(buf)?;
                                *in_case_pat = true;
                            } else {
                                self.copy_one(buf)?;
                            }
                            *word_start = true;
                        }
                        b'(' => {
                            if !*in_case_pat {
                                self.enter_inline_depth()?;
                                *paren_depth += 1;
                            }
                            self.copy_one(buf)?;
                            *word_start = true;
                        }
                        b')' => {
                            self.copy_one(buf)?;
                            if *in_case_pat {
                                *in_case_pat = false;
                                *word_start = true;
                            } else {
                                *paren_depth -= 1;
                                if *paren_depth == 0 {
                                    action = ScanAction::Pop;
                                } else {
                                    self.leave_inline_depth();
                                    *word_start = true;
                                }
                            }
                        }
                        _ => {
                            self.copy_one(buf)?;
                            if !b.is_ascii_alphabetic() {
                                *word_len = 0;
                                *word_start = false;
                            } else if *word_start || *word_len > 0 {
                                if (*word_len as usize) < word_buf.len() {
                                    word_buf[*word_len as usize] = b;
                                    *word_len += 1;
                                } else {
                                    *word_len = (word_buf.len() as u8) + 1;
                                }
                                *word_start = false;
                            }
                        }
                    }
                }
            }
            match action {
                ScanAction::None => {}
                ScanAction::Pop => {
                    if let Some(frame) = frames.pop() {
                        self.depth = frame.outer_depth;
                    }
                }
                ScanAction::Push(which) => {
                    self.push_scan_frame(frames, buf, which)?;
                }
            }
        }
        Ok(())
    }

    fn scan_dollar_in_frame(
        &mut self,
        buf: &mut KVec<u8>,
        allow_ansic: bool,
        allow_legacy: bool,
    ) -> LRes<ScanAction> {
        match self.peek_at(1) {
            Some(b'\'') if allow_ansic => {
                self.copy_one(buf)?;
                self.scan_sq(buf, true)?;
                Ok(ScanAction::None)
            }
            Some(b'{') => {
                self.copy_one(buf)?;
                Ok(ScanAction::Push(ScanPush::BraceExpand))
            }
            Some(b'(') => {
                self.copy_one(buf)?;
                let push = if self.peek_at(1) == Some(b'(') && self.is_arith_subst(self.at)? {
                    ScanPush::ArithSubst
                } else {
                    ScanPush::ProcOrCmdSubst
                };
                Ok(ScanAction::Push(push))
            }
            Some(b'[') if allow_legacy => {
                self.copy_one(buf)?;
                Ok(ScanAction::Push(ScanPush::LegacyArith))
            }
            _ => {
                self.copy_one(buf)?;
                Ok(ScanAction::None)
            }
        }
    }

    fn copy_escaped_in_word(&mut self, buf: &mut KVec<u8>) -> LRes {
        if self.peek_at(1) == Some(b'\n') {
            self.advance_n(2);
            return Ok(());
        }
        self.copy_one(buf)?;
        if self.peek().is_some() {
            self.copy_one(buf)?;
        }
        Ok(())
    }

    /// Disambiguate `$(( ... ))` from `$( ( ... ) )` starting at the first `(`.
    fn is_arith_subst(&mut self, start: usize) -> LRes<bool> {
        if self.depth >= self.depth_cap {
            return Ok(false);
        }
        let (total_rparens, _) = self.rparen_stats()?;
        let mut rem_rparens = total_rparens.saturating_sub(self.rparens_seen);
        if rem_rparens == 0 {
            return Ok(true);
        }
        let mut i = start + 2;
        let mut depth: i32 = 2;
        let mut next_charge_at = i + 64;
        while i < self.src.len() {
            self.charge_scan(i, &mut next_charge_at)?;
            if (depth as usize).saturating_sub(1) > rem_rparens {
                return Ok(true);
            }
            match self.src[i] {
                b'\\' if i + 1 < self.src.len() => {
                    if self.src[i + 1] == b')' {
                        rem_rparens = rem_rparens.saturating_sub(1);
                    }
                    i += 2;
                }
                b'\'' => {
                    i = skip_quoted_counting(self.src, i + 1, b'\'', false, b')', &mut rem_rparens);
                }
                b'"' => {
                    i = skip_quoted_counting(self.src, i + 1, b'"', true, b')', &mut rem_rparens);
                }
                b'(' => {
                    depth += 1;
                    i += 1;
                }
                b')' => {
                    if depth == 2 {
                        return Ok(self.src.get(i + 1) == Some(&b')'));
                    }
                    depth -= 1;
                    rem_rparens = rem_rparens.saturating_sub(1);
                    i += 1;
                }
                _ => i += 1,
            }
        }
        self.charge_scan(i, &mut next_charge_at)?;
        // Unclosed `$((` -> treat as arith subst or cmd subst (unclosed `)` at EOF).
        Ok(true)
    }

    fn scan_backtick(&mut self, buf: &mut KVec<u8>) -> LRes {
        self.copy_one(buf)?; // opening '`'
        while let Some(b) = self.peek() {
            self.checkpoint()?;
            if b == b'\\' {
                self.copy_escaped_in_word(buf)?;
                continue;
            }
            self.copy_one(buf)?;
            if b == b'`' {
                return Ok(());
            }
        }
        let pos = self.pos();
        Err(self.fail_eof_parser(pos, "unexpected EOF while looking for matching ``'"))
    }

    fn peek_subscript_assign(&mut self, start: usize) -> LRes<bool> {
        let (total_rbrackets, last_assign) = self.rbracket_stats()?;
        let Some(last_close) = last_assign else {
            return Ok(false);
        };
        if start >= last_close {
            return Ok(false);
        }
        let mut rem_rbrackets = total_rbrackets.saturating_sub(self.rbrackets_seen);
        if rem_rbrackets == 0 {
            return Ok(false);
        }
        let mut i = start + 1;
        let mut depth: u32 = 1;
        let mut next_charge_at = i + 64;
        while i < self.src.len() && depth > 0 {
            self.charge_scan(i, &mut next_charge_at)?;
            if i > last_close || (depth as usize) > rem_rbrackets || depth > self.depth_cap + 2 {
                return Ok(false);
            }
            match self.src[i] {
                b'\\' if i + 1 < self.src.len() => {
                    if self.src[i + 1] == b']' {
                        rem_rbrackets = rem_rbrackets.saturating_sub(1);
                    }
                    i += 2;
                }
                b'\'' => {
                    i = skip_quoted_counting(self.src, i + 1, b'\'', false, b']', &mut rem_rbrackets);
                }
                b'"' => {
                    i = skip_quoted_counting(self.src, i + 1, b'"', true, b']', &mut rem_rbrackets);
                }
                b'[' => {
                    depth += 1;
                    i += 1;
                }
                b']' => {
                    depth -= 1;
                    rem_rbrackets = rem_rbrackets.saturating_sub(1);
                    i += 1;
                }
                b'\n' => return Ok(false),
                _ => i += 1,
            }
        }
        self.charge_scan(i, &mut next_charge_at)?;
        if depth != 0 {
            return Ok(false);
        }
        Ok(matches!(
            self.src.get(i..),
            Some([b'=', ..]) | Some([b'+', b'=', ..])
        ))
    }

    /// Pre-scan the delimiter after `<<` / `<<-` without consuming it from the token stream.
    fn prescan_heredoc_delim(&mut self, strip_tabs: bool) -> LRes {
        let mut i = self.at;
        let mut next_charge = i;
        while i < self.src.len() && matches!(self.src[i], b' ' | b'\t') {
            if self.depth_cap < DEPTH_CAP { self.charge_scan(i, &mut next_charge)?; }
            i += 1;
        }
        if i >= self.src.len() || is_delimiter(self.src[i]) {
            return Ok(());
        }
        let mut delim = KBytes::new_in(self.budget);
        let mut quoted = false;
        while i < self.src.len() && !is_delimiter(self.src[i]) {
            if self.depth_cap < DEPTH_CAP { self.charge_scan(i, &mut next_charge)?; }
            match self.src[i] {
                b'\'' | b'$' if self.src[i] == b'\'' || self.src.get(i + 1) == Some(&b'\'') => {
                    let allow_esc = self.src[i] == b'$';
                    quoted = true;
                    i += if allow_esc { 2 } else { 1 };
                    let start = i;
                    while i < self.src.len() && self.src[i] != b'\'' {
                        if self.depth_cap < DEPTH_CAP { self.charge_scan(i, &mut next_charge)?; }
                        if allow_esc && self.src[i] == b'\\' && i + 1 < self.src.len() {
                            i += 2;
                            continue;
                        }
                        i += 1;
                    }
                    if i >= self.src.len() {
                        let line = self.line;
                        return Err(self.fail_eof_lexer(
                            line,
                            "unexpected EOF while looking for matching `''",
                        ));
                    }
                    delim.try_extend_from_slice(self.src.get(start..i).unwrap_or(b"")).map_err(|e| self.fail_mem(e))?;
                    i += 1;
                }
                b'"' | b'$' if self.src[i] == b'"' || self.src.get(i + 1) == Some(&b'"') => {
                    quoted = true;
                    i += if self.src[i] == b'"' { 1 } else { 2 };
                    while let Some(&c) = self.src.get(i) {
                        if c == b'"' {
                            break;
                        }
                        if self.depth_cap < DEPTH_CAP { self.charge_scan(i, &mut next_charge)?; }
                        if c == b'\\' && i + 1 < self.src.len() {
                            i += 1;
                        }
                        let ch = self.src.get(i).copied().unwrap_or(0);
                        delim.try_push(ch).map_err(|e| self.fail_mem(e))?;
                        i += 1;
                    }
                    if i >= self.src.len() {
                        let line = self.line;
                        return Err(self.fail_eof_lexer(
                            line,
                            "unexpected EOF while looking for matching `\"'",
                        ));
                    }
                    i += 1;
                }
                b'$' if self.src.get(i + 1) == Some(&b'(') => {
                    let start = i;
                    i += 2;
                    let mut p = 1u32;
                    while i < self.src.len() && p > 0 {
                        if self.depth_cap < DEPTH_CAP { self.charge_scan(i, &mut next_charge)?; }
                        match self.src[i] {
                            b'(' => p += 1,
                            b')' => p -= 1,
                            _ => {}
                        }
                        i += 1;
                    }
                    if p != 0 {
                        let line = self.line;
                        return Err(self.fail_eof_lexer(
                            line,
                            "unexpected EOF while looking for matching `)'",
                        ));
                    }
                    delim.try_extend_from_slice(self.src.get(start..i).unwrap_or(b"")).map_err(|e| self.fail_mem(e))?;
                }
                b'\\' => {
                    quoted = true;
                    i += 1;
                    if i < self.src.len() {
                        delim.try_push(self.src[i]).map_err(|e| self.fail_mem(e))?;
                        i += 1;
                    }
                }
                c => {
                    delim.try_push(c).map_err(|e| self.fail_mem(e))?;
                    i += 1;
                }
            }
        }
        let span = self.push_bytes(&delim)?;
        if let Err(e) = self.pending_heredocs.try_push(PendingHeredoc {
            delim: span,
            strip_tabs,
            quoted,
        }) {
            return Err(self.fail_mem(e));
        }
        Ok(())
    }

    #[inline(never)]
    fn read_heredocs(&mut self) -> LRes {
        let pending = core::mem::replace(&mut self.pending_heredocs, KVec::new_in(self.budget));
        for hd in pending.iter() {
            let src_start = self.at;
            let pos = self.pos();
            let mut body = KBytes::new_in(self.budget);
            while self.at < self.src.len() {
                self.checkpoint()?;
                let line_start = self.at;
                let line_num = self.line;
                while let Some(b) = self.peek() {
                    self.checkpoint()?;
                    if b == b'\n' {
                        break;
                    }
                    self.advance_one();
                }
                let line_end = self.at;
                let had_nl = if self.peek() == Some(b'\n') {
                    self.advance_one();
                    true
                } else {
                    false
                };
                let raw_line = self.src.get(line_start..line_end).unwrap_or(b"");
                let check = if hd.strip_tabs {
                    strip_leading_tabs(raw_line)
                } else {
                    raw_line
                };
                if check == hd.delim.get(&self.bytes) {
                    break;
                }
                let content_line = check;
                let joins = !hd.quoted && had_nl && has_odd_trailing_backslashes(content_line);
                let added = if joins { content_line.len() - 1 } else { content_line.len() + 1 };
                if (body.len() + added) as u64 > self.max_heredoc_size {
                    if self.depth_cap < DEPTH_CAP { return Err(()); }
                    return Err(self.fail_heredoc_limit(line_num));
                }
                if joins {
                    body.try_extend_from_slice(content_line.get(..added).unwrap_or(b"")).map_err(|e| self.fail_mem(e))?;
                } else {
                    body.try_extend_from_slice(content_line).map_err(|e| self.fail_mem(e))?;
                    body.try_push(b'\n').map_err(|e| self.fail_mem(e))?;
                }
            }
            let text = self.push_bytes(&body)?;
            self.emit(TokenKind::HeredocContent, text, src_start, pos, hd.quoted)?;
        }
        Ok(())
    }
}

struct ScanFrame {
    outer_depth: u32,
    kind: ScanKind,
}

#[derive(Clone, Copy)]
enum ScanPush {
    DoubleQuote,
    BraceExpand,
    ArithSubst,
    LegacyArith,
    ProcOrCmdSubst,
    BalancedParens,
    ArrayLiteral,
    BalancedBrackets,
}

enum ScanAction {
    None,
    Pop,
    Push(ScanPush),
}

#[derive(Clone, Copy)]
enum DelimEof {
    None,
    Brace,
    Bracket,
    Array,
}

enum ScanKind {
    DoubleQuote { open_line: u32 },
    ArithSubst { depth: u32 },
    Delim { open: u8, close: u8, eof: DelimEof, allow_subst: bool, depth: u32 },
    ProcOrCmdSubst {
        paren_depth: u32,
        case_depth: u32,
        in_case_pat: bool,
        word_start: bool,
        word_buf: [u8; 4],
        word_len: u8,
    },
}

#[cold]
#[inline(never)]
fn make_err_bytes(budget: &Budget, parts: &[&[u8]]) -> Result<KBytes, MemError> {
    let mut out = KBytes::new_in(budget);
    for p in parts {
        out.try_extend_from_slice(p)?;
    }
    Ok(out)
}

#[cold]
#[inline(never)]
pub(super) fn make_parser_err(pos: Pos, budget: &Budget, parts: &[&[u8]]) -> Error {
    match make_err_bytes(budget, parts) {
        Ok(message) => Error::Parser { line: pos.line, col: pos.col, message },
        Err(e) => Error::Memory(e),
    }
}

#[cold]
#[inline(never)]
fn make_lexer_err(line: u32, budget: &Budget, parts: &[&[u8]]) -> Error {
    match make_err_bytes(budget, parts) {
        Ok(message) => Error::Lexer { line, message },
        Err(e) => Error::Memory(e),
    }
}

#[cold]
#[inline(never)]
fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    loop {
        i -= 1;
        if let Some(slot) = buf.get_mut(i) {
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    buf.get(i..).unwrap_or(b"0")
}

#[cold]
#[inline(never)]
fn err_token_cap(budget: &Budget, total_tokens: usize) -> Error {
    let mut buf = [0u8; 20];
    let num = fmt_u64(total_tokens as u64, &mut buf);
    make_parser_err(
        Pos { line: 1, col: 1 },
        budget,
        &[b"Too many tokens: ", num, b" exceeds limit of 100000"],
    )
}

pub fn is_delimiter(b: u8) -> bool {
    matches!(
        b,
        b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>'
    )
}

fn strip_leading_tabs(mut s: &[u8]) -> &[u8] {
    while let Some(rest) = s.strip_prefix(b"\t") {
        s = rest;
    }
    s
}

fn has_odd_trailing_backslashes(s: &[u8]) -> bool {
    s.iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 1
}

fn is_assign_lhs(lhs: &[u8]) -> bool {
    let lhs = lhs.strip_suffix(b"+").unwrap_or(lhs);
    if identifier(lhs) {
        return true;
    }
    // Check `ident[...]`
    let Some(lb) = lhs.iter().position(|&b| b == b'[') else {
        return false;
    };
    lb > 0 && identifier(&lhs[..lb]) && lhs.ends_with(b"]")
}

fn skip_quoted_counting(
    src: &[u8],
    mut i: usize,
    quote: u8,
    allow_esc: bool,
    target: u8,
    rem: &mut usize,
) -> usize {
    while i < src.len() {
        let b = src[i];
        if allow_esc && b == b'\\' && i + 1 < src.len() {
            if src[i + 1] == target {
                *rem = rem.saturating_sub(1);
            }
            i += 2;
            continue;
        }
        if b == quote {
            return i + 1;
        }
        if b == target {
            *rem = rem.saturating_sub(1);
        }
        i += 1;
    }
    src.len()
}

/// Checks if raw token bytes start with an unquoted assignment LHS followed by `=` or `+=`.
pub fn is_assignment_word(buf: &[u8]) -> bool {
    let mut i = 0;
    if !buf.first().is_some_and(|&b| ident_start(b)) {
        return false;
    }
    while i < buf.len() && ident_byte(buf[i]) {
        i += 1;
    }
    if buf.get(i) == Some(&b'[') {
        i += 1;
        let mut depth = 1u32;
        while i < buf.len() && depth > 0 {
            match buf[i] {
                b'\\' if i + 1 < buf.len() => i += 2,
                b'\'' => i = super::word::skip_quoted(buf, i + 1, b'\'', false),
                b'"' => i = super::word::skip_quoted(buf, i + 1, b'"', true),
                b'[' => { depth += 1; i += 1; }
                b']' => { depth -= 1; i += 1; }
                _ => i += 1,
            }
        }
        if depth != 0 {
            return false;
        }
    }
    if buf.get(i) == Some(&b'+') {
        i += 1;
    }
    buf.get(i) == Some(&b'=')
}

/// Decode ANSI-C `$'...'` body bytes (between the quotes) per spec section 5.4.8.
pub fn decode_ansic(body: &[u8], out: &mut KVec<u8>, budget: &Budget) -> Result<(), crate::mem::MemError> {
    let mut i = 0;
    let mut byte_run = KBytes::new_in(budget);
    while i < body.len() {
        if body[i] != b'\\' {
            flush_byte_run(&mut byte_run, out)?;
            out.try_push(body[i])?;
            i += 1;
            continue;
        }
        let Some(&next) = body.get(i + 1) else {
            flush_byte_run(&mut byte_run, out)?;
            out.try_push(b'\\')?;
            i += 1;
            continue;
        };
        if next == b'x' {
            if let Some((val, used)) = parse_hex_escape(body.get(i + 2..).unwrap_or(b""), 2) {
                byte_run.try_push(val as u8)?;
                i += 2 + used;
            } else {
                flush_byte_run(&mut byte_run, out)?;
                out.try_extend_from_slice(b"\\x")?;
                i += 2;
            }
            continue;
        }
        flush_byte_run(&mut byte_run, out)?;
        match next {
            b'a' => { out.try_push(0x07)?; i += 2; }
            b'b' => { out.try_push(0x08)?; i += 2; }
            b'e' | b'E' => { out.try_push(0x1B)?; i += 2; }
            b'f' => { out.try_push(0x0C)?; i += 2; }
            b'n' => { out.try_push(0x0A)?; i += 2; }
            b'r' => { out.try_push(0x0D)?; i += 2; }
            b't' => { out.try_push(0x09)?; i += 2; }
            b'v' => { out.try_push(0x0B)?; i += 2; }
            b'\\' => { out.try_push(b'\\')?; i += 2; }
            b'\'' => { out.try_push(b'\'')?; i += 2; }
            b'"' => { out.try_push(b'"')?; i += 2; }
            b'u' => {
                if let Some((val, used)) = parse_hex_escape(body.get(i + 2..).unwrap_or(b""), 4) {
                    let ch = char::from_u32(val).unwrap_or(char::REPLACEMENT_CHARACTER);
                    let mut enc = [0u8; 4];
                    out.try_extend_from_slice(ch.encode_utf8(&mut enc).as_bytes())?;
                    i += 2 + used;
                } else {
                    out.try_extend_from_slice(b"\\u")?;
                    i += 2;
                }
            }
            b'0'..=b'7' => {
                let rem = body.get(i + 1..).unwrap_or(b"");
                let mut oct_len = 0usize;
                let mut val: u32 = 0;
                for &d in rem.iter().take(3) {
                    if !matches!(d, b'0'..=b'7') {
                        break;
                    }
                    val = val * 8 + (d - b'0') as u32;
                    oct_len += 1;
                }
                let ch = char::from_u32(val & 0xFF).unwrap_or('\0');
                if val < 0x80 {
                    out.try_push(val as u8)?;
                } else {
                    let mut enc = [0u8; 4];
                    out.try_extend_from_slice(ch.encode_utf8(&mut enc).as_bytes())?;
                }
                i += 1 + oct_len;
            }
            b'c' => {
                if let Some(&ch) = body.get(i + 2) {
                    out.try_push(ch & 0x1F)?;
                    i += 3;
                } else {
                    // `\c` directly before closing `'` -> `0x27 & 0x1F = 0x07`
                    out.try_push(b'\'' & 0x1F)?;
                    i += 2;
                }
            }
            other => {
                out.try_push(b'\\')?;
                out.try_push(other)?;
                i += 2;
            }
        }
    }
    flush_byte_run(&mut byte_run, out)?;
    Ok(())
}

/// Decodes consecutive `\xHH` bytes as UTF-8 with per-byte Latin-1 recovery (`U+00XX`).
fn flush_byte_run(run: &mut KBytes, out: &mut KVec<u8>) -> Result<(), crate::mem::MemError> {
    if run.is_empty() {
        return Ok(());
    }
    for chunk in run.utf8_chunks() {
        out.try_extend_from_slice(chunk.valid().as_bytes())?;
        for &b in chunk.invalid() {
            let mut enc = [0u8; 4];
            out.try_extend_from_slice((b as char).encode_utf8(&mut enc).as_bytes())?;
        }
    }
    run.clear();
    Ok(())
}

fn parse_hex_escape(rem: &[u8], max: usize) -> Option<(u32, usize)> {
    let inspect_len = rem.len().min(max);
    let inspect = rem.get(..inspect_len).unwrap_or(b"");
    let hex_len = inspect.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    if hex_len == 0 {
        return None;
    }
    let mut val = 0u32;
    for &d in inspect.iter().take(hex_len) {
        val = val * 16 + hex_val(d) as u32;
    }
    Some((val, inspect_len))
}

fn hex_val(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'a'..=b'f' => b - b'a' + 10,
        b'A'..=b'F' => b - b'A' + 10,
        _ => 0,
    }
}
