//! Explicit-stack word, parameter expansion (all 15 forms), brace, tilde, glob, and array literal parsers.
use super::ast::{
    ArithExpr, ArithId, BraceItem, CaseDir, ParamExpand, ParamOp, Pos, RemovalSide, ReplaceAnchor,
    Span, KeyWord, WordId, WordPart,
};
use super::lexer::{decode_ansic, make_parser_err};
use super::parser::{opt_u32, OriginInfo, PRes, ParseCtx, ParseFrame, SliceRef, NONE_U32};
use super::{has_key_meta, ident_byte, ident_start, identifier};
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

#[inline]
pub(super) fn is_plain_word(raw: &[u8], allow_tilde: bool) -> bool {
    !(allow_tilde && raw.first() == Some(&b'~'))
        && !raw.iter().any(|&b| {
            matches!(
                b,
                b'\\'
                    | b'\''
                    | b'"'
                    | b'$'
                    | b'`'
                    | b'<'
                    | b'>'
                    | b'{'
                    | b'*'
                    | b'?'
                    | b'['
                    | b'@'
                    | b'+'
                    | b'!'
            )
        })
}

const WP_NONE: u8 = 0;
const WP_DIRECT: u8 = 1;
const WP_PARAM: u8 = 2;
const WP_ARITH: u8 = 3;
const WP_CMD: u8 = 4;
const WP_CMD_BT: u8 = 5;
const WP_PROC_IN: u8 = 6;
const WP_PROC_OUT: u8 = 7;

const WF_MODE_MASK: u8 = 3;
const WF_NORMAL: u8 = 0;
const WF_DQ: u8 = 1;
const WF_HEREDOC: u8 = 2;
const WF_BRACE: u8 = 1 << 2;
const WF_GLOB: u8 = 1 << 3;
const WF_LOC: u8 = 1 << 4;
const WF_RBRACK: u8 = 1 << 5;
const WF_POP: u8 = 1 << 6;

#[derive(Clone, Copy)]
pub(super) struct WordFrame {
    raw: SliceRef,
    parts_base: u32,
    i: u32,
    scan_idx: u32,
    meta_idx: u32,
    /// End of an open `[...]` or `@(...)` read as ordinary parts: no nested glob scan before it.
    glob_end: u32,
    flags: u8,
    pending: u8,
}

impl WordFrame {
    #[inline]
    fn mode(self) -> u8 { self.flags & WF_MODE_MASK }
    #[inline]
    fn has(self, bit: u8) -> bool { (self.flags & bit) != 0 }
}

fn scan_contains(aux: &mut [u32], slot: usize, buf: &[u32], idx: usize) -> bool {
    let end = aux.get(slot + 1).copied().unwrap_or(0) as usize;
    let mut c = aux.get(slot + 2).copied().unwrap_or(0) as usize;
    while c < end && buf.get(c).is_some_and(|&v| (v as usize) < idx) {
        c += 1;
    }
    if let Some(cur) = aux.get_mut(slot + 2) {
        *cur = c as u32;
    }
    c < end && buf.get(c) == Some(&(idx as u32))
}

const WAITING_BIT: u32 = 1 << 31;

#[derive(Clone, Copy)]
pub(super) struct BraceCommaFrame {
    raw: SliceRef,
    idx_wait: u32,
    seg_start: u32,
    items_base: u32,
    /// `[err_line, err_col, orig, enc_s, enc_e, close_idx, commas_base, commas_end]` in `tmp_aux`.
    meta_idx: u32,
}

#[derive(Clone, Copy)]
pub(super) struct ArrayElemsFrame {
    raw: SliceRef,
    i_wait: u32,
    words_base: u32,
    meta_idx: u32,
}

#[derive(Clone, Copy)]
enum ParamWordKind {
    DefaultValue { check_empty: bool },
    AssignDefault { check_empty: bool },
    ErrorIfUnset { check_empty: bool },
    UseAlternative { check_empty: bool },
    PatternRemoval { side: RemovalSide, greedy: bool },
    CaseModification { direction: CaseDir, all: bool },
}

#[derive(Clone, Copy)]
enum ParamPending {
    Indirection,
    WordOp(ParamWordKind),
    ReplacePat { aux_idx: u32, all: bool, anchor: Option<ReplaceAnchor> },
    ReplaceRep { pattern: WordId, all: bool, anchor: Option<ReplaceAnchor> },
    SubstrOff { aux_idx: u32 },
    SubstrLen { offset: ArithId },
    /// The subscript of parameter `idx`, parsed as a word.
    Key { idx: u32 },
}

#[derive(Clone, Copy)]
pub(super) struct ParamExpandFrame {
    parameter: Span,
    pending: ParamPending,
}

#[derive(Clone, Copy)]
pub(super) struct ArithRootFrame {
    inner: SliceRef,
    expr: u32,
    meta_idx: u32,
    pop_temp: bool,
}

enum DollarChild {
    Ready(WordPart, usize),
    Param { inner: SliceRef, origin: OriginInfo, next_i: usize },
    Arith { inner: SliceRef, origin: OriginInfo, raw_span: Span, next_i: usize },
    SubScript { inner: SliceRef, origin: OriginInfo, next_i: usize },
}

impl ParseCtx<'_, '_> {
    pub(super) fn start_word(
        &mut self,
        raw: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
        allow_brace: bool,
        allow_tilde: bool,
        allow_glob: bool,
        pop_temp: bool,
    ) -> PRes {
        if is_plain_word(self.slice(raw), allow_tilde) {
            let w = self.push_literal_slice(raw)?;
            if pop_temp {
                self.bufs.pop();
            }
            self.set_u32(w.0);
            return Ok(());
        }
        self.start_word_complex(raw, err_pos, origin, allow_brace, allow_tilde, allow_glob, pop_temp)
    }

    fn push_word_frame(
        &mut self,
        raw: SliceRef,
        parts_base: u32,
        i: usize,
        flags: u8,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let meta_idx = self.push_origin(err_pos, origin)?;
        self.push_frame(ParseFrame::Word(WordFrame {
            raw,
            parts_base,
            i: i as u32,
            scan_idx: NONE_U32,
            meta_idx,
            glob_end: 0,
            flags,
            pending: WP_NONE,
        }))
    }

    fn start_word_complex(
        &mut self,
        raw: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
        allow_brace: bool,
        allow_tilde: bool,
        allow_glob: bool,
        pop_temp: bool,
    ) -> PRes {
        let parts_base = self.tmp_parts.len() as u32;
        let i = if allow_tilde && self.slice(raw).first() == Some(&b'~') {
            self.parse_leading_tilde(raw)?
        } else {
            0
        };
        let mut flags = WF_NORMAL | WF_RBRACK;
        if allow_brace { flags |= WF_BRACE; }
        if allow_glob { flags |= WF_GLOB; }
        if pop_temp { flags |= WF_POP; }
        self.push_word_frame(raw, parts_base, i, flags, err_pos, origin)
    }

    pub(super) fn start_heredoc_word(
        &mut self,
        raw: SliceRef,
        quoted: bool,
        err_pos: Pos,
        origin: OriginInfo,
        pop_temp: bool,
    ) -> PRes {
        if quoted {
            let w = self.push_literal_slice(raw)?;
            if pop_temp {
                self.bufs.pop();
            }
            self.set_u32(w.0);
            return Ok(());
        }
        let parts_base = self.tmp_parts.len() as u32;
        self.push_word_frame(raw, parts_base, 0, WF_HEREDOC | if pop_temp { WF_POP } else { 0 }, err_pos, origin)
    }

    pub(super) fn start_arith_root(
        &mut self,
        inner: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
        pop_temp: bool,
    ) -> PRes {
        let meta_idx = self.push_origin(err_pos, origin)?;
        self.push_frame(ParseFrame::ArithRoot(ArithRootFrame {
            inner,
            expr: NONE_U32,
            meta_idx,
            pop_temp,
        }))?;
        self.start_arith(inner, err_pos, origin)?;
        Ok(())
    }

    pub(super) fn start_array_elements(
        &mut self,
        raw: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let words_base = self.tmp_words.len() as u32;
        let meta_idx = self.push_origin(err_pos, origin)?;
        self.push_frame(ParseFrame::ArrayElems(ArrayElemsFrame {
            raw,
            i_wait: 0,
            words_base,
            meta_idx,
        }))
    }

    pub(super) fn step_arith_root(&mut self, mut f: ArithRootFrame) -> PRes {
        if let Some(expr) = opt_u32(f.expr) {
            let word = self.ret_word();
            let id = self.push_arith(ArithExpr::TextWord { word, expr: ArithId(expr) })?;
            if f.pop_temp {
                self.bufs.pop();
            }
            self.set_u32(id.0);
            return Ok(());
        }
        let expr = self.ret_arith();
        let (err_pos, origin) = self.load_origin(f.meta_idx);
        self.tmp_aux.truncate(f.meta_idx as usize);
        let bytes = self.slice(f.inner);
        if !(bytes.windows(2).any(|w| w == b"${" || w == b"$(") || bytes.contains(&b'`')) {
            if f.pop_temp {
                self.bufs.pop();
            }
            self.set_u32(expr.0);
            return Ok(());
        }
        let mut bare = KBytes::new_in(self.budget);
        let (mut depth, mut i) = (0u32, 0);
        while let Some(&c) = bytes.get(i) {
            match c {
                b'\\' if i + 1 < bytes.len() => {
                    if let Err(e) = bare.try_extend_from_slice(bytes.get(i..i + 2).unwrap_or(b"")) {
                        return Err(self.fail_mem(e));
                    }
                    i += 2;
                    continue;
                }
                b'(' | b'{' if depth > 0 || (i > 0 && bytes.get(i - 1) == Some(&b'$')) => depth += 1,
                b')' | b'}' if depth > 0 => depth -= 1,
                b'"' if depth == 0 => {
                    i += 1;
                    continue;
                }
                _ => {}
            }
            if let Err(e) = bare.try_push(c) {
                return Err(self.fail_mem(e));
            }
            i += 1;
        }
        let bare_ref = self.push_temp_raw(bare)?;
        let bare_origin = OriginInfo::from_opts(None, origin.enclosing_opt());
        f.expr = expr.0;
        self.push_frame(ParseFrame::ArithRoot(f))?;
        self.start_heredoc_word(bare_ref, false, err_pos, bare_origin, true)
    }

    pub(super) fn step_word(&mut self, mut f: WordFrame) -> PRes {
        if f.pending != WP_NONE {
            let pending = core::mem::replace(&mut f.pending, WP_NONE);
            let (part, next_i) = self.finish_pending_part(pending, f.i);
            self.push_part(part)?;
            f.i = next_i as u32;
        }
        let (err_pos, origin) = self.load_origin(f.meta_idx);
        let mut lit_start = f.i as usize;
        let mut closed_quote = false;

        let len = f.raw.len();
        while (f.i as usize) < len {
            let i = f.i as usize;
            let b = self.slice(f.raw).get(i).copied().unwrap_or(0);
            match f.mode() {
                WF_NORMAL => match b {
                    b'\\' => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let next_i = self.parse_word_backslash(f.raw, i)?;
                        f.i = next_i as u32;
                        lit_start = next_i;
                    }
                    b'\'' => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let next_i = self.parse_word_single_quote(f.raw, i, err_pos)?;
                        f.i = next_i as u32;
                        lit_start = next_i;
                    }
                    b'"' => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let raw = f.raw;
                        f.pending = WP_DIRECT;
                        self.push_frame(ParseFrame::Word(f))?;
                        return self.start_double_quoted(raw, i, err_pos, origin);
                    }
                    b'$' if self.slice(f.raw).get(i + 1) == Some(&b'\'') => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let (part, next_i) = self.parse_ansic_part(f.raw, i)?;
                        self.push_part(part)?;
                        f.i = next_i as u32;
                        lit_start = next_i;
                    }
                    b'$' if self.slice(f.raw).get(i + 1) == Some(&b'"') => {
                        f.flags |= WF_LOC;
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let raw = f.raw;
                        f.pending = WP_DIRECT;
                        self.push_frame(ParseFrame::Word(f))?;
                        return self.start_double_quoted(raw, i + 1, err_pos, origin);
                    }
                    b'$' => {
                        if self.step_word_dollar(&mut f, &mut lit_start, err_pos, origin)? {
                            return Ok(());
                        }
                    }
                    b'`' => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let next_i = self.launch_backtick(f.raw, i, err_pos, origin, false)?;
                        f.i = next_i as u32;
                        f.pending = WP_CMD_BT;
                        return self.push_frame(ParseFrame::Word(f));
                    }
                    b'<' | b'>' if self.slice(f.raw).get(i + 1) == Some(&b'(') => {
                        self.flush_lit_slice(f.raw, lit_start, i)?;
                        let Some((inner_s, inner_e, next_i)) =
                            scan_cmd_subst_bounds(self.slice(f.raw), i + 1)
                        else {
                            return Err(self.fail_word_eof(
                                err_pos,
                                "unexpected EOF while looking for matching `)'",
                            ));
                        };
                        let inner = f.raw.sub(inner_s, inner_e);
                        let sub_origin = origin.sub(inner_s, inner_e);
                        f.i = next_i as u32;
                        f.pending = if b == b'>' { WP_PROC_OUT } else { WP_PROC_IN };
                        self.push_frame(ParseFrame::Word(f))?;
                        return self.start_sub_script(inner, err_pos, sub_origin);
                    }
                    b'{' if f.has(WF_BRACE) => {
                        match self.try_brace_at(f.raw, i, err_pos, &mut f.scan_idx)? {
                            BraceOutcome::None => f.i += 1,
                            BraceOutcome::Range(part, next_i) => {
                                self.flush_lit_slice(f.raw, lit_start, i)?;
                                self.push_part(part)?;
                                f.i = next_i as u32;
                                lit_start = next_i;
                            }
                            BraceOutcome::CommaList { open_idx, close_idx, commas_base, commas_end } => {
                                self.flush_lit_slice(f.raw, lit_start, i)?;
                                let raw = f.raw;
                                self.step(err_pos)?;
                                self.enter_depth(err_pos)?;
                                f.pending = WP_DIRECT;
                                self.push_frame(ParseFrame::Word(f))?;
                                let items_base = self.tmp_brace_items.len() as u32;
                                let meta_idx = self.push_origin(err_pos, origin)?;
                                self.push_tmp_aux_slice(&[close_idx as u32, commas_base, commas_end])?;
                                return self.push_frame(ParseFrame::BraceComma(BraceCommaFrame {
                                    raw,
                                    idx_wait: commas_base,
                                    seg_start: (open_idx + 1) as u32,
                                    items_base,
                                    meta_idx,
                                }));
                            }
                        }
                    }
                    b'@' | b'*' | b'+' | b'?' | b'!' | b'[' if f.has(WF_GLOB) && f.i >= f.glob_end => {
                        if let Some(end) = self.parse_word_glob(&mut f)? {
                            self.flush_lit_slice(f.raw, lit_start, i)?;
                            // Quotes and expansions inside a group are ordinary parts: only its
                            // opener is a glob part, and the evaluated text forms the pattern.
                            let bytes = self.slice(f.raw);
                            let group = bytes.get(i..end).unwrap_or(b"");
                            // `[key]=` opening an array element, here or inside `declare a=(...)`,
                            // stays raw: the array code reads the key itself.
                            let opens = if i == 0 {
                                matches!(self.frames.last(), Some(ParseFrame::ArrayElems(_)))
                            } else {
                                matches!(bytes.get(lit_start..i), Some([.., b' ' | b'\t' | b'\r' | b'\n'] | [.., b'=', b'(']))
                            };
                            let keyed = opens && matches!(bytes.get(end..), Some([b'=', ..] | [b'+', b'=', ..]));
                            let stop = if !keyed && group.iter().any(|c| b"$`\\'\"".contains(c)) {
                                f.glob_end = end as u32;
                                i + if b == b'[' { 1 } else { 2 }
                            } else {
                                end
                            };
                            let pattern = self.push_slice_bytes(f.raw.sub(i, stop))?;
                            self.push_part(WordPart::Glob { pattern })?;
                            f.i = stop as u32;
                            lit_start = stop;
                        } else {
                            f.i += 1;
                        }
                    }
                    _ => f.i += 1,
                },
                _ => {
                    let is_dq = f.mode() == WF_DQ;
                    match b {
                        b'"' if is_dq => {
                            self.flush_lit_slice(f.raw, lit_start, i)?;
                            f.i += 1;
                            closed_quote = true;
                            break;
                        }
                        b'\\'
                            if self.slice(f.raw).get(i + 1).is_some_and(|&c| {
                                matches!(c, b'\\' | b'$' | b'`' | b'\n') || (is_dq && c == b'"')
                            }) =>
                        {
                            if !is_dq {
                                self.step(err_pos)?;
                            }
                            self.flush_lit_slice(f.raw, lit_start, i)?;
                            let next = self.slice(f.raw).get(i + 1).copied().unwrap_or(0);
                            f.i += 2;
                            if next != b'\n' {
                                let s = self.push_bytes(&[next])?;
                                self.push_part(WordPart::Escaped(s))?;
                            }
                            lit_start = f.i as usize;
                        }
                        b'\\' if is_dq => {
                            f.i += if i + 1 < len { 2 } else { 1 };
                        }
                        b'$' => {
                            if !is_dq {
                                self.step(err_pos)?;
                            }
                            if self.step_word_dollar(&mut f, &mut lit_start, err_pos, origin)? {
                                return Ok(());
                            }
                        }
                        b'`' => {
                            if !is_dq {
                                self.step(err_pos)?;
                            }
                            self.flush_lit_slice(f.raw, lit_start, i)?;
                            let next_i = self.launch_backtick(f.raw, i, err_pos, origin, true)?;
                            f.i = next_i as u32;
                            f.pending = WP_CMD_BT;
                            return self.push_frame(ParseFrame::Word(f));
                        }
                        _ => f.i += 1,
                    }
                }
            }
        }

        if f.mode() == WF_DQ && !closed_quote && self.word_eof_strict {
            return Err(self.fail_word_eof(err_pos, "unexpected EOF while looking for matching quote"));
        }

        if let Some(s) = opt_u32(f.scan_idx) {
            let si = s as usize;
            let min_base = self.aux_raw(si).min(self.aux_raw(si + 3));
            if min_base != NONE_U32 {
                self.tmp_scan_opens.truncate(min_base as usize);
            }
        }
        self.tmp_aux.truncate(f.meta_idx as usize);
        if f.mode() != WF_DQ {
            self.flush_lit_slice(f.raw, lit_start, f.i as usize)?;
        }
        let base = f.parts_base as usize;
        let p_start = self.ast.parts.len();
        if let Err(e) = self.ast.parts.try_extend_from_slice(self.tmp_parts.get(base..).unwrap_or(&[])) {
            return Err(self.fail_mem(e));
        }
        self.tmp_parts.truncate(base);
        let parts_span = Span::new(p_start, self.ast.parts.len());

        if f.mode() == WF_DQ {
            self.set_word_part_at(WordPart::DoubleQuoted(parts_span), f.i);
            return Ok(());
        }
        let word = self.push_word(parts_span)?;
        if f.mode() == WF_NORMAL {
            let source = if self.analyzing() {
                origin.span_or_enclosing(len)
            } else {
                None
            };
            if let Some(data) = self.ast.words.as_mut_slice().get_mut(word.0 as usize) {
                data.localized = f.has(WF_LOC);
                data.source = source;
            }
        }
        if f.has(WF_POP) {
            self.bufs.pop();
        }
        self.set_u32(word.0);
        Ok(())
    }

    fn step_word_dollar(
        &mut self,
        f: &mut WordFrame,
        lit_start: &mut usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes<bool> {
        let i = f.i as usize;
        self.flush_lit_slice(f.raw, *lit_start, i)?;
        match self.inspect_dollar(f.raw, i, err_pos, origin)? {
            DollarChild::Ready(part, next_i) => {
                self.push_part(part)?;
                f.i = next_i as u32;
                *lit_start = next_i;
                Ok(false)
            }
            DollarChild::Param { inner, origin: sub_origin, next_i } => {
                f.i = next_i as u32;
                f.pending = WP_PARAM;
                self.push_frame(ParseFrame::Word(*f))?;
                self.start_param_expand(inner, err_pos, sub_origin)?;
                Ok(true)
            }
            DollarChild::Arith { inner, origin: sub_origin, raw_span, next_i } => {
                self.push_tmp_aux_slice(&[raw_span.start, raw_span.end])?;
                f.i = next_i as u32;
                f.pending = WP_ARITH;
                self.push_frame(ParseFrame::Word(*f))?;
                self.start_arith_root(inner, err_pos, sub_origin, false)?;
                Ok(true)
            }
            DollarChild::SubScript { inner, origin: sub_origin, next_i } => {
                f.i = next_i as u32;
                f.pending = WP_CMD;
                self.push_frame(ParseFrame::Word(*f))?;
                self.start_sub_script(inner, err_pos, sub_origin)?;
                Ok(true)
            }
        }
    }

    fn start_double_quoted(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        self.step(err_pos)?;
        let parts_base = self.tmp_parts.len() as u32;
        self.push_word_frame(raw, parts_base, open_idx + 1, WF_DQ, err_pos, origin)
    }

    pub(super) fn step_brace_comma(&mut self, mut f: BraceCommaFrame) -> PRes {
        if (f.idx_wait & WAITING_BIT) != 0 {
            let w = self.ret_word();
            self.tmp_brace_items
                .try_push(BraceItem::Word(w))
                .map_err(|e| self.fail_mem(e))?;
            f.idx_wait &= !WAITING_BIT;
        }
        let mi = f.meta_idx as usize;
        let (close_idx, commas_base, commas_end) = (
            self.aux_raw(mi + 5),
            self.aux_raw(mi + 6),
            self.aux_raw(mi + 7),
        );
        let idx = f.idx_wait;
        if idx <= commas_end {
            let (err_pos, origin) = self.load_origin(f.meta_idx);
            let seg_end = if idx < commas_end {
                self.tmp_commas.get(idx as usize).copied().unwrap_or(0) as usize
            } else {
                close_idx as usize
            };
            let seg = f.raw.sub(f.seg_start as usize, seg_end);
            let seg_origin = origin.sub(f.seg_start as usize, seg_end);
            f.seg_start = (seg_end + 1) as u32;
            f.idx_wait = (idx + 1) | WAITING_BIT;
            self.push_frame(ParseFrame::BraceComma(f))?;
            return self.start_word(seg, err_pos, seg_origin, true, true, true, false);
        }
        self.leave_depth();
        self.tmp_commas.truncate(commas_base as usize);
        self.tmp_aux.truncate(mi);
        let ibase = f.items_base as usize;
        let start = self.ast.brace_items.len();
        if let Err(e) = self.ast.brace_items.try_extend_from_slice(self.tmp_brace_items.get(ibase..).unwrap_or(&[])) {
            return Err(self.fail_mem(e));
        }
        self.tmp_brace_items.truncate(ibase);
        self.set_word_part_at(
            WordPart::BraceExpand(Span::new(start, self.ast.brace_items.len())),
            close_idx + 1,
        );
        Ok(())
    }

    pub(super) fn step_array_elems(&mut self, mut f: ArrayElemsFrame) -> PRes {
        if (f.i_wait & WAITING_BIT) != 0 {
            let w = self.ret_word();
            self.push_tmp_word(w)?;
            f.i_wait &= !WAITING_BIT;
        }
        let (err_pos, origin) = self.load_origin(f.meta_idx);
        let len = f.raw.len();
        let mut i = f.i_wait as usize;
        loop {
            let inner = self.slice(f.raw);
            while inner.get(i).is_some_and(|&c| matches!(c, b' ' | b'\t' | b'\r' | b'\n')) {
                i += 1;
            }
            if i >= len {
                break;
            }
            if inner.get(i) == Some(&b'#') {
                while inner.get(i).is_some_and(|&c| c != b'\n') {
                    i += 1;
                }
                continue;
            }
            self.step(err_pos)?;
            let inner = self.slice(f.raw);
            let start = i;
            while let Some(&c) = inner.get(i) {
                if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
                    break;
                }
                if let Some(next) = try_skip_quote_or_esc(inner, i) {
                    i = next;
                } else if matches!(c, b'$' | b'<' | b'>')
                    && matches!(inner.get(i + 1), Some(b'(' | b'{'))
                {
                    let end = match inner.get(i + 1) {
                        Some(&b'(') => scan_cmd_subst_bounds(inner, i + 1).map(|(_, _, a)| a),
                        _ if c == b'$' => scan_braced_bounds(inner, i + 1).map(|(_, _, a)| a),
                        _ => None,
                    };
                    i = end.unwrap_or(i + 1);
                } else if c == b'`' {
                    i = skip_quoted(inner, i + 1, b'`', true);
                } else {
                    i += 1;
                }
            }
            let elem = f.raw.sub(start, i);
            let elem_origin = origin.sub(start, i);
            f.i_wait = (i as u32) | WAITING_BIT;
            self.push_frame(ParseFrame::ArrayElems(f))?;
            self.start_word(elem, err_pos, elem_origin, true, true, true, false)?;
            return Ok(());
        }
        self.tmp_aux.truncate(f.meta_idx as usize);
        let span = self.flush_tmp_words(f.words_base as usize)?;
        self.set_span(span);
        Ok(())
    }

    pub(super) fn step_param_expand(&mut self, f: ParamExpandFrame) -> PRes {
        let op = match f.pending {
            ParamPending::Key { idx } => {
                let word = self.ret_word();
                if let Some(p) = self.ast.param_expands.as_mut_slice().get_mut(idx as usize) {
                    p.key = KeyWord::new(word);
                }
                self.leave_depth();
                self.set_u32(idx);
                return Ok(());
            }
            ParamPending::Indirection => {
                let inner_op = self.ret_u32();
                ParamOp::Indirection { inner_op: Some(inner_op) }
            }
            ParamPending::WordOp(kind) => {
                let word = self.ret_word();
                match kind {
                    ParamWordKind::DefaultValue { check_empty } => {
                        ParamOp::DefaultValue { word, check_empty }
                    }
                    ParamWordKind::AssignDefault { check_empty } => {
                        ParamOp::AssignDefault { word, check_empty }
                    }
                    ParamWordKind::ErrorIfUnset { check_empty } => {
                        ParamOp::ErrorIfUnset { word: Some(word), check_empty }
                    }
                    ParamWordKind::UseAlternative { check_empty } => {
                        ParamOp::UseAlternative { word, check_empty }
                    }
                    ParamWordKind::PatternRemoval { side, greedy } => {
                        ParamOp::PatternRemoval { pattern: word, side, greedy }
                    }
                    ParamWordKind::CaseModification { direction, all } => {
                        ParamOp::CaseModification { direction, all, pattern: Some(word) }
                    }
                }
            }
            ParamPending::ReplacePat { aux_idx, all, anchor } => {
                let pattern = self.ret_word();
                if aux_idx != NONE_U32 {
                    let (rep_ref, err_pos, rep_origin) = self.load_slice_origin(aux_idx);
                    self.tmp_aux.truncate(aux_idx as usize);
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                        parameter: f.parameter,
                        pending: ParamPending::ReplaceRep { pattern, all, anchor },
                    }))?;
                    return self.start_word(rep_ref, err_pos, rep_origin, false, true, true, false);
                }
                ParamOp::PatternReplacement { pattern, replacement: None, all, anchor }
            }
            ParamPending::ReplaceRep { pattern, all, anchor } => {
                let rep = self.ret_word();
                ParamOp::PatternReplacement { pattern, replacement: Some(rep), all, anchor }
            }
            ParamPending::SubstrOff { aux_idx } => {
                let offset = self.ret_arith();
                if aux_idx != NONE_U32 {
                    let (len_ref, err_pos, len_origin) = self.load_slice_origin(aux_idx);
                    self.tmp_aux.truncate(aux_idx as usize);
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                        parameter: f.parameter,
                        pending: ParamPending::SubstrLen { offset },
                    }))?;
                    return self.start_arith(len_ref, err_pos, len_origin);
                }
                ParamOp::Substring { offset, length: None }
            }
            ParamPending::SubstrLen { offset } => {
                let length = self.ret_arith();
                ParamOp::Substring { offset, length: Some(length) }
            }
        };
        self.finish_param(f.parameter, Some(op))
    }

    fn finish_param(&mut self, parameter: Span, op: Option<ParamOp>) -> PRes {
        let idx = self.push_param(ParamExpand { parameter, key: None, op })?;
        self.finish_param_key(idx)
    }

    /// Ends parameter `idx`, once the subscript of `name[sub]` is parsed as a word if it needs one.
    fn finish_param_key(&mut self, idx: u32) -> PRes {
        if let Some(&ParamExpand { parameter, op, .. }) = self.ast.param_expands.get(idx as usize) {
            let name = self.ast.bytes(parameter);
            let open = name.iter().position(|&c| c == b'[').filter(|_| name.ends_with(b"]"));
            if let Some(open) = open.filter(|_| !matches!(op, Some(ParamOp::BadSubstitution { .. }))) {
                let sub = Span::new(parameter.start as usize + open + 1, parameter.end as usize - 1);
                if self.needs_key_word(sub) {
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame { parameter, pending: ParamPending::Key { idx } }))?;
                    return self.start_key_word(sub);
                }
            }
        }
        self.leave_depth();
        self.set_u32(idx);
        Ok(())
    }

    /// True for a subscript whose text is not its own key. Site analysis reads only the raw text.
    pub(super) fn needs_key_word(&self, sub: Span) -> bool {
        !self.analyzing() && has_key_meta(self.ast.bytes(sub))
    }

    pub(super) fn start_key_word(&mut self, sub: Span) -> PRes {
        let raw = bytes_in(self.ast.bytes(sub), self.budget).map_err(|e| self.fail_mem(e))?;
        let raw = self.push_temp_raw(raw)?;
        self.start_word(raw, self.cur_pos(), OriginInfo::NONE, false, false, false, true)
    }

    fn finish_bad_subst(&mut self, inner: SliceRef, parameter: Option<Span>) -> PRes {
        let text = self.push_slice_bytes(inner)?;
        self.finish_param(parameter.unwrap_or(text), Some(ParamOp::BadSubstitution { text }))
    }

    fn start_param_expand(
        &mut self,
        mut inner: SliceRef,
        err_pos: Pos,
        mut origin: OriginInfo,
    ) -> PRes {
        loop {
            self.step(err_pos)?;
            self.enter_depth(err_pos)?;
            let bytes = self.slice(inner);
            let Some(&first) = bytes.first() else {
                let p = self.push_bytes(b"")?;
                return self.finish_param(p, None);
            };
            match first {
                b'#' => {
                    return match self.parse_param_hash_leaf(inner, err_pos) {
                        Ok(idx) => self.finish_param_key(idx),
                        Err(()) => {
                            self.leave_depth();
                            Err(())
                        }
                    };
                }
                b'!' => {
                    if bytes.len() == 1 {
                        let p = self.push_bytes(b"!")?;
                        return self.finish_param(p, None);
                    }
                    let rest = bytes.get(1..).unwrap_or(b"");
                    if let Some(lb) = rest.iter().position(|&b| b == b'[') {
                        let arr = rest.get(..lb).unwrap_or(b"");
                        let after = rest.get(lb..).unwrap_or(b"");
                        if identifier(arr) && (after == b"[@]" || after == b"[*]") {
                            let star = after == b"[*]";
                            let array = self.push_slice_bytes(inner.sub(1, 1 + lb))?;
                            return self.finish_param(array, Some(ParamOp::ArrayKeys { array, star }));
                        }
                    }
                    if let Some((&last, pfx)) = rest.split_last() {
                        if !pfx.is_empty() && matches!(last, b'*' | b'@') && identifier(pfx) {
                            let star = last == b'*';
                            let prefix = self.push_slice_bytes(inner.sub(1, bytes.len() - 1))?;
                            return self.finish_param(prefix, Some(ParamOp::VarNamePrefix { prefix, star }));
                        }
                    }
                    let (name_end, multi_sub) = scan_param_name(rest);
                    if name_end == 0 || multi_sub {
                        return self.finish_bad_subst(inner, None);
                    }
                    let tail_empty = name_end == rest.len();
                    let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
                    if tail_empty {
                        return self.finish_param(parameter, Some(ParamOp::Indirection { inner_op: None }));
                    }
                    // Tail non-empty: push Indirection frame and iterate on `rest` (zero recursion).
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                        parameter,
                        pending: ParamPending::Indirection,
                    }))?;
                    let len = inner.len();
                    inner = inner.sub(1, len);
                    origin = origin.sub(1, len);
                    continue;
                }
                _ => {
                    let (name_end, multi_sub) = scan_param_name(bytes);
                    if name_end == 0 || multi_sub {
                        return self.finish_bad_subst(inner, None);
                    }
                    let tail_start = name_end;
                    let len = bytes.len();
                    if tail_start == len {
                        let parameter = self.push_slice_bytes(inner.sub(0, name_end))?;
                        return self.finish_param(parameter, None);
                    }
                    if bytes.get(tail_start) == Some(&b'!') {
                        self.leave_depth();
                        return Err(self.fail_bad_subst(err_pos, inner));
                    }
                    let parameter = self.push_slice_bytes(inner.sub(0, name_end))?;
                    let tail = self.slice(inner).get(tail_start..).unwrap_or(b"");
                    match tail {
                        [b':', b'-', ..]
                        | [b'-', ..]
                        | [b':', b'=', ..]
                        | [b'=', ..]
                        | [b':', b'+', ..]
                        | [b'+', ..]
                        | [b'#', ..]
                        | [b'%', ..] => {
                            let (kind, skip) = match tail {
                                [b':', b'-', ..] => (ParamWordKind::DefaultValue { check_empty: true }, 2),
                                [b'-', ..] => (ParamWordKind::DefaultValue { check_empty: false }, 1),
                                [b':', b'=', ..] => (ParamWordKind::AssignDefault { check_empty: true }, 2),
                                [b'=', ..] => (ParamWordKind::AssignDefault { check_empty: false }, 1),
                                [b':', b'+', ..] => (ParamWordKind::UseAlternative { check_empty: true }, 2),
                                [b'+', ..] => (ParamWordKind::UseAlternative { check_empty: false }, 1),
                                [b'#', b'#', ..] => (ParamWordKind::PatternRemoval { side: RemovalSide::Prefix, greedy: true }, 2),
                                [b'#', ..] => (ParamWordKind::PatternRemoval { side: RemovalSide::Prefix, greedy: false }, 1),
                                [b'%', b'%', ..] => (ParamWordKind::PatternRemoval { side: RemovalSide::Suffix, greedy: true }, 2),
                                _ => (ParamWordKind::PatternRemoval { side: RemovalSide::Suffix, greedy: false }, 1),
                            };
                            let off = tail_start + skip;
                            self.push_param_word_op(
                                parameter,
                                kind,
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b':', b'?', ..] | [b'?', ..] => {
                            let check_empty = tail.first() == Some(&b':');
                            let off = tail_start + if check_empty { 2 } else { 1 };
                            if off == len {
                                return self.finish_param(
                                    parameter,
                                    Some(ParamOp::ErrorIfUnset { word: None, check_empty }),
                                );
                            }
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::ErrorIfUnset { check_empty },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b':', ..] => {
                            let rest_off = tail_start + 1;
                            let (off_end, len_start) = split_substring_colon_idx(
                                self.slice(inner).get(rest_off..).unwrap_or(b""),
                            );
                            let off_ref = inner.sub(rest_off, rest_off + off_end);
                            let off_origin = origin.sub(rest_off, rest_off + off_end);
                            let aux_idx = match len_start {
                                Some(ls) => self.push_slice_origin(
                                    inner.sub(rest_off + ls, len),
                                    err_pos,
                                    origin.sub(rest_off + ls, len),
                                )?,
                                None => NONE_U32,
                            };
                            self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                                parameter,
                                pending: ParamPending::SubstrOff { aux_idx },
                            }))?;
                            self.start_arith(off_ref, err_pos, off_origin)?;
                        }
                        [b'/', rest_after_slash @ ..] => {
                            let (all, anchor, body_off) = match rest_after_slash {
                                [b'/', ..] => (true, None, tail_start + 2),
                                [b'#', ..] => (false, Some(ReplaceAnchor::Start), tail_start + 2),
                                [b'%', ..] => (false, Some(ReplaceAnchor::End), tail_start + 2),
                                _ => (false, None, tail_start + 1),
                            };
                            let (pat_end, rep_start) = split_replacement_slash_idx(
                                self.slice(inner).get(body_off..).unwrap_or(b""),
                            );
                            let pat_ref = inner.sub(body_off, body_off + pat_end);
                            let pat_origin = origin.sub(body_off, body_off + pat_end);
                            let aux_idx = match rep_start {
                                Some(rs) => self.push_slice_origin(
                                    inner.sub(body_off + rs, len),
                                    err_pos,
                                    origin.sub(body_off + rs, len),
                                )?,
                                None => NONE_U32,
                            };
                            self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                                parameter,
                                pending: ParamPending::ReplacePat { aux_idx, all, anchor },
                            }))?;
                            self.start_word(pat_ref, err_pos, pat_origin, false, true, true, false)?;
                        }
                        [c @ (b'^' | b',' | b'~'), ..] => {
                            let c = *c;
                            let all = tail.get(1) == Some(&c);
                            let dir = match c {
                                b'^' => CaseDir::Upper,
                                b',' => CaseDir::Lower,
                                _ => CaseDir::Toggle,
                            };
                            let off = tail_start + if all { 2 } else { 1 };
                            self.push_param_case_op(parameter, dir, all, inner, off, len, err_pos, origin)?;
                        }
                        [b'@', op_byte]
                            if matches!(
                                op_byte,
                                b'Q' | b'E' | b'P' | b'A' | b'K' | b'a' | b'k' | b'u' | b'U' | b'L'
                            ) =>
                        {
                            return self.finish_param(
                                parameter,
                                Some(ParamOp::Transform { operator: *op_byte }),
                            );
                        }
                        _ => {
                            return self.finish_bad_subst(inner, Some(parameter));
                        }
                    }
                    return Ok(());
                }
            }
        }
    }

    fn push_param_word_op(
        &mut self,
        parameter: Span,
        kind: ParamWordKind,
        rest: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
            parameter,
            pending: ParamPending::WordOp(kind),
        }))?;
        self.start_word(rest, err_pos, origin, false, true, true, false)
    }

    fn push_param_case_op(
        &mut self,
        parameter: Span,
        direction: CaseDir,
        all: bool,
        inner: SliceRef,
        off: usize,
        len: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        if off == len {
            return self.finish_param(
                parameter,
                Some(ParamOp::CaseModification { direction, all, pattern: None }),
            );
        }
        self.push_param_word_op(
            parameter,
            ParamWordKind::CaseModification { direction, all },
            inner.sub(off, len),
            err_pos,
            origin.sub(off, len),
        )
    }

    fn parse_param_hash_leaf(&mut self, inner: SliceRef, err_pos: Pos) -> PRes<u32> {
        let bytes = self.slice(inner);
        if bytes.len() == 1 {
            let p = self.push_bytes(b"#")?;
            return self.push_param(ParamExpand { parameter: p, key: None, op: None });
        }
        let rest = bytes.get(1..).unwrap_or(b"");
        let (name_end, multi_sub) = scan_param_name(rest);
        if name_end == 0 || multi_sub {
            let text = self.push_slice_bytes(inner)?;
            return self.push_param(ParamExpand {
                parameter: text,
                key: None,
                op: Some(ParamOp::BadSubstitution { text }),
            });
        }
        if name_end == rest.len() {
            let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
            return self.push_param(ParamExpand { parameter, key: None, op: Some(ParamOp::Length) });
        }
        if rest.get(name_end) == Some(&b':') {
            let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
            return self.push_param(ParamExpand { parameter, key: None, op: Some(ParamOp::LengthSliceError) });
        }
        Err(self.fail_bad_subst(err_pos, inner))
    }

    fn finish_pending_part(&mut self, pending: u8, next_i: u32) -> (WordPart, usize) {
        let ni = next_i as usize;
        match pending {
            WP_PARAM => (WordPart::ParamExpand(self.ret_u32()), ni),
            WP_ARITH => {
                let end = self.tmp_aux.pop().unwrap_or(0);
                let start = self.tmp_aux.pop().unwrap_or(0);
                (WordPart::ArithExpand { expr: self.ret_arith(), raw: Span { start, end } }, ni)
            }
            WP_CMD | WP_CMD_BT => (
                WordPart::CommandSubst { body: self.ret_span(), backtick: pending == WP_CMD_BT },
                ni,
            ),
            WP_PROC_IN | WP_PROC_OUT => (
                WordPart::ProcessSubst { body: self.ret_span(), output: pending == WP_PROC_OUT },
                ni,
            ),
            _ => self.ret_word_part_at(),
        }
    }

    fn inspect_dollar(
        &mut self,
        raw: SliceRef,
        dollar_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes<DollarChild> {
        self.step(err_pos)?;
        let next = dollar_idx + 1;
        let bytes = self.slice(raw);
        match bytes.get(next).copied() {
            Some(b'{') => {
                let Some((s, e, end_after)) = scan_braced_bounds(bytes, next) else {
                    return Err(self.fail_word_eof(
                        Pos { line: 0, col: 0 },
                        "unexpected EOF while looking for matching '}'",
                    ));
                };
                Ok(DollarChild::Param {
                    inner: raw.sub(s, e),
                    origin: origin.sub(s, e),
                    next_i: end_after,
                })
            }
            Some(b'(') => {
                if bytes.get(next + 1) == Some(&b'(') {
                    if let Some((s, e, end_after)) = scan_dparen_bounds(bytes, next) {
                        let inner = raw.sub(s, e);
                        let raw_span = self.push_slice_bytes(inner)?;
                        return Ok(DollarChild::Arith {
                            inner,
                            origin: origin.sub(s, e),
                            raw_span,
                            next_i: end_after,
                        });
                    }
                }
                let Some((s, e, end_after)) = scan_cmd_subst_bounds(bytes, next) else {
                    return Err(self.fail_word_eof(
                        err_pos,
                        "unexpected EOF while looking for matching `)'",
                    ));
                };
                Ok(DollarChild::SubScript {
                    inner: raw.sub(s, e),
                    origin: origin.sub(s, e),
                    next_i: end_after,
                })
            }
            Some(b'[') => {
                let Some(end) = find_matching_bracket(bytes, next) else {
                    return Err(self.fail_word_eof(
                        err_pos,
                        "unexpected EOF while looking for matching `]'",
                    ));
                };
                let (s, e, end_after) = (next + 1, end, end + 1);
                let inner = raw.sub(s, e);
                let raw_span = self.push_slice_bytes(inner)?;
                Ok(DollarChild::Arith {
                    inner,
                    origin: origin.sub(s, e),
                    raw_span,
                    next_i: end_after,
                })
            }
            Some(b) if ident_start(b) => {
                let mut end = next + 1;
                while bytes.get(end).is_some_and(|&c| ident_byte(c)) {
                    end += 1;
                }
                let param = self.push_slice_bytes(raw.sub(next, end))?;
                let idx = self.push_param(ParamExpand { parameter: param, key: None, op: None })?;
                Ok(DollarChild::Ready(WordPart::ParamExpand(idx), end))
            }
            Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                let param = self.push_slice_bytes(raw.sub(next, next + 1))?;
                let idx = self.push_param(ParamExpand { parameter: param, key: None, op: None })?;
                Ok(DollarChild::Ready(WordPart::ParamExpand(idx), next + 1))
            }
            _ => {
                let s = self.push_bytes(b"$")?;
                Ok(DollarChild::Ready(WordPart::Literal(s), next))
            }
        }
    }

    fn launch_backtick(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
        in_dq: bool,
    ) -> PRes<usize> {
        self.step(err_pos)?;
        let len = raw.len();
        let mut i = open_idx + 1;
        let mut closed = false;
        let mut unescaped = KBytes::new_in(self.budget);
        let mut checkpoint = i;
        while i < len {
            if self.analyzing() {
                self.charge_scan(i, &mut checkpoint)?;
            }
            let bytes = self.slice(raw);
            let Some(&c) = bytes.get(i) else { break; };
            if c == b'`' {
                i += 1;
                closed = true;
                break;
            }
            if c == b'\\' {
                if let Some(&next) = bytes.get(i + 1) {
                    let strip = matches!(next, b'$' | b'`' | b'\\') || (in_dq && next == b'"');
                    if strip {
                        unescaped.try_push(next).map_err(|e| self.fail_mem(e))?;
                        i += 2;
                        continue;
                    }
                }
            }
            unescaped.try_push(c).map_err(|e| self.fail_mem(e))?;
            i += 1;
        }
        if !closed {
            return Err(self.fail_word_eof(
                err_pos,
                "unexpected EOF while looking for matching ``'",
            ));
        }
        let orig_len = (i - 1) - (open_idx + 1);
        if orig_len == unescaped.len() {
            let inner = raw.sub(open_idx + 1, i - 1);
            let sub_origin = origin.sub(open_idx + 1, i - 1);
            self.start_sub_script(inner, err_pos, sub_origin)?;
        } else {
            let enclosing = origin.sub(open_idx, i).span_or_enclosing(i - open_idx);
            self.start_sub_script_bytes(
                unescaped,
                err_pos,
                OriginInfo::from_opts(None, enclosing),
            )?;
        }
        Ok(i)
    }

    fn parse_leading_tilde(&mut self, raw: SliceRef) -> PRes<usize> {
        let bytes = self.slice(raw);
        let mut end = 1;
        while end < bytes.len() && bytes[end] != b'/' {
            let c = bytes[end];
            if matches!(c, b'\'' | b'"' | b'\\' | b'$' | b'`' | b'{' | b'*' | b'?' | b'[') {
                return Ok(0);
            }
            end += 1;
        }
        let user = if end > 1 {
            Some(self.push_slice_bytes(raw.sub(1, end))?)
        } else {
            None
        };
        self.push_part(WordPart::TildeExpand { user })?;
        Ok(end)
    }

    fn parse_word_backslash(&mut self, raw: SliceRef, i: usize) -> PRes<usize> {
        if let Some(&next) = self.slice(raw).get(i + 1) {
            if next == b'\n' {
                return Ok(i + 2);
            }
            let s = self.push_bytes(&[next])?;
            self.push_part(WordPart::Escaped(s))?;
            Ok(i + 2)
        } else {
            let s = self.push_bytes(b"\\")?;
            self.push_part(WordPart::Escaped(s))?;
            Ok(i + 1)
        }
    }

    fn parse_word_single_quote(&mut self, raw: SliceRef, i: usize, pos: Pos) -> PRes<usize> {
        let start = i + 1;
        let bytes = self.slice(raw);
        let len = bytes.len();
        let end = match bytes
            .get(start..)
            .unwrap_or(b"")
            .iter()
            .position(|&c| c == b'\'')
            .map(|p| start + p)
        {
            Some(end) => end,
            None if self.word_eof_strict => {
                return Err(self.fail_word_eof(pos, "unexpected EOF while looking for matching quote"));
            }
            None => len,
        };
        let s = self.push_slice_bytes(raw.sub(start, end))?;
        self.push_part(WordPart::SingleQuoted(s))?;
        Ok((end + 1).min(len))
    }

    fn parse_ansic_part(&mut self, raw: SliceRef, dollar_idx: usize) -> PRes<(WordPart, usize)> {
        let start = dollar_idx + 2;
        let bytes = self.slice(raw);
        let len = bytes.len();
        let mut end = start;
        while let Some(&c) = bytes.get(end) {
            if c == b'\\' && end + 1 < len {
                end += 2;
                continue;
            }
            if c == b'\'' {
                break;
            }
            end += 1;
        }
        let mut decoded = KBytes::new_in(self.budget);
        decode_ansic(bytes.get(start..end).unwrap_or(b""), &mut decoded, self.budget)
            .map_err(|e| self.fail_mem(e))?;
        let s = self.push_bytes(&decoded)?;
        Ok((WordPart::AnsiCQuoted(s), (end + 1).min(len)))
    }

    fn flush_lit_slice(&mut self, raw: SliceRef, start: usize, end: usize) -> PRes {
        if end > start {
            let s = self.push_slice_bytes(raw.sub(start, end))?;
            self.push_part(WordPart::Literal(s))?;
        }
        Ok(())
    }

    fn ensure_scan_slot(&mut self, scan_idx: &mut u32) -> PRes<usize> {
        if *scan_idx == NONE_U32 {
            *scan_idx = self.push_tmp_aux_slice(&[NONE_U32; 6])?;
        }
        Ok(*scan_idx as usize)
    }

    /// The end of the glob at `f.i`: `*`, `?`, a closed `[...]` or a closed extglob group.
    fn parse_word_glob(&mut self, f: &mut WordFrame) -> PRes<Option<usize>> {
        let (raw, i) = (f.raw, f.i as usize);
        let scan_idx = &mut f.scan_idx;
        let b = self.slice(raw).get(i).copied().unwrap_or(0);
        if matches!(b, b'@' | b'*' | b'+' | b'?' | b'!')
            && self.slice(raw).get(i + 1) == Some(&b'(')
        {
            let open = i + 1;
            let analyzed = opt_u32(*scan_idx).is_some_and(|s| self.aux_raw(s as usize + 3) != NONE_U32);
            let matched = if analyzed {
                let s = *scan_idx as usize;
                if scan_contains(self.tmp_aux.as_mut_slice(), s + 3, &self.tmp_scan_opens, open) {
                    None
                } else {
                    self.find_matching_paren(raw, open)?
                }
            } else {
                let found = self.find_matching_paren(raw, open)?;
                if found.is_none() {
                    self.analyze_unmatched_parens(raw, open, scan_idx)?;
                }
                found
            };
            if let Some(end) = matched {
                return Ok(Some(end + 1));
            }
        }
        if matches!(b, b'*' | b'?') {
            return Ok(Some(i + 1));
        }
        if b == b'[' && (f.flags & WF_RBRACK) != 0 {
            if let Some(end) = find_glob_bracket(self.slice(raw), i) {
                return Ok(Some(end + 1));
            }
            f.flags &= !WF_RBRACK;
        }
        Ok(None)
    }

    fn find_matching_paren(&mut self, raw: SliceRef, open: usize) -> PRes<Option<usize>> {
        let mut i = open + 1;
        let len = raw.len();
        let mut depth = 1u32;
        let mut next_charge_at = i + 64;
        while i < len {
            self.charge_scan(i, &mut next_charge_at)?;
            match self.slice(raw).get(i).copied().unwrap_or(0) {
                b'\\' if i + 1 < len => i += 2,
                b'(' => {
                    depth += 1;
                    i += 1;
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(Some(i));
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        Ok(None)
    }

    fn analyze_unmatched_parens(
        &mut self,
        raw: SliceRef,
        from: usize,
        scan_idx: &mut u32,
    ) -> PRes {
        let base = self.tmp_scan_opens.len();
        let mut j = from;
        let len = raw.len();
        let mut next_charge_at = j + 64;
        while j < len {
            self.charge_scan(j, &mut next_charge_at)?;
            match self.slice(raw).get(j).copied().unwrap_or(0) {
                b'\\' if j + 1 < len => j += 2,
                b'(' => {
                    self.tmp_scan_opens.try_push(j as u32).map_err(|e| self.fail_mem(e))?;
                    j += 1;
                }
                b')' => {
                    if self.tmp_scan_opens.len() > base {
                        self.tmp_scan_opens.pop();
                    }
                    j += 1;
                }
                _ => j += 1,
            }
        }
        let s = self.ensure_scan_slot(scan_idx)?;
        let end = self.tmp_scan_opens.len() as u32;
        if let Some([a, b, c]) = self.tmp_aux.as_mut_slice().get_mut(s + 3..s + 6) {
            *a = base as u32;
            *b = end;
            *c = base as u32;
        }
        Ok(())
    }

    fn try_brace_at(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        _err_pos: Pos,
        scan_idx: &mut u32,
    ) -> PRes<BraceOutcome> {
        let brace_analyzed = opt_u32(*scan_idx).is_some_and(|s| self.aux_raw(s as usize) != NONE_U32);
        if brace_analyzed
            && !scan_contains(
                self.tmp_aux.as_mut_slice(),
                *scan_idx as usize,
                &self.tmp_scan_opens,
                open_idx,
            )
        {
            return Ok(BraceOutcome::None);
        }
        let len = raw.len();
        let mut i = open_idx + 1;
        let mut depth = 1u32;
        let commas_base = self.tmp_commas.len() as u32;
        let mut next_charge_at = i + 64;

        while i < len && depth > 0 {
            self.charge_scan(i, &mut next_charge_at)?;
            let bytes = self.slice(raw);
            if let Some(next) = try_skip_quote_or_esc(bytes, i) {
                i = next;
                continue;
            }
            match bytes.get(i).copied().unwrap_or(0) {
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    let Some((_, _, end)) = scan_braced_bounds(bytes, i + 1) else {
                        self.tmp_commas.truncate(commas_base as usize);
                        if !brace_analyzed {
                            self.analyze_valid_braces(raw, open_idx + 1, scan_idx)?;
                        }
                        return Ok(BraceOutcome::None);
                    };
                    i = end;
                }
                b'{' => {
                    depth += 1;
                    i += 1;
                }
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    i += 1;
                }
                b',' if depth == 1 => {
                    self.tmp_commas.try_push(i as u32).map_err(|e| self.fail_mem(e))?;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        self.charge_scan(i, &mut next_charge_at)?;
        if depth != 0 {
            self.tmp_commas.truncate(commas_base as usize);
            if !brace_analyzed {
                self.analyze_valid_braces(raw, open_idx + 1, scan_idx)?;
            }
            return Ok(BraceOutcome::None);
        }
        let close_idx = i;
        let commas_end = self.tmp_commas.len() as u32;
        if commas_end > commas_base {
            return Ok(BraceOutcome::CommaList { open_idx, close_idx, commas_base, commas_end });
        }
        if let Some(mut range_item) =
            parse_brace_range(self.slice(raw).get(open_idx + 1..close_idx).unwrap_or(b""))
        {
            let full = self.push_slice_bytes(raw.sub(open_idx, close_idx + 1))?;
            if let BraceItem::Range { raw: r, .. } = &mut range_item {
                *r = full;
            }
            let start = self.ast.brace_items.len();
            if let Err(e) = self.ast.brace_items.try_push(range_item) {
                return Err(self.fail_mem(e));
            }
            return Ok(BraceOutcome::Range(
                WordPart::BraceExpand(Span::new(start, self.ast.brace_items.len())),
                close_idx + 1,
            ));
        }
        if !brace_analyzed {
            self.analyze_valid_braces(raw, open_idx + 1, scan_idx)?;
        }
        Ok(BraceOutcome::None)
    }

    fn analyze_valid_braces(
        &mut self,
        raw: SliceRef,
        start_from: usize,
        scan_idx: &mut u32,
    ) -> PRes {
        const FLAG_COMMA: u32 = 1 << 31;
        const FLAG_RANGE_OK: u32 = 1 << 30;
        const IDX_MASK: u32 = !(FLAG_COMMA | FLAG_RANGE_OK);

        let base = self.tmp_scan_opens.len();
        let mut stack: KVec<u32> = KVec::new_in(self.budget);
        let len = raw.len();
        let mut i = start_from;
        let mut next_charge_at = i + 64;
        while i < len {
            self.charge_scan(i, &mut next_charge_at)?;
            let bytes = self.slice(raw);
            if let Some(next) = try_skip_quote_or_esc(bytes, i) {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                i = next;
                continue;
            }
            match bytes.get(i).copied().unwrap_or(0) {
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    let Some((_, _, end)) = scan_braced_bounds(bytes, i + 1) else {
                        break;
                    };
                    i = end;
                }
                b'{' => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    stack.try_push((i as u32) | FLAG_RANGE_OK).map_err(|e| self.fail_mem(e))?;
                    i += 1;
                }
                b',' => {
                    if let Some(top) = stack.last_mut() {
                        *top = (*top | FLAG_COMMA) & !FLAG_RANGE_OK;
                    }
                    i += 1;
                }
                b'}' => {
                    if let Some(entry) = stack.pop() {
                        let open = (entry & IDX_MASK) as usize;
                        let has_comma = (entry & FLAG_COMMA) != 0;
                        let can_be_range = (entry & FLAG_RANGE_OK) != 0;
                        if has_comma
                            || (can_be_range
                                && parse_brace_range(bytes.get(open + 1..i).unwrap_or(b"")).is_some())
                        {
                            self.tmp_scan_opens
                                .try_push(open as u32)
                                .map_err(|e| self.fail_mem(e))?;
                        }
                    }
                    i += 1;
                }
                b => {
                    if !matches!(b, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'.' | b'+' | b'-') {
                        if let Some(top) = stack.last_mut() {
                            *top &= !FLAG_RANGE_OK;
                        }
                    }
                    i += 1;
                }
            }
        }
        self.charge_scan(i, &mut next_charge_at)?;
        if let Some(sl) = self.tmp_scan_opens.as_mut_slice().get_mut(base..) {
            sl.sort_unstable();
        }
        let s = self.ensure_scan_slot(scan_idx)?;
        let end = self.tmp_scan_opens.len() as u32;
        if let Some([a, b, c]) = self.tmp_aux.as_mut_slice().get_mut(s..s + 3) {
            *a = base as u32;
            *b = end;
            *c = base as u32;
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn fail_word_eof(&mut self, pos: Pos, msg: &'static str) {
        let e = make_parser_err(pos, self.budget, &[msg.as_bytes()]);
        self.fail(e);
    }

    #[cold]
    #[inline(never)]
    fn fail_bad_subst(&mut self, err_pos: Pos, inner: SliceRef) {
        let e = make_parser_err(err_pos, self.budget, &[b"${", self.slice(inner), b"}: bad substitution"]);
        self.fail(e);
    }
}

enum BraceOutcome {
    None,
    Range(WordPart, usize),
    CommaList { open_idx: usize, close_idx: usize, commas_base: u32, commas_end: u32 },
}

fn scan_param_name(s: &[u8]) -> (usize, bool) {
    let Some(&first) = s.first() else {
        return (0, false);
    };
    if ident_start(first) {
        let mut i = 1;
        while s.get(i).is_some_and(|&b| ident_byte(b)) {
            i += 1;
        }
        if s.get(i) == Some(&b'[') {
            if let Some(end) = find_matching_bracket(s, i) {
                i = end + 1;
                if s.get(i) == Some(&b'[') {
                    return (i, true);
                }
            }
        }
        return (i, false);
    }
    if first.is_ascii_digit() {
        let mut i = 1;
        while s.get(i).is_some_and(|b| b.is_ascii_digit()) {
            i += 1;
        }
        return (i, false);
    }
    if matches!(first, b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-') {
        return (1, false);
    }
    (0, false)
}

fn split_substring_colon_idx(s: &[u8]) -> (usize, Option<usize>) {
    let mut paren = 0u32;
    let mut brace = 0u32;
    let mut bracket = 0u32;
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'\\' if i + 1 < s.len() => i += 2,
            b'(' => { paren += 1; i += 1; }
            b')' => { paren = paren.saturating_sub(1); i += 1; }
            b'{' => { brace += 1; i += 1; }
            b'}' => { brace = brace.saturating_sub(1); i += 1; }
            b'[' => { bracket += 1; i += 1; }
            b']' => { bracket = bracket.saturating_sub(1); i += 1; }
            b':' if paren == 0 && brace == 0 && bracket == 0 => return (i, Some(i + 1)),
            _ => i += 1,
        }
    }
    (s.len(), None)
}

fn split_replacement_slash_idx(s: &[u8]) -> (usize, Option<usize>) {
    let mut i = 0;
    let mut brace = 0u32;
    let mut bracket = 0u32;
    while i < s.len() {
        match s[i] {
            b'\\' if i + 1 < s.len() => i += 2,
            b'\'' => i = skip_quoted(s, i + 1, b'\'', false),
            b'"' => i = skip_quoted(s, i + 1, b'"', true),
            b'{' => { brace += 1; i += 1; }
            b'}' => { brace = brace.saturating_sub(1); i += 1; }
            b'[' => { bracket += 1; i += 1; }
            b']' => { bracket = bracket.saturating_sub(1); i += 1; }
            b'/' if brace == 0 && bracket == 0 => return (i, Some(i + 1)),
            _ => i += 1,
        }
    }
    (s.len(), None)
}

fn parse_brace_range(inner: &[u8]) -> Option<BraceItem> {
    let first_dd = find_double_dot(inner, 0)?;
    let part1 = inner.get(..first_dd)?;
    let rest = inner.get(first_dd + 2..)?;
    let (part2, part3) = match find_double_dot(rest, 0) {
        Some(second_dd) => (rest.get(..second_dd)?, rest.get(second_dd + 2..)),
        None => (rest, None),
    };
    if part1.is_empty() || part2.is_empty() {
        return None;
    }
    let step = match part3 {
        Some(s) => Some(parse_signed_i64(s)?),
        None => None,
    };
    if let (Some(a), Some(b)) = (parse_signed_i64(part1), parse_signed_i64(part2)) {
        return Some(BraceItem::Range {
            start_num: Some(a),
            end_num: Some(b),
            start_char: None,
            end_char: None,
            step,
            raw: Span::empty(),
        });
    }
    if part1.len() == 1
        && part2.len() == 1
        && part1[0].is_ascii_alphabetic()
        && part2[0].is_ascii_alphabetic()
    {
        return Some(BraceItem::Range {
            start_num: None,
            end_num: None,
            start_char: Some(part1[0]),
            end_char: Some(part2[0]),
            step,
            raw: Span::empty(),
        });
    }
    None
}

fn find_double_dot(s: &[u8], from: usize) -> Option<usize> {
    let mut i = from;
    while i + 1 < s.len() {
        if s[i] == b'.' && s[i + 1] == b'.' {
            return Some(i);
        }
        i += 1;
    }
    None
}

fn parse_signed_i64(s: &[u8]) -> Option<i64> {
    if s.is_empty() {
        return None;
    }
    let (neg, digits) = if let Some(rest) = s.strip_prefix(b"-") {
        (true, rest)
    } else if let Some(rest) = s.strip_prefix(b"+") {
        (false, rest)
    } else {
        (false, s)
    };
    if digits.is_empty() || !digits.iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut acc: i64 = 0;
    for &b in digits {
        let d = (b - b'0') as i64;
        acc = if neg {
            acc.checked_mul(10)?.checked_sub(d)?
        } else {
            acc.checked_mul(10)?.checked_add(d)?
        };
    }
    Some(acc)
}

pub(super) fn skip_quoted(raw: &[u8], mut i: usize, quote: u8, allow_esc: bool) -> usize {
    while i < raw.len() {
        if allow_esc && raw[i] == b'\\' && i + 1 < raw.len() {
            i += 2;
        } else if raw[i] == quote {
            return i + 1;
        } else {
            i += 1;
        }
    }
    raw.len()
}

fn try_skip_quote_or_esc(raw: &[u8], i: usize) -> Option<usize> {
    match raw.get(i).copied().unwrap_or(0) {
        b'\\' if i + 1 < raw.len() => Some(i + 2),
        b'\'' => Some(skip_quoted(raw, i + 1, b'\'', false)),
        b'"' => Some(skip_quoted(raw, i + 1, b'"', true)),
        b'$' if raw.get(i + 1) == Some(&b'\'') => Some(skip_quoted(raw, i + 2, b'\'', true)),
        _ => None,
    }
}

fn scan_braced_bounds(raw: &[u8], open_brace: usize) -> Option<(usize, usize, usize)> {
    let mut i = open_brace + 1;
    let mut depth = 1u32;
    while i < raw.len() && depth > 0 {
        if let Some(next) = try_skip_quote_or_esc(raw, i) {
            i = next;
            continue;
        }
        match raw[i] {
            b'{' => { depth += 1; i += 1; }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((open_brace + 1, i, i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn scan_dparen_bounds(raw: &[u8], first_lparen: usize) -> Option<(usize, usize, usize)> {
    let start = first_lparen + 2;
    let mut i = start;
    let mut depth = 2u32;
    while i < raw.len() {
        if let Some(next) = try_skip_quote_or_esc(raw, i) {
            i = next;
            continue;
        }
        match raw[i] {
            b'(' => { depth += 1; i += 1; }
            b')' => {
                if depth == 2 {
                    return (raw.get(i + 1) == Some(&b')')).then_some((start, i, i + 2));
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn scan_cmd_subst_bounds(raw: &[u8], open_paren: usize) -> Option<(usize, usize, usize)> {
    let start = open_paren + 1;
    let mut i = start;
    let mut paren_depth = 1u32;
    let mut case_depth = 0u32;
    let mut in_case_pat = false;
    let mut word_start = true;
    let mut wbuf = [0u8; 8];
    let mut wlen = 0usize;

    while i < raw.len() {
        let b = raw[i];
        if super::lexer::is_delimiter(b) && wlen > 0 {
            let w = wbuf.get(..wlen).unwrap_or(b"");
            if w == b"case" {
                case_depth += 1;
            } else if w == b"in" && case_depth > 0 {
                in_case_pat = true;
            } else if w == b"esac" && case_depth > 0 {
                case_depth -= 1;
                in_case_pat = false;
            }
            wlen = 0;
        }
        if let Some(next) = try_skip_quote_or_esc(raw, i) {
            i = next;
            word_start = false;
            wlen = 0;
            continue;
        }
        match b {
            b'#' if word_start => {
                while i < raw.len() && raw[i] != b'\n' { i += 1; }
            }
            b';' if case_depth > 0 => {
                if raw.get(i + 1) == Some(&b';') {
                    i += if raw.get(i + 2) == Some(&b'&') { 3 } else { 2 };
                    in_case_pat = true;
                } else if raw.get(i + 1) == Some(&b'&') {
                    i += 2;
                    in_case_pat = true;
                } else {
                    i += 1;
                }
                word_start = true;
            }
            b'(' => {
                if !in_case_pat { paren_depth += 1; }
                i += 1;
                word_start = true;
            }
            b')' => {
                if in_case_pat {
                    in_case_pat = false;
                    i += 1;
                    word_start = true;
                } else {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        return Some((start, i, i + 1));
                    }
                    i += 1;
                    word_start = true;
                }
            }
            b' ' | b'\t' | b'\r' | b'\n' => { i += 1; word_start = true; }
            _ => {
                if (word_start || wlen > 0) && b.is_ascii_alphabetic() {
                    if wlen < wbuf.len() {
                        wbuf[wlen] = b;
                        wlen += 1;
                    } else {
                        wlen = 0;
                    }
                    word_start = false;
                } else {
                    wlen = 0;
                    word_start = false;
                }
                i += 1;
            }
        }
    }
    None
}

pub(in crate::fiber) fn find_matching_bracket(raw: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 1;
    let mut depth = 1u32;
    while i < raw.len() {
        match raw[i] {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'[' => { depth += 1; i += 1; }
            b']' => {
                depth -= 1;
                if depth == 0 { return Some(i); }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn find_glob_bracket(raw: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 1;
    if i >= raw.len() {
        return None;
    }
    if matches!(raw[i], b'!' | b'^') {
        i += 1;
    }
    if raw.get(i) == Some(&b']') {
        i += 1;
    }
    while i < raw.len() {
        match raw[i] {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'[' if raw.get(i + 1).is_some_and(|c| matches!(c, b':' | b'.' | b'=')) => {
                let delim = raw[i + 1];
                i += 2;
                while i + 1 < raw.len() && !(raw[i] == delim && raw[i + 1] == b']') {
                    i += 1;
                }
                i = (i + 2).min(raw.len());
            }
            b']' => return Some(i),
            _ => i += 1,
        }
    }
    None
}
