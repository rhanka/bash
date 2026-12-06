//! Zero-recursion explicit-stack bash parser covering all 12 command kinds,
//! all 12 redirection operators, deferred root `}`/`)` errors, shared sub-parser caps,
//! and a flat fast path for plain simple commands.
use super::ast::{
    ArithExpr, ArithId, Assign, Ast, BraceItem, CaseItem, CaseTerm, CmdId, Command, CondExpr,
    CondId, IfClause, ListOp, ParamExpand, Pipeline, Pos, Redir, RedirOp, RedirTarget, SimpleCmd,
    Span, Stmt, StmtId, WordId, WordPart,
};
use super::cond::CondFrame;
use super::lexer::{lex, LexOutput, Token, TokenKind};
use super::word::is_plain_word;
use super::{parser_err, Error, ANALYSIS_ARGV, DEPTH_CAP, STEP_CAP, TOKEN_CAP, TOP_STMT_CAP};
use crate::mem::{Budget, KBytes, KVec, MemError};
use crate::util::parse_u64;

pub(super) type PRes<T = ()> = Result<T, ()>;

pub(super) const NONE_U32: u32 = u32::MAX;
pub(super) const NONE_SPAN: Span = Span { start: u32::MAX, end: 0 };

#[inline]
pub(super) const fn opt_u32(v: u32) -> Option<u32> {
    if v == NONE_U32 { None } else { Some(v) }
}

#[inline]
pub(super) const fn pack_u32(v: Option<u32>) -> u32 {
    match v {
        Some(x) => x,
        None => NONE_U32,
    }
}

#[inline]
pub(super) const fn opt_span(s: Span) -> Option<Span> {
    if s.start == NONE_U32 { None } else { Some(s) }
}

#[inline]
pub(super) const fn pack_span(s: Option<Span>) -> Span {
    match s {
        Some(x) => x,
        None => NONE_SPAN,
    }
}

#[derive(Clone, Copy)]
pub(super) struct SliceRef {
    buf_id: u32,
    pub(super) start: u32,
    pub(super) end: u32,
}

impl SliceRef {
    const TEMP_BIT: u32 = 0x8000_0000;
    pub(super) const NONE: Self = Self { buf_id: u32::MAX, start: u32::MAX, end: 0 };

    #[inline]
    pub(super) const fn script(idx: u32, start: u32, end: u32) -> Self {
        Self { buf_id: idx, start, end }
    }

    #[inline]
    pub(super) const fn temp(idx: u32, start: u32, end: u32) -> Self {
        Self { buf_id: idx | Self::TEMP_BIT, start, end }
    }

    #[inline]
    pub(super) const fn is_none(self) -> bool {
        self.start == u32::MAX
    }

    #[inline]
    pub(super) const fn len(self) -> usize {
        (self.end - self.start) as usize
    }

    #[inline]
    pub(super) const fn sub(self, rel_start: usize, rel_end: usize) -> Self {
        Self {
            buf_id: self.buf_id,
            start: self.start + rel_start as u32,
            end: self.start + rel_end as u32,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct OriginInfo {
    origin: u32,
    enclosing: Span,
}

impl OriginInfo {
    pub(super) const NONE: Self = Self { origin: NONE_U32, enclosing: NONE_SPAN };

    #[inline]
    pub(super) fn from_opts(origin: Option<usize>, enclosing: Option<Span>) -> Self {
        Self {
            origin: origin.map_or(NONE_U32, |o| o as u32),
            enclosing: pack_span(enclosing),
        }
    }

    #[inline]
    pub(super) fn origin_opt(self) -> Option<usize> {
        opt_u32(self.origin).map(|o| o as usize)
    }

    #[inline]
    pub(super) fn enclosing_opt(self) -> Option<Span> {
        opt_span(self.enclosing)
    }

    #[inline]
    pub(super) fn sub(self, start: usize, end: usize) -> Self {
        let exact = self.origin_opt().map(|b| b + start);
        let enclosing = exact.map(|i| Span::new(i, i + (end - start))).or_else(|| self.enclosing_opt());
        Self::from_opts(exact, enclosing)
    }

    #[inline]
    pub(super) fn span_or_enclosing(self, len: usize) -> Option<Span> {
        self.origin_opt().map(|i| Span::new(i, i + len)).or_else(|| self.enclosing_opt())
    }
}

pub(super) struct ScriptState {
    pub(super) lex: LexOutput,
    pub(super) at: usize,
    pub(super) origin: Option<usize>,
    pub(super) enclosing: Option<Span>,
    /// Packed `(redir_idx << 2) | (strip_tabs as u32) | ((quoted as u32) << 1)`.
    pending_heredocs: KVec<u32>,
}

pub(super) enum ParseResult {
    None,
    StmtList(Span),
    Stmt(StmtId),
    Pipeline(Pipeline),
    Cmd(CmdId),
    Word(WordId),
    WordPartAt(WordPart, usize),
    WordList(Span),
    Param(u32),
    Cond(super::ast::CondId),
    Arith(ArithId),
    ArithAt(ArithId, usize),
    Redirs(Span),
}

#[derive(Clone, Copy)]
pub(super) enum ParseFrame {
    List(ListFrame),
    Statement(StatementFrame),
    Pipeline(PipelineFrame),
    If(IfFrame),
    For(ForFrame),
    CStyleFor(CStyleForFrame),
    WhileUntil(WhileUntilFrame),
    Case(CaseFrame),
    Wrap(WrapFrame),
    FuncDef(FuncDefFrame),
    Coproc(CoprocFrame),
    ArithCmd(ArithCmdFrame),
    CondCmd(CondCmdFrame),
    SimpleCmd(SimpleCmdFrame),
    TrailingRedirs(TrailingRedirsFrame),
    HeredocAttach(HeredocAttachFrame),
    Cond(CondFrame),
    Word(super::word::WordFrame),
    BraceComma(super::word::BraceCommaFrame),
    ArrayElems(super::word::ArrayElemsFrame),
    ParamExpand(super::word::ParamExpandFrame),
    ArithRoot(super::word::ArithRootFrame),
    ArithExpr(super::arith::ArithExprFrame),
}

enum SubScriptSrc {
    Slice(SliceRef),
    Owned(KBytes),
}

struct PendingSubScript {
    src: SubScriptSrc,
    origin: OriginInfo,
}

/// Shared parser state across the root script and every nested sub-parser.
pub struct ParseCtx<'a, 'w> {
    pub ast: Ast,
    pub budget: &'a Budget,
    pub work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    pub max_heredoc_size: u64,
    pub cumulative_tokens: usize,
    pub depth: u32,
    depth_cap: u32,
    pub iterations: usize,
    root_script: Option<ScriptState>,
    sub_scripts: KVec<ScriptState>,
    pub(super) bufs: KVec<KBytes>,
    pub(super) frames: KVec<ParseFrame>,
    // Shared LIFO scratch buffers (u32/u8 where possible to avoid extra KVec monomorphizations).
    tmp_stmts: KVec<u32>,
    tmp_pipes: KVec<Pipeline>,
    tmp_ops: KBytes,
    tmp_cmds: KVec<u32>,
    tmp_stderr: KBytes,
    tmp_if_clauses: KVec<IfClause>,
    pub(super) tmp_words: KVec<u32>,
    tmp_case_items: KVec<CaseItem>,
    tmp_assigns: KVec<Assign>,
    tmp_redirs: KVec<Redir>,
    tmp_redir_hd: KBytes,
    tmp_heredocs: KVec<u32>,
    pub(super) tmp_parts: KVec<WordPart>,
    pub(super) tmp_brace_items: KVec<BraceItem>,
    pub(super) tmp_commas: KVec<u32>,
    pub(super) tmp_brace_opens: KVec<u32>,
    pub(super) tmp_paren_opens: KVec<u32>,
    pub(super) tmp_aux: KVec<u32>,
    pub(super) arith_assign: KVec<ArithExpr>,
    pub(super) arith_ternary: KVec<u32>,
    pub(super) arith_bin_vals: KVec<u32>,
    pub(super) arith_bin_ops: KVec<u32>,
    pub(super) arith_unary: KBytes,
    pub(super) arith_concat: KVec<u32>,
    pub(super) ret: ParseResult,
    pending_sub: Option<PendingSubScript>,
    pub(super) err: Option<Error>,
}

impl<'a, 'w> ParseCtx<'a, 'w> {
    fn new(
        budget: &'a Budget,
        work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
        max_heredoc_size: u64,
        cumulative_tokens: usize,
        depth_cap: u32,
    ) -> Self {
        Self {
            ast: Ast::new_in(budget),
            budget,
            work,
            max_heredoc_size,
            cumulative_tokens,
            depth: 0,
            depth_cap,
            iterations: 0,
            root_script: None,
            sub_scripts: KVec::new_in(budget),
            bufs: KVec::new_in(budget),
            frames: KVec::new_in(budget),
            tmp_stmts: KVec::new_in(budget),
            tmp_pipes: KVec::new_in(budget),
            tmp_ops: KVec::new_in(budget),
            tmp_cmds: KVec::new_in(budget),
            tmp_stderr: KVec::new_in(budget),
            tmp_if_clauses: KVec::new_in(budget),
            tmp_words: KVec::new_in(budget),
            tmp_case_items: KVec::new_in(budget),
            tmp_assigns: KVec::new_in(budget),
            tmp_redirs: KVec::new_in(budget),
            tmp_redir_hd: KVec::new_in(budget),
            tmp_heredocs: KVec::new_in(budget),
            tmp_parts: KVec::new_in(budget),
            tmp_brace_items: KVec::new_in(budget),
            tmp_commas: KVec::new_in(budget),
            tmp_brace_opens: KVec::new_in(budget),
            tmp_paren_opens: KVec::new_in(budget),
            tmp_aux: KVec::new_in(budget),
            arith_assign: KVec::new_in(budget),
            arith_ternary: KVec::new_in(budget),
            arith_bin_vals: KVec::new_in(budget),
            arith_bin_ops: KVec::new_in(budget),
            arith_unary: KVec::new_in(budget),
            arith_concat: KVec::new_in(budget),
            ret: ParseResult::None,
            pending_sub: None,
            err: None,
        }
    }

    pub(super) fn take_err(&mut self) -> Error {
        self.err.take().unwrap_or(Error::Work)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn fail(&mut self, e: Error) {
        self.err = Some(e);
    }

    #[cold]
    #[inline(never)]
    pub(super) fn fail_mem(&mut self, e: MemError) {
        self.err = Some(Error::Memory(e));
    }

    #[inline(never)]
    pub(super) fn push_bytes(&mut self, data: &[u8]) -> PRes<Span> {
        self.ast.push_bytes(data).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_word(&mut self, parts: Span) -> PRes<WordId> {
        self.ast.push_word(parts).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_literal_word(&mut self, data: &[u8]) -> PRes<WordId> {
        self.ast.push_literal_word(data).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_cmd(&mut self, cmd: Command) -> PRes<CmdId> {
        self.ast.push_cmd(cmd).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    fn finish_cmd(&mut self, cmd: Command) -> PRes {
        let id = self.push_cmd(cmd)?;
        self.ret = ParseResult::Cmd(id);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn flush_tmp_words(&mut self, base: usize) -> PRes<Span> {
        let start = self.ast.word_lists.len();
        for i in base..self.tmp_words.len() {
            if let Err(e) = self.ast.word_lists.try_push(WordId(self.tmp_words[i])) {
                return Err(self.fail_mem(e));
            }
        }
        self.tmp_words.truncate(base);
        Ok(Span::new(start, self.ast.word_lists.len()))
    }

    #[inline(never)]
    pub(super) fn push_stmt(&mut self, stmt: Stmt) -> PRes<StmtId> {
        self.ast.push_stmt(stmt).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_arith(&mut self, expr: ArithExpr) -> PRes<ArithId> {
        self.ast.push_arith(expr).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_cond(&mut self, expr: CondExpr) -> PRes<CondId> {
        self.ast.push_cond(expr).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_param(&mut self, param: ParamExpand) -> PRes<u32> {
        self.ast.push_param(param).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_part(&mut self, part: WordPart) -> PRes {
        self.tmp_parts.try_push(part).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_tmp_word(&mut self, w: WordId) -> PRes {
        self.tmp_words.try_push(w.0).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_arith_concat(&mut self, id: ArithId) -> PRes {
        self.arith_concat.try_push(id.0).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_tmp_aux_slice(&mut self, vals: &[u32]) -> PRes<u32> {
        let idx = self.tmp_aux.len() as u32;
        self.tmp_aux.try_extend_from_slice(vals).map_err(|e| self.fail_mem(e))?;
        Ok(idx)
    }

    pub(super) fn analyzing(&self) -> bool {
        self.depth_cap < DEPTH_CAP
    }

    pub(super) fn take_ret(&mut self) -> ParseResult {
        core::mem::replace(&mut self.ret, ParseResult::None)
    }

    #[inline(never)]
    pub(super) fn slice(&self, r: SliceRef) -> &[u8] {
        slice_of(&self.root_script, &self.sub_scripts, &self.bufs, r)
    }

    #[inline(never)]
    pub(super) fn append_cur_token(
        &mut self,
        buf: &mut KBytes,
        prev_end: &mut Option<u32>,
    ) -> PRes {
        let s = self.cur_script();
        let tok = s.lex.at(s.at);
        if let Some(pe) = *prev_end {
            if tok.src_start > pe {
                if let Err(e) = buf.try_push(b' ') {
                    return Err(self.fail_mem(e));
                }
            }
        }
        if let Err(e) = buf.try_extend_from_slice(tok.text.get(&s.lex.bytes)) {
            return Err(self.fail_mem(e));
        }
        *prev_end = Some(tok.src_end);
        self.cur_advance();
        Ok(())
    }

    #[inline(never)]
    pub(super) fn push_slice_bytes(&mut self, r: SliceRef) -> PRes<Span> {
        let data = slice_of(&self.root_script, &self.sub_scripts, &self.bufs, r);
        self.ast.push_bytes(data).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_literal_slice(&mut self, r: SliceRef) -> PRes<WordId> {
        let data = slice_of(&self.root_script, &self.sub_scripts, &self.bufs, r);
        self.ast.push_literal_word(data).map_err(|e| self.fail_mem(e))
    }

    #[inline(never)]
    pub(super) fn push_temp_raw(&mut self, buf: KBytes) -> PRes<SliceRef> {
        let len = buf.len() as u32;
        let idx = self.bufs.len() as u32;
        self.bufs.try_push(buf).map_err(|e| self.fail_mem(e))?;
        Ok(SliceRef::temp(idx, 0, len))
    }

    #[inline(never)]
    pub(super) fn push_temp_buf(
        &mut self,
        buf: KBytes,
        start: u32,
        root_source: &[u8],
    ) -> PRes<(SliceRef, OriginInfo, Pos)> {
        let origin = self.compute_buffer_origin(&buf, start, root_source)?;
        let err_pos = self.cur_pos();
        let slice = self.push_temp_raw(buf)?;
        Ok((slice, origin, err_pos))
    }

    #[inline(never)]
    pub(super) fn step(&mut self, pos: Pos) -> PRes {
        (self.work)(1)?;
        self.iterations += 1;
        if self.iterations > STEP_CAP {
            if self.analyzing() {
                return Err(());
            }
            let e = err_max_iter(pos, self.budget);
            return Err(self.fail(e));
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn charge_scan(&mut self, i: usize, next_charge_at: &mut usize) -> PRes {
        if i >= *next_charge_at {
            let chunks = (i - *next_charge_at) / 32 + 1;
            (self.work)(chunks as u64)?;
            *next_charge_at += chunks * 32;
        }
        Ok(())
    }

    #[inline(never)]
    pub(super) fn enter_depth(&mut self, pos: Pos) -> PRes {
        self.depth += 1;
        if self.depth > self.depth_cap {
            self.depth -= 1;
            if self.analyzing() {
                return Err(());
            }
            let e = err_depth_cap(pos, self.budget);
            return Err(self.fail(e));
        }
        Ok(())
    }

    pub fn leave_depth(&mut self) {
        self.depth = self.depth.saturating_sub(1);
    }

    fn check_lexical_depth(&self, lexical_depth: u8) -> PRes {
        if self.depth + u32::from(lexical_depth) > self.depth_cap {
            return Err(());
        }
        Ok(())
    }

    // --- Active script accessors ---

    #[inline(never)]
    pub(super) fn cur_script(&self) -> &ScriptState {
        self.sub_scripts.last().unwrap_or_else(|| self.root_script.as_ref().unwrap())
    }

    #[inline(never)]
    fn cur_script_mut(&mut self) -> &mut ScriptState {
        self.sub_scripts.last_mut().unwrap_or_else(|| self.root_script.as_mut().unwrap())
    }

    #[inline]
    fn cur_script_idx(&self) -> u32 {
        self.sub_scripts.len() as u32
    }

    fn pop_script(&mut self) {
        if !self.sub_scripts.is_empty() {
            self.sub_scripts.pop();
        } else {
            self.root_script = None;
        }
    }

    #[inline(never)]
    pub(super) fn cur_kind(&self) -> TokenKind {
        self.cur_peek_kind(0)
    }

    #[inline(never)]
    pub(super) fn cur_peek_kind(&self, offset: usize) -> TokenKind {
        let s = self.cur_script();
        s.lex.get(s.at + offset).map_or(TokenKind::Eof, |t| t.kind)
    }

    #[inline(never)]
    pub(super) fn cur_is_quoted(&self) -> bool {
        let s = self.cur_script();
        s.lex.get(s.at).is_some_and(|t| t.quoted)
    }

    #[inline(never)]
    pub(super) fn cur_lexeme(&self) -> &[u8] {
        self.cur_lexeme_at(0)
    }

    #[inline(never)]
    fn cur_lexeme_at(&self, offset: usize) -> &[u8] {
        let s = self.cur_script();
        s.lex
            .get(s.at + offset)
            .map_or(b"", |t| t.text.get(&s.lex.bytes))
    }

    #[inline(never)]
    pub(super) fn cur_pos(&self) -> Pos {
        let s = self.cur_script();
        s.lex.get(s.at).map_or(s.lex.eof_pos, |t| t.pos)
    }

    #[inline(never)]
    pub(super) fn cur_src_start(&self) -> u32 {
        let s = self.cur_script();
        s.lex.get(s.at).map_or(s.lex.src_len, |t| t.src_start)
    }

    #[inline(never)]
    fn cur_prev_src_end(&self) -> u32 {
        let s = self.cur_script();
        s.at.checked_sub(1)
            .and_then(|i| s.lex.get(i))
            .map_or(0, |t| t.src_end)
    }

    #[inline(never)]
    pub(super) fn cur_advance(&mut self) {
        let s = self.cur_script_mut();
        if s.at < s.lex.len() {
            s.at += 1;
        }
    }

    #[inline(never)]
    pub(super) fn cur_step(&mut self) -> PRes {
        let pos = self.cur_pos();
        self.step(pos)
    }

    #[inline(never)]
    fn cur_root_span(&self, start: u32, end: u32) -> Option<Span> {
        let s = self.cur_script();
        s.origin
            .map(|base| Span::new(base + start as usize, base + end as usize))
            .or(s.enclosing)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn fail_static(&mut self, msg: &'static str) {
        let e = parser_err(self.cur_pos(), self.budget, format_args!("{msg}"));
        self.fail(e);
    }

    #[cold]
    #[inline(never)]
    fn fail_unexpected(&mut self) {
        let lex = self.cur_lexeme();
        let display = if lex.is_empty() {
            self.cur_kind().display_name()
        } else {
            core::str::from_utf8(lex).unwrap_or("?")
        };
        let e = parser_err(
            self.cur_pos(),
            self.budget,
            format_args!("syntax error near unexpected token `{display}'"),
        );
        self.fail(e);
    }

    #[cold]
    #[inline(never)]
    fn fail_unexpected_str(&mut self, tok: &'static str) {
        let e = parser_err(
            self.cur_pos(),
            self.budget,
            format_args!("syntax error near unexpected token `{tok}'"),
        );
        self.fail(e);
    }

    #[cold]
    #[inline(never)]
    fn fail_expected_kind(&mut self, expected: &'static str) {
        let e = parser_err(
            self.cur_pos(),
            self.budget,
            format_args!("Expected {expected}, got {}", self.cur_kind().display_name()),
        );
        self.fail(e);
    }

    #[inline(never)]
    pub(super) fn cur_expect(&mut self, expected: TokenKind) -> PRes {
        if self.cur_kind() == expected {
            self.cur_advance();
            Ok(())
        } else {
            Err(self.fail_expected_kind(expected.display_name()))
        }
    }

    #[inline(never)]
    pub(super) fn push_frame(&mut self, frame: ParseFrame) -> PRes {
        self.frames.try_push(frame).map_err(|e| self.fail_mem(e))
    }

    /// Skips newlines; if pending heredocs must attach, pushes `parent` and `HeredocAttach` and returns `Ok(true)`.
    #[inline(never)]
    pub(super) fn skip_newlines_then_attach(&mut self, parent: ParseFrame) -> PRes<bool> {
        while self.cur_kind() == TokenKind::Newline {
            self.cur_advance();
            if self.attach_heredocs_if_needed(parent)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    #[inline(never)]
    fn attach_heredocs_if_needed(&mut self, parent: ParseFrame) -> PRes<bool> {
        if self.cur_script().pending_heredocs.is_empty() {
            return Ok(false);
        }
        self.push_frame(parent)?;
        self.push_heredoc_attach_slow()?;
        Ok(true)
    }

    #[inline(never)]
    fn push_heredoc_attach_slow(&mut self) -> PRes {
        let base = self.tmp_heredocs.len() as u32;
        let budget = self.budget;
        let pending = core::mem::replace(
            &mut self.cur_script_mut().pending_heredocs,
            KVec::new_in(budget),
        );
        self.tmp_heredocs.try_extend_from_slice(&pending).map_err(|e| self.fail_mem(e))?;
        let end = self.tmp_heredocs.len() as u32;
        self.push_frame(ParseFrame::HeredocAttach(HeredocAttachFrame {
            base,
            end,
            idx: base,
            waiting_word: false,
        }))
    }

    fn compute_word_origin(
        &mut self,
        raw: SliceRef,
        token: Token,
        root_source: &[u8],
    ) -> PRes<OriginInfo> {
        self.check_lexical_depth(token.lexical_depth)?;
        self.compute_origin(
            raw,
            token.src_start,
            token.src_end,
            token.kind == TokenKind::HeredocContent,
            root_source,
        )
    }

    pub(super) fn compute_buffer_origin(
        &mut self,
        buf: &[u8],
        start: u32,
        root_source: &[u8],
    ) -> PRes<OriginInfo> {
        if self.analyzing() {
            let at = self.cur_script().at;
            for index in (0..at).rev() {
                let token = self.cur_script().lex.at(index);
                if token.src_start < start {
                    break;
                }
                (self.work)(1)?;
                self.check_lexical_depth(token.lexical_depth)?;
            }
        }
        let end = self.cur_prev_src_end().max(start);
        self.compute_origin_bytes(buf, start, end, false, root_source)
    }

    #[inline(never)]
    fn compute_origin(
        &mut self,
        raw: SliceRef,
        start: u32,
        end: u32,
        prefix: bool,
        root_source: &[u8],
    ) -> PRes<OriginInfo> {
        if !self.analyzing() {
            return Ok(OriginInfo::NONE);
        }
        let s = self.sub_scripts.last().unwrap_or_else(|| self.root_script.as_ref().unwrap());
        let raw_bytes = slice_of(&self.root_script, &self.sub_scripts, &self.bufs, raw);
        compute_origin_inner(s, raw_bytes, start, end, prefix, root_source, self.work)
    }

    #[inline(never)]
    fn compute_origin_bytes(
        &mut self,
        raw_bytes: &[u8],
        start: u32,
        end: u32,
        prefix: bool,
        root_source: &[u8],
    ) -> PRes<OriginInfo> {
        if !self.analyzing() {
            return Ok(OriginInfo::NONE);
        }
        let s = self.sub_scripts.last().unwrap_or_else(|| self.root_script.as_ref().unwrap());
        compute_origin_inner(s, raw_bytes, start, end, prefix, root_source, self.work)
    }

    #[inline(never)]
    pub(super) fn start_consume_word(
        &mut self,
        allow_brace: bool,
        root_source: &[u8],
    ) -> PRes {
        let script_idx = self.cur_script_idx();
        let token = {
            let s = self.cur_script();
            s.lex.at(s.at)
        };
        let slice = SliceRef::script(script_idx, token.text.start, token.text.end);
        let origin = self.compute_word_origin(slice, token, root_source)?;
        self.cur_advance();
        let err_pos = self.cur_pos();
        self.start_word(slice, err_pos, origin, allow_brace, true, true, false)
    }

    #[inline(never)]
    pub(super) fn start_sub_script(
        &mut self,
        source_ref: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        self.enter_depth(err_pos)?;
        self.pending_sub = Some(PendingSubScript {
            src: SubScriptSrc::Slice(source_ref),
            origin,
        });
        Ok(())
    }

    #[inline(never)]
    pub(super) fn start_sub_script_bytes(
        &mut self,
        bytes: KBytes,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        self.enter_depth(err_pos)?;
        self.pending_sub = Some(PendingSubScript {
            src: SubScriptSrc::Owned(bytes),
            origin,
        });
        Ok(())
    }

    #[inline(never)]
    fn lex_pending_sub(&mut self, sub: PendingSubScript) -> PRes {
        let res = match &sub.src {
            SubScriptSrc::Slice(r) => {
                let bytes = slice_of(&self.root_script, &self.sub_scripts, &self.bufs, *r);
                lex(bytes, self.max_heredoc_size, self.budget, self.work, self.depth_cap)
            }
            SubScriptSrc::Owned(bytes) => {
                lex(bytes, self.max_heredoc_size, self.budget, self.work, self.depth_cap)
            }
        };
        let lex_out = match res {
            Ok(out) => out,
            Err(e) => return Err(self.fail(e)),
        };
        self.finish_start_sub_script(lex_out, sub.origin)
    }

    fn finish_start_sub_script(
        &mut self,
        lex_out: LexOutput,
        origin: OriginInfo,
    ) -> PRes {
        self.cumulative_tokens = self.cumulative_tokens.saturating_add(lex_out.len() + 1);
        if self.cumulative_tokens > TOKEN_CAP {
            self.leave_depth();
            if self.analyzing() {
                return Err(());
            }
            let e = err_cumulative_tokens(self.budget);
            return Err(self.fail(e));
        }
        self.sub_scripts
            .try_push(ScriptState {
                lex: lex_out,
                at: 0,
                origin: origin.origin_opt(),
                enclosing: origin.enclosing_opt(),
                pending_heredocs: KVec::new_in(self.budget),
            })
            .map_err(|e| self.fail_mem(e))?;
        let base = self.tmp_stmts.len() as u32;
        self.push_frame(ParseFrame::List(ListFrame {
            base,
            top_count: 0,
            kind: ListKind::SubScript,
            phase: ListPhase::Next,
        }))
    }

    /// Unified non-recursive trampoline driving all parser, conditional, word, and arithmetic frames.
    #[inline(never)]
    pub(super) fn run_parse_loop(&mut self, root_source: &[u8]) -> Result<ParseResult, Error> {
        loop {
            if let Some(sub) = self.pending_sub.take() {
                if self.lex_pending_sub(sub).is_err() {
                    return Err(self.take_err());
                }
            }
            if self.frames.is_empty() {
                return Ok(self.take_ret());
            }
            if self.step_one_frame(root_source).is_err() {
                return Err(self.take_err());
            }
        }
    }

    #[inline(never)]
    fn step_one_frame(&mut self, root_source: &[u8]) -> PRes {
        let frame = self.frames.pop().unwrap();
        match frame {
            ParseFrame::List(f) => self.step_list(f, root_source),
            ParseFrame::Statement(f) => self.step_statement(f, root_source),
            ParseFrame::Pipeline(f) => self.step_pipeline(f, root_source),
            ParseFrame::If(f) => self.step_if(f),
            ParseFrame::For(f) => self.step_for(f, root_source),
            ParseFrame::CStyleFor(f) => self.step_c_style_for(f, root_source),
            ParseFrame::WhileUntil(f) => self.step_while_until(f),
            ParseFrame::Case(f) => self.step_case(f, root_source),
            ParseFrame::Wrap(f) => self.step_wrap(f),
            ParseFrame::FuncDef(f) => self.step_func_def(f, root_source),
            ParseFrame::Coproc(f) => self.step_coproc(f, root_source),
            ParseFrame::ArithCmd(f) => self.step_arith_cmd(f),
            ParseFrame::CondCmd(f) => self.step_cond_cmd(f),
            ParseFrame::SimpleCmd(f) => self.step_simple_cmd(f, root_source),
            ParseFrame::TrailingRedirs(f) => self.step_trailing_redirs(f, root_source),
            ParseFrame::HeredocAttach(f) => self.step_heredoc_attach(f, root_source),
            ParseFrame::Cond(f) => self.step_cond(f, root_source),
            ParseFrame::Word(f) => self.step_word(f),
            ParseFrame::BraceComma(f) => self.step_brace_comma(f),
            ParseFrame::ArrayElems(f) => self.step_array_elems(f),
            ParseFrame::ParamExpand(f) => self.step_param_expand(f),
            ParseFrame::ArithRoot(f) => self.step_arith_root(f),
            ParseFrame::ArithExpr(f) => self.step_arith_expr(f),
        }
    }
}

#[inline(never)]
fn compute_origin_inner(
    s: &ScriptState,
    raw_bytes: &[u8],
    start: u32,
    end: u32,
    prefix: bool,
    root_source: &[u8],
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> PRes<OriginInfo> {
    let (start, end) = (start as usize, end as usize);
    let enclosing = s.origin.map(|base| Span::new(base + start, base + end)).or(s.enclosing);
    let mut origin = None;
    if let Some(base) = s.origin {
        work((raw_bytes.len() as u64).div_ceil(32))?;
        if (prefix || raw_bytes.len() == end - start)
            && root_source[base + start..base + end].starts_with(raw_bytes)
        {
            origin = Some(base + start);
        }
    }
    Ok(OriginInfo::from_opts(origin, enclosing))
}

#[inline(never)]
fn slice_of<'a>(
    root: &'a Option<ScriptState>,
    subs: &'a [ScriptState],
    bufs: &'a [KBytes],
    r: SliceRef,
) -> &'a [u8] {
    let bytes: &[u8] = if (r.buf_id & SliceRef::TEMP_BIT) != 0 {
        &bufs[(r.buf_id & !SliceRef::TEMP_BIT) as usize]
    } else if r.buf_id == 0 {
        &root.as_ref().unwrap().lex.bytes
    } else {
        &subs[(r.buf_id - 1) as usize].lex.bytes
    };
    &bytes[r.start as usize..r.end as usize]
}

pub fn parse_script(
    source: &[u8],
    max_heredoc_size: u64,
    budget: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
    depth_cap: u32,
) -> Result<Ast, Error> {
    let lex_out = lex(source, max_heredoc_size, budget, work, depth_cap)?;
    if depth_cap >= DEPTH_CAP {
        if let Some(ast) = try_parse_plain_simple(&lex_out, budget, work)? {
            return Ok(ast);
        }
    }
    parse_script_slow(source, lex_out, max_heredoc_size, budget, work, depth_cap)
}

/// Fast path for single-pipeline plain simple commands (e.g. `echo hi`) and empty scripts:
/// avoids constructing `ParseCtx` or invoking/compiling `run_parse_loop` on V8 Liftoff.
fn try_parse_plain_simple(
    lex_out: &LexOutput,
    budget: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Option<Ast>, Error> {
    let len = lex_out.len();
    let mut first = 0;
    while first < len && lex_out.at(first).kind == TokenKind::Newline {
        first += 1;
    }
    if first == len {
        return Ok(Some(Ast::new_in(budget)));
    }
    let mut last = len;
    while last > first && lex_out.at(last - 1).kind == TokenKind::Newline {
        last -= 1;
    }
    for idx in first..last {
        let tok = lex_out.at(idx);
        if tok.quoted
            || !matches!(tok.kind, TokenKind::Name | TokenKind::Word | TokenKind::Number)
            || !is_plain_word(tok.text.get(&lex_out.bytes), true)
        {
            return Ok(None);
        }
    }
    let first_tok = lex_out.at(first);
    let last_tok = lex_out.at(last - 1);
    work(2).map_err(|()| Error::Work)?;
    let mut ast = Ast::new_in(budget);
    let name = ast.push_literal_word(first_tok.text.get(&lex_out.bytes))?;
    let arg_start = ast.word_lists.len();
    for idx in first + 1..last {
        let tok = lex_out.at(idx);
        let w = ast.push_literal_word(tok.text.get(&lex_out.bytes))?;
        ast.word_lists.try_push(w)?;
    }
    let args = Span::new(arg_start, ast.word_lists.len());
    let name_source = Some(Span::new(first_tok.src_start as usize, first_tok.src_end as usize));
    let cmd = ast.push_cmd(Command::Simple(SimpleCmd {
        assigns: Span::empty(),
        name: Some(name),
        name_source,
        args,
        redirs: Span::empty(),
        line: first_tok.pos.line,
    }))?;
    let c_start = ast.cmd_lists.len();
    ast.cmd_lists.try_push(cmd)?;
    let p_start = ast.pipelines.len();
    ast.pipelines.try_push(Pipeline {
        commands: Span::new(c_start, ast.cmd_lists.len()),
        pipe_stderr: Span::empty(),
        negated: false,
        has_negation: false,
        timed: false,
        time_posix: false,
    })?;
    let source_span = Span::new(first_tok.src_start as usize, last_tok.src_end as usize);
    let stmt = ast.push_stmt(Stmt {
        pipelines: Span::new(p_start, ast.pipelines.len()),
        ops: Span::empty(),
        background: false,
        deferred_error: None,
        root_source: Some(source_span),
        origin_unknown: false,
        source_span,
        line: first_tok.pos.line,
    })?;
    let s_start = ast.stmt_lists.len();
    ast.stmt_lists.try_push(stmt)?;
    ast.root = Span::new(s_start, ast.stmt_lists.len());
    Ok(Some(ast))
}

#[inline(never)]
fn parse_script_slow(
    source: &[u8],
    lex_out: LexOutput,
    max_heredoc_size: u64,
    budget: &Budget,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
    depth_cap: u32,
) -> Result<Ast, Error> {
    let token_count = lex_out.len() + 1;
    let mut ctx = ParseCtx::new(budget, work, max_heredoc_size, token_count, depth_cap);
    ctx.root_script = Some(ScriptState {
        lex: lex_out,
        at: 0,
        origin: Some(0),
        enclosing: None,
        pending_heredocs: KVec::new_in(budget),
    });
    ctx.push_frame(ParseFrame::List(ListFrame {
        base: 0,
        top_count: 0,
        kind: ListKind::RootScript,
        phase: ListPhase::Next,
    }))
    .map_err(|()| ctx.take_err())?;
    let ParseResult::StmtList(root) = ctx.run_parse_loop(source)? else {
        unreachable!();
    };
    ctx.root_script = None;
    ctx.ast.root = root;
    Ok(ctx.ast)
}

/// Builds a root-level context for a standalone parse that owns its own `Ast`
/// (for example an isolated arithmetic expression), with no enclosing lexical source.
pub fn root_ctx<'a, 'w>(
    budget: &'a Budget,
    work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
) -> ParseCtx<'a, 'w> {
    ParseCtx::new(budget, work, 0, 0, DEPTH_CAP)
}

// ============================================================================
// Parser frame types (all Copy, zero heap Drop)
// ============================================================================

#[derive(Clone, Copy)]
enum ScriptPhase {
    Next,
    AfterStmt,
}

pub(super) struct ScriptFrame {
    first_stmt: Option<StmtId>,
    stmts: KVec<StmtId>,
    top_count: usize,
    is_sub_script: bool,
    phase: ScriptPhase,
}

impl ScriptFrame {
    fn new(budget: &Budget, is_sub_script: bool) -> Self {
        Self {
            first_stmt: None,
            stmts: KVec::new_in(budget),
            top_count: 0,
            is_sub_script,
            phase: ScriptPhase::Next,
        }
    }
}

#[derive(Clone, Copy)]
enum CListPhase {
    Next,
    AfterStmt,
}

pub(super) struct CompoundListFrame {
    stmts: KVec<StmtId>,
    phase: CListPhase,
}

#[derive(Clone, Copy)]
enum StmtPhase {
    AfterFirst,
    AfterOpNewlines,
    AfterNext,
}

pub(super) struct StatementFrame {
    start_pos: Pos,
    src_start: u32,
    first_pipe: Option<Pipeline>,
    pipes: KVec<Pipeline>,
    ops: KVec<ListOp>,
    phase: StmtPhase,
}

#[derive(Clone, Copy)]
enum PipePhase {
    AfterFirst,
    AfterPipeNewlines,
    AfterNext,
}

pub(super) struct PipelineFrame {
    negated: bool,
    has_negation: bool,
    timed: bool,
    time_posix: bool,
    first_cmd: Option<CmdId>,
    cmds: KVec<CmdId>,
    stderr_flags: KVec<bool>,
    phase: PipePhase,
}

#[derive(Clone, Copy)]
enum IfPhase {
    AfterCond,
    AfterBody,
    AfterElse,
    AfterRedirs,
}

pub(super) struct IfFrame {
    clauses: KVec<IfClause>,
    cur_cond: Span,
    else_body: Option<Span>,
    phase: IfPhase,
}

#[derive(Clone, Copy)]
enum ForPhase {
    BeforeIn,
    InWords,
    AfterInWord,
    BeforeDo,
    AfterBody,
    AfterRedirs,
}

pub(super) struct ForFrame {
    select: bool,
    start: u32,
    var: Span,
    words: KVec<WordId>,
    words_span: Option<Span>,
    body: Span,
    phase: ForPhase,
}

#[derive(Clone, Copy)]
enum CForPhase {
    Init,
    AfterInit,
    Cond,
    AfterCond,
    Update,
    AfterUpdate,
    AfterSep,
    AfterBody,
    AfterRedirs,
}

pub(super) struct CStyleForFrame {
    line: u32,
    init: Option<super::ast::ArithId>,
    cond: Option<super::ast::ArithId>,
    update: Option<super::ast::ArithId>,
    empty_cond: bool,
    brace_body: bool,
    body: Span,
    phase: CForPhase,
}

#[derive(Clone, Copy)]
enum WhilePhase {
    AfterCond,
    AfterBody,
    AfterRedirs,
}

pub(super) struct WhileUntilFrame {
    until: bool,
    cond: Span,
    body: Span,
    phase: WhilePhase,
}

#[derive(Clone, Copy)]
enum CasePhase {
    AfterWord,
    BeforeIn,
    NextItem,
    AfterPattern,
    AfterRParen,
    AfterBody,
    AfterRedirs,
}

pub(super) struct CaseFrame {
    word: WordId,
    items: KVec<CaseItem>,
    patterns: KVec<WordId>,
    phase: CasePhase,
}

#[derive(Clone, Copy)]
enum WrapPhase {
    AfterBody,
    AfterRedirs,
}

pub(super) struct SubshellFrame {
    body: Span,
    phase: WrapPhase,
}

pub(super) struct GroupFrame {
    body: Span,
    phase: WrapPhase,
}

#[derive(Clone, Copy)]
enum FuncPhase {
    BeforeBody,
    AfterBody,
    AfterRedirs,
}

pub(super) struct FuncDefFrame {
    name: Span,
    body: CmdId,
    phase: FuncPhase,
}

pub(super) struct CoprocFrame {
    start: u32,
    started: bool,
}

pub(super) struct ArithCmdFrame {
    line: u32,
    expr: super::ast::ArithId,
    waiting_redirs: bool,
}

pub(super) struct CondCmdFrame {
    line: u32,
    expr: super::ast::CondId,
    phase: CondCmdPhase,
}

#[derive(Clone, Copy)]
enum CondCmdPhase {
    AfterExpr,
    AfterNewlines,
    AfterRedirs,
}

enum SimplePhase {
    Loop,
    AfterWord { name_source: Option<Span> },
    AfterRedirWord { fd: Option<u32>, fd_var: Option<Span>, op: RedirOp },
    AfterAssignValue { name: Span, subscript: Option<Span>, append: bool },
    AfterAssignArray { name: Span, append: bool },
}

pub(super) struct SimpleCmdFrame {
    line: u32,
    assigns: KVec<Assign>,
    args: KVec<WordId>,
    redirs: KVec<(Redir, Option<(bool, bool)>)>,
    name: Option<WordId>,
    name_source: Option<Span>,
    phase: SimplePhase,
}

enum TrailingRedirPhase {
    Loop,
    AfterWord { fd: Option<u32>, fd_var: Option<Span>, op: RedirOp },
}

pub(super) struct TrailingRedirsFrame {
    redirs: KVec<(Redir, Option<(bool, bool)>)>,
    phase: TrailingRedirPhase,
}

pub(super) struct HeredocAttachFrame {
    pending: KVec<PendingHeredocRedir>,
    idx: usize,
    waiting_word: bool,
}

// ============================================================================
// Parser step handlers
// ============================================================================

impl ParseCtx<'_, '_> {
    #[inline(never)]
    fn step_heredoc_attach(
        &mut self,
        mut f: HeredocAttachFrame,
        root_source: &[u8],
    ) -> Result<(), Error> {
        if f.waiting_word {
            let ParseResult::Word(content) = self.take_ret() else {
                unreachable!();
            };
            let item = &f.pending[f.idx];
            self.ast.redirs.as_mut_slice()[item.redir_idx].target = RedirTarget::HereDoc {
                content,
                strip_tabs: item.strip_tabs,
                quoted: item.quoted,
            };
            f.idx += 1;
            f.waiting_word = false;
        }
        while f.idx < f.pending.len() {
            let strip_tabs = f.pending[f.idx].strip_tabs;
            let quoted = f.pending[f.idx].quoted;
            let redir_idx = f.pending[f.idx].redir_idx;
            if self.cur_kind() == TokenKind::HeredocContent {
                let script_idx = (self.scripts.len() - 1) as u32;
                let token = {
                    let s = self.cur_script();
                    s.lex.at(s.at)
                };
                let slice = SliceRef {
                    buf: BufSrc::ScriptLex(script_idx),
                    start: token.text.start,
                    end: token.text.end,
                };
                let origin = self.compute_word_origin(slice, token, root_source)?;
                self.cur_advance();
                let err_pos = self.cur_pos();
                f.waiting_word = true;
                self.push_frame(ParseFrame::HeredocAttach(f))?;
                self.start_heredoc_word(slice, quoted, err_pos, origin, false)?;
                return Ok(());
            }
            let content = self.ast.push_literal_word(b"")?;
            self.ast.redirs.as_mut_slice()[redir_idx].target = RedirTarget::HereDoc {
                content,
                strip_tabs,
                quoted,
            };
            f.idx += 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn step_script(&mut self, mut f: ScriptFrame) -> Result<(), Error> {
        loop {
            match f.phase {
                ScriptPhase::Next => {
                    if self.skip_newlines_or_attach()? || self.push_heredoc_attach_if_needed()? {
                        self.push_under_top(ParseFrame::Script(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::Eof {
                        let start = self.ast.stmt_lists.len();
                        if let Some(first) = f.first_stmt {
                            self.ast.stmt_lists.try_push(first)?;
                        } else if !f.stmts.is_empty() {
                            self.ast.stmt_lists.try_extend_from_slice(&f.stmts)?;
                        }
                        let span = Span::new(start, self.ast.stmt_lists.len());
                        if f.is_sub_script {
                            self.scripts.pop();
                            self.leave_depth();
                        }
                        self.ret = ParseResult::StmtList(span);
                        return Ok(());
                    }
                    self.cur_step()?;
                    f.top_count += 1;
                    if f.top_count > TOP_STMT_CAP {
                        if self.analyzing() {
                            return Err(Error::Work);
                        }
                        return Err(err_top_stmt_cap(self.cur_pos(), self.budget));
                    }
                    if matches!(self.cur_kind(), TokenKind::RBrace | TokenKind::RParen) {
                        let tok_str = if self.cur_kind() == TokenKind::RBrace {
                            b"syntax error near unexpected token `}'".as_slice()
                        } else {
                            b"syntax error near unexpected token `)'".as_slice()
                        };
                        let src_start = self.cur_src_start();
                        self.cur_advance();
                        let src_end = self.cur_prev_src_end();
                        let msg = self.ast.push_bytes(tok_str)?;
                        let root_source = self.cur_root_span(src_start, src_end);
                        let origin_unknown = self.cur_script().origin.is_none();
                        let stmt_id = self.ast.push_stmt(Stmt {
                            pipelines: Span::empty(),
                            ops: Span::empty(),
                            background: false,
                            deferred_error: Some(msg),
                            root_source,
                            origin_unknown,
                            source_span: Span::new(src_start as usize, src_end as usize),
                            line: 1,
                        })?;
                        push_script_stmt(&mut f, stmt_id)?;
                        continue;
                    }
                    f.phase = ScriptPhase::AfterStmt;
                    self.push_frame(ParseFrame::Script(f))?;
                    self.start_statement()?;
                    return Ok(());
                }
                ScriptPhase::AfterStmt => {
                    let ParseResult::Stmt(stmt_id) = self.take_ret() else {
                        unreachable!();
                    };
                    push_script_stmt(&mut f, stmt_id)?;
                    f.phase = ScriptPhase::Next;
                    match self.cur_kind() {
                        TokenKind::Semicolon => self.cur_advance(),
                        TokenKind::Newline => {
                            self.cur_advance();
                            if self.push_heredoc_attach_if_needed()? {
                                self.push_under_top(ParseFrame::Script(f))?;
                                return Ok(());
                            }
                        }
                        TokenKind::Eof => {}
                        TokenKind::DSemi | TokenKind::SemiAnd | TokenKind::SemiSemiAnd => {
                            return Err(self.err_unexpected_token());
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn start_compound_list(&mut self) -> Result<(), Error> {
        self.push_frame(ParseFrame::CompoundList(CompoundListFrame {
            stmts: KVec::new_in(self.budget),
            phase: CListPhase::Next,
        }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_compound_list(&mut self, mut f: CompoundListFrame) -> Result<(), Error> {
        loop {
            match f.phase {
                CListPhase::Next => {
                    if self.skip_newlines_or_attach()? || self.push_heredoc_attach_if_needed()? {
                        self.push_under_top(ParseFrame::CompoundList(f))?;
                        return Ok(());
                    }
                    if self.is_compound_list_end()
                        || (f.stmts.is_empty() && self.cur_kind() == TokenKind::Semicolon)
                    {
                        let start = self.ast.stmt_lists.len();
                        self.ast.stmt_lists.try_extend_from_slice(&f.stmts)?;
                        self.ret = ParseResult::StmtList(Span::new(start, self.ast.stmt_lists.len()));
                        return Ok(());
                    }
                    self.cur_step()?;
                    f.phase = CListPhase::AfterStmt;
                    self.push_frame(ParseFrame::CompoundList(f))?;
                    self.start_statement()?;
                    return Ok(());
                }
                CListPhase::AfterStmt => {
                    let ParseResult::Stmt(stmt_id) = self.take_ret() else {
                        unreachable!();
                    };
                    f.stmts.try_push(stmt_id)?;
                    match self.cur_kind() {
                        TokenKind::Semicolon => {
                            self.cur_advance();
                            f.phase = CListPhase::Next;
                        }
                        TokenKind::Newline => {
                            self.cur_advance();
                            f.phase = CListPhase::Next;
                            if self.push_heredoc_attach_if_needed()? {
                                self.push_under_top(ParseFrame::CompoundList(f))?;
                                return Ok(());
                            }
                        }
                        _ if self.is_compound_list_end() => {
                            let start = self.ast.stmt_lists.len();
                            self.ast.stmt_lists.try_extend_from_slice(&f.stmts)?;
                            self.ret = ParseResult::StmtList(Span::new(start, self.ast.stmt_lists.len()));
                            return Ok(());
                        }
                        TokenKind::DSemi | TokenKind::SemiAnd | TokenKind::SemiSemiAnd => {
                            let start = self.ast.stmt_lists.len();
                            self.ast.stmt_lists.try_extend_from_slice(&f.stmts)?;
                            self.ret = ParseResult::StmtList(Span::new(start, self.ast.stmt_lists.len()));
                            return Ok(());
                        }
                        _ => f.phase = CListPhase::Next,
                    }
                }
            }
        }
    }

    fn is_compound_list_end(&self) -> bool {
        matches!(
            self.cur_kind(),
            TokenKind::Eof
                | TokenKind::Then
                | TokenKind::Else
                | TokenKind::Elif
                | TokenKind::Fi
                | TokenKind::Do
                | TokenKind::Done
                | TokenKind::Esac
                | TokenKind::RBrace
                | TokenKind::RParen
                | TokenKind::DSemi
                | TokenKind::SemiAnd
                | TokenKind::SemiSemiAnd
        )
    }

    fn start_statement(&mut self) -> Result<(), Error> {
        if matches!(
            self.cur_kind(),
            TokenKind::Do
                | TokenKind::Done
                | TokenKind::Then
                | TokenKind::Else
                | TokenKind::Elif
                | TokenKind::Fi
                | TokenKind::Esac
                | TokenKind::DSemi
                | TokenKind::SemiAnd
                | TokenKind::SemiSemiAnd
                | TokenKind::Semicolon
                | TokenKind::Amp
                | TokenKind::AndAnd
                | TokenKind::OrOr
                | TokenKind::Pipe
                | TokenKind::PipeAmp
                | TokenKind::RBrace
                | TokenKind::RParen
        ) {
            return Err(self.err_unexpected_token());
        }
        let start_pos = self.cur_pos();
        let src_start = self.cur_src_start();
        self.push_frame(ParseFrame::Statement(StatementFrame {
            start_pos,
            src_start,
            first_pipe: None,
            pipes: KVec::new_in(self.budget),
            ops: KVec::new_in(self.budget),
            phase: StmtPhase::AfterFirst,
        }))?;
        self.start_pipeline()
    }

    #[inline(never)]
    fn step_statement(&mut self, mut f: StatementFrame, _root_source: &[u8]) -> Result<(), Error> {
        loop {
            match f.phase {
                StmtPhase::AfterFirst | StmtPhase::AfterNext => {
                    let ParseResult::Pipeline(p) = self.take_ret() else {
                        unreachable!();
                    };
                    if matches!(f.phase, StmtPhase::AfterFirst) {
                        f.first_pipe = Some(p);
                    } else {
                        f.pipes.try_push(p)?;
                    }
                    if matches!(self.cur_kind(), TokenKind::AndAnd | TokenKind::OrOr) {
                        if f.pipes.is_empty() {
                            f.pipes.try_push(f.first_pipe.take().unwrap())?;
                        }
                        let op = if self.cur_kind() == TokenKind::AndAnd {
                            ListOp::And
                        } else {
                            ListOp::Or
                        };
                        self.cur_advance();
                        f.ops.try_push(op)?;
                        f.phase = StmtPhase::AfterOpNewlines;
                        continue;
                    }
                    return self.finish_statement(f);
                }
                StmtPhase::AfterOpNewlines => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Statement(f))?;
                        return Ok(());
                    }
                    if self.is_empty_rhs_end() {
                        let empty = self.make_empty_pipeline(false, false, false)?;
                        f.pipes.try_push(empty)?;
                        return self.finish_statement(f);
                    }
                    f.phase = StmtPhase::AfterNext;
                    self.push_frame(ParseFrame::Statement(f))?;
                    self.start_pipeline()?;
                    return Ok(());
                }
            }
        }
    }

    fn finish_statement(&mut self, f: StatementFrame) -> Result<(), Error> {
        let background = if self.cur_kind() == TokenKind::Amp {
            self.cur_advance();
            true
        } else {
            false
        };
        let p_start = self.ast.pipelines.len();
        if f.pipes.is_empty() {
            self.ast.pipelines.try_push(f.first_pipe.unwrap())?;
        } else {
            self.ast.pipelines.try_extend_from_slice(&f.pipes)?;
        }
        let pipelines = Span::new(p_start, self.ast.pipelines.len());
        let o_start = self.ast.list_ops.len();
        self.ast.list_ops.try_extend_from_slice(&f.ops)?;
        let ops_span = Span::new(o_start, self.ast.list_ops.len());
        let src_end = self.cur_prev_src_end().max(f.src_start);
        let root_source = self.cur_root_span(f.src_start, src_end);
        let origin_unknown = self.cur_script().origin.is_none();
        let id = self.ast.push_stmt(Stmt {
            pipelines,
            ops: ops_span,
            background,
            deferred_error: None,
            root_source,
            origin_unknown,
            source_span: Span::new(f.src_start as usize, src_end as usize),
            line: f.start_pos.line,
        })?;
        self.ret = ParseResult::Stmt(id);
        Ok(())
    }

    fn is_empty_rhs_end(&self) -> bool {
        matches!(
            self.cur_kind(),
            TokenKind::Eof
                | TokenKind::Newline
                | TokenKind::Semicolon
                | TokenKind::Amp
                | TokenKind::AndAnd
                | TokenKind::OrOr
                | TokenKind::Pipe
                | TokenKind::PipeAmp
                | TokenKind::RParen
                | TokenKind::RBrace
                | TokenKind::Then
                | TokenKind::Else
                | TokenKind::Elif
                | TokenKind::Fi
                | TokenKind::Do
                | TokenKind::Done
                | TokenKind::Esac
                | TokenKind::DSemi
                | TokenKind::SemiAnd
                | TokenKind::SemiSemiAnd
        )
    }

    fn make_empty_pipeline(
        &mut self,
        negated: bool,
        timed: bool,
        time_posix: bool,
    ) -> Result<Pipeline, Error> {
        let line = self.cur_pos().line;
        let cmd = self.ast.push_cmd(Command::Simple(SimpleCmd {
            assigns: Span::empty(),
            name: None,
            name_source: None,
            args: Span::empty(),
            redirs: Span::empty(),
            line,
        }))?;
        let c_start = self.ast.cmd_lists.len();
        self.ast.cmd_lists.try_push(cmd)?;
        Ok(Pipeline {
            commands: Span::new(c_start, self.ast.cmd_lists.len()),
            pipe_stderr: Span::empty(),
            negated,
            has_negation: negated,
            timed,
            time_posix,
        })
    }

    fn start_pipeline(&mut self) -> Result<(), Error> {
        let mut negated = false;
        let mut leading_bangs = 0u32;
        while self.cur_kind() == TokenKind::Bang {
            self.cur_advance();
            negated = !negated;
            leading_bangs += 1;
        }

        let mut timed = false;
        let mut time_posix = false;
        if leading_bangs == 0 && self.cur_kind() == TokenKind::Time {
            timed = true;
            self.cur_advance();
            if matches!(self.cur_kind(), TokenKind::Word | TokenKind::Name)
                && !self.cur_is_quoted()
                && self.cur_lexeme() == b"-p"
            {
                time_posix = true;
                self.cur_advance();
            }
            while self.cur_kind() == TokenKind::Bang {
                self.cur_advance();
                negated = !negated;
            }
        }

        if (leading_bangs > 0 || timed) && self.is_empty_rhs_end() {
            let p = self.make_empty_pipeline(negated, timed, time_posix)?;
            self.ret = ParseResult::Pipeline(p);
            return Ok(());
        }

        self.push_frame(ParseFrame::Pipeline(PipelineFrame {
            negated,
            has_negation: leading_bangs > 0,
            timed,
            time_posix,
            first_cmd: None,
            cmds: KVec::new_in(self.budget),
            stderr_flags: KVec::new_in(self.budget),
            phase: PipePhase::AfterFirst,
        }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_pipeline(&mut self, mut f: PipelineFrame, root_source: &[u8]) -> Result<(), Error> {
        // When first pushed by start_pipeline with ret == None, dispatch the first command.
        if matches!(f.phase, PipePhase::AfterFirst) && matches!(self.ret, ParseResult::None) {
            self.push_frame(ParseFrame::Pipeline(f))?;
            self.start_command(root_source)?;
            return Ok(());
        }
        loop {
            match f.phase {
                PipePhase::AfterFirst | PipePhase::AfterNext => {
                    let ParseResult::Cmd(c) = self.take_ret() else {
                        unreachable!();
                    };
                    if matches!(f.phase, PipePhase::AfterFirst) {
                        f.first_cmd = Some(c);
                    } else {
                        f.cmds.try_push(c)?;
                    }
                    if matches!(self.cur_kind(), TokenKind::Pipe | TokenKind::PipeAmp) {
                        if f.cmds.is_empty() {
                            f.cmds.try_push(f.first_cmd.take().unwrap())?;
                        }
                        let is_both = self.cur_kind() == TokenKind::PipeAmp;
                        self.cur_advance();
                        f.stderr_flags.try_push(is_both)?;
                        f.phase = PipePhase::AfterPipeNewlines;
                        continue;
                    }
                    return self.finish_pipeline(f);
                }
                PipePhase::AfterPipeNewlines => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Pipeline(f))?;
                        return Ok(());
                    }
                    if self.is_empty_rhs_end() {
                        let line = self.cur_pos().line;
                        let empty = self.ast.push_cmd(Command::Simple(SimpleCmd {
                            assigns: Span::empty(),
                            name: None,
                            name_source: None,
                            args: Span::empty(),
                            redirs: Span::empty(),
                            line,
                        }))?;
                        f.cmds.try_push(empty)?;
                        return self.finish_pipeline(f);
                    }
                    f.phase = PipePhase::AfterNext;
                    self.push_frame(ParseFrame::Pipeline(f))?;
                    self.start_command(root_source)?;
                    return Ok(());
                }
            }
        }
    }

    fn finish_pipeline(&mut self, f: PipelineFrame) -> Result<(), Error> {
        let c_start = self.ast.cmd_lists.len();
        if f.cmds.is_empty() {
            self.ast.cmd_lists.try_push(f.first_cmd.unwrap())?;
        } else {
            self.ast.cmd_lists.try_extend_from_slice(&f.cmds)?;
        }
        let p_start = self.ast.pipe_stderr.len();
        if !f.stderr_flags.is_empty() {
            self.ast.pipe_stderr.try_extend_from_slice(&f.stderr_flags)?;
        }
        self.ret = ParseResult::Pipeline(Pipeline {
            commands: Span::new(c_start, self.ast.cmd_lists.len()),
            pipe_stderr: Span::new(p_start, self.ast.pipe_stderr.len()),
            negated: f.negated,
            has_negation: f.has_negation,
            timed: f.timed,
            time_posix: f.time_posix,
        });
        Ok(())
    }

    fn start_command(&mut self, root_source: &[u8]) -> Result<(), Error> {
        self.cur_step()?;
        match self.cur_kind() {
            TokenKind::If => self.start_if(),
            TokenKind::For => self.start_for(false),
            TokenKind::While => self.start_while_until(false),
            TokenKind::Until => self.start_while_until(true),
            TokenKind::Case => self.start_case(root_source),
            TokenKind::LParen => self.start_subshell(),
            TokenKind::LBrace => self.start_group(),
            TokenKind::DParenStart => self.start_arith_cmd(root_source),
            TokenKind::DBrackStart => self.start_cond_cmd(),
            TokenKind::Function => self.start_function_keyword(),
            TokenKind::Name
                if self.analyzing() && !self.cur_is_quoted() && self.cur_lexeme() == b"select" =>
            {
                self.start_for(true)
            }
            TokenKind::Name
                if self.analyzing() && !self.cur_is_quoted() && self.cur_lexeme() == b"coproc" =>
            {
                self.start_coproc()
            }
            TokenKind::Name | TokenKind::Word
                if self.cur_peek_kind(1) == TokenKind::LParen
                    && self.cur_peek_kind(2) == TokenKind::RParen
                    && self.is_valid_fn_name() =>
            {
                self.start_function_parens()
            }
            _ => self.start_simple_command(),
        }
    }

    fn is_valid_fn_name(&self) -> bool {
        if self.cur_is_quoted() || self.cur_kind() == TokenKind::Number {
            return false;
        }
        let name = self.cur_lexeme();
        !name.is_empty() && !name.contains(&b'=') && !name.iter().all(|b| b.is_ascii_digit())
    }

    fn enter_compound(&mut self) -> Result<(), Error> {
        let pos = self.cur_pos();
        self.enter_depth(pos)
    }

    fn start_coproc(&mut self) -> Result<(), Error> {
        let start = self.cur_src_start();
        self.cur_advance();
        if self.cur_kind() == TokenKind::Name && !self.cur_is_quoted() && self.starts_coproc_body()
        {
            self.cur_advance();
        }
        self.enter_compound()?;
        self.push_frame(ParseFrame::Coproc(CoprocFrame { start, started: false }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_coproc(&mut self, mut f: CoprocFrame, root_source: &[u8]) -> Result<(), Error> {
        if !f.started {
            f.started = true;
            self.push_frame(ParseFrame::Coproc(f))?;
            return self.start_command(root_source);
        }
        let ParseResult::Cmd(body) = self.take_ret() else {
            unreachable!();
        };
        self.leave_depth();
        let source = self.cur_root_span(f.start, self.cur_prev_src_end());
        let id = self.ast.push_cmd(Command::AnalysisCoprocess { body, source })?;
        self.ret = ParseResult::Cmd(id);
        Ok(())
    }

    fn starts_coproc_body(&self) -> bool {
        match self.cur_peek_kind(1) {
            TokenKind::LBrace
            | TokenKind::LParen
            | TokenKind::If
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Until
            | TokenKind::Case
            | TokenKind::DParenStart
            | TokenKind::DBrackStart => true,
            TokenKind::Name => self.cur_lexeme_at(1) == b"select",
            _ => false,
        }
    }

    fn start_if(&mut self) -> Result<(), Error> {
        self.cur_advance();
        self.enter_compound()?;
        self.push_frame(ParseFrame::If(IfFrame {
            clauses: KVec::new_in(self.budget),
            cur_cond: Span::empty(),
            else_body: None,
            phase: IfPhase::AfterCond,
        }))?;
        self.start_compound_list()
    }

    #[inline(never)]
    fn step_if(&mut self, mut f: IfFrame) -> Result<(), Error> {
        match f.phase {
            IfPhase::AfterCond => {
                let ParseResult::StmtList(cond) = self.take_ret() else {
                    unreachable!();
                };
                self.cur_expect(TokenKind::Then)?;
                f.cur_cond = cond;
                f.phase = IfPhase::AfterBody;
                self.push_frame(ParseFrame::If(f))?;
                self.start_compound_list()
            }
            IfPhase::AfterBody => {
                let ParseResult::StmtList(body) = self.take_ret() else {
                    unreachable!();
                };
                if body.is_empty() {
                    let tok = match self.cur_kind() {
                        TokenKind::Elif => "elif",
                        TokenKind::Else => "else",
                        _ => "fi",
                    };
                    self.leave_depth();
                    return Err(self.err_unexpected_str(tok));
                }
                f.clauses.try_push(IfClause { cond: f.cur_cond, body })?;
                if self.cur_kind() == TokenKind::Elif {
                    self.cur_advance();
                    f.phase = IfPhase::AfterCond;
                    self.push_frame(ParseFrame::If(f))?;
                    return self.start_compound_list();
                }
                if self.cur_kind() == TokenKind::Else {
                    self.cur_advance();
                    f.phase = IfPhase::AfterElse;
                    self.push_frame(ParseFrame::If(f))?;
                    return self.start_compound_list();
                }
                self.cur_expect(TokenKind::Fi)?;
                self.leave_depth();
                f.phase = IfPhase::AfterRedirs;
                self.push_frame(ParseFrame::If(f))?;
                self.start_trailing_redirs()
            }
            IfPhase::AfterElse => {
                let ParseResult::StmtList(eb) = self.take_ret() else {
                    unreachable!();
                };
                if eb.is_empty() {
                    self.leave_depth();
                    return Err(self.err_unexpected_str("fi"));
                }
                f.else_body = Some(eb);
                self.cur_expect(TokenKind::Fi)?;
                self.leave_depth();
                f.phase = IfPhase::AfterRedirs;
                self.push_frame(ParseFrame::If(f))?;
                self.start_trailing_redirs()
            }
            IfPhase::AfterRedirs => {
                let ParseResult::Redirs(redirs) = self.take_ret() else {
                    unreachable!();
                };
                let c_start = self.ast.if_clauses.len();
                self.ast.if_clauses.try_extend_from_slice(&f.clauses)?;
                let id = self.ast.push_cmd(Command::If {
                    clauses: Span::new(c_start, self.ast.if_clauses.len()),
                    else_body: f.else_body,
                    redirs,
                })?;
                self.ret = ParseResult::Cmd(id);
                Ok(())
            }
        }
    }

    fn start_for(&mut self, select: bool) -> Result<(), Error> {
        let start = self.cur_src_start();
        let start_line = self.cur_pos().line;
        self.cur_advance();
        self.enter_compound()?;

        if !select && self.cur_kind() == TokenKind::DParenStart {
            self.cur_advance(); // consume `((`
            self.push_frame(ParseFrame::CStyleFor(CStyleForFrame {
                line: start_line,
                init: None,
                cond: None,
                update: None,
                empty_cond: false,
                brace_body: false,
                body: Span::empty(),
                phase: CForPhase::Init,
            }))?;
            return Ok(());
        }

        if !matches!(
            self.cur_kind(),
            TokenKind::Name
                | TokenKind::Word
                | TokenKind::Number
                | TokenKind::In
                | TokenKind::Do
                | TokenKind::Done
        ) {
            self.leave_depth();
            return Err(self.err_expected_kind("NAME"));
        }
        let var = self.push_cur_lexeme()?;
        self.cur_advance();
        self.push_frame(ParseFrame::For(ForFrame {
            select,
            start,
            var,
            words: KVec::new_in(self.budget),
            words_span: None,
            body: Span::empty(),
            phase: ForPhase::BeforeIn,
        }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_for(&mut self, mut f: ForFrame, root_source: &[u8]) -> Result<(), Error> {
        loop {
            match f.phase {
                ForPhase::BeforeIn => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::For(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::In {
                        self.cur_advance();
                        f.phase = ForPhase::InWords;
                    } else {
                        if self.cur_kind() == TokenKind::Semicolon {
                            self.cur_advance();
                        }
                        f.phase = ForPhase::BeforeDo;
                    }
                }
                ForPhase::InWords => {
                    if self.is_word_like_in_list() {
                        f.phase = ForPhase::AfterInWord;
                        self.push_frame(ParseFrame::For(f))?;
                        self.start_consume_word(true, root_source)?;
                        return Ok(());
                    }
                    let start = self.ast.word_lists.len();
                    self.ast.word_lists.try_extend_from_slice(&f.words)?;
                    f.words_span = Some(Span::new(start, self.ast.word_lists.len()));
                    f.phase = ForPhase::BeforeDo;
                    if matches!(self.cur_kind(), TokenKind::Semicolon | TokenKind::Newline) {
                        self.cur_advance();
                        if self.push_heredoc_attach_if_needed()? {
                            self.push_under_top(ParseFrame::For(f))?;
                            return Ok(());
                        }
                    }
                }
                ForPhase::AfterInWord => {
                    let ParseResult::Word(w) = self.take_ret() else {
                        unreachable!();
                    };
                    f.words.try_push(w)?;
                    f.phase = ForPhase::InWords;
                }
                ForPhase::BeforeDo => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::For(f))?;
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::Do)?;
                    f.phase = ForPhase::AfterBody;
                    self.push_frame(ParseFrame::For(f))?;
                    self.start_compound_list()?;
                    return Ok(());
                }
                ForPhase::AfterBody => {
                    let ParseResult::StmtList(body) = self.take_ret() else {
                        unreachable!();
                    };
                    if body.is_empty() {
                        self.leave_depth();
                        return Err(self.err_unexpected_str("done"));
                    }
                    self.cur_expect(TokenKind::Done)?;
                    self.leave_depth();
                    f.body = body;
                    f.phase = ForPhase::AfterRedirs;
                    self.push_frame(ParseFrame::For(f))?;
                    self.start_trailing_redirs()?;
                    return Ok(());
                }
                ForPhase::AfterRedirs => {
                    let ParseResult::Redirs(redirs) = self.take_ret() else {
                        unreachable!();
                    };
                    let select_source = f
                        .select
                        .then(|| self.cur_root_span(f.start, self.cur_prev_src_end()))
                        .flatten();
                    let id = self.ast.push_cmd(Command::For {
                        var: f.var,
                        words: f.words_span,
                        body: f.body,
                        redirs,
                        select_source,
                    })?;
                    self.ret = ParseResult::Cmd(id);
                    return Ok(());
                }
            }
        }
    }

    #[inline(never)]
    fn step_c_style_for(&mut self, mut f: CStyleForFrame, root_source: &[u8]) -> Result<(), Error> {
        loop {
            match f.phase {
                CForPhase::Init => {
                    if let Some((slice, origin, err_pos)) = self.collect_c_for_clause(root_source)? {
                        f.phase = CForPhase::AfterInit;
                        self.push_frame(ParseFrame::CStyleFor(f))?;
                        self.start_arith_root(slice, err_pos, origin, true)?;
                        return Ok(());
                    }
                    f.phase = CForPhase::Cond;
                }
                CForPhase::AfterInit => {
                    let ParseResult::Arith(id) = self.take_ret() else {
                        unreachable!();
                    };
                    f.init = Some(id);
                    f.phase = CForPhase::Cond;
                }
                CForPhase::Cond => {
                    f.empty_cond = self.cur_kind() == TokenKind::DSemi;
                    if self.cur_kind() == TokenKind::Semicolon {
                        self.cur_advance();
                        if let Some((slice, origin, err_pos)) =
                            self.collect_c_for_clause(root_source)?
                        {
                            f.phase = CForPhase::AfterCond;
                            self.push_frame(ParseFrame::CStyleFor(f))?;
                            self.start_arith_root(slice, err_pos, origin, true)?;
                            return Ok(());
                        }
                    }
                    f.phase = CForPhase::Update;
                }
                CForPhase::AfterCond => {
                    let ParseResult::Arith(id) = self.take_ret() else {
                        unreachable!();
                    };
                    f.cond = Some(id);
                    f.phase = CForPhase::Update;
                }
                CForPhase::Update => {
                    if f.empty_cond || self.cur_kind() == TokenKind::Semicolon {
                        self.cur_advance();
                        if let Some((slice, origin, err_pos)) =
                            self.collect_c_for_clause(root_source)?
                        {
                            f.phase = CForPhase::AfterUpdate;
                            self.push_frame(ParseFrame::CStyleFor(f))?;
                            self.start_arith_root(slice, err_pos, origin, true)?;
                            return Ok(());
                        }
                        if self.cur_kind() == TokenKind::Semicolon {
                            self.cur_advance();
                        }
                    }
                    self.cur_expect(TokenKind::DParenEnd)?;
                    f.phase = CForPhase::AfterSep;
                }
                CForPhase::AfterUpdate => {
                    let ParseResult::Arith(id) = self.take_ret() else {
                        unreachable!();
                    };
                    f.update = Some(id);
                    if self.cur_kind() == TokenKind::Semicolon {
                        self.cur_advance();
                    }
                    self.cur_expect(TokenKind::DParenEnd)?;
                    f.phase = CForPhase::AfterSep;
                }
                CForPhase::AfterSep => {
                    while matches!(self.cur_kind(), TokenKind::Semicolon | TokenKind::Newline) {
                        self.cur_advance();
                        if self.push_heredoc_attach_if_needed()? {
                            self.push_under_top(ParseFrame::CStyleFor(f))?;
                            return Ok(());
                        }
                    }
                    if self.cur_kind() == TokenKind::LBrace {
                        self.cur_advance();
                        f.brace_body = true;
                    } else {
                        self.cur_expect(TokenKind::Do)?;
                        f.brace_body = false;
                    }
                    f.phase = CForPhase::AfterBody;
                    self.push_frame(ParseFrame::CStyleFor(f))?;
                    self.start_compound_list()?;
                    return Ok(());
                }
                CForPhase::AfterBody => {
                    let ParseResult::StmtList(body) = self.take_ret() else {
                        unreachable!();
                    };
                    if f.brace_body {
                        self.cur_expect(TokenKind::RBrace)?;
                    } else {
                        if body.is_empty() {
                            return Err(self.err_unexpected_str("done"));
                        }
                        self.cur_expect(TokenKind::Done)?;
                    }
                    f.body = body;
                    f.phase = CForPhase::AfterRedirs;
                    self.push_frame(ParseFrame::CStyleFor(f))?;
                    self.start_trailing_redirs()?;
                    return Ok(());
                }
                CForPhase::AfterRedirs => {
                    let ParseResult::Redirs(redirs) = self.take_ret() else {
                        unreachable!();
                    };
                    let id = self.ast.push_cmd(Command::CStyleFor {
                        init: f.init,
                        cond: f.cond,
                        update: f.update,
                        body: f.body,
                        redirs,
                        line: f.line,
                    })?;
                    self.leave_depth();
                    self.ret = ParseResult::Cmd(id);
                    return Ok(());
                }
            }
        }
    }

    fn collect_c_for_clause(
        &mut self,
        root_source: &[u8],
    ) -> Result<Option<(SliceRef, OriginInfo, Pos)>, Error> {
        let start = self.cur_src_start();
        let mut buf = KBytes::new_in(self.budget);
        let mut prev_end: Option<u32> = None;
        while !matches!(
            self.cur_kind(),
            TokenKind::Semicolon | TokenKind::DSemi | TokenKind::DParenEnd | TokenKind::Eof
        ) {
            if self.analyzing() {
                self.cur_step()?;
            }
            let s = self.cur_script();
            let tok = s.lex.at(s.at);
            if let Some(pe) = prev_end {
                if tok.src_start > pe {
                    buf.try_push(b' ')?;
                }
            }
            buf.try_extend_from_slice(tok.text.get(&s.lex.bytes))?;
            prev_end = Some(tok.src_end);
            self.cur_advance();
        }
        if buf.is_empty() {
            return Ok(None);
        }
        let err_pos = self.cur_pos();
        let origin = self.compute_buffer_origin(&buf, start, root_source)?;
        let len = buf.len();
        let idx = self.bufs.len() as u32;
        self.bufs.try_push(buf)?;
        Ok(Some((
            SliceRef { buf: BufSrc::Temp(idx), start: 0, end: len as u32 },
            origin,
            err_pos,
        )))
    }

    fn start_while_until(&mut self, until: bool) -> Result<(), Error> {
        self.cur_advance();
        self.enter_compound()?;
        self.push_frame(ParseFrame::WhileUntil(WhileUntilFrame {
            until,
            cond: Span::empty(),
            body: Span::empty(),
            phase: WhilePhase::AfterCond,
        }))?;
        self.start_compound_list()
    }

    #[inline(never)]
    fn step_while_until(&mut self, mut f: WhileUntilFrame) -> Result<(), Error> {
        match f.phase {
            WhilePhase::AfterCond => {
                let ParseResult::StmtList(cond) = self.take_ret() else {
                    unreachable!();
                };
                self.cur_expect(TokenKind::Do)?;
                f.cond = cond;
                f.phase = WhilePhase::AfterBody;
                self.push_frame(ParseFrame::WhileUntil(f))?;
                self.start_compound_list()
            }
            WhilePhase::AfterBody => {
                let ParseResult::StmtList(body) = self.take_ret() else {
                    unreachable!();
                };
                if body.is_empty() {
                    self.leave_depth();
                    return Err(self.err_unexpected_str("done"));
                }
                self.cur_expect(TokenKind::Done)?;
                self.leave_depth();
                f.body = body;
                f.phase = WhilePhase::AfterRedirs;
                self.push_frame(ParseFrame::WhileUntil(f))?;
                self.start_trailing_redirs()
            }
            WhilePhase::AfterRedirs => {
                let ParseResult::Redirs(redirs) = self.take_ret() else {
                    unreachable!();
                };
                let cmd = if f.until {
                    Command::Until { cond: f.cond, body: f.body, redirs }
                } else {
                    Command::While { cond: f.cond, body: f.body, redirs }
                };
                let id = self.ast.push_cmd(cmd)?;
                self.ret = ParseResult::Cmd(id);
                Ok(())
            }
        }
    }

    fn start_case(&mut self, root_source: &[u8]) -> Result<(), Error> {
        self.cur_advance();
        self.enter_compound()?;
        if !self.is_word_like_in_list() {
            self.leave_depth();
            return Err(self.err_expected_kind("WORD"));
        }
        self.push_frame(ParseFrame::Case(CaseFrame {
            word: WordId(0),
            items: KVec::new_in(self.budget),
            patterns: KVec::new_in(self.budget),
            phase: CasePhase::AfterWord,
        }))?;
        self.start_consume_word(false, root_source)
    }

    #[inline(never)]
    fn step_case(&mut self, mut f: CaseFrame, root_source: &[u8]) -> Result<(), Error> {
        loop {
            match f.phase {
                CasePhase::AfterWord => {
                    let ParseResult::Word(w) = self.take_ret() else {
                        unreachable!();
                    };
                    f.word = w;
                    f.phase = CasePhase::BeforeIn;
                }
                CasePhase::BeforeIn => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Case(f))?;
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::In)?;
                    f.phase = CasePhase::NextItem;
                }
                CasePhase::NextItem => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Case(f))?;
                        return Ok(());
                    }
                    if self.cur_kind() == TokenKind::Esac || self.cur_kind() == TokenKind::Eof {
                        self.cur_expect(TokenKind::Esac)?;
                        self.leave_depth();
                        f.phase = CasePhase::AfterRedirs;
                        self.push_frame(ParseFrame::Case(f))?;
                        self.start_trailing_redirs()?;
                        return Ok(());
                    }
                    self.cur_step()?;
                    let had_lparen = if self.cur_kind() == TokenKind::LParen {
                        self.cur_advance();
                        true
                    } else {
                        false
                    };
                    if !had_lparen && self.cur_kind() == TokenKind::Esac {
                        self.cur_expect(TokenKind::Esac)?;
                        self.leave_depth();
                        f.phase = CasePhase::AfterRedirs;
                        self.push_frame(ParseFrame::Case(f))?;
                        self.start_trailing_redirs()?;
                        return Ok(());
                    }
                    f.patterns.clear();
                    f.phase = CasePhase::AfterPattern;
                    self.push_frame(ParseFrame::Case(f))?;
                    self.start_case_pattern(root_source)?;
                    return Ok(());
                }
                CasePhase::AfterPattern => {
                    let ParseResult::Word(p) = self.take_ret() else {
                        unreachable!();
                    };
                    f.patterns.try_push(p)?;
                    if self.cur_kind() == TokenKind::Pipe {
                        self.cur_advance();
                        self.push_frame(ParseFrame::Case(f))?;
                        self.start_case_pattern(root_source)?;
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::RParen)?;
                    f.phase = CasePhase::AfterRParen;
                }
                CasePhase::AfterRParen => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::Case(f))?;
                        return Ok(());
                    }
                    f.phase = CasePhase::AfterBody;
                    self.push_frame(ParseFrame::Case(f))?;
                    self.start_compound_list()?;
                    return Ok(());
                }
                CasePhase::AfterBody => {
                    let ParseResult::StmtList(body) = self.take_ret() else {
                        unreachable!();
                    };
                    let terminator = match self.cur_kind() {
                        TokenKind::DSemi => {
                            self.cur_advance();
                            CaseTerm::DoubleSemi
                        }
                        TokenKind::SemiAnd => {
                            self.cur_advance();
                            CaseTerm::SemiAnd
                        }
                        TokenKind::SemiSemiAnd => {
                            self.cur_advance();
                            CaseTerm::SemiSemiAnd
                        }
                        _ => CaseTerm::DoubleSemi,
                    };
                    let p_start = self.ast.word_lists.len();
                    self.ast.word_lists.try_extend_from_slice(&f.patterns)?;
                    f.items.try_push(CaseItem {
                        patterns: Span::new(p_start, self.ast.word_lists.len()),
                        body,
                        terminator,
                    })?;
                    f.phase = CasePhase::NextItem;
                }
                CasePhase::AfterRedirs => {
                    let ParseResult::Redirs(redirs) = self.take_ret() else {
                        unreachable!();
                    };
                    let i_start = self.ast.case_items.len();
                    self.ast.case_items.try_extend_from_slice(&f.items)?;
                    let id = self.ast.push_cmd(Command::Case {
                        word: f.word,
                        items: Span::new(i_start, self.ast.case_items.len()),
                        redirs,
                    })?;
                    self.ret = ParseResult::Cmd(id);
                    return Ok(());
                }
            }
        }
    }

    fn start_case_pattern(&mut self, root_source: &[u8]) -> Result<(), Error> {
        if matches!(
            self.cur_kind(),
            TokenKind::Eof
                | TokenKind::Newline
                | TokenKind::RParen
                | TokenKind::Pipe
                | TokenKind::DSemi
                | TokenKind::SemiAnd
                | TokenKind::SemiSemiAnd
        ) {
            return Err(self.err_unexpected_token());
        }
        self.start_consume_word(false, root_source)
    }

    fn start_subshell(&mut self) -> Result<(), Error> {
        self.cur_advance();
        self.enter_compound()?;
        self.push_frame(ParseFrame::Subshell(SubshellFrame {
            body: Span::empty(),
            phase: WrapPhase::AfterBody,
        }))?;
        self.start_compound_list()
    }

    #[inline(never)]
    fn step_subshell(&mut self, mut f: SubshellFrame) -> Result<(), Error> {
        match f.phase {
            WrapPhase::AfterBody => {
                let ParseResult::StmtList(body) = self.take_ret() else {
                    unreachable!();
                };
                self.cur_expect(TokenKind::RParen)?;
                self.leave_depth();
                f.body = body;
                f.phase = WrapPhase::AfterRedirs;
                self.push_frame(ParseFrame::Subshell(f))?;
                self.start_trailing_redirs()
            }
            WrapPhase::AfterRedirs => {
                let ParseResult::Redirs(redirs) = self.take_ret() else {
                    unreachable!();
                };
                let id = self.ast.push_cmd(Command::Subshell { body: f.body, redirs })?;
                self.ret = ParseResult::Cmd(id);
                Ok(())
            }
        }
    }

    fn start_group(&mut self) -> Result<(), Error> {
        self.cur_advance();
        self.enter_compound()?;
        self.push_frame(ParseFrame::Group(GroupFrame {
            body: Span::empty(),
            phase: WrapPhase::AfterBody,
        }))?;
        self.start_compound_list()
    }

    #[inline(never)]
    fn step_group(&mut self, mut f: GroupFrame) -> Result<(), Error> {
        match f.phase {
            WrapPhase::AfterBody => {
                let ParseResult::StmtList(body) = self.take_ret() else {
                    unreachable!();
                };
                self.cur_expect(TokenKind::RBrace)?;
                self.leave_depth();
                f.body = body;
                f.phase = WrapPhase::AfterRedirs;
                self.push_frame(ParseFrame::Group(f))?;
                self.start_trailing_redirs()
            }
            WrapPhase::AfterRedirs => {
                let ParseResult::Redirs(redirs) = self.take_ret() else {
                    unreachable!();
                };
                let id = self.ast.push_cmd(Command::Group { body: f.body, redirs })?;
                self.ret = ParseResult::Cmd(id);
                Ok(())
            }
        }
    }

    fn start_function_keyword(&mut self) -> Result<(), Error> {
        self.cur_advance();
        if !matches!(self.cur_kind(), TokenKind::Name | TokenKind::Word) || !self.is_valid_fn_name()
        {
            return Err(self.err_static_here("Expected function name"));
        }
        let name = self.push_cur_lexeme()?;
        self.cur_advance();
        if self.cur_kind() == TokenKind::LParen {
            self.cur_advance();
            self.cur_expect(TokenKind::RParen)?;
        }
        self.push_frame(ParseFrame::FuncDef(FuncDefFrame {
            name,
            body: CmdId(0),
            phase: FuncPhase::BeforeBody,
        }))?;
        Ok(())
    }

    fn start_function_parens(&mut self) -> Result<(), Error> {
        let name = self.push_cur_lexeme()?;
        self.cur_advance(); // name
        self.cur_advance(); // `(`
        self.cur_advance(); // `)`
        self.push_frame(ParseFrame::FuncDef(FuncDefFrame {
            name,
            body: CmdId(0),
            phase: FuncPhase::BeforeBody,
        }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_func_def(&mut self, mut f: FuncDefFrame, root_source: &[u8]) -> Result<(), Error> {
        match f.phase {
            FuncPhase::BeforeBody => {
                if self.skip_newlines_or_attach()? {
                    self.push_under_top(ParseFrame::FuncDef(f))?;
                    return Ok(());
                }
                f.phase = FuncPhase::AfterBody;
                self.push_frame(ParseFrame::FuncDef(f))?;
                match self.cur_kind() {
                    TokenKind::LBrace => self.start_group(),
                    TokenKind::LParen => self.start_subshell(),
                    TokenKind::If => self.start_if(),
                    TokenKind::For => self.start_for(false),
                    TokenKind::While => self.start_while_until(false),
                    TokenKind::Until => self.start_while_until(true),
                    TokenKind::Case => self.start_case(root_source),
                    TokenKind::DParenStart => self.start_arith_cmd(root_source),
                    TokenKind::DBrackStart => self.start_cond_cmd(),
                    _ => Err(self.err_static_here("Expected compound command for function body")),
                }
            }
            FuncPhase::AfterBody => {
                let ParseResult::Cmd(body) = self.take_ret() else {
                    unreachable!();
                };
                f.body = body;
                f.phase = FuncPhase::AfterRedirs;
                self.push_frame(ParseFrame::FuncDef(f))?;
                self.start_trailing_redirs()
            }
            FuncPhase::AfterRedirs => {
                let ParseResult::Redirs(redirs) = self.take_ret() else {
                    unreachable!();
                };
                let id = self.ast.push_cmd(Command::FunctionDef {
                    name: f.name,
                    body: f.body,
                    redirs,
                })?;
                self.ret = ParseResult::Cmd(id);
                Ok(())
            }
        }
    }

    fn start_arith_cmd(&mut self, root_source: &[u8]) -> Result<(), Error> {
        let line = self.cur_pos().line;
        self.cur_advance(); // consume `((`
        let start = self.cur_src_start();
        let mut buf = KBytes::new_in(self.budget);
        let mut prev_end: Option<u32> = None;
        while !matches!(self.cur_kind(), TokenKind::DParenEnd | TokenKind::Eof) {
            if self.analyzing() {
                self.cur_step()?;
            }
            let s = self.cur_script();
            let tok = s.lex.at(s.at);
            if let Some(pe) = prev_end {
                if tok.src_start > pe {
                    buf.try_push(b' ')?;
                }
            }
            buf.try_extend_from_slice(tok.text.get(&s.lex.bytes))?;
            prev_end = Some(tok.src_end);
            self.cur_advance();
        }
        let origin = self.compute_buffer_origin(&buf, start, root_source)?;
        self.cur_expect(TokenKind::DParenEnd)?;
        let err_pos = self.cur_pos();
        let len = buf.len();
        let idx = self.bufs.len() as u32;
        self.bufs.try_push(buf)?;
        let slice = SliceRef { buf: BufSrc::Temp(idx), start: 0, end: len as u32 };
        self.push_frame(ParseFrame::ArithCmd(ArithCmdFrame {
            line,
            expr: super::ast::ArithId(0),
            waiting_redirs: false,
        }))?;
        self.start_arith_root(slice, err_pos, origin, true)
    }

    #[inline(never)]
    fn step_arith_cmd(&mut self, mut f: ArithCmdFrame) -> Result<(), Error> {
        if !f.waiting_redirs {
            let ParseResult::Arith(expr) = self.take_ret() else {
                unreachable!();
            };
            f.expr = expr;
            f.waiting_redirs = true;
            self.push_frame(ParseFrame::ArithCmd(f))?;
            return self.start_trailing_redirs();
        }
        let ParseResult::Redirs(redirs) = self.take_ret() else {
            unreachable!();
        };
        let id = self.ast.push_cmd(Command::Arithmetic {
            expr: f.expr,
            redirs,
            line: f.line,
        })?;
        self.ret = ParseResult::Cmd(id);
        Ok(())
    }

    fn start_cond_cmd(&mut self) -> Result<(), Error> {
        let line = self.cur_pos().line;
        self.cur_advance(); // consume `[[`
        self.push_frame(ParseFrame::CondCmd(CondCmdFrame {
            line,
            expr: super::ast::CondId(0),
            phase: CondCmdPhase::AfterExpr,
        }))?;
        self.push_frame(ParseFrame::Cond(CondFrame::new()))?;
        Ok(())
    }

    #[inline(never)]
    fn step_cond_cmd(&mut self, mut f: CondCmdFrame) -> Result<(), Error> {
        loop {
            match f.phase {
                CondCmdPhase::AfterExpr => {
                    let ParseResult::Cond(expr) = self.take_ret() else {
                        unreachable!();
                    };
                    f.expr = expr;
                    f.phase = CondCmdPhase::AfterNewlines;
                }
                CondCmdPhase::AfterNewlines => {
                    if self.skip_newlines_or_attach()? {
                        self.push_under_top(ParseFrame::CondCmd(f))?;
                        return Ok(());
                    }
                    self.cur_expect(TokenKind::DBrackEnd)?;
                    f.phase = CondCmdPhase::AfterRedirs;
                    self.push_frame(ParseFrame::CondCmd(f))?;
                    self.start_trailing_redirs()?;
                    return Ok(());
                }
                CondCmdPhase::AfterRedirs => {
                    let ParseResult::Redirs(redirs) = self.take_ret() else {
                        unreachable!();
                    };
                    let id = self.ast.push_cmd(Command::Conditional {
                        expr: f.expr,
                        redirs,
                        line: f.line,
                    })?;
                    self.ret = ParseResult::Cmd(id);
                    return Ok(());
                }
            }
        }
    }

    fn start_simple_command(&mut self) -> Result<(), Error> {
        let line = self.cur_pos().line;
        let frame = KBox::try_new_in(
            SimpleCmdFrame {
                line,
                assigns: KVec::new_in(self.budget),
                args: KVec::new_in(self.budget),
                redirs: KVec::new_in(self.budget),
                name: None,
                name_source: None,
                phase: SimplePhase::Loop,
            },
            self.budget,
        )
        .map_err(|(_, e)| Error::Memory(e))?;
        self.push_frame(ParseFrame::SimpleCmd(frame))?;
        Ok(())
    }

    #[inline(never)]
    fn step_simple_cmd(
        &mut self,
        mut f: KBox<SimpleCmdFrame>,
        root_source: &[u8],
    ) -> Result<(), Error> {
        match core::mem::replace(&mut f.phase, SimplePhase::Loop) {
            SimplePhase::Loop => {}
            SimplePhase::AfterWord { name_source } => {
                let ParseResult::Word(w) = self.take_ret() else {
                    unreachable!();
                };
                if f.name.is_none() {
                    f.name = Some(w);
                    f.name_source = name_source;
                } else {
                    f.args.try_push(w)?;
                }
            }
            SimplePhase::AfterRedirWord { fd, fd_var, op } => {
                let ParseResult::Word(target_word) = self.take_ret() else {
                    unreachable!();
                };
                f.redirs.try_push((
                    Redir { fd, fd_var, op, target: RedirTarget::Word(target_word) },
                    None,
                ))?;
            }
            SimplePhase::AfterAssignValue { name, subscript, append } => {
                let ParseResult::Word(value) = self.take_ret() else {
                    unreachable!();
                };
                f.assigns.try_push(Assign {
                    name,
                    subscript,
                    value: Some(value),
                    array: None,
                    append,
                })?;
            }
            SimplePhase::AfterAssignArray { name, append } => {
                let ParseResult::WordList(arr) = self.take_ret() else {
                    unreachable!();
                };
                f.assigns.try_push(Assign {
                    name,
                    subscript: None,
                    value: None,
                    array: Some(arr),
                    append,
                })?;
            }
        }

        loop {
            if self.is_redir_start() {
                if let Some((fd, fd_var, op)) = self.begin_redirection_entry(&mut f.redirs)? {
                    let allow_brace =
                        !matches!(op, RedirOp::HereStr | RedirOp::DupIn | RedirOp::DupOut);
                    f.phase = SimplePhase::AfterRedirWord { fd, fd_var, op };
                    self.push_frame(ParseFrame::SimpleCmd(f))?;
                    self.start_consume_word(allow_brace, root_source)?;
                    return Ok(());
                }
                continue;
            }

            if f.name.is_none() && self.cur_kind() == TokenKind::AssignmentWord {
                let script_idx = (self.scripts.len() - 1) as u32;
                let token = {
                    let s = self.cur_script();
                    s.lex.at(s.at)
                };
                let raw_ref = SliceRef {
                    buf: BufSrc::ScriptLex(script_idx),
                    start: token.text.start,
                    end: token.text.end,
                };
                let origin = self.compute_word_origin(raw_ref, token, root_source)?;
                self.cur_advance();
                let err_pos = self.cur_pos();

                let (name_end, sub_bounds, append, rhs_start, raw_len) = {
                    let raw = self.slice(raw_ref);
                    let mut i = 0;
                    while i < raw.len() && super::ident_byte(raw[i]) {
                        i += 1;
                    }
                    let name_end = i;
                    let sub_bounds = if raw.get(i) == Some(&b'[') {
                        let sub_start = i + 1;
                        let mut depth = 1u32;
                        i += 1;
                        while i < raw.len() && depth > 0 {
                            match raw[i] {
                                b'\\' if i + 1 < raw.len() => i += 2,
                                b'[' => { depth += 1; i += 1; }
                                b']' => { depth -= 1; i += 1; }
                                _ => i += 1,
                            }
                        }
                        Some((sub_start, i.saturating_sub(1)))
                    } else {
                        None
                    };
                    let append = if raw.get(i) == Some(&b'+') {
                        i += 1;
                        true
                    } else {
                        false
                    };
                    if raw.get(i) == Some(&b'=') {
                        i += 1;
                    }
                    (name_end, sub_bounds, append, i, raw.len())
                };
                let name = self.push_slice_bytes(raw_ref.sub(0, name_end))?;
                let subscript = match sub_bounds {
                    Some((s, e)) => Some(self.push_slice_bytes(raw_ref.sub(s, e))?),
                    None => None,
                };
                let rhs = &self.slice(raw_ref)[rhs_start..raw_len];
                if subscript.is_none()
                    && rhs.starts_with(b"(")
                    && rhs.ends_with(b")")
                    && rhs.len() >= 2
                {
                    let inner = raw_ref.sub(rhs_start + 1, raw_len - 1);
                    let inner_origin = origin.sub(rhs_start + 1, raw_len - 1);
                    f.phase = SimplePhase::AfterAssignArray { name, append };
                    self.push_frame(ParseFrame::SimpleCmd(f))?;
                    self.start_array_elements(inner, err_pos, inner_origin)?;
                    return Ok(());
                }
                let rhs_ref = raw_ref.sub(rhs_start, raw_len);
                let rhs_origin = origin.sub(rhs_start, raw_len);
                f.phase = SimplePhase::AfterAssignValue { name, subscript, append };
                self.push_frame(ParseFrame::SimpleCmd(f))?;
                self.start_word(rhs_ref, err_pos, rhs_origin, false, true, true, false)?;
                return Ok(());
            }

            if self.cur_kind() == TokenKind::LParen {
                return Err(self.err_unexpected_token());
            }

            if self.is_simple_word(f.name.is_some()) {
                if self.analyzing() && f.args.len() >= ANALYSIS_ARGV - 1 {
                    return Err(Error::Work);
                }
                let (token, origin_base) = {
                    let s = self.cur_script();
                    (s.lex.at(s.at), s.origin)
                };
                let name_source = if f.name.is_none() {
                    origin_base.map(|base| {
                        Span::new(base + token.src_start as usize, base + token.src_end as usize)
                    })
                } else {
                    None
                };
                // Inline fast path for plain literal words inside simple commands.
                if !self.analyzing() && is_plain_word(self.cur_lexeme(), true) {
                    let script_idx = (self.scripts.len() - 1) as u32;
                    let slice = SliceRef {
                        buf: BufSrc::ScriptLex(script_idx),
                        start: token.text.start,
                        end: token.text.end,
                    };
                    let w = self.push_literal_slice(slice)?;
                    self.cur_advance();
                    if f.name.is_none() {
                        f.name = Some(w);
                        f.name_source = name_source;
                    } else {
                        f.args.try_push(w)?;
                    }
                    continue;
                }
                f.phase = SimplePhase::AfterWord { name_source };
                self.push_frame(ParseFrame::SimpleCmd(f))?;
                self.start_consume_word(true, root_source)?;
                return Ok(());
            }

            break;
        }

        if f.name.is_none() && f.assigns.is_empty() && f.redirs.is_empty() {
            return Err(self.err_unexpected_token());
        }

        let a_start = self.ast.assigns.len();
        self.ast.assigns.try_extend_from_slice(&f.assigns)?;
        let arg_start = self.ast.word_lists.len();
        self.ast.word_lists.try_extend_from_slice(&f.args)?;
        let r_start = self.ast.redirs.len();
        if !f.redirs.is_empty() {
            self.commit_redirs(&f.redirs, r_start)?;
        }

        let id = self.ast.push_cmd(Command::Simple(SimpleCmd {
            assigns: Span::new(a_start, self.ast.assigns.len()),
            name: f.name,
            name_source: f.name_source,
            args: Span::new(arg_start, self.ast.word_lists.len()),
            redirs: Span::new(r_start, self.ast.redirs.len()),
            line: f.line,
        }))?;
        self.ret = ParseResult::Cmd(id);
        Ok(())
    }

    fn start_trailing_redirs(&mut self) -> Result<(), Error> {
        if !self.is_redir_start() {
            self.ret = ParseResult::Redirs(Span::empty());
            return Ok(());
        }
        self.push_frame(ParseFrame::TrailingRedirs(TrailingRedirsFrame {
            redirs: KVec::new_in(self.budget),
            phase: TrailingRedirPhase::Loop,
        }))?;
        Ok(())
    }

    #[inline(never)]
    fn step_trailing_redirs(
        &mut self,
        mut f: TrailingRedirsFrame,
        root_source: &[u8],
    ) -> Result<(), Error> {
        if let TrailingRedirPhase::AfterWord { fd, fd_var, op } =
            core::mem::replace(&mut f.phase, TrailingRedirPhase::Loop)
        {
            let ParseResult::Word(target_word) = self.take_ret() else {
                unreachable!();
            };
            f.redirs.try_push((
                Redir { fd, fd_var, op, target: RedirTarget::Word(target_word) },
                None,
            ))?;
        }
        while self.is_redir_start() {
            if let Some((fd, fd_var, op)) = self.begin_redirection_entry(&mut f.redirs)? {
                let allow_brace =
                    !matches!(op, RedirOp::HereStr | RedirOp::DupIn | RedirOp::DupOut);
                f.phase = TrailingRedirPhase::AfterWord { fd, fd_var, op };
                self.push_frame(ParseFrame::TrailingRedirs(f))?;
                self.start_consume_word(allow_brace, root_source)?;
                return Ok(());
            }
        }
        if f.redirs.is_empty() {
            self.ret = ParseResult::Redirs(Span::empty());
            return Ok(());
        }
        let r_start = self.ast.redirs.len();
        self.commit_redirs(&f.redirs, r_start)?;
        self.ret = ParseResult::Redirs(Span::new(r_start, self.ast.redirs.len()));
        Ok(())
    }

    fn push_cur_lexeme(&mut self) -> Result<Span, Error> {
        let script_idx = (self.scripts.len() - 1) as u32;
        let tok = {
            let s = self.cur_script();
            s.lex.at(s.at)
        };
        self.push_slice_bytes(SliceRef {
            buf: BufSrc::ScriptLex(script_idx),
            start: tok.text.start,
            end: tok.text.end,
        })
    }

    fn is_simple_word(&self, has_cmd: bool) -> bool {
        match self.cur_kind() {
            TokenKind::Word
            | TokenKind::Name
            | TokenKind::Number
            | TokenKind::Time
            | TokenKind::In => true,
            TokenKind::AssignmentWord
            | TokenKind::If
            | TokenKind::Then
            | TokenKind::Else
            | TokenKind::Elif
            | TokenKind::Fi
            | TokenKind::For
            | TokenKind::While
            | TokenKind::Until
            | TokenKind::Do
            | TokenKind::Done
            | TokenKind::Case
            | TokenKind::Esac
            | TokenKind::Function
            | TokenKind::LBrace
            | TokenKind::RBrace
            | TokenKind::Bang
            | TokenKind::DBrackStart
            | TokenKind::DBrackEnd
                if has_cmd =>
            {
                true
            }
            _ => false,
        }
    }

    fn is_word_like_in_list(&self) -> bool {
        !matches!(
            self.cur_kind(),
            TokenKind::Eof
                | TokenKind::Newline
                | TokenKind::Semicolon
                | TokenKind::Amp
                | TokenKind::Pipe
                | TokenKind::PipeAmp
                | TokenKind::AndAnd
                | TokenKind::OrOr
                | TokenKind::LParen
                | TokenKind::RParen
                | TokenKind::DSemi
                | TokenKind::SemiAnd
                | TokenKind::SemiSemiAnd
        ) && !self.cur_kind().is_redir_op()
    }

    fn is_redir_start(&self) -> bool {
        if self.cur_kind().is_redir_op() {
            return true;
        }
        if self.cur_kind() == TokenKind::FdVariable && self.cur_peek_kind(1).is_redir_op() {
            return true;
        }
        if self.cur_kind() == TokenKind::Number
            && !self.cur_is_quoted()
            && self.cur_peek_kind(1).is_redir_op()
        {
            let s = self.cur_script();
            let cur = s.lex.at(s.at);
            let next = s.lex.at(s.at + 1);
            if cur.src_end == next.src_start {
                if let Some(n) = parse_u64(cur.text.get(&s.lex.bytes)) {
                    return n <= i32::MAX as u64;
                }
            }
        }
        false
    }

    /// Consumes a redirection prefix/op; pushes heredocs immediately (`Ok(None)`)
    /// or returns `Ok(Some((fd, fd_var, op)))` when a target word must be parsed next.
    #[inline(never)]
    fn begin_redirection_entry(
        &mut self,
        redirs: &mut KVec<(Redir, Option<(bool, bool)>)>,
    ) -> Result<Option<(Option<u32>, Option<Span>, RedirOp)>, Error> {
        let mut fd: Option<u32> = None;
        let mut fd_var: Option<Span> = None;

        if self.cur_kind() == TokenKind::Number {
            fd = parse_u64(self.cur_lexeme()).map(|v| v as u32);
            self.cur_advance();
        } else if self.cur_kind() == TokenKind::FdVariable {
            fd_var = Some(self.push_cur_lexeme()?);
            self.cur_advance();
        }

        let op_kind = self.cur_kind();
        self.cur_advance();

        if matches!(op_kind, TokenKind::DLess | TokenKind::DLessDash) {
            let strip_tabs = op_kind == TokenKind::DLessDash;
            if !self.is_word_like_in_list() {
                return Err(self.err_static_here("Expected here-document delimiter"));
            }
            let quoted = self.cur_is_quoted();
            self.cur_advance();
            let placeholder = self.ast.push_literal_word(b"")?;
            let r = Redir {
                fd,
                fd_var,
                op: RedirOp::In,
                target: RedirTarget::HereDoc { content: placeholder, strip_tabs, quoted },
            };
            redirs.try_push((r, Some((strip_tabs, quoted))))?;
            return Ok(None);
        }

        let op = match op_kind {
            TokenKind::Less => RedirOp::In,
            TokenKind::Great => RedirOp::Out,
            TokenKind::DGreat => RedirOp::Append,
            TokenKind::LessAnd => RedirOp::DupIn,
            TokenKind::GreatAnd => RedirOp::DupOut,
            TokenKind::LessGreat => RedirOp::ReadWrite,
            TokenKind::Clobber => RedirOp::Clobber,
            TokenKind::TLess => RedirOp::HereStr,
            TokenKind::AndGreat => RedirOp::AndOut,
            TokenKind::AndDGreat => RedirOp::AndAppend,
            _ => return Err(self.err_unexpected_token()),
        };

        if !self.is_word_like_in_list() {
            return Err(self.err_static_here("Expected redirection target"));
        }
        Ok(Some((fd, fd_var, op)))
    }

    #[inline(never)]
    fn commit_redirs(
        &mut self,
        redirs: &[(Redir, Option<(bool, bool)>)],
        base_idx: usize,
    ) -> Result<(), Error> {
        for (i, &(redir, hd)) in redirs.iter().enumerate() {
            self.ast.redirs.try_push(redir)?;
            if let Some((strip_tabs, quoted)) = hd {
                self.cur_script_mut().pending_heredocs.try_push(PendingHeredocRedir {
                    redir_idx: base_idx + i,
                    strip_tabs,
                    quoted,
                })?;
            }
        }
        Ok(())
    }
}

fn push_script_stmt(f: &mut ScriptFrame, stmt_id: StmtId) -> Result<(), Error> {
    if f.stmts.is_empty() {
        if let Some(first) = f.first_stmt.take() {
            f.stmts.try_push(first)?;
            f.stmts.try_push(stmt_id)?;
        } else {
            f.first_stmt = Some(stmt_id);
        }
    } else {
        f.stmts.try_push(stmt_id)?;
    }
    Ok(())
}

#[cold]
#[inline(never)]
fn err_max_iter(pos: Pos, budget: &Budget) -> Error {
    parser_err(
        pos,
        budget,
        format_args!("Maximum parse iterations exceeded (possible infinite loop)"),
    )
}

#[cold]
#[inline(never)]
fn err_depth_cap(pos: Pos, budget: &Budget) -> Error {
    parser_err(
        pos,
        budget,
        format_args!("Maximum parser nesting depth exceeded ({DEPTH_CAP})"),
    )
}

#[cold]
#[inline(never)]
fn err_cumulative_tokens(budget: &Budget) -> Error {
    parser_err(
        Pos { line: 1, col: 1 },
        budget,
        format_args!("Too many tokens: cumulative count exceeds limit of {TOKEN_CAP}"),
    )
}

#[cold]
#[inline(never)]
fn err_top_stmt_cap(pos: Pos, budget: &Budget) -> Error {
    parser_err(
        pos,
        budget,
        format_args!("Parser stuck: too many iterations (>{TOP_STMT_CAP})"),
    )
}
