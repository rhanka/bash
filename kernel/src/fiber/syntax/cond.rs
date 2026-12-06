//! Conditional command `[[ ... ]]` explicit-stack parser (precedence, unary/binary ops, `=~`, extglob `!(...)`).
use super::ast::{CondBinOp, CondExpr, CondId, CondUnaryOp, WordId};
use super::lexer::TokenKind;
use super::parser::{BufSrc, OriginInfo, ParseCtx, ParseFrame, ParseResult, SliceRef};
use super::Error;
use crate::mem::KBytes;

#[derive(Clone, Copy)]
enum CondPhase {
    StartOr,
    StartNot,
    Primary,
    AfterGroup,
    AfterGroupNewlines(CondId),
    AfterUnaryWord(CondUnaryOp),
    AfterLhsWord,
    AfterRhsWord { op: CondBinOp, left: WordId, pop_temp: bool },
    AfterAnd,
    AfterAndOp,
    AfterOr,
    AfterOrOp,
}

pub(super) struct CondFrame {
    or_left: Option<CondId>,
    and_left: Option<CondId>,
    negations: usize,
    phase: CondPhase,
}

impl CondFrame {
    pub(super) fn new() -> Self {
        Self {
            or_left: None,
            and_left: None,
            negations: 0,
            phase: CondPhase::StartOr,
        }
    }
}

impl ParseCtx<'_, '_> {
    #[inline(never)]
    pub(super) fn step_cond(&mut self, mut f: CondFrame, root_source: &[u8]) -> Result<(), Error> {
        loop {
            match f.phase {
                CondPhase::StartOr => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    f.phase = CondPhase::StartNot;
                }
                CondPhase::StartNot => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::Bang {
                        self.cur_step()?;
                        self.cur_advance();
                        f.negations += 1;
                    } else {
                        f.phase = CondPhase::Primary;
                    }
                }
                CondPhase::Primary => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    self.cur_step()?;
                    match self.cur_kind() {
                        TokenKind::DBrackEnd
                        | TokenKind::Eof
                        | TokenKind::AndAnd
                        | TokenKind::OrOr
                        | TokenKind::RParen => {
                            return Err(self.err_static_here("Expected conditional expression"));
                        }
                        TokenKind::LParen => {
                            self.cur_advance();
                            let pos = self.cur_pos();
                            self.enter_depth(pos)?;
                            f.phase = CondPhase::AfterGroup;
                            self.push_frame(ParseFrame::Cond(f))?;
                            self.push_frame(ParseFrame::Cond(CondFrame::new()))?;
                            return Ok(());
                        }
                        _ => {}
                    }

                    // Check unary operator (only when not quoted and not followed by a binary operator).
                    if !self.cur_is_quoted() {
                        if let Some(op) = match_unary_op(self.cur_lexeme()) {
                            if self.peek_cond_binary_op(1).is_none() {
                                let op_text = self.cur_lexeme();
                                let mut op_copy = [0u8; 4];
                                let op_len = op_text.len().min(op_copy.len());
                                op_copy[..op_len].copy_from_slice(&op_text[..op_len]);
                                self.cur_advance();
                                if matches!(
                                    self.cur_kind(),
                                    TokenKind::DBrackEnd
                                        | TokenKind::Eof
                                        | TokenKind::AndAnd
                                        | TokenKind::OrOr
                                        | TokenKind::RParen
                                        | TokenKind::Newline
                                ) {
                                    return Err(self.err_expected_operand(&op_copy[..op_len]));
                                }
                                f.phase = CondPhase::AfterUnaryWord(op);
                                self.push_frame(ParseFrame::Cond(f))?;
                                self.start_consume_word(false, root_source)?;
                                return Ok(());
                            }
                        }
                    }

                    f.phase = CondPhase::AfterLhsWord;
                    self.push_frame(ParseFrame::Cond(f))?;
                    self.start_consume_word(false, root_source)?;
                    return Ok(());
                }
                CondPhase::AfterGroup => {
                    let ParseResult::Cond(inner) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    f.phase = CondPhase::AfterGroupNewlines(inner);
                }
                CondPhase::AfterGroupNewlines(inner) => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::RParen)?;
                    let expr = self.ast.push_cond(CondExpr::Group(inner))?;
                    self.cond_apply_not(&mut f, expr)?;
                }
                CondPhase::AfterUnaryWord(op) => {
                    let ParseResult::Word(operand) = self.take_ret() else {
                        unreachable!();
                    };
                    let expr = self.ast.push_cond(CondExpr::Unary { op, operand })?;
                    self.cond_apply_not(&mut f, expr)?;
                }
                CondPhase::AfterLhsWord => {
                    let ParseResult::Word(left) = self.take_ret() else {
                        unreachable!();
                    };
                    if let Some(op) = self.peek_cond_binary_op(0) {
                        self.cur_advance();
                        if op == CondBinOp::RegexMatch {
                            let (slice, origin, err_pos) =
                                self.collect_regex_word(root_source)?;
                            f.phase = CondPhase::AfterRhsWord { op, left, pop_temp: true };
                            self.push_frame(ParseFrame::Cond(f))?;
                            self.start_word(slice, err_pos, origin, false, true, true, false)?;
                            return Ok(());
                        }
                        if matches!(op, CondBinOp::StrEq | CondBinOp::StrNe)
                            && self.cur_kind() == TokenKind::Bang
                            && self.cur_peek_kind(1) == TokenKind::LParen
                        {
                            if let Some((slice, origin, err_pos)) =
                                self.try_collect_extglob_negation(root_source)?
                            {
                                f.phase = CondPhase::AfterRhsWord { op, left, pop_temp: true };
                                self.push_frame(ParseFrame::Cond(f))?;
                                self.start_word(slice, err_pos, origin, false, true, true, false)?;
                                return Ok(());
                            }
                        }
                        if self.cur_kind() == TokenKind::Eof {
                            return Err(self.err_static_here("Expected conditional expression"));
                        }
                        f.phase = CondPhase::AfterRhsWord { op, left, pop_temp: false };
                        self.push_frame(ParseFrame::Cond(f))?;
                        self.start_consume_word(false, root_source)?;
                        return Ok(());
                    }
                    let expr = self.ast.push_cond(CondExpr::Word(left))?;
                    self.cond_apply_not(&mut f, expr)?;
                }
                CondPhase::AfterRhsWord { op, left, pop_temp } => {
                    let ParseResult::Word(right) = self.take_ret() else {
                        unreachable!();
                    };
                    if pop_temp {
                        self.bufs.pop();
                    }
                    let expr = self.ast.push_cond(CondExpr::Binary { op, left, right })?;
                    self.cond_apply_not(&mut f, expr)?;
                }
                CondPhase::AfterAnd => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::AndAnd {
                        self.cur_advance();
                        f.phase = CondPhase::AfterAndOp;
                    } else {
                        let a = f.and_left.take().unwrap();
                        f.or_left = Some(match f.or_left {
                            Some(l) => self.ast.push_cond(CondExpr::Or { left: l, right: a })?,
                            None => a,
                        });
                        f.phase = CondPhase::AfterOr;
                    }
                }
                CondPhase::AfterAndOp => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    f.phase = CondPhase::StartNot;
                }
                CondPhase::AfterOr => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::OrOr {
                        self.cur_advance();
                        f.phase = CondPhase::AfterOrOp;
                    } else {
                        self.ret = ParseResult::Cond(f.or_left.unwrap());
                        return Ok(());
                    }
                }
                CondPhase::AfterOrOp => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Cond(f))?;
                        return Ok(());
                    }
                    f.phase = CondPhase::StartNot;
                }
            }
        }
    }

        Ok(self.ctx.ast.push_cond(CondExpr::Word(left))?)
    }

    fn peek_binary_op(&self, offset: usize) -> Option<CondBinOp> {
        let tok = self.lex.get(self.at + offset)?;
        if tok.quoted {
            return None;
        }
        match tok.kind {
            TokenKind::Less => Some(CondBinOp::StrLt),
            TokenKind::Great => Some(CondBinOp::StrGt),
            TokenKind::Word | TokenKind::Name => match tok.text.get(&self.lex.bytes) {
                b"==" | b"=" => Some(CondBinOp::StrEq),
                b"!=" => Some(CondBinOp::StrNe),
                b"=~" => Some(CondBinOp::RegexMatch),
                b"-eq" => Some(CondBinOp::Eq),
                b"-ne" => Some(CondBinOp::Ne),
                b"-lt" => Some(CondBinOp::Lt),
                b"-le" => Some(CondBinOp::Le),
                b"-gt" => Some(CondBinOp::Gt),
                b"-ge" => Some(CondBinOp::Ge),
                b"-nt" => Some(CondBinOp::Nt),
                b"-ot" => Some(CondBinOp::Ot),
                b"-ef" => Some(CondBinOp::Ef),
                _ => None,
            },
            _ => None,
        }
    }

    fn consume_cond_word(&mut self) -> Result<WordId, Error> {
        self.consume_word(false)
    }

    fn try_consume_extglob_negation(&mut self) -> Result<Option<WordId>, Error> {
        // Scan ahead from `!` + `(` to find matching `)`.
        let mut idx = self.at + 2;
        let mut depth = 1u32;
        while idx < self.lex.len() && depth > 0 {
            match self.lex.at(idx).kind {
                TokenKind::LParen => depth += 1,
                TokenKind::RParen => depth -= 1,
                TokenKind::DBrackEnd | TokenKind::Eof => return Ok(None),
                _ => {}
            }
            idx += 1;
        }
        if depth != 0 {
            return Ok(None);
        }
        let after = self.lex.get(idx).map_or(TokenKind::Eof, |t| t.kind);
        if !matches!(
            after,
            TokenKind::DBrackEnd | TokenKind::AndAnd | TokenKind::OrOr | TokenKind::RParen
        ) {
            return Ok(None);
        }
        let start = self.src_start();
        let mut buf = KBytes::new_in(self.ctx.budget);
        let mut prev_end: Option<u32> = None;
        while self.at < idx {
            let tok = self.lex.at(self.at);
            if let Some(pe) = prev_end {
                if tok.src_start > pe {
                    buf.try_push(b' ')?;
                }
            }
            buf.try_extend_from_slice(tok.text.get(&self.lex.bytes))?;
            prev_end = Some(tok.src_end);
            self.advance();
        }
        self.set_buffer_origin(&buf, start)?;
        let err_pos = self.pos();
        Ok(Some(parse_word_no_brace(&buf, err_pos, self.ctx)?))
    }

    fn consume_regex_word(&mut self) -> Result<WordId, Error> {
        if matches!(
            self.kind(),
            TokenKind::DBrackEnd
                | TokenKind::Eof
                | TokenKind::AndAnd
                | TokenKind::OrOr
                | TokenKind::RParen
                | TokenKind::Newline
        ) {
            return Err(self.error_here(format_args!("Expected regex pattern after =~")));
        }
        let start = self.src_start();
        let mut buf = KBytes::new_in(self.ctx.budget);
        let mut paren_depth = 0u32;
        let mut prev_end: Option<u32> = None;

        loop {
            let kind = self.kind();
            if kind == TokenKind::Eof || kind == TokenKind::DBrackEnd || kind == TokenKind::Newline
            {
                break;
            }
            if paren_depth == 0
                && matches!(
                    kind,
                    TokenKind::AndAnd | TokenKind::OrOr | TokenKind::RParen
                )
            {
                break;
            }
            let tok = self.lex.at(self.at);
            if let Some(pe) = prev_end {
                if paren_depth == 0 && tok.src_start > pe {
                    // Whitespace separates another word (e.g. `[[ a =~ b c ]]`): stop!
                    break;
                }
                if tok.src_start > pe {
                    buf.try_push(b' ')?;
                }
            }
            if kind == TokenKind::LParen {
                paren_depth += 1;
            } else if kind == TokenKind::RParen && paren_depth > 0 {
                paren_depth -= 1;
            }
            buf.try_extend_from_slice(tok.text.get(&self.lex.bytes))?;
            prev_end = Some(tok.src_end);
            self.advance();
        }
        self.set_buffer_origin(&buf, start)?;
        let err_pos = self.pos();
        parse_word_no_brace(&buf, err_pos, self.ctx)
    }
}

fn match_unary_op(lexeme: &[u8]) -> Option<CondUnaryOp> {
    match lexeme {
        b"-a" => Some(CondUnaryOp::ExistsA),
        b"-b" => Some(CondUnaryOp::BlockB),
        b"-c" => Some(CondUnaryOp::CharC),
        b"-d" => Some(CondUnaryOp::DirD),
        b"-e" => Some(CondUnaryOp::ExistsE),
        b"-f" => Some(CondUnaryOp::FileF),
        b"-g" => Some(CondUnaryOp::SetgidG),
        b"-h" => Some(CondUnaryOp::SymlinkH),
        b"-k" => Some(CondUnaryOp::StickyK),
        b"-L" => Some(CondUnaryOp::SymlinkL),
        b"-n" => Some(CondUnaryOp::NonEmptyN),
        b"-o" => Some(CondUnaryOp::OptionO),
        b"-p" => Some(CondUnaryOp::PipeP),
        b"-r" => Some(CondUnaryOp::ReadableR),
        b"-s" => Some(CondUnaryOp::NonZeroSizeS),
        b"-t" => Some(CondUnaryOp::TerminalT),
        b"-u" => Some(CondUnaryOp::SetuidU),
        b"-v" => Some(CondUnaryOp::VarSetV),
        b"-w" => Some(CondUnaryOp::WritableW),
        b"-x" => Some(CondUnaryOp::ExecutableX),
        b"-z" => Some(CondUnaryOp::EmptyZ),
        b"-N" => Some(CondUnaryOp::ModifiedN),
        b"-O" => Some(CondUnaryOp::OwnUidO),
        b"-G" => Some(CondUnaryOp::OwnGidG),
        b"-S" => Some(CondUnaryOp::SocketS),
        _ => None,
    }
}
