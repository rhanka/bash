//! Conditional command `[[ ... ]]` explicit-stack parser (precedence, unary/binary ops, `=~`, extglob `!(...)`).
use super::ast::{CondBinOp, CondExpr, CondId, CondUnaryOp, WordId};
use super::lexer::{make_parser_err, TokenKind};
use super::parser::{opt_u32, OriginInfo, PRes, ParseCtx, ParseFrame, SliceRef, NONE_U32};
use crate::mem::KBytes;

#[derive(Clone, Copy)]
enum CondPhase {
    StartNot,
    Primary,
    AfterGroup,
    AfterGroupNewlines(CondId),
    AfterUnaryWord(CondUnaryOp),
    AfterLhsWord,
    AfterRhsWord { op: CondBinOp, left: WordId, pop_temp: bool },
    AfterAnd,
    AfterOr,
}

#[derive(Clone, Copy)]
pub(super) struct CondFrame {
    or_left: u32,
    and_left: u32,
    negations: u32,
    phase: CondPhase,
}

impl CondFrame {
    pub(super) fn new() -> Self {
        Self {
            or_left: NONE_U32,
            and_left: NONE_U32,
            negations: 0,
            phase: CondPhase::StartNot,
        }
    }
}

impl ParseCtx<'_, '_> {
    pub(super) fn step_cond(&mut self, mut f: CondFrame, root_source: &[u8]) -> PRes {
        loop {
            match f.phase {
                CondPhase::StartNot => {
                    if self.skip_newlines_then_attach(ParseFrame::Cond(f))? {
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
                    if self.skip_newlines_then_attach(ParseFrame::Cond(f))? {
                        return Ok(());
                    }
                    self.cur_step()?;
                    match self.cur_kind() {
                        TokenKind::DBrackEnd
                        | TokenKind::Eof
                        | TokenKind::AndAnd
                        | TokenKind::OrOr
                        | TokenKind::RParen => {
                            return Err(self.fail_static("Expected conditional expression"));
                        }
                        TokenKind::LParen => {
                            self.cur_advance();
                            let pos = self.cur_pos();
                            self.enter_depth(pos)?;
                            f.phase = CondPhase::AfterGroup;
                            self.push_frame(ParseFrame::Cond(f))?;
                            return self.push_frame(ParseFrame::Cond(CondFrame::new()));
                        }
                        _ => {}
                    }

                    // Check unary operator (only when not quoted and not followed by a binary operator).
                    if !self.cur_is_quoted() {
                        if let Some(op) = match_unary_op(self.cur_lexeme()) {
                            let next_is_bin = match self.peek_cond_binary_op(1) {
                                Some(CondBinOp::StrLt | CondBinOp::StrGt) => !is_cond_stop(self.cur_peek_kind(2)),
                                Some(_) => true,
                                None => false,
                            };
                            if !next_is_bin {
                                let op_text = self.cur_lexeme();
                                let mut op_copy = [0u8; 4];
                                let mut op_len = 0usize;
                                for (d, &s) in op_copy.iter_mut().zip(op_text) {
                                    *d = s;
                                    op_len += 1;
                                }
                                self.cur_advance();
                                if is_cond_stop(self.cur_kind()) {
                                    return Err(self.fail_expected_operand(op_copy.get(..op_len).unwrap_or(b"")));
                                }
                                if matches!(self.cur_kind(), TokenKind::Less | TokenKind::Great) {
                                    let msg = if self.cur_kind() == TokenKind::Less {
                                        "unexpected argument `<' to conditional unary operator"
                                    } else {
                                        "unexpected argument `>' to conditional unary operator"
                                    };
                                    return Err(self.fail_static(msg));
                                }
                                f.phase = CondPhase::AfterUnaryWord(op);
                                self.push_frame(ParseFrame::Cond(f))?;
                                return self.start_consume_word(false, root_source);
                            }
                        }
                    }

                    f.phase = CondPhase::AfterLhsWord;
                    self.push_frame(ParseFrame::Cond(f))?;
                    return self.start_consume_word(false, root_source);
                }
                CondPhase::AfterGroup => {
                    let inner = self.ret_cond();
                    self.leave_depth();
                    f.phase = CondPhase::AfterGroupNewlines(inner);
                }
                CondPhase::AfterGroupNewlines(inner) => {
                    if self.skip_newlines_then_attach(ParseFrame::Cond(f))? {
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::RParen)?;
                    self.cond_push_and_not(&mut f, CondExpr::Group(inner))?;
                }
                CondPhase::AfterUnaryWord(op) => {
                    let operand = self.ret_word();
                    self.cond_push_and_not(&mut f, CondExpr::Unary { op, operand })?;
                }
                CondPhase::AfterLhsWord => {
                    let left = self.ret_word();
                    if let Some(op) = self.peek_cond_binary_op(0) {
                        self.cur_advance();
                        let temp = if op == CondBinOp::RegexMatch {
                            Some(self.collect_regex_word(root_source)?)
                        } else if matches!(op, CondBinOp::StrEq | CondBinOp::StrNe)
                            && self.cur_kind() == TokenKind::Bang
                            && self.cur_peek_kind(1) == TokenKind::LParen
                        {
                            self.try_collect_extglob_negation(root_source)?
                        } else {
                            None
                        };
                        if let Some((slice, origin, err_pos)) = temp {
                            f.phase = CondPhase::AfterRhsWord { op, left, pop_temp: true };
                            self.push_frame(ParseFrame::Cond(f))?;
                            return self.start_word(slice, err_pos, origin, false, true, true, false);
                        }
                        if self.cur_kind() == TokenKind::Eof {
                            return Err(self.fail_static("Expected conditional expression"));
                        }
                        f.phase = CondPhase::AfterRhsWord { op, left, pop_temp: false };
                        self.push_frame(ParseFrame::Cond(f))?;
                        return self.start_consume_word(false, root_source);
                    }
                    self.cond_push_and_not(&mut f, CondExpr::Word(left))?;
                }
                CondPhase::AfterRhsWord { op, left, pop_temp } => {
                    let right = self.ret_word();
                    if pop_temp {
                        self.bufs.pop();
                    }
                    self.cond_push_and_not(&mut f, CondExpr::Binary { op, left, right })?;
                }
                CondPhase::AfterAnd => {
                    if self.skip_newlines_then_attach(ParseFrame::Cond(f))? {
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::AndAnd {
                        self.cur_advance();
                        f.phase = CondPhase::StartNot;
                    } else {
                        let a = CondId(f.and_left);
                        f.and_left = NONE_U32;
                        let next_or = match opt_u32(f.or_left) {
                            Some(l) => self.push_cond(CondExpr::Or { left: CondId(l), right: a })?,
                            None => a,
                        };
                        f.or_left = next_or.0;
                        f.phase = CondPhase::AfterOr;
                    }
                }
                CondPhase::AfterOr => {
                    if self.skip_newlines_then_attach(ParseFrame::Cond(f))? {
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::OrOr {
                        self.cur_advance();
                        f.phase = CondPhase::StartNot;
                    } else {
                        self.set_u32(f.or_left);
                        return Ok(());
                    }
                }
            }
        }
    }

    fn cond_push_and_not(&mut self, f: &mut CondFrame, node: CondExpr) -> PRes {
        let mut expr = self.push_cond(node)?;
        for _ in 0..f.negations {
            expr = self.push_cond(CondExpr::Not(expr))?;
        }
        f.negations = 0;
        let next_and = match opt_u32(f.and_left) {
            Some(l) => self.push_cond(CondExpr::And { left: CondId(l), right: expr })?,
            None => expr,
        };
        f.and_left = next_and.0;
        f.phase = CondPhase::AfterAnd;
        Ok(())
    }

    fn peek_cond_binary_op(&self, offset: usize) -> Option<CondBinOp> {
        const BIN_TOKS: &[u8] = b"==\0=\0!=\0=~\0-eq\0-ne\0-lt\0-le\0-gt\0-ge\0-nt\0-ot\0-ef";
        const BIN_OPS: [CondBinOp; 13] = [
            CondBinOp::StrEq, CondBinOp::StrEq, CondBinOp::StrNe, CondBinOp::RegexMatch,
            CondBinOp::Eq, CondBinOp::Ne, CondBinOp::Lt, CondBinOp::Le,
            CondBinOp::Gt, CondBinOp::Ge, CondBinOp::Nt, CondBinOp::Ot, CondBinOp::Ef,
        ];
        let s = self.cur_script();
        let tok = s.lex.get(s.at + offset)?;
        if tok.quoted {
            return None;
        }
        match tok.kind {
            TokenKind::Less => Some(CondBinOp::StrLt),
            TokenKind::Great => Some(CondBinOp::StrGt),
            TokenKind::Word | TokenKind::Name => {
                let text = tok.text.get(&s.lex.bytes);
                for (i, t) in BIN_TOKS.split(|&b| b == 0).enumerate() {
                    if text == t {
                        return BIN_OPS.get(i).copied();
                    }
                }
                None
            }
            _ => None,
        }
    }

    fn try_collect_extglob_negation(
        &mut self,
        root_source: &[u8],
    ) -> PRes<Option<(SliceRef, OriginInfo, super::ast::Pos)>> {
        let s = self.cur_script();
        let mut idx = s.at + 2;
        let mut depth = 1u32;
        while idx < s.lex.len() && depth > 0 {
            match s.lex.at(idx).kind {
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
        let after = s.lex.get(idx).map_or(TokenKind::Eof, |t| t.kind);
        if !matches!(
            after,
            TokenKind::DBrackEnd | TokenKind::AndAnd | TokenKind::OrOr | TokenKind::RParen
        ) {
            return Ok(None);
        }
        let start = self.cur_src_start();
        let mut buf = KBytes::new_in(self.budget);
        let mut prev_end: Option<u32> = None;
        while self.cur_script().at < idx {
            self.append_cur_token(&mut buf, &mut prev_end)?;
        }
        Ok(Some(self.push_temp_buf(buf, start, root_source)?))
    }

    fn collect_regex_word(
        &mut self,
        root_source: &[u8],
    ) -> PRes<(SliceRef, OriginInfo, super::ast::Pos)> {
        if is_cond_stop(self.cur_kind()) {
            return Err(self.fail_static("Expected regex pattern after =~"));
        }
        let start = self.cur_src_start();
        let mut buf = KBytes::new_in(self.budget);
        let mut paren_depth = 0u32;
        let mut prev_end: Option<u32> = None;

        loop {
            let kind = self.cur_kind();
            if kind == TokenKind::Eof || kind == TokenKind::DBrackEnd || kind == TokenKind::Newline {
                break;
            }
            if paren_depth == 0
                && matches!(kind, TokenKind::AndAnd | TokenKind::OrOr | TokenKind::RParen)
            {
                break;
            }
            if let Some(pe) = prev_end {
                if paren_depth == 0 && self.cur_src_start() > pe {
                    break;
                }
            }
            if kind == TokenKind::LParen {
                paren_depth += 1;
            } else if kind == TokenKind::RParen && paren_depth > 0 {
                paren_depth -= 1;
            }
            self.append_cur_token(&mut buf, &mut prev_end)?;
        }
        self.push_temp_buf(buf, start, root_source)
    }

    #[cold]
    #[inline(never)]
    fn fail_expected_operand(&mut self, op: &[u8]) {
        let e = make_parser_err(self.cur_pos(), self.budget, &[b"Expected operand after ", op]);
        self.fail(e);
    }
}

fn is_cond_stop(kind: TokenKind) -> bool {
    kind.in_mask(
        TokenKind::DBrackEnd.bit()
            | TokenKind::Eof.bit()
            | TokenKind::AndAnd.bit()
            | TokenKind::OrOr.bit()
            | TokenKind::RParen.bit()
            | TokenKind::Newline.bit(),
    )
}

fn match_unary_op(lexeme: &[u8]) -> Option<CondUnaryOp> {
    const CHARS: &[u8; 26] = b"abcdefgkLhoprstuvwxzNOGSRn";
    const OPS: [CondUnaryOp; 26] = [
        CondUnaryOp::ExistsA, CondUnaryOp::BlockB, CondUnaryOp::CharC, CondUnaryOp::DirD,
        CondUnaryOp::ExistsE, CondUnaryOp::FileF, CondUnaryOp::SetgidG, CondUnaryOp::StickyK,
        CondUnaryOp::SymlinkL, CondUnaryOp::SymlinkH, CondUnaryOp::OptionO, CondUnaryOp::PipeP,
        CondUnaryOp::ReadableR, CondUnaryOp::NonZeroSizeS, CondUnaryOp::TerminalT,
        CondUnaryOp::SetuidU, CondUnaryOp::VarSetV, CondUnaryOp::WritableW,
        CondUnaryOp::ExecutableX, CondUnaryOp::EmptyZ, CondUnaryOp::ModifiedN,
        CondUnaryOp::OwnUidO, CondUnaryOp::OwnGidG, CondUnaryOp::SocketS,
        CondUnaryOp::NamerefR, CondUnaryOp::NonEmptyN,
    ];
    if lexeme.len() != 2 || lexeme.first() != Some(&b'-') {
        return None;
    }
    let ch = lexeme.get(1).copied()?;
    CHARS.iter().position(|&c| c == ch).and_then(|i| OPS.get(i).copied())
}
