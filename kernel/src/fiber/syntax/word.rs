//! Explicit-stack word, parameter expansion (all 15 forms), brace, tilde, glob, and array literal parsers.
use super::ast::{
    ArithExpr, ArithId, BraceItem, CaseDir, ParamExpand, ParamOp, Pos, RemovalSide, ReplaceAnchor,
    Span, WordId, WordPart,
};
use super::lexer::decode_ansic;
use super::parser::{BufSrc, OriginInfo, ParseCtx, ParseFrame, ParseResult, SliceRef};
use super::{ident_byte, ident_start, identifier, parser_err, Error};
use crate::mem::{Budget, KBox, KBytes, KVec};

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

#[derive(Clone, Copy)]
enum PendingPart {
    None,
    Direct,
    Param { next_i: usize },
    Arith { raw: Span, next_i: usize },
    CmdSubst { backtick: bool, next_i: usize },
    ProcSubst { output: bool, next_i: usize },
}

pub(super) struct WordFrame {
    raw: SliceRef,
    err_pos: Pos,
    origin: OriginInfo,
    allow_brace: bool,
    allow_glob: bool,
    parts: KVec<WordPart>,
    i: usize,
    lit_start: usize,
    localized: bool,
    brace_scan: BraceScan,
    paren_scan: ParenScan,
    can_have_rbracket: bool,
    pending: PendingPart,
    pop_temp: bool,
}

pub(super) struct DoubleQuotedFrame {
    raw: SliceRef,
    err_pos: Pos,
    origin: OriginInfo,
    parts: KVec<WordPart>,
    i: usize,
    lit_start: usize,
    pending: PendingPart,
}

pub(super) struct HeredocWordFrame {
    raw: SliceRef,
    err_pos: Pos,
    origin: OriginInfo,
    parts: KVec<WordPart>,
    i: usize,
    lit_start: usize,
    pending: PendingPart,
    pop_temp: bool,
}

pub(super) struct BraceCommaFrame {
    raw: SliceRef,
    close_idx: usize,
    commas: KVec<usize>,
    idx: usize,
    seg_start: usize,
    err_pos: Pos,
    origin: OriginInfo,
    items: KVec<BraceItem>,
    waiting: bool,
}

pub(super) struct ArrayElemsFrame {
    raw: SliceRef,
    i: usize,
    err_pos: Pos,
    origin: OriginInfo,
    words: KVec<WordId>,
    waiting: bool,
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

enum ParamPending {
    Indirection,
    WordOp(ParamWordKind),
    ReplacePat {
        rep_slice: Option<(SliceRef, OriginInfo)>,
        all: bool,
        anchor: Option<ReplaceAnchor>,
        err_pos: Pos,
    },
    ReplaceRep {
        pattern: WordId,
        all: bool,
        anchor: Option<ReplaceAnchor>,
    },
    SubstrOff {
        len_slice: Option<(SliceRef, OriginInfo)>,
        err_pos: Pos,
    },
    SubstrLen {
        offset: ArithId,
    },
}

pub(super) struct ParamExpandFrame {
    parameter: Span,
    pending: ParamPending,
}

pub(super) struct ArithRootFrame {
    inner: SliceRef,
    err_pos: Pos,
    origin: OriginInfo,
    expr: Option<ArithId>,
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
    ) -> Result<(), Error> {
        if is_plain_word(self.slice(raw), allow_tilde) {
            let w = self.push_literal_slice(raw)?;
            if pop_temp {
                self.bufs.pop();
            }
            self.ret = ParseResult::Word(w);
            return Ok(());
        }
        self.start_word_complex(raw, err_pos, origin, allow_brace, allow_tilde, allow_glob, pop_temp)
    }

    #[inline(never)]
    fn start_word_complex(
        &mut self,
        raw: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
        allow_brace: bool,
        allow_tilde: bool,
        allow_glob: bool,
        pop_temp: bool,
    ) -> Result<(), Error> {
        let mut parts = KVec::new_in(self.budget);
        let i = if allow_tilde && self.slice(raw).first() == Some(&b'~') {
            self.parse_leading_tilde(raw, &mut parts)?
        } else {
            0
        };
        let frame = KBox::try_new_in(
            WordFrame {
                raw,
                err_pos,
                origin,
                allow_brace,
                allow_glob,
                parts,
                i,
                lit_start: i,
                localized: false,
                brace_scan: BraceScan::new(self.budget),
                paren_scan: ParenScan::new(self.budget),
                can_have_rbracket: true,
                pending: PendingPart::None,
                pop_temp,
            },
            self.budget,
        )
        .map_err(|(_, e)| Error::Memory(e))?;
        self.push_frame(ParseFrame::Word(frame))?;
        Ok(())
    }

    pub(super) fn start_heredoc_word(
        &mut self,
        raw: SliceRef,
        quoted: bool,
        err_pos: Pos,
        origin: OriginInfo,
        pop_temp: bool,
    ) -> Result<(), Error> {
        if quoted {
            let w = self.push_literal_slice(raw)?;
            if pop_temp {
                self.bufs.pop();
            }
            self.ret = ParseResult::Word(w);
            return Ok(());
        }
        self.push_frame(ParseFrame::HeredocWord(HeredocWordFrame {
            raw,
            err_pos,
            origin,
            parts: KVec::new_in(self.budget),
            i: 0,
            lit_start: 0,
            pending: PendingPart::None,
            pop_temp,
        }))?;
        Ok(())
    }

    pub(super) fn start_arith_root(
        &mut self,
        inner: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
        pop_temp: bool,
    ) -> Result<(), Error> {
        self.push_frame(ParseFrame::ArithRoot(ArithRootFrame {
            inner,
            err_pos,
            origin,
            expr: None,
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
    ) -> Result<(), Error> {
        self.push_frame(ParseFrame::ArrayElems(ArrayElemsFrame {
            raw,
            i: 0,
            err_pos,
            origin,
            words: KVec::new_in(self.budget),
            waiting: false,
        }))?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_arith_root(&mut self, mut f: ArithRootFrame) -> Result<(), Error> {
        if let Some(expr) = f.expr {
            let ParseResult::Word(word) = self.take_ret() else {
                unreachable!();
            };
            let id = self.ast.push_arith(ArithExpr::TextWord { word, expr })?;
            if f.pop_temp {
                self.bufs.pop();
            }
            self.ret = ParseResult::Arith(id);
            return Ok(());
        }
        let ParseResult::Arith(expr) = self.take_ret() else {
            unreachable!();
        };
        let bytes = self.slice(f.inner);
        if !(bytes.windows(2).any(|w| w == b"${" || w == b"$(") || bytes.contains(&b'`')) {
            if f.pop_temp {
                self.bufs.pop();
            }
            self.ret = ParseResult::Arith(expr);
            return Ok(());
        }
        let mut bare = KBytes::new_in(self.budget);
        let (mut depth, mut i) = (0u32, 0);
        while i < bytes.len() {
            let c = bytes[i];
            match c {
                b'\\' if i + 1 < bytes.len() => {
                    bare.try_extend_from_slice(&bytes[i..i + 2])?;
                    i += 2;
                    continue;
                }
                b'(' | b'{' if depth > 0 || (i > 0 && bytes[i - 1] == b'$') => depth += 1,
                b')' | b'}' if depth > 0 => depth -= 1,
                b'"' if depth == 0 => {
                    i += 1;
                    continue;
                }
                _ => {}
            }
            bare.try_push(c)?;
            i += 1;
        }
        let len = bare.len();
        let idx = self.bufs.len() as u32;
        self.bufs.try_push(bare)?;
        let bare_ref = SliceRef { buf: BufSrc::Temp(idx), start: 0, end: len as u32 };
        let err_pos = f.err_pos;
        let bare_origin = OriginInfo { origin: None, enclosing: f.origin.enclosing };
        f.expr = Some(expr);
        self.push_frame(ParseFrame::ArithRoot(f))?;
        self.start_heredoc_word(bare_ref, false, err_pos, bare_origin, true)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_word(&mut self, mut f: KBox<WordFrame>) -> Result<(), Error> {
        if !matches!(f.pending, PendingPart::None) {
            let pending = core::mem::replace(&mut f.pending, PendingPart::None);
            let (part, next_i) = self.finish_pending_part(pending);
            f.parts.try_push(part)?;
            f.i = next_i;
            f.lit_start = next_i;
        }

        let len = f.raw.len();
        while f.i < len {
            let b = self.slice(f.raw)[f.i];
            match b {
                b'\\' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    f.i = self.parse_word_backslash(f.raw, f.i, &mut f.parts)?;
                    f.lit_start = f.i;
                }
                b'\'' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    f.i = self.parse_word_single_quote(f.raw, f.i, &mut f.parts)?;
                    f.lit_start = f.i;
                }
                b'"' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (raw, open_idx, err_pos, origin) = (f.raw, f.i, f.err_pos, f.origin);
                    f.pending = PendingPart::Direct;
                    self.push_frame(ParseFrame::Word(f))?;
                    self.start_double_quoted(raw, open_idx, err_pos, origin)?;
                    return Ok(());
                }
                b'$' if self.slice(f.raw).get(f.i + 1) == Some(&b'\'') => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (part, next_i) = self.parse_ansic_part(f.raw, f.i)?;
                    f.parts.try_push(part)?;
                    f.i = next_i;
                    f.lit_start = next_i;
                }
                b'$' if self.slice(f.raw).get(f.i + 1) == Some(&b'"') => {
                    f.localized = true;
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (raw, open_idx, err_pos, origin) = (f.raw, f.i + 1, f.err_pos, f.origin);
                    f.pending = PendingPart::Direct;
                    self.push_frame(ParseFrame::Word(f))?;
                    self.start_double_quoted(raw, open_idx, err_pos, origin)?;
                    return Ok(());
                }
                b'$' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    match self.inspect_dollar(f.raw, f.i, f.err_pos, f.origin)? {
                        DollarChild::Ready(part, next_i) => {
                            f.parts.try_push(part)?;
                            f.i = next_i;
                            f.lit_start = next_i;
                        }
                        DollarChild::Param { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Param { next_i };
                            self.push_frame(ParseFrame::Word(f))?;
                            self.start_param_expand(inner, err_pos, origin)?;
                            return Ok(());
                        }
                        DollarChild::Arith { inner, origin, raw_span, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Arith { raw: raw_span, next_i };
                            self.push_frame(ParseFrame::Word(f))?;
                            self.start_arith_root(inner, err_pos, origin, false)?;
                            return Ok(());
                        }
                        DollarChild::SubScript { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::CmdSubst { backtick: false, next_i };
                            self.push_frame(ParseFrame::Word(f))?;
                            self.start_sub_script(inner, err_pos, origin)?;
                            return Ok(());
                        }
                    }
                }
                b'`' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (raw, i, err_pos, origin) = (f.raw, f.i, f.err_pos, f.origin);
                    let next_i = self.launch_backtick(raw, i, err_pos, origin, false)?;
                    f.pending = PendingPart::CmdSubst { backtick: true, next_i };
                    self.push_frame(ParseFrame::Word(f))?;
                    return Ok(());
                }
                b'<' | b'>' if self.slice(f.raw).get(f.i + 1) == Some(&b'(') => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let Some((inner_s, inner_e, next_i)) =
                        scan_cmd_subst_bounds(self.slice(f.raw), f.i + 1)
                    else {
                        return Err(self.err_word_eof(f.err_pos, "unexpected EOF while looking for matching `)'"));
                    };
                    let inner = f.raw.sub(inner_s, inner_e);
                    let origin = f.origin.sub(inner_s, inner_e);
                    let err_pos = f.err_pos;
                    f.pending = PendingPart::ProcSubst { output: b == b'>', next_i };
                    self.push_frame(ParseFrame::Word(f))?;
                    self.start_sub_script(inner, err_pos, origin)?;
                    return Ok(());
                }
                b'{' if f.allow_brace => {
                    match self.try_brace_at(f.raw, f.i, f.err_pos, &mut f.brace_scan)? {
                        BraceOutcome::None => f.i += 1,
                        BraceOutcome::Range(part, next_i) => {
                            self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                            f.parts.try_push(part)?;
                            f.i = next_i;
                            f.lit_start = next_i;
                        }
                        BraceOutcome::CommaList { open_idx, close_idx, commas } => {
                            self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                            let (raw, err_pos, origin) = (f.raw, f.err_pos, f.origin);
                            self.step(err_pos)?;
                            self.enter_depth(err_pos)?;
                            f.pending = PendingPart::Direct;
                            self.push_frame(ParseFrame::Word(f))?;
                            self.push_frame(ParseFrame::BraceComma(BraceCommaFrame {
                                raw,
                                close_idx,
                                commas,
                                idx: 0,
                                seg_start: open_idx + 1,
                                err_pos,
                                origin,
                                items: KVec::new_in(self.budget),
                                waiting: false,
                            }))?;
                            return Ok(());
                        }
                    }
                }
                b'@' | b'*' | b'+' | b'?' | b'!' | b'[' if f.allow_glob => {
                    let wf = &mut *f;
                    if let Some((part, next_i)) = self.parse_word_glob(
                        wf.raw,
                        wf.i,
                        &mut wf.paren_scan,
                        &mut wf.can_have_rbracket,
                    )? {
                        self.flush_lit_slice(wf.raw, wf.lit_start, wf.i, &mut wf.parts)?;
                        wf.parts.try_push(part)?;
                        wf.i = next_i;
                        wf.lit_start = next_i;
                    } else {
                        wf.i += 1;
                    }
                }
                _ => f.i += 1,
            }
        }
        self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;

        let p_start = self.ast.parts.len();
        self.ast.parts.try_extend_from_slice(&f.parts)?;
        let word = self.ast.push_word(Span::new(p_start, self.ast.parts.len()))?;
        let source = if self.analyzing() {
            f.origin.span_or_enclosing(len)
        } else {
            None
        };
        let data = &mut self.ast.words[word.0 as usize];
        data.localized = f.localized;
        data.source = source;
        if f.pop_temp {
            self.bufs.pop();
        }
        self.ret = ParseResult::Word(word);
        Ok(())
    }

    fn start_double_quoted(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> Result<(), Error> {
        self.step(err_pos)?;
        let start = open_idx + 1;
        self.push_frame(ParseFrame::DoubleQuoted(DoubleQuotedFrame {
            raw,
            err_pos,
            origin,
            parts: KVec::new_in(self.budget),
            i: start,
            lit_start: start,
            pending: PendingPart::None,
        }))?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_double_quoted(&mut self, mut f: DoubleQuotedFrame) -> Result<(), Error> {
        if !matches!(f.pending, PendingPart::None) {
            let pending = core::mem::replace(&mut f.pending, PendingPart::None);
            let (part, next_i) = self.finish_pending_part(pending);
            f.parts.try_push(part)?;
            f.i = next_i;
            f.lit_start = next_i;
        }

        let len = f.raw.len();
        while f.i < len {
            let b = self.slice(f.raw)[f.i];
            match b {
                b'"' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    f.i += 1;
                    break;
                }
                b'\\'
                    if self
                        .slice(f.raw)
                        .get(f.i + 1)
                        .is_some_and(|c| matches!(c, b'"' | b'\\' | b'$' | b'`' | b'\n')) =>
                {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let next = self.slice(f.raw)[f.i + 1];
                    f.i += 2;
                    if next != b'\n' {
                        let s = self.ast.push_bytes(&[next])?;
                        f.parts.try_push(WordPart::Escaped(s))?;
                    }
                    f.lit_start = f.i;
                }
                b'\\' => {
                    f.i += if f.i + 1 < len { 2 } else { 1 };
                }
                b'$' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    match self.inspect_dollar(f.raw, f.i, f.err_pos, f.origin)? {
                        DollarChild::Ready(part, next_i) => {
                            f.parts.try_push(part)?;
                            f.i = next_i;
                            f.lit_start = next_i;
                        }
                        DollarChild::Param { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Param { next_i };
                            self.push_frame(ParseFrame::DoubleQuoted(f))?;
                            self.start_param_expand(inner, err_pos, origin)?;
                            return Ok(());
                        }
                        DollarChild::Arith { inner, origin, raw_span, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Arith { raw: raw_span, next_i };
                            self.push_frame(ParseFrame::DoubleQuoted(f))?;
                            self.start_arith_root(inner, err_pos, origin, false)?;
                            return Ok(());
                        }
                        DollarChild::SubScript { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::CmdSubst { backtick: false, next_i };
                            self.push_frame(ParseFrame::DoubleQuoted(f))?;
                            self.start_sub_script(inner, err_pos, origin)?;
                            return Ok(());
                        }
                    }
                }
                b'`' => {
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (raw, i, err_pos, origin) = (f.raw, f.i, f.err_pos, f.origin);
                    let next_i = self.launch_backtick(raw, i, err_pos, origin, true)?;
                    f.pending = PendingPart::CmdSubst { backtick: true, next_i };
                    self.push_frame(ParseFrame::DoubleQuoted(f))?;
                    return Ok(());
                }
                _ => f.i += 1,
            }
        }
        let p_start = self.ast.parts.len();
        self.ast.parts.try_extend_from_slice(&f.parts)?;
        self.ret = ParseResult::WordPartAt(
            WordPart::DoubleQuoted(Span::new(p_start, self.ast.parts.len())),
            f.i,
        );
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_heredoc_word(&mut self, mut f: HeredocWordFrame) -> Result<(), Error> {
        if !matches!(f.pending, PendingPart::None) {
            let pending = core::mem::replace(&mut f.pending, PendingPart::None);
            let (part, next_i) = self.finish_pending_part(pending);
            f.parts.try_push(part)?;
            f.i = next_i;
            f.lit_start = next_i;
        }

        let len = f.raw.len();
        while f.i < len {
            let b = self.slice(f.raw)[f.i];
            match b {
                b'\\'
                    if self
                        .slice(f.raw)
                        .get(f.i + 1)
                        .is_some_and(|c| matches!(c, b'$' | b'`' | b'\\' | b'\n')) =>
                {
                    self.step(f.err_pos)?;
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let next = self.slice(f.raw)[f.i + 1];
                    f.i += 2;
                    if next != b'\n' {
                        let s = self.ast.push_bytes(&[next])?;
                        f.parts.try_push(WordPart::Escaped(s))?;
                    }
                    f.lit_start = f.i;
                }
                b'$' => {
                    self.step(f.err_pos)?;
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    match self.inspect_dollar(f.raw, f.i, f.err_pos, f.origin)? {
                        DollarChild::Ready(part, next_i) => {
                            f.parts.try_push(part)?;
                            f.i = next_i;
                            f.lit_start = next_i;
                        }
                        DollarChild::Param { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Param { next_i };
                            self.push_frame(ParseFrame::HeredocWord(f))?;
                            self.start_param_expand(inner, err_pos, origin)?;
                            return Ok(());
                        }
                        DollarChild::Arith { inner, origin, raw_span, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::Arith { raw: raw_span, next_i };
                            self.push_frame(ParseFrame::HeredocWord(f))?;
                            self.start_arith_root(inner, err_pos, origin, false)?;
                            return Ok(());
                        }
                        DollarChild::SubScript { inner, origin, next_i } => {
                            let err_pos = f.err_pos;
                            f.pending = PendingPart::CmdSubst { backtick: false, next_i };
                            self.push_frame(ParseFrame::HeredocWord(f))?;
                            self.start_sub_script(inner, err_pos, origin)?;
                            return Ok(());
                        }
                    }
                }
                b'`' => {
                    self.step(f.err_pos)?;
                    self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
                    let (raw, i, err_pos, origin) = (f.raw, f.i, f.err_pos, f.origin);
                    let next_i = self.launch_backtick(raw, i, err_pos, origin, true)?;
                    f.pending = PendingPart::CmdSubst { backtick: true, next_i };
                    self.push_frame(ParseFrame::HeredocWord(f))?;
                    return Ok(());
                }
                _ => f.i += 1,
            }
        }
        self.flush_lit_slice(f.raw, f.lit_start, f.i, &mut f.parts)?;
        let p_start = self.ast.parts.len();
        self.ast.parts.try_extend_from_slice(&f.parts)?;
        let word = self.ast.push_word(Span::new(p_start, self.ast.parts.len()))?;
        if f.pop_temp {
            self.bufs.pop();
        }
        self.ret = ParseResult::Word(word);
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_brace_comma(&mut self, mut f: BraceCommaFrame) -> Result<(), Error> {
        if f.waiting {
            let ParseResult::Word(w) = self.take_ret() else {
                unreachable!();
            };
            f.items.try_push(BraceItem::Word(w))?;
            f.waiting = false;
        }
        if f.idx < f.commas.len() {
            let c_idx = f.commas[f.idx];
            let seg = f.raw.sub(f.seg_start, c_idx);
            let seg_origin = f.origin.sub(f.seg_start, c_idx);
            let err_pos = f.err_pos;
            f.seg_start = c_idx + 1;
            f.idx += 1;
            f.waiting = true;
            self.push_frame(ParseFrame::BraceComma(f))?;
            self.start_word(seg, err_pos, seg_origin, true, true, true, false)?;
            return Ok(());
        }
        if f.idx == f.commas.len() {
            let seg = f.raw.sub(f.seg_start, f.close_idx);
            let seg_origin = f.origin.sub(f.seg_start, f.close_idx);
            let err_pos = f.err_pos;
            f.idx += 1;
            f.waiting = true;
            self.push_frame(ParseFrame::BraceComma(f))?;
            self.start_word(seg, err_pos, seg_origin, true, true, true, false)?;
            return Ok(());
        }
        self.leave_depth();
        let start = self.ast.brace_items.len();
        self.ast.brace_items.try_extend_from_slice(&f.items)?;
        self.ret = ParseResult::WordPartAt(
            WordPart::BraceExpand(Span::new(start, self.ast.brace_items.len())),
            f.close_idx + 1,
        );
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_array_elems(&mut self, mut f: ArrayElemsFrame) -> Result<(), Error> {
        if f.waiting {
            let ParseResult::Word(w) = self.take_ret() else {
                unreachable!();
            };
            f.words.try_push(w)?;
            f.waiting = false;
        }
        let len = f.raw.len();
        loop {
            let inner = self.slice(f.raw);
            while f.i < len && matches!(inner[f.i], b' ' | b'\t' | b'\r' | b'\n') {
                f.i += 1;
            }
            if f.i >= len {
                break;
            }
            if inner[f.i] == b'#' {
                while f.i < len && inner[f.i] != b'\n' {
                    f.i += 1;
                }
                continue;
            }
            self.step(f.err_pos)?;
            let inner = self.slice(f.raw);
            let start = f.i;
            while f.i < len && !matches!(inner[f.i], b' ' | b'\t' | b'\r' | b'\n') {
                match inner[f.i] {
                    b'\\' if f.i + 1 < len => f.i += 2,
                    b'\'' => {
                        f.i += 1;
                        while f.i < len && inner[f.i] != b'\'' {
                            f.i += 1;
                        }
                        if f.i < len {
                            f.i += 1;
                        }
                    }
                    b'"' => {
                        f.i += 1;
                        while f.i < len && inner[f.i] != b'"' {
                            if inner[f.i] == b'\\' && f.i + 1 < len {
                                f.i += 2;
                            } else {
                                f.i += 1;
                            }
                        }
                        if f.i < len {
                            f.i += 1;
                        }
                    }
                    b'$' if inner.get(f.i + 1) == Some(&b'\'') => {
                        f.i += 2;
                        while f.i < len && inner[f.i] != b'\'' {
                            if inner[f.i] == b'\\' && f.i + 1 < len {
                                f.i += 2;
                            } else {
                                f.i += 1;
                            }
                        }
                        if f.i < len {
                            f.i += 1;
                        }
                    }
                    b'$' | b'<' | b'>' if matches!(inner.get(f.i + 1), Some(b'(' | b'{')) => {
                        let end = match inner[f.i + 1] {
                            b'(' => scan_cmd_subst_bounds(inner, f.i + 1).map(|(_, _, a)| a),
                            _ if inner[f.i] == b'$' => {
                                scan_braced_bounds(inner, f.i + 1).map(|(_, _, a)| a)
                            }
                            _ => None,
                        };
                        f.i = end.unwrap_or(f.i + 1);
                    }
                    b'`' => {
                        f.i += 1;
                        while f.i < len && inner[f.i] != b'`' {
                            f.i += if inner[f.i] == b'\\' { 2 } else { 1 };
                        }
                        f.i = (f.i + 1).min(len);
                    }
                    _ => f.i += 1,
                }
            }
            let elem = f.raw.sub(start, f.i);
            let elem_origin = f.origin.sub(start, f.i);
            let err_pos = f.err_pos;
            f.waiting = true;
            self.push_frame(ParseFrame::ArrayElems(f))?;
            self.start_word(elem, err_pos, elem_origin, true, true, true, false)?;
            return Ok(());
        }
        let start = self.ast.word_lists.len();
        self.ast.word_lists.try_extend_from_slice(&f.words)?;
        self.ret = ParseResult::WordList(Span::new(start, self.ast.word_lists.len()));
        Ok(())
    }

    #[inline(never)]
    pub(super) fn step_param_expand(&mut self, f: ParamExpandFrame) -> Result<(), Error> {
        let op = match f.pending {
            ParamPending::Indirection => {
                let ParseResult::Param(inner_op) = self.take_ret() else {
                    unreachable!();
                };
                ParamOp::Indirection { inner_op: Some(inner_op) }
            }
            ParamPending::WordOp(kind) => {
                let ParseResult::Word(word) = self.take_ret() else {
                    unreachable!();
                };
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
            ParamPending::ReplacePat { rep_slice, all, anchor, err_pos } => {
                let ParseResult::Word(pattern) = self.take_ret() else {
                    unreachable!();
                };
                if let Some((rep_ref, rep_origin)) = rep_slice {
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                        parameter: f.parameter,
                        pending: ParamPending::ReplaceRep { pattern, all, anchor },
                    }))?;
                    self.start_word(rep_ref, err_pos, rep_origin, false, true, true, false)?;
                    return Ok(());
                }
                ParamOp::PatternReplacement { pattern, replacement: None, all, anchor }
            }
            ParamPending::ReplaceRep { pattern, all, anchor } => {
                let ParseResult::Word(rep) = self.take_ret() else {
                    unreachable!();
                };
                ParamOp::PatternReplacement { pattern, replacement: Some(rep), all, anchor }
            }
            ParamPending::SubstrOff { len_slice, err_pos } => {
                let ParseResult::Arith(offset) = self.take_ret() else {
                    unreachable!();
                };
                if let Some((len_ref, len_origin)) = len_slice {
                    self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                        parameter: f.parameter,
                        pending: ParamPending::SubstrLen { offset },
                    }))?;
                    self.start_arith(len_ref, err_pos, len_origin)?;
                    return Ok(());
                }
                ParamOp::Substring { offset, length: None }
            }
            ParamPending::SubstrLen { offset } => {
                let ParseResult::Arith(length) = self.take_ret() else {
                    unreachable!();
                };
                ParamOp::Substring { offset, length: Some(length) }
            }
        };
        let idx = self.ast.push_param(ParamExpand { parameter: f.parameter, op: Some(op) })?;
        self.leave_depth();
        self.ret = ParseResult::Param(idx);
        Ok(())
    }

    #[inline(never)]
    fn start_param_expand(
        &mut self,
        mut inner: SliceRef,
        err_pos: Pos,
        mut origin: OriginInfo,
    ) -> Result<(), Error> {
        loop {
            self.step(err_pos)?;
            self.enter_depth(err_pos)?;
            let bytes = self.slice(inner);
            if bytes.is_empty() {
                let p = self.ast.push_bytes(b"")?;
                let idx = self.ast.push_param(ParamExpand { parameter: p, op: None })?;
                self.leave_depth();
                self.ret = ParseResult::Param(idx);
                return Ok(());
            }
            match bytes[0] {
                b'#' => {
                    let res = self.parse_param_hash_leaf(inner, err_pos);
                    self.leave_depth();
                    self.ret = ParseResult::Param(res?);
                    return Ok(());
                }
                b'!' => {
                    if bytes.len() == 1 {
                        let p = self.ast.push_bytes(b"!")?;
                        let idx = self.ast.push_param(ParamExpand { parameter: p, op: None })?;
                        self.leave_depth();
                        self.ret = ParseResult::Param(idx);
                        return Ok(());
                    }
                    let rest = &bytes[1..];
                    if let Some(lb) = rest.iter().position(|&b| b == b'[') {
                        let arr = &rest[..lb];
                        let after = &rest[lb..];
                        if identifier(arr) && (after == b"[@]" || after == b"[*]") {
                            let star = after == b"[*]";
                            let array = self.push_slice_bytes(inner.sub(1, 1 + lb))?;
                            let idx = self.ast.push_param(ParamExpand {
                                parameter: array,
                                op: Some(ParamOp::ArrayKeys { array, star }),
                            })?;
                            self.leave_depth();
                            self.ret = ParseResult::Param(idx);
                            return Ok(());
                        }
                    }
                    if rest.len() >= 2 && matches!(rest.last(), Some(b'*' | b'@')) {
                        let pfx = &rest[..rest.len() - 1];
                        if identifier(pfx) {
                            let star = *rest.last().unwrap() == b'*';
                            let prefix = self.push_slice_bytes(inner.sub(1, bytes.len() - 1))?;
                            let idx = self.ast.push_param(ParamExpand {
                                parameter: prefix,
                                op: Some(ParamOp::VarNamePrefix { prefix, star }),
                            })?;
                            self.leave_depth();
                            self.ret = ParseResult::Param(idx);
                            return Ok(());
                        }
                    }
                    let (name_end, multi_sub) = scan_param_name(rest);
                    if name_end == 0 || multi_sub {
                        let text = self.push_slice_bytes(inner)?;
                        let idx = self.ast.push_param(ParamExpand {
                            parameter: text,
                            op: Some(ParamOp::BadSubstitution { text }),
                        })?;
                        self.leave_depth();
                        self.ret = ParseResult::Param(idx);
                        return Ok(());
                    }
                    let tail_empty = name_end == rest.len();
                    let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
                    if tail_empty {
                        let idx = self.ast.push_param(ParamExpand {
                            parameter,
                            op: Some(ParamOp::Indirection { inner_op: None }),
                        })?;
                        self.leave_depth();
                        self.ret = ParseResult::Param(idx);
                        return Ok(());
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
                        let text = self.push_slice_bytes(inner)?;
                        let idx = self.ast.push_param(ParamExpand {
                            parameter: text,
                            op: Some(ParamOp::BadSubstitution { text }),
                        })?;
                        self.leave_depth();
                        self.ret = ParseResult::Param(idx);
                        return Ok(());
                    }
                    let tail_start = name_end;
                    let len = bytes.len();
                    if tail_start == len {
                        let parameter = self.push_slice_bytes(inner.sub(0, name_end))?;
                        let idx = self.ast.push_param(ParamExpand { parameter, op: None })?;
                        self.leave_depth();
                        self.ret = ParseResult::Param(idx);
                        return Ok(());
                    }
                    if bytes[tail_start] == b'!' {
                        let err = self.err_bad_subst(err_pos, inner);
                        self.leave_depth();
                        return Err(err);
                    }
                    let parameter = self.push_slice_bytes(inner.sub(0, name_end))?;
                    let tail = &self.slice(inner)[tail_start..];
                    match tail {
                        [b':', b'-', ..] => {
                            let rest = inner.sub(tail_start + 2, len);
                            let ro = origin.sub(tail_start + 2, len);
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::DefaultValue { check_empty: true },
                                rest,
                                err_pos,
                                ro,
                            )?;
                        }
                        [b'-', ..] => {
                            let rest = inner.sub(tail_start + 1, len);
                            let ro = origin.sub(tail_start + 1, len);
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::DefaultValue { check_empty: false },
                                rest,
                                err_pos,
                                ro,
                            )?;
                        }
                        [b':', b'=', ..] => {
                            let rest = inner.sub(tail_start + 2, len);
                            let ro = origin.sub(tail_start + 2, len);
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::AssignDefault { check_empty: true },
                                rest,
                                err_pos,
                                ro,
                            )?;
                        }
                        [b'=', ..] => {
                            let rest = inner.sub(tail_start + 1, len);
                            let ro = origin.sub(tail_start + 1, len);
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::AssignDefault { check_empty: false },
                                rest,
                                err_pos,
                                ro,
                            )?;
                        }
                        [b':', b'?', ..] => {
                            let off = tail_start + 2;
                            if off == len {
                                let idx = self.ast.push_param(ParamExpand {
                                    parameter,
                                    op: Some(ParamOp::ErrorIfUnset { word: None, check_empty: true }),
                                })?;
                                self.leave_depth();
                                self.ret = ParseResult::Param(idx);
                            } else {
                                self.push_param_word_op(
                                    parameter,
                                    ParamWordKind::ErrorIfUnset { check_empty: true },
                                    inner.sub(off, len),
                                    err_pos,
                                    origin.sub(off, len),
                                )?;
                            }
                        }
                        [b'?', ..] => {
                            let off = tail_start + 1;
                            if off == len {
                                let idx = self.ast.push_param(ParamExpand {
                                    parameter,
                                    op: Some(ParamOp::ErrorIfUnset { word: None, check_empty: false }),
                                })?;
                                self.leave_depth();
                                self.ret = ParseResult::Param(idx);
                            } else {
                                self.push_param_word_op(
                                    parameter,
                                    ParamWordKind::ErrorIfUnset { check_empty: false },
                                    inner.sub(off, len),
                                    err_pos,
                                    origin.sub(off, len),
                                )?;
                            }
                        }
                        [b':', b'+', ..] => {
                            let off = tail_start + 2;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::UseAlternative { check_empty: true },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b'+', ..] => {
                            let off = tail_start + 1;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::UseAlternative { check_empty: false },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b':', ..] => {
                            let rest_off = tail_start + 1;
                            let (off_end, len_start) =
                                split_substring_colon_idx(&self.slice(inner)[rest_off..]);
                            let off_ref = inner.sub(rest_off, rest_off + off_end);
                            let off_origin = origin.sub(rest_off, rest_off + off_end);
                            let len_slice = len_start.map(|ls| {
                                (
                                    inner.sub(rest_off + ls, len),
                                    origin.sub(rest_off + ls, len),
                                )
                            });
                            self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                                parameter,
                                pending: ParamPending::SubstrOff { len_slice, err_pos },
                            }))?;
                            self.start_arith(off_ref, err_pos, off_origin)?;
                        }
                        [b'#', b'#', ..] => {
                            let off = tail_start + 2;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::PatternRemoval { side: RemovalSide::Prefix, greedy: true },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b'#', ..] => {
                            let off = tail_start + 1;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::PatternRemoval { side: RemovalSide::Prefix, greedy: false },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b'%', b'%', ..] => {
                            let off = tail_start + 2;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::PatternRemoval { side: RemovalSide::Suffix, greedy: true },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b'%', ..] => {
                            let off = tail_start + 1;
                            self.push_param_word_op(
                                parameter,
                                ParamWordKind::PatternRemoval { side: RemovalSide::Suffix, greedy: false },
                                inner.sub(off, len),
                                err_pos,
                                origin.sub(off, len),
                            )?;
                        }
                        [b'/', ..] => {
                            let (all, anchor, body_off) = match &tail[1..] {
                                [b'/', ..] => (true, None, tail_start + 2),
                                [b'#', ..] => (false, Some(ReplaceAnchor::Start), tail_start + 2),
                                [b'%', ..] => (false, Some(ReplaceAnchor::End), tail_start + 2),
                                _ => (false, None, tail_start + 1),
                            };
                            let (pat_end, rep_start) =
                                split_replacement_slash_idx(&self.slice(inner)[body_off..]);
                            let pat_ref = inner.sub(body_off, body_off + pat_end);
                            let pat_origin = origin.sub(body_off, body_off + pat_end);
                            let rep_slice = rep_start.map(|rs| {
                                (
                                    inner.sub(body_off + rs, len),
                                    origin.sub(body_off + rs, len),
                                )
                            });
                            self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
                                parameter,
                                pending: ParamPending::ReplacePat { rep_slice, all, anchor, err_pos },
                            }))?;
                            self.start_word(pat_ref, err_pos, pat_origin, false, true, true, false)?;
                        }
                        [b'^', b'^', ..] => self.push_param_case_op(parameter, CaseDir::Upper, true, inner, tail_start + 2, len, err_pos, origin)?,
                        [b'^', ..] => self.push_param_case_op(parameter, CaseDir::Upper, false, inner, tail_start + 1, len, err_pos, origin)?,
                        [b',', b',', ..] => self.push_param_case_op(parameter, CaseDir::Lower, true, inner, tail_start + 2, len, err_pos, origin)?,
                        [b',', ..] => self.push_param_case_op(parameter, CaseDir::Lower, false, inner, tail_start + 1, len, err_pos, origin)?,
                        [b'~', b'~', ..] => self.push_param_case_op(parameter, CaseDir::Toggle, true, inner, tail_start + 2, len, err_pos, origin)?,
                        [b'~', ..] => self.push_param_case_op(parameter, CaseDir::Toggle, false, inner, tail_start + 1, len, err_pos, origin)?,
                        [b'@', op_byte]
                            if matches!(
                                op_byte,
                                b'Q' | b'E' | b'P' | b'A' | b'K' | b'a' | b'k' | b'u' | b'U' | b'L'
                            ) =>
                        {
                            let operator = *op_byte;
                            let idx = self.ast.push_param(ParamExpand {
                                parameter,
                                op: Some(ParamOp::Transform { operator }),
                            })?;
                            self.leave_depth();
                            self.ret = ParseResult::Param(idx);
                        }
                        _ => {
                            let text = self.push_slice_bytes(inner)?;
                            let idx = self.ast.push_param(ParamExpand {
                                parameter,
                                op: Some(ParamOp::BadSubstitution { text }),
                            })?;
                            self.leave_depth();
                            self.ret = ParseResult::Param(idx);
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
    ) -> Result<(), Error> {
        self.push_frame(ParseFrame::ParamExpand(ParamExpandFrame {
            parameter,
            pending: ParamPending::WordOp(kind),
        }))?;
        self.start_word(rest, err_pos, origin, false, true, true, false)
    }

    #[allow(clippy::too_many_arguments)]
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
    ) -> Result<(), Error> {
        if off == len {
            let idx = self.ast.push_param(ParamExpand {
                parameter,
                op: Some(ParamOp::CaseModification { direction, all, pattern: None }),
            })?;
            self.leave_depth();
            self.ret = ParseResult::Param(idx);
            return Ok(());
        }
        self.push_param_word_op(
            parameter,
            ParamWordKind::CaseModification { direction, all },
            inner.sub(off, len),
            err_pos,
            origin.sub(off, len),
        )
    }

    #[inline(never)]
    fn parse_param_hash_leaf(&mut self, inner: SliceRef, err_pos: Pos) -> Result<u32, Error> {
        let bytes = self.slice(inner);
        if bytes.len() == 1 {
            let p = self.ast.push_bytes(b"#")?;
            return Ok(self.ast.push_param(ParamExpand { parameter: p, op: None })?);
        }
        let rest = &bytes[1..];
        let (name_end, multi_sub) = scan_param_name(rest);
        if name_end == 0 || multi_sub {
            let text = self.push_slice_bytes(inner)?;
            return Ok(self.ast.push_param(ParamExpand {
                parameter: text,
                op: Some(ParamOp::BadSubstitution { text }),
            })?);
        }
        if name_end == rest.len() {
            let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
            return Ok(self.ast.push_param(ParamExpand { parameter, op: Some(ParamOp::Length) })?);
        }
        if rest[name_end] == b':' {
            let parameter = self.push_slice_bytes(inner.sub(1, 1 + name_end))?;
            return Ok(self
                .ast
                .push_param(ParamExpand { parameter, op: Some(ParamOp::LengthSliceError) })?);
        }
        Err(self.err_bad_subst(err_pos, inner))
    }

    fn finish_pending_part(&mut self, pending: PendingPart) -> (WordPart, usize) {
        match pending {
            PendingPart::None => unreachable!(),
            PendingPart::Direct => match self.take_ret() {
                ParseResult::WordPartAt(part, next_i) => (part, next_i),
                _ => unreachable!(),
            },
            PendingPart::Param { next_i } => match self.take_ret() {
                ParseResult::Param(idx) => (WordPart::ParamExpand(idx), next_i),
                _ => unreachable!(),
            },
            PendingPart::Arith { raw, next_i } => match self.take_ret() {
                ParseResult::Arith(expr) => (WordPart::ArithExpand { expr, raw }, next_i),
                _ => unreachable!(),
            },
            PendingPart::CmdSubst { backtick, next_i } => match self.take_ret() {
                ParseResult::StmtList(body) => (WordPart::CommandSubst { body, backtick }, next_i),
                _ => unreachable!(),
            },
            PendingPart::ProcSubst { output, next_i } => match self.take_ret() {
                ParseResult::StmtList(body) => (WordPart::ProcessSubst { body, output }, next_i),
                _ => unreachable!(),
            },
        }
    }

    fn inspect_dollar(
        &mut self,
        raw: SliceRef,
        dollar_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> Result<DollarChild, Error> {
        self.step(err_pos)?;
        let next = dollar_idx + 1;
        let bytes = self.slice(raw);
        match bytes.get(next).copied() {
            Some(b'{') => {
                let Some((s, e, end_after)) = scan_braced_bounds(bytes, next) else {
                    return Err(self.err_word_eof(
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
                if bytes.get(next + 1) == Some(&b'(') && is_arith_in_word(bytes, next) {
                    let Some((s, e, end_after)) = scan_dparen_bounds(bytes, next) else {
                        return Err(self.err_word_eof(
                            err_pos,
                            "unexpected EOF while looking for matching `)'",
                        ));
                    };
                    let inner = raw.sub(s, e);
                    let raw_span = self.push_slice_bytes(inner)?;
                    Ok(DollarChild::Arith {
                        inner,
                        origin: origin.sub(s, e),
                        raw_span,
                        next_i: end_after,
                    })
                } else {
                    let Some((s, e, end_after)) = scan_cmd_subst_bounds(bytes, next) else {
                        return Err(self.err_word_eof(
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
            }
            Some(b'[') => {
                let Some((s, e, end_after)) = scan_bracket_arith_bounds(bytes, next) else {
                    return Err(self.err_word_eof(
                        err_pos,
                        "unexpected EOF while looking for matching `]'",
                    ));
                };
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
                let idx = self.ast.push_param(ParamExpand { parameter: param, op: None })?;
                Ok(DollarChild::Ready(WordPart::ParamExpand(idx), end))
            }
            Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                let param = self.push_slice_bytes(raw.sub(next, next + 1))?;
                let idx = self.ast.push_param(ParamExpand { parameter: param, op: None })?;
                Ok(DollarChild::Ready(WordPart::ParamExpand(idx), next + 1))
            }
            _ => {
                let s = self.ast.push_bytes(b"$")?;
                Ok(DollarChild::Ready(WordPart::Literal(s), next))
            }
        }
    }

    #[inline(never)]
    fn launch_backtick(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        err_pos: Pos,
        origin: OriginInfo,
        in_dq: bool,
    ) -> Result<usize, Error> {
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
            if bytes[i] == b'`' {
                i += 1;
                closed = true;
                break;
            }
            if bytes[i] == b'\\' {
                if let Some(&next) = bytes.get(i + 1) {
                    let strip = matches!(next, b'$' | b'`' | b'\\') || (in_dq && next == b'"');
                    if strip {
                        unescaped.try_push(next)?;
                        i += 2;
                        continue;
                    }
                }
            }
            unescaped.try_push(bytes[i])?;
            i += 1;
        }
        if !closed {
            return Err(self.err_word_eof(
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
                OriginInfo { origin: None, enclosing },
            )?;
        }
        Ok(i)
    }

    #[inline(never)]
    fn parse_leading_tilde(
        &mut self,
        raw: SliceRef,
        parts: &mut KVec<WordPart>,
    ) -> Result<usize, Error> {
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
        parts.try_push(WordPart::TildeExpand { user })?;
        Ok(end)
    }

    #[inline(never)]
    fn parse_word_backslash(
        &mut self,
        raw: SliceRef,
        i: usize,
        parts: &mut KVec<WordPart>,
    ) -> Result<usize, Error> {
        if let Some(&next) = self.slice(raw).get(i + 1) {
            if next == b'\n' {
                return Ok(i + 2);
            }
            let s = self.ast.push_bytes(&[next])?;
            parts.try_push(WordPart::Escaped(s))?;
            Ok(i + 2)
        } else {
            let s = self.ast.push_bytes(b"\\")?;
            parts.try_push(WordPart::Escaped(s))?;
            Ok(i + 1)
        }
    }

    #[inline(never)]
    fn parse_word_single_quote(
        &mut self,
        raw: SliceRef,
        i: usize,
        parts: &mut KVec<WordPart>,
    ) -> Result<usize, Error> {
        let start = i + 1;
        let bytes = self.slice(raw);
        let len = bytes.len();
        let end = bytes[start..]
            .iter()
            .position(|&c| c == b'\'')
            .map_or(len, |p| start + p);
        let s = self.push_slice_bytes(raw.sub(start, end))?;
        parts.try_push(WordPart::SingleQuoted(s))?;
        Ok((end + 1).min(len))
    }

    #[inline(never)]
    fn parse_ansic_part(&mut self, raw: SliceRef, dollar_idx: usize) -> Result<(WordPart, usize), Error> {
        let start = dollar_idx + 2;
        let bytes = self.slice(raw);
        let len = bytes.len();
        let mut end = start;
        while end < len {
            if bytes[end] == b'\\' && end + 1 < len {
                end += 2;
                continue;
            }
            if bytes[end] == b'\'' {
                break;
            }
            end += 1;
        }
        let mut decoded = KBytes::new_in(self.budget);
        decode_ansic(&bytes[start..end], &mut decoded, self.budget)?;
        let s = self.ast.push_bytes(&decoded)?;
        Ok((WordPart::AnsiCQuoted(s), (end + 1).min(len)))
    }

    fn flush_lit_slice(
        &mut self,
        raw: SliceRef,
        start: usize,
        end: usize,
        parts: &mut KVec<WordPart>,
    ) -> Result<(), Error> {
        if end > start {
            let s = self.push_slice_bytes(raw.sub(start, end))?;
            parts.try_push(WordPart::Literal(s))?;
        }
        Ok(())
    }

    #[inline(never)]
    fn parse_word_glob(
        &mut self,
        raw: SliceRef,
        i: usize,
        paren_scan: &mut ParenScan,
        can_have_rbracket: &mut bool,
    ) -> Result<Option<(WordPart, usize)>, Error> {
        let b = self.slice(raw)[i];
        if matches!(b, b'@' | b'*' | b'+' | b'?' | b'!')
            && self.slice(raw).get(i + 1) == Some(&b'(')
        {
            let open = i + 1;
            let matched = if paren_scan.analyzed {
                if paren_scan.is_unmatched(open) {
                    None
                } else {
                    self.find_matching_paren(raw, open)?
                }
            } else {
                let found = self.find_matching_paren(raw, open)?;
                if found.is_none() {
                    self.analyze_unmatched_parens(raw, open, paren_scan)?;
                }
                found
            };
            if let Some(end) = matched {
                let pattern = self.push_slice_bytes(raw.sub(i, end + 1))?;
                return Ok(Some((WordPart::Glob { pattern }, end + 1)));
            }
            if matches!(b, b'*' | b'?') {
                let pattern = self.push_slice_bytes(raw.sub(i, i + 1))?;
                return Ok(Some((WordPart::Glob { pattern }, i + 1)));
            }
            return Ok(None);
        }
        if matches!(b, b'*' | b'?') {
            let pattern = self.push_slice_bytes(raw.sub(i, i + 1))?;
            return Ok(Some((WordPart::Glob { pattern }, i + 1)));
        }
        if b == b'[' && *can_have_rbracket {
            if let Some(end) = find_glob_bracket(self.slice(raw), i) {
                let pattern = self.push_slice_bytes(raw.sub(i, end + 1))?;
                return Ok(Some((WordPart::Glob { pattern }, end + 1)));
            }
            *can_have_rbracket = false;
        }
        Ok(None)
    }

    fn find_matching_paren(&mut self, raw: SliceRef, open: usize) -> Result<Option<usize>, Error> {
        let mut i = open + 1;
        let len = raw.len();
        let mut depth = 1u32;
        let mut next_charge_at = i + 64;
        while i < len {
            self.charge_scan(i, &mut next_charge_at)?;
            match self.slice(raw)[i] {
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
        scan: &mut ParenScan,
    ) -> Result<(), Error> {
        scan.analyzed = true;
        let mut j = from;
        let len = raw.len();
        let mut next_charge_at = j + 64;
        while j < len {
            self.charge_scan(j, &mut next_charge_at)?;
            match self.slice(raw)[j] {
                b'\\' if j + 1 < len => j += 2,
                b'(' => {
                    scan.unmatched_opens.try_push(j as u32)?;
                    j += 1;
                }
                b')' => {
                    scan.unmatched_opens.pop();
                    j += 1;
                }
                _ => j += 1,
            }
        }
        Ok(())
    }

    fn try_brace_at(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        _err_pos: Pos,
        scan: &mut BraceScan,
    ) -> Result<BraceOutcome, Error> {
        if scan.analyzed && !scan.is_valid_open(open_idx) {
            return Ok(BraceOutcome::None);
        }
        let len = raw.len();
        let mut i = open_idx + 1;
        let mut depth = 1u32;
        let mut in_sq = false;
        let mut in_dq = false;
        let mut commas = KVec::new_in(self.budget);
        let mut next_charge_at = i + 64;

        while i < len && depth > 0 {
            self.charge_scan(i, &mut next_charge_at)?;
            let bytes = self.slice(raw);
            let b = bytes[i];
            if in_sq {
                if b == b'\'' {
                    in_sq = false;
                }
                i += 1;
                continue;
            }
            if in_dq {
                if b == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_dq = false;
                }
                i += 1;
                continue;
            }
            match b {
                b'\\' if i + 1 < len => i += 2,
                b'$' if bytes.get(i + 1) == Some(&b'\'') => {
                    i = skip_ansic(bytes, i);
                }
                b'\'' => {
                    in_sq = true;
                    i += 1;
                }
                b'"' => {
                    in_dq = true;
                    i += 1;
                }
                b'$' if bytes.get(i + 1) == Some(&b'{') => {
                    let Some((_, _, end)) = scan_braced_bounds(bytes, i + 1) else {
                        if !scan.analyzed {
                            self.analyze_valid_braces(raw, open_idx + 1, scan)?;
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
                    commas.try_push(i)?;
                    i += 1;
                }
                _ => i += 1,
            }
        }
        if depth != 0 {
            if !scan.analyzed {
                self.analyze_valid_braces(raw, open_idx + 1, scan)?;
            }
            return Ok(BraceOutcome::None);
        }
        let close_idx = i;
        if !commas.is_empty() {
            return Ok(BraceOutcome::CommaList { open_idx, close_idx, commas });
        }
        if let Some(range_item) = self.try_parse_brace_range(raw, open_idx, close_idx)? {
            let start = self.ast.brace_items.len();
            self.ast.brace_items.try_push(range_item)?;
            return Ok(BraceOutcome::Range(
                WordPart::BraceExpand(Span::new(start, self.ast.brace_items.len())),
                close_idx + 1,
            ));
        }
        if !scan.analyzed {
            self.analyze_valid_braces(raw, open_idx + 1, scan)?;
        }
        Ok(BraceOutcome::None)
    }

    fn analyze_valid_braces(
        &mut self,
        raw: SliceRef,
        start_from: usize,
        scan: &mut BraceScan,
    ) -> Result<(), Error> {
        const FLAG_COMMA: u32 = 1 << 31;
        const FLAG_RANGE_OK: u32 = 1 << 30;
        const IDX_MASK: u32 = !(FLAG_COMMA | FLAG_RANGE_OK);

        scan.analyzed = true;
        let mut stack: KVec<u32> = KVec::new_in(self.budget);
        let len = raw.len();
        let mut i = start_from;
        let mut in_sq = false;
        let mut in_dq = false;
        let mut next_charge_at = i + 64;
        while i < len {
            self.charge_scan(i, &mut next_charge_at)?;
            let bytes = self.slice(raw);
            let b = bytes[i];
            if in_sq {
                if b == b'\'' {
                    in_sq = false;
                }
                i += 1;
                continue;
            }
            if in_dq {
                if b == b'\\' && i + 1 < len {
                    i += 2;
                    continue;
                }
                if b == b'"' {
                    in_dq = false;
                }
                i += 1;
                continue;
            }
            match b {
                b'\\' if i + 1 < len => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    i += 2;
                }
                b'$' if bytes.get(i + 1) == Some(&b'\'') => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    i = skip_ansic(bytes, i);
                }
                b'\'' => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    in_sq = true;
                    i += 1;
                }
                b'"' => {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                    in_dq = true;
                    i += 1;
                }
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
                    stack.try_push((i as u32) | FLAG_RANGE_OK)?;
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
                        if has_comma || (can_be_range && is_valid_brace_range(&bytes[open + 1..i]))
                        {
                            scan.valid_opens.try_push(open as u32)?;
                        }
                    }
                    i += 1;
                }
                _ => {
                    if !matches!(b, b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'.' | b'+' | b'-') {
                        if let Some(top) = stack.last_mut() {
                            *top &= !FLAG_RANGE_OK;
                        }
                    }
                    i += 1;
                }
            }
        }
        scan.valid_opens.as_mut_slice().sort_unstable();
        Ok(())
    }

    fn try_parse_brace_range(
        &mut self,
        raw: SliceRef,
        open_idx: usize,
        close_idx: usize,
    ) -> Result<Option<BraceItem>, Error> {
        let inner = &self.slice(raw)[open_idx + 1..close_idx];
        let Some(first_dd) = find_double_dot(inner, 0) else {
            return Ok(None);
        };
        let part1 = &inner[..first_dd];
        let rest = &inner[first_dd + 2..];
        let (part2, part3) = match find_double_dot(rest, 0) {
            Some(second_dd) => (&rest[..second_dd], Some(&rest[second_dd + 2..])),
            None => (rest, None),
        };
        if part1.is_empty() || part2.is_empty() {
            return Ok(None);
        }
        let step = match part3 {
            Some(s) => {
                let Some(n) = parse_signed_i64(s) else {
                    return Ok(None);
                };
                Some(n)
            }
            None => None,
        };
        if let (Some(a), Some(b)) = (parse_signed_i64(part1), parse_signed_i64(part2)) {
            let full = self.push_slice_bytes(raw.sub(open_idx, close_idx + 1))?;
            return Ok(Some(BraceItem::Range {
                start_num: Some(a),
                end_num: Some(b),
                start_char: None,
                end_char: None,
                step,
                raw: full,
            }));
        }
        if part1.len() == 1
            && part2.len() == 1
            && part1[0].is_ascii_alphabetic()
            && part2[0].is_ascii_alphabetic()
        {
            let (c1, c2) = (part1[0], part2[0]);
            let full = self.push_slice_bytes(raw.sub(open_idx, close_idx + 1))?;
            return Ok(Some(BraceItem::Range {
                start_num: None,
                end_num: None,
                start_char: Some(c1),
                end_char: Some(c2),
                step,
                raw: full,
            }));
        }
        Ok(None)
    }

    #[cold]
    #[inline(never)]
    fn err_word_eof(&self, pos: Pos, msg: &'static str) -> Error {
        parser_err(pos, self.budget, format_args!("{msg}"))
    }

    #[cold]
    #[inline(never)]
    fn err_bad_subst(&self, err_pos: Pos, inner: SliceRef) -> Error {
        let inner_str = core::str::from_utf8(self.slice(inner)).unwrap_or("?");
        parser_err(err_pos, self.budget, format_args!("${{{inner_str}}}: bad substitution"))
    }
}

enum BraceOutcome {
    None,
    Range(WordPart, usize),
    CommaList { open_idx: usize, close_idx: usize, commas: KVec<usize> },
}

struct BraceScan {
    analyzed: bool,
    valid_opens: KVec<u32>,
    cursor: usize,
}

impl BraceScan {
    fn new(budget: &Budget) -> Self {
        Self { analyzed: false, valid_opens: KVec::new_in(budget), cursor: 0 }
    }

    fn is_valid_open(&mut self, open_idx: usize) -> bool {
        while self.cursor < self.valid_opens.len()
            && (self.valid_opens[self.cursor] as usize) < open_idx
        {
            self.cursor += 1;
        }
        self.valid_opens.get(self.cursor) == Some(&(open_idx as u32))
    }
}

struct ParenScan {
    analyzed: bool,
    unmatched_opens: KVec<u32>,
    cursor: usize,
}

impl ParenScan {
    fn new(budget: &Budget) -> Self {
        Self { analyzed: false, unmatched_opens: KVec::new_in(budget), cursor: 0 }
    }

    while i < raw.len() && depth > 0 {
        ctx.charge_scan(i, &mut next_charge_at)?;
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                i = skip_ansic(raw, i);
            }
            b'\'' => {
                in_sq = true;
                i += 1;
            }
            b'"' => {
                in_dq = true;
                i += 1;
            }
            b'$' if raw.get(i + 1) == Some(&b'{') => {
                let Some((_, end)) = scan_braced_inner(raw, i + 1) else {
                    if !scan.analyzed {
                        analyze_valid_braces(raw, open_idx + 1, ctx, scan)?;
                    }
                    return Ok(None);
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
                commas.try_push(i)?;
                i += 1;
            }
            _ => i += 1,
        }
    }
    if depth != 0 {
        if !scan.analyzed {
            analyze_valid_braces(raw, open_idx + 1, ctx, scan)?;
        }
        return Ok(None);
    }
    let close_idx = i;
    let inner = &raw[open_idx + 1..close_idx];

    // Comma list `{a,b,...}`
    if !commas.is_empty() {
        return parse_brace_comma_list(raw, open_idx, close_idx, &commas, err_pos, ctx);
    }

    // Sequence `{start..end}` or `{start..end..step}`
    if let Some(range_item) = try_parse_brace_range(inner, &raw[open_idx..=close_idx], ctx)? {
        let start = ctx.ast.brace_items.len();
        ctx.ast.brace_items.try_push(range_item)?;
        return Ok(Some((
            WordPart::BraceExpand(Span::new(start, ctx.ast.brace_items.len())),
            close_idx + 1,
        )));
    }

    if !scan.analyzed {
        analyze_valid_braces(raw, open_idx + 1, ctx, scan)?;
    }
    Ok(None)
}

/// Single O(N) stack pass recording every `{` index in `raw[start_from..]` that forms a valid
/// brace expansion (comma list or range), invoked at most once per word after a failed `{` scan.
fn analyze_valid_braces(
    raw: &[u8],
    start_from: usize,
    ctx: &mut ParseCtx<'_, '_>,
    scan: &mut BraceScan,
) -> Result<(), Error> {
    const FLAG_COMMA: u32 = 1 << 31;
    const FLAG_RANGE_OK: u32 = 1 << 30;
    const IDX_MASK: u32 = !(FLAG_COMMA | FLAG_RANGE_OK);

    scan.analyzed = true;
    let mut stack: KVec<u32> = KVec::new_in(ctx.budget);
    let mut i = start_from;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut next_charge_at = i + 64;
    while i < raw.len() {
        ctx.charge_scan(i, &mut next_charge_at)?;
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < raw.len() => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                i += 2;
            }
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                i = skip_ansic(raw, i);
            }
            b'\'' => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                in_sq = true;
                i += 1;
            }
            b'"' => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                in_dq = true;
                i += 1;
            }
            b'$' if raw.get(i + 1) == Some(&b'{') => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                let Some((_, end)) = scan_braced_inner(raw, i + 1) else {
                    break;
                };
                i = end;
            }
            b'{' => {
                if let Some(top) = stack.last_mut() {
                    *top &= !FLAG_RANGE_OK;
                }
                stack.try_push((i as u32) | FLAG_RANGE_OK)?;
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
                    if has_comma || (can_be_range && is_valid_brace_range(&raw[open + 1..i])) {
                        scan.valid_opens.try_push(open as u32)?;
                    }
                }
                i += 1;
            }
            _ => {
                if !matches!(
                    b,
                    b'0'..=b'9' | b'a'..=b'z' | b'A'..=b'Z' | b'.' | b'+' | b'-'
                ) {
                    if let Some(top) = stack.last_mut() {
                        *top &= !FLAG_RANGE_OK;
                    }
                }
                i += 1;
            }
        }
    }
    scan.valid_opens.as_mut_slice().sort_unstable();
    Ok(())
}

fn is_valid_brace_range(inner: &[u8]) -> bool {
    let Some(first_dd) = find_double_dot(inner, 0) else {
        return false;
    };
    let part1 = &inner[..first_dd];
    let rest = &inner[first_dd + 2..];
    let (part2, part3) = match find_double_dot(rest, 0) {
        Some(second_dd) => (&rest[..second_dd], Some(&rest[second_dd + 2..])),
        None => (rest, None),
    };
    if part1.is_empty() || part2.is_empty() {
        return false;
    }
    if let Some(s) = part3 {
        if parse_signed_i64(s).is_none() {
            return false;
        }
    }
    if parse_signed_i64(part1).is_some() && parse_signed_i64(part2).is_some() {
        return true;
    }
    part1.len() == 1
        && part2.len() == 1
        && part1[0].is_ascii_alphabetic()
        && part2[0].is_ascii_alphabetic()
}

#[inline(never)]
fn parse_brace_comma_list(
    raw: &[u8],
    open_idx: usize,
    close_idx: usize,
    commas: &[usize],
    err_pos: Pos,
    ctx: &mut ParseCtx<'_, '_>,
) -> Result<Option<(WordPart, usize)>, Error> {
    ctx.step(err_pos)?;
    ctx.enter_depth(err_pos)?;
    let mut items = KVec::new_in(ctx.budget);
    let mut seg_start = open_idx + 1;
    for &c_idx in commas.iter() {
        match parse_word(&raw[seg_start..c_idx], err_pos, ctx) {
            Ok(w) => {
                if let Err(e) = items.try_push(BraceItem::Word(w)) {
                    ctx.leave_depth();
                    return Err(e.into());
                }
            }
            Err(e) => {
                ctx.leave_depth();
                return Err(e);
            }
        }
        seg_start = c_idx + 1;
    }
    let last_w = match parse_word(&raw[seg_start..close_idx], err_pos, ctx) {
        Ok(w) => w,
        Err(e) => {
            ctx.leave_depth();
            return Err(e);
        }
    };
    ctx.leave_depth();
    items.try_push(BraceItem::Word(last_w))?;
    let start = ctx.ast.brace_items.len();
    ctx.ast.brace_items.try_extend_from_slice(&items)?;
    Ok(Some((
        WordPart::BraceExpand(Span::new(start, ctx.ast.brace_items.len())),
        close_idx + 1,
    )))
}

fn try_parse_brace_range(
    inner: &[u8],
    full_raw: &[u8],
    ctx: &mut ParseCtx<'_, '_>,
) -> Result<Option<BraceItem>, Error> {
    // Split on `..`
    let Some(first_dd) = find_double_dot(inner, 0) else {
        return Ok(None);
    };
    let part1 = &inner[..first_dd];
    let rest = &inner[first_dd + 2..];
    let (part2, part3) = match find_double_dot(rest, 0) {
        Some(second_dd) => (&rest[..second_dd], Some(&rest[second_dd + 2..])),
        None => (rest, None),
    };
    if part1.is_empty() || part2.is_empty() {
        return Ok(None);
    }
    let step = match part3 {
        Some(s) => {
            let Some(n) = parse_signed_i64(s) else {
                return Ok(None);
            };
            Some(n)
        }
        None => None,
    };
    // Integer range
    if let (Some(a), Some(b)) = (parse_signed_i64(part1), parse_signed_i64(part2)) {
        let raw = ctx.ast.push_bytes(full_raw)?;
        return Ok(Some(BraceItem::Range {
            start_num: Some(a),
            end_num: Some(b),
            start_char: None,
            end_char: None,
            step,
            raw,
        }));
    }
    // Single ASCII letter range
    if part1.len() == 1
        && part2.len() == 1
        && part1[0].is_ascii_alphabetic()
        && part2[0].is_ascii_alphabetic()
    {
        let raw = ctx.ast.push_bytes(full_raw)?;
        return Ok(Some(BraceItem::Range {
            start_num: None,
            end_num: None,
            start_char: Some(part1[0]),
            end_char: Some(part2[0]),
            step,
            raw,
        }));
    }
    Ok(None)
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

fn skip_ansic(raw: &[u8], dollar_idx: usize) -> usize {
    let mut i = dollar_idx + 2;
    while i < raw.len() {
        if raw[i] == b'\\' && i + 1 < raw.len() {
            i += 2;
        } else if raw[i] == b'\'' {
            return i + 1;
        } else {
            i += 1;
        }
    }
    raw.len()
}

fn scan_braced_inner(raw: &[u8], open_brace: usize) -> Option<(&[u8], usize)> {
    let mut i = open_brace + 1;
    let mut depth = 1u32;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < raw.len() && depth > 0 {
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                i = skip_ansic(raw, i);
            }
            b'\'' => {
                in_sq = true;
                i += 1;
            }
            b'"' => {
                in_dq = true;
                i += 1;
            }
            b'{' => {
                depth += 1;
                i += 1;
            }
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&raw[open_brace + 1..i], i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn is_arith_in_word(raw: &[u8], first_lparen: usize) -> bool {
    let mut i = first_lparen + 2;
    let mut depth = 2i32;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < raw.len() {
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                i = skip_ansic(raw, i);
            }
            b'\'' => {
                in_sq = true;
                i += 1;
            }
            b'"' => {
                in_dq = true;
                i += 1;
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                if depth == 2 {
                    return raw.get(i + 1) == Some(&b')');
                }
                depth -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

fn scan_dparen_inner(raw: &[u8], first_lparen: usize) -> Option<(&[u8], usize)> {
    let start = first_lparen + 2;
    let mut i = start;
    let mut depth = 2u32;
    let mut in_sq = false;
    let mut in_dq = false;
    while i < raw.len() {
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        match b {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                i = skip_ansic(raw, i);
            }
            b'\'' => {
                in_sq = true;
                i += 1;
            }
            b'"' => {
                in_dq = true;
                i += 1;
            }
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                if depth == 2 && raw.get(i + 1) == Some(&b')') {
                    return Some((&raw[start..i], i + 2));
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn scan_bracket_arith_inner(raw: &[u8], open_bracket: usize) -> Option<(&[u8], usize)> {
    let start = open_bracket + 1;
    let mut i = start;
    let mut depth = 1u32;
    while i < raw.len() && depth > 0 {
        match raw[i] {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some((&raw[start..i], i + 1));
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn scan_cmd_subst_inner(raw: &[u8], open_paren: usize) -> Option<(&[u8], usize)> {
    let start = open_paren + 1;
    let mut i = start;
    let mut paren_depth = 1u32;
    let mut case_depth = 0u32;
    let mut in_case_pat = false;
    let mut in_sq = false;
    let mut in_dq = false;
    let mut word_start = true;
    let mut wbuf = [0u8; 8];
    let mut wlen = 0usize;

    while i < raw.len() {
        let b = raw[i];
        if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
            i += 1;
            continue;
        }
        if in_dq {
            if b == b'\\' && i + 1 < raw.len() {
                i += 2;
                continue;
            }
            if b == b'"' {
                in_dq = false;
            }
            i += 1;
            continue;
        }
        if super::lexer::is_delimiter(b) && wlen > 0 {
            let w = &wbuf[..wlen];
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
        match b {
            b'\\' if i + 1 < raw.len() => {
                i += 2;
                word_start = false;
                wlen = 0;
            }
            b'$' if raw.get(i + 1) == Some(&b'\'') => {
                i = skip_ansic(raw, i);
                word_start = false;
                wlen = 0;
            }
            b'\'' => {
                in_sq = true;
                i += 1;
                word_start = false;
                wlen = 0;
            }
            b'"' => {
                in_dq = true;
                i += 1;
                word_start = false;
                wlen = 0;
            }
            b'#' if word_start => {
                while i < raw.len() && raw[i] != b'\n' {
                    i += 1;
                }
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
                if !in_case_pat {
                    paren_depth += 1;
                }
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
                        return Some((&raw[start..i], i + 1));
                    }
                    i += 1;
                    word_start = true;
                }
            }
            b' ' | b'\t' | b'\r' | b'\n' => {
                i += 1;
                word_start = true;
            }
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

fn find_matching_paren(
    raw: &[u8],
    open: usize,
    ctx: &mut ParseCtx<'_, '_>,
) -> Result<Option<usize>, Error> {
    let mut i = open + 1;
    let mut depth = 1u32;
    let mut next_charge_at = i + 64;
    while i < raw.len() {
        ctx.charge_scan(i, &mut next_charge_at)?;
        match raw[i] {
            b'\\' if i + 1 < raw.len() => i += 2,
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

fn find_matching_bracket(raw: &[u8], open: usize) -> Option<usize> {
    let mut i = open + 1;
    let mut depth = 1u32;
    while i < raw.len() {
        match raw[i] {
            b'\\' if i + 1 < raw.len() => i += 2,
            b'[' => {
                depth += 1;
                i += 1;
            }
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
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
    // Optional negation `!` or `^`
    if matches!(raw[i], b'!' | b'^') {
        i += 1;
    }
    // Leading `]` is literal inside `[...]`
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
