//! Explicit-stack bash arithmetic expression parser (`$((...))`, `$[...]`, `((...))`, `for ((;;))`).
use super::ast::{ArithAssignOp, ArithBinOp, ArithExpr, ArithId, ArithUnaryOp, Pos, Span};
use super::parser::{opt_u32, OriginInfo, PRes, ParseCtx, ParseFrame, SliceRef, NONE_U32};
use super::{ident_byte, ident_start, Error};
use crate::mem::{KBytes, KVec};

/// Parse a standalone arithmetic expression string into `Ast::arith_nodes`.
/// Depth-cap, memory, and work errors propagate as `Err`; arithmetic syntax errors
/// produce `Ok(ArithExpr::SyntaxError { .. })` for runtime reporting.
pub fn parse_arith(
    src: &[u8],
    err_pos: Pos,
    ctx: &mut ParseCtx<'_, '_>,
) -> Result<ArithId, Error> {
    let mut buf = KBytes::new_in(ctx.budget);
    buf.try_extend_from_slice(src)?;
    let slice = ctx.push_temp_raw(buf).map_err(|()| ctx.take_err())?;
    let res = (|| {
        ctx.start_arith(slice, err_pos, OriginInfo::NONE).map_err(|()| ctx.take_err())?;
        ctx.run_parse_loop(&[])?;
        Ok(ctx.ret_arith())
    })();
    ctx.bufs.pop();
    res
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArithMode {
    Root,
    Group,
    TernaryCons,
}

#[derive(Clone, Copy)]
enum ArithPhase {
    ParseUnary,
    AfterGroup,
    AfterDoubleQuote,
    AfterBacktickFirst,
    AfterDollarNestedFirst,
    AfterDollarCmdFirst,
    AfterSubscript1,
    AfterSubscript2,
    InConcat,
    AfterConcatNested,
    AfterConcatCmd { backtick: bool },
    AfterTernaryCons,
}

#[derive(Clone, Copy)]
pub(super) struct ArithExprFrame {
    mode: ArithMode,
    src: SliceRef,
    at: u32,
    comma_left: u32,
    /// Index of 10-u32 `[assign, ternary, bin, unary, concat, err_line, err_col, orig, enc_s, enc_e]` in `ctx.tmp_aux`.
    save_idx: u32,
    phase: ArithPhase,
}

const SAVE_ASSIGN: usize = 0;
const SAVE_TERNARY: usize = 1;
const SAVE_BIN: usize = 2;
const SAVE_UNARY: usize = 3;
const SAVE_CONCAT: usize = 4;
const SAVE_META: u32 = 5;

const UNARY_TOKS: &[u8] = b"-\0+\0!\0~\0++\0--";
const BIN_TOKS: &[u8] = b"+\0-\0*\0/\0%\0**\0<<\0>>\0&\0|\0^\0<\0<=\0>\0>=\0==\0!=\0&&\0||\0,";
const ASSIGN_TOKS: &[u8] = b"=\0+=\0-=\0*=\0/=\0%=\0<<=\0>>=\0&=\0|=\0^=";

fn nth_tok(table: &'static [u8], idx: usize) -> &'static [u8] {
    table.split(|&b| b == 0).nth(idx).unwrap_or(b"")
}

fn unary_from_u8(v: u8) -> ArithUnaryOp {
    match v {
        0 => ArithUnaryOp::Neg,
        1 => ArithUnaryOp::Pos,
        2 => ArithUnaryOp::LogNot,
        3 => ArithUnaryOp::BitNot,
        4 => ArithUnaryOp::Inc,
        _ => ArithUnaryOp::Dec,
    }
}

fn bin_from_u8(v: u8) -> ArithBinOp {
    match v {
        0 => ArithBinOp::Add,
        1 => ArithBinOp::Sub,
        2 => ArithBinOp::Mul,
        3 => ArithBinOp::Div,
        4 => ArithBinOp::Mod,
        5 => ArithBinOp::Pow,
        6 => ArithBinOp::Shl,
        7 => ArithBinOp::Shr,
        8 => ArithBinOp::BitAnd,
        9 => ArithBinOp::BitOr,
        10 => ArithBinOp::BitXor,
        11 => ArithBinOp::Lt,
        12 => ArithBinOp::Le,
        13 => ArithBinOp::Gt,
        14 => ArithBinOp::Ge,
        15 => ArithBinOp::Eq,
        16 => ArithBinOp::Ne,
        17 => ArithBinOp::LogAnd,
        18 => ArithBinOp::LogOr,
        _ => ArithBinOp::Comma,
    }
}

enum Reduction {
    Continue,
    Done,
    Suspended,
}

impl ParseCtx<'_, '_> {
    fn arith_push_frame(
        &mut self,
        mode: ArithMode,
        src: SliceRef,
        at: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let enc = origin.raw_enclosing();
        let save_idx = self.push_tmp_aux_slice(&[
            self.arith_assign.len() as u32,
            self.arith_ternary.len() as u32,
            self.arith_bin.len() as u32,
            self.arith_unary.len() as u32,
            self.arith_concat.len() as u32,
            err_pos.line,
            err_pos.col,
            origin.raw_origin(),
            enc.start,
            enc.end,
        ])?;
        self.push_frame(ParseFrame::ArithExpr(ArithExprFrame {
            mode,
            src,
            at: at as u32,
            comma_left: NONE_U32,
            save_idx,
            phase: ArithPhase::ParseUnary,
        }))
    }

    pub(super) fn start_arith(
        &mut self,
        src: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let mut at = 0;
        skip_ws(self.slice(src), &mut at);
        if at >= src.len() {
            let id = self.push_arith(ArithExpr::Number(0))?;
            self.set_u32(id.0);
            return Ok(());
        }
        self.arith_push_frame(ArithMode::Root, src, at, err_pos, origin)
    }

    pub(super) fn step_arith_expr(&mut self, mut f: ArithExprFrame) -> PRes {
        let (err_pos, origin) = self.load_origin(f.save_idx + SAVE_META);
        loop {
            let mut try_concat = false;
            let primary: ArithId = match f.phase {
                ArithPhase::ParseUnary => {
                    loop {
                        let mut at = f.at as usize;
                        skip_ws(self.slice(f.src), &mut at);
                        f.at = at as u32;
                        let Some((op, len)) = peek_unary_op(self.slice(f.src).get(at..).unwrap_or(b"")) else {
                            break;
                        };
                        self.step(err_pos)?;
                        f.at += len as u32;
                        self.arith_unary.try_push(op as u8).map_err(|e| self.fail_mem(e))?;
                    }
                    let mut at = f.at as usize;
                    skip_ws(self.slice(f.src), &mut at);
                    f.at = at as u32;
                    self.step(err_pos)?;
                    let Some(&b) = self.slice(f.src).get(at) else {
                        let err = self.arith_syntax_error(b"operand expected", b"")?;
                        match self.arith_finish_primary(&mut f, err, err_pos)? {
                            Reduction::Continue => continue,
                            Reduction::Done => return Ok(()),
                            Reduction::Suspended => return self.arith_push_ternary_cons(f, err_pos, origin),
                        }
                    };
                    match b {
                        b'(' => {
                            f.at += 1;
                            self.enter_depth(err_pos)?;
                            let (src, next_at) = (f.src, f.at as usize);
                            f.phase = ArithPhase::AfterGroup;
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.arith_push_frame(ArithMode::Group, src, next_at, err_pos, origin);
                        }
                        b'\'' => self.arith_parse_single_quote(&mut f)?,
                        b'"' => {
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, origin, b'"');
                            return self.arith_push_sub_arith(f, ArithPhase::AfterDoubleQuote, inner, err_pos, inner_origin);
                        }
                        b'`' => {
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, origin, b'`');
                            f.phase = ArithPhase::AfterBacktickFirst;
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.start_sub_script(inner, err_pos, inner_origin);
                        }
                        b'$' => {
                            if self.arith_try_dollar_compound(
                                &mut f,
                                err_pos,
                                origin,
                                ArithPhase::AfterDollarNestedFirst,
                                ArithPhase::AfterDollarCmdFirst,
                            )? {
                                return Ok(());
                            }
                            let first = self.arith_parse_dollar_leaf(&mut f, origin)?;
                            if self.slice(f.src).get(f.at as usize) == Some(&b'#') {
                                if let Some(base_span) = self.extract_dynamic_base_span(first) {
                                    f.at += 1;
                                    let val_start = f.at as usize;
                                    let bytes = self.slice(f.src);
                                    while bytes
                                        .get(f.at as usize)
                                        .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'@' || c == b'_')
                                    {
                                        f.at += 1;
                                    }
                                    let value = self.push_slice_bytes(f.src.sub(val_start, f.at as usize))?;
                                    self.push_arith(ArithExpr::DynamicBase {
                                        base_expr: base_span,
                                        value,
                                    })?
                                } else {
                                    try_concat = true;
                                    first
                                }
                            } else {
                                try_concat = true;
                                first
                            }
                        }
                        b'0'..=b'9' => self.arith_parse_number(&mut f)?,
                        c if ident_start(c) => {
                            let Some(id) = self.arith_parse_ident(&mut f, err_pos, origin, &mut try_concat)? else {
                                return Ok(());
                            };
                            id
                        }
                        _ => {
                            let rest = f.src.sub(f.at as usize, f.src.len());
                            self.arith_syntax_error_slice(b"operand expected", rest)?
                        }
                    }
                }
                ArithPhase::AfterGroup => {
                    let (inner, new_at) = self.ret_arith_at();
                    f.at = new_at as u32;
                    self.leave_depth();
                    if self.arith_is_syntax_error(inner) {
                        inner
                    } else {
                        let mut at = f.at as usize;
                        skip_ws(self.slice(f.src), &mut at);
                        f.at = at as u32;
                        if self.slice(f.src).get(at) != Some(&b')') {
                            let rest = f.src.sub(at, f.src.len());
                            self.arith_syntax_error_slice(b"missing `)'", rest)?
                        } else {
                            f.at += 1;
                            self.push_arith(ArithExpr::Group(inner))?
                        }
                    }
                }
                ArithPhase::AfterDoubleQuote => {
                    let res = self.ret_arith();
                    self.leave_depth();
                    res
                }
                ArithPhase::AfterBacktickFirst | ArithPhase::AfterDollarCmdFirst => {
                    let backtick = matches!(f.phase, ArithPhase::AfterBacktickFirst);
                    let body = self.ret_span();
                    try_concat = true;
                    self.push_arith(ArithExpr::CommandSubst { body, backtick })?
                }
                ArithPhase::AfterDollarNestedFirst => {
                    let nested = self.ret_arith();
                    self.leave_depth();
                    try_concat = true;
                    self.push_arith(ArithExpr::Nested(nested))?
                }
                ArithPhase::AfterSubscript1 => {
                    let idx = self.ret_arith();
                    self.leave_depth();
                    let end = self.tmp_aux.pop().unwrap_or(0);
                    let start = self.tmp_aux.pop().unwrap_or(0);
                    let array = Span { start, end };
                    let Some(id) = self.arith_finish_subscript(&mut f, err_pos, origin, array, Some(idx), None)? else {
                        return Ok(());
                    };
                    id
                }
                ArithPhase::AfterSubscript2 => {
                    self.leave_depth();
                    let idx1 = self.tmp_aux.pop().unwrap_or(NONE_U32);
                    let end = self.tmp_aux.pop().unwrap_or(0);
                    let start = self.tmp_aux.pop().unwrap_or(0);
                    let array = Span { start, end };
                    let index = match opt_u32(idx1) {
                        Some(id) => ArithId(id),
                        None => self.push_arith(ArithExpr::Number(0))?,
                    };
                    self.push_arith(ArithExpr::DoubleSubscript { array, index })?
                }
                ArithPhase::InConcat => {
                    while let Some(&c) = self.slice(f.src).get(f.at as usize) {
                        if c == b'$' {
                            self.step(err_pos)?;
                            if self.arith_try_dollar_compound(
                                &mut f,
                                err_pos,
                                origin,
                                ArithPhase::AfterConcatNested,
                                ArithPhase::AfterConcatCmd { backtick: false },
                            )? {
                                return Ok(());
                            }
                            let piece = self.arith_parse_dollar_leaf(&mut f, origin)?;
                            self.push_arith_concat(piece)?;
                        } else if c == b'`' {
                            self.step(err_pos)?;
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, origin, b'`');
                            f.phase = ArithPhase::AfterConcatCmd { backtick: true };
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.start_sub_script(inner, err_pos, inner_origin);
                        } else if ident_byte(c) {
                            self.step(err_pos)?;
                            let s = f.at as usize;
                            let bytes = self.slice(f.src);
                            while bytes.get(f.at as usize).is_some_and(|&x| ident_byte(x)) {
                                f.at += 1;
                            }
                            let sp = self.push_slice_bytes(f.src.sub(s, f.at as usize))?;
                            let node = self.push_arith(ArithExpr::Var {
                                name: sp,
                                has_dollar: false,
                            })?;
                            self.push_arith_concat(node)?;
                        } else {
                            break;
                        }
                    }
                    let list_start = self.ast.arith_lists.len();
                    let base = self.aux(f.save_idx as usize + SAVE_CONCAT);
                    for &id in self.arith_concat.get(base..).unwrap_or(&[]) {
                        if let Err(e) = self.ast.arith_lists.try_push(ArithId(id)) {
                            return Err(self.fail_mem(e));
                        }
                    }
                    self.arith_concat.truncate(base);
                    let span = Span::new(list_start, self.ast.arith_lists.len());
                    self.push_arith(ArithExpr::Concat(span))?
                }
                ArithPhase::AfterConcatNested => {
                    let nested = self.ret_arith();
                    self.leave_depth();
                    let node = self.push_arith(ArithExpr::Nested(nested))?;
                    self.push_arith_concat(node)?;
                    f.phase = ArithPhase::InConcat;
                    continue;
                }
                ArithPhase::AfterConcatCmd { backtick } => {
                    let body = self.ret_span();
                    let node = self.push_arith(ArithExpr::CommandSubst { body, backtick })?;
                    self.push_arith_concat(node)?;
                    f.phase = ArithPhase::InConcat;
                    continue;
                }
                ArithPhase::AfterTernaryCons => {
                    let (consequent, new_at) = self.ret_arith_at();
                    f.at = new_at as u32;
                    self.leave_depth();
                    let err_opt = if self.arith_is_syntax_error(consequent) {
                        Some(consequent)
                    } else {
                        let mut at = f.at as usize;
                        skip_ws(self.slice(f.src), &mut at);
                        f.at = at as u32;
                        if self.slice(f.src).get(at) != Some(&b':') {
                            let rest = f.src.sub(at, f.src.len());
                            Some(self.arith_syntax_error_slice(
                                b"`:' expected for conditional expression",
                                rest,
                            )?)
                        } else {
                            f.at += 1;
                            self.arith_ternary.try_push(consequent.0).map_err(|e| self.fail_mem(e))?;
                            f.phase = ArithPhase::ParseUnary;
                            None
                        }
                    };
                    if let Some(err) = err_opt {
                        let tbase = self.aux(f.save_idx as usize + SAVE_TERNARY);
                        self.arith_ternary.truncate(tbase);
                        match self.arith_finish_ternary(&mut f, err, err_pos)? {
                            Reduction::Continue => {}
                            Reduction::Done => return Ok(()),
                            Reduction::Suspended => return self.arith_push_ternary_cons(f, err_pos, origin),
                        }
                    }
                    continue;
                }
            };
            if try_concat && self.arith_starts_concat(&f) {
                self.push_arith_concat(primary)?;
                f.phase = ArithPhase::InConcat;
                continue;
            }
            match self.arith_finish_primary(&mut f, primary, err_pos)? {
                Reduction::Continue => {}
                Reduction::Done => return Ok(()),
                Reduction::Suspended => return self.arith_push_ternary_cons(f, err_pos, origin),
            }
        }
    }

    fn arith_try_dollar_compound(
        &mut self,
        f: &mut ArithExprFrame,
        err_pos: Pos,
        origin: OriginInfo,
        nested_phase: ArithPhase,
        cmd_phase: ArithPhase,
    ) -> PRes<bool> {
        let mut at = f.at as usize;
        let next1 = self.slice(f.src).get(at + 1).copied();
        let next2 = self.slice(f.src).get(at + 2).copied();
        match next1 {
            Some(b'(') if next2 == Some(b'(') => {
                at += 1;
                let (start, end) = scan_nested_dparen(self.slice(f.src), &mut at);
                f.at = at as u32;
                let (inner, inner_origin) = (f.src.sub(start, end), origin.sub(start, end));
                self.arith_push_sub_arith(*f, nested_phase, inner, err_pos, inner_origin)?;
                Ok(true)
            }
            Some(b'[') => {
                at += 1;
                let (start, end) = scan_delimited(self.slice(f.src), &mut at, b'[', b']');
                f.at = at as u32;
                let (inner, inner_origin) = (f.src.sub(start, end), origin.sub(start, end));
                self.arith_push_sub_arith(*f, nested_phase, inner, err_pos, inner_origin)?;
                Ok(true)
            }
            Some(b'(') => {
                at += 1;
                let (start, end) = scan_delimited(self.slice(f.src), &mut at, b'(', b')');
                f.at = at as u32;
                let (inner, inner_origin) = (f.src.sub(start, end), origin.sub(start, end));
                f.phase = cmd_phase;
                self.push_frame(ParseFrame::ArithExpr(*f))?;
                self.start_sub_script(inner, err_pos, inner_origin)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    fn arith_push_sub_arith(
        &mut self,
        mut f: ArithExprFrame,
        phase: ArithPhase,
        inner: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        self.enter_depth(err_pos)?;
        f.phase = phase;
        self.push_frame(ParseFrame::ArithExpr(f))?;
        self.start_arith(inner, err_pos, origin)
    }

    fn arith_push_ternary_cons(
        &mut self,
        f: ArithExprFrame,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let (src, at) = (f.src, f.at as usize);
        self.push_frame(ParseFrame::ArithExpr(f))?;
        self.arith_push_frame(ArithMode::TernaryCons, src, at, err_pos, origin)
    }

    fn arith_parse_ident(
        &mut self,
        f: &mut ArithExprFrame,
        err_pos: Pos,
        origin: OriginInfo,
        try_concat: &mut bool,
    ) -> PRes<Option<ArithId>> {
        let start = f.at as usize;
        let bytes = self.slice(f.src);
        let mut at = start;
        while bytes.get(at).is_some_and(|&x| ident_byte(x)) {
            at += 1;
        }
        f.at = at as u32;
        let ident_slice = f.src.sub(start, at);
        if self.slice(f.src).get(at) != Some(&b'[') {
            let name = self.push_slice_bytes(ident_slice)?;
            *try_concat = true;
            return Ok(Some(self.push_arith(ArithExpr::Var { name, has_dollar: false })?));
        }
        let array = self.push_slice_bytes(ident_slice)?;
        let (sub_start, sub_end) = scan_delimited(self.slice(f.src), &mut at, b'[', b']');
        f.at = at as u32;
        let (ts, te) = trim_ascii_bounds(self.slice(f.src), sub_start, sub_end);
        let trimmed = self.slice(f.src).get(ts..te).unwrap_or(b"");
        if trimmed.is_empty() || is_quoted_key(trimmed) {
            let string_key = if trimmed.is_empty() {
                None
            } else {
                Some(self.push_slice_bytes(f.src.sub(ts + 1, te - 1))?)
            };
            self.arith_finish_subscript(f, err_pos, origin, array, None, string_key)
        } else {
            let (sub_ref, sub_origin) = (f.src.sub(ts, te), origin.sub(ts, te));
            self.push_tmp_aux_slice(&[array.start, array.end])?;
            self.arith_push_sub_arith(*f, ArithPhase::AfterSubscript1, sub_ref, err_pos, sub_origin)?;
            Ok(None)
        }
    }

    fn arith_finish_subscript(
        &mut self,
        f: &mut ArithExprFrame,
        err_pos: Pos,
        origin: OriginInfo,
        array: Span,
        idx1: Option<ArithId>,
        string_key: Option<Span>,
    ) -> PRes<Option<ArithId>> {
        if self.slice(f.src).get(f.at as usize) == Some(&b'[') {
            if let Some((sub_ref, sub_origin)) = self.arith_scan_second_subscript(f, origin) {
                self.push_tmp_aux_slice(&[array.start, array.end, idx1.map_or(NONE_U32, |id| id.0)])?;
                self.arith_push_sub_arith(
                    *f,
                    ArithPhase::AfterSubscript2,
                    sub_ref,
                    err_pos,
                    sub_origin,
                )?;
                return Ok(None);
            }
            let index = match idx1 {
                Some(id) => id,
                None => self.push_arith(ArithExpr::Number(0))?,
            };
            return Ok(Some(self.push_arith(ArithExpr::DoubleSubscript { array, index })?));
        }
        Ok(Some(self.push_arith(ArithExpr::ArrayElement {
            array,
            index: idx1,
            string_key,
        })?))
    }

    fn arith_scan_second_subscript(
        &self,
        f: &mut ArithExprFrame,
        origin: OriginInfo,
    ) -> Option<(SliceRef, OriginInfo)> {
        let mut at = f.at as usize;
        let (sub_start, sub_end) = scan_delimited(self.slice(f.src), &mut at, b'[', b']');
        f.at = at as u32;
        let (ts, te) = trim_ascii_bounds(self.slice(f.src), sub_start, sub_end);
        let trimmed = self.slice(f.src).get(ts..te).unwrap_or(b"");
        if trimmed.is_empty() || is_quoted_key(trimmed) {
            return None;
        }
        Some((f.src.sub(ts, te), origin.sub(ts, te)))
    }

    fn arith_starts_concat(&self, f: &ArithExprFrame) -> bool {
        let next = self.slice(f.src).get(f.at as usize);
        matches!(next, Some(b'$' | b'`')) || next.is_some_and(|&c| ident_byte(c))
    }

    fn arith_reduce_bin(&mut self, bbase: usize, min_prec: u8, right_assoc: bool, expr: &mut ArithId) -> PRes {
        while self.arith_bin.len() > bbase {
            let Some(&packed) = self.arith_bin.last() else { break; };
            let top_op = bin_from_u8((packed & 0xff) as u8);
            let top_prec = (packed >> 8) as u8;
            if top_prec > min_prec || (top_prec == min_prec && !right_assoc) {
                self.arith_bin.pop();
                let left = ArithId(self.arith_bin.pop().unwrap_or(0));
                *expr = self.push_arith(ArithExpr::Binary { op: top_op, left, right: *expr })?;
            } else {
                break;
            }
        }
        Ok(())
    }

    fn arith_finish_primary(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
        err_pos: Pos,
    ) -> PRes<Reduction> {
        // Postfix ++/--
        if !self.arith_is_syntax_error(expr) {
            let mut at = f.at as usize;
            skip_ws(self.slice(f.src), &mut at);
            f.at = at as u32;
            let post_op = match self.slice(f.src).get(at..).unwrap_or(b"") {
                [b'+', b'+', ..] => Some(ArithUnaryOp::Inc),
                [b'-', b'-', ..] => Some(ArithUnaryOp::Dec),
                _ => None,
            };
            if let Some(op) = post_op {
                self.step(err_pos)?;
                f.at += 2;
                expr = self.push_arith(ArithExpr::Unary {
                    op,
                    operand: expr,
                    prefix: false,
                })?;
            }
        }

        // Prefix unary chain
        let si = f.save_idx as usize;
        let ubase = self.aux(si + SAVE_UNARY);
        if self.arith_unary.len() > ubase {
            if self.arith_is_syntax_error(expr) {
                if let Some(&op_idx) = self.arith_unary.last() {
                    self.arith_patch_err_tok(expr, nth_tok(UNARY_TOKS, op_idx as usize))?;
                }
                self.arith_unary.truncate(ubase);
            } else {
                while self.arith_unary.len() > ubase {
                    let Some(op_u8) = self.arith_unary.pop() else { break; };
                    expr = self.push_arith(ArithExpr::Unary {
                        op: unary_from_u8(op_u8),
                        operand: expr,
                        prefix: true,
                    })?;
                }
            }
        }

        // Binary shunting-yard
        let bbase = self.aux(si + SAVE_BIN);
        if self.arith_is_syntax_error(expr) {
            if self.arith_bin.len() > bbase {
                if let Some(&packed) = self.arith_bin.last() {
                    self.arith_patch_err_tok(expr, nth_tok(BIN_TOKS, (packed & 0xff) as usize))?;
                }
                self.arith_bin.truncate(bbase);
            }
            return self.arith_finish_bin(f, expr, err_pos);
        }

        let mut at = f.at as usize;
        skip_ws(self.slice(f.src), &mut at);
        f.at = at as u32;
        if let Some((op, prec, len)) = peek_bin_op(self.slice(f.src).get(at..).unwrap_or(b"")) {
            self.arith_reduce_bin(bbase, prec, op == ArithBinOp::Pow, &mut expr)?;
            self.step(err_pos)?;
            f.at += len as u32;
            self.arith_bin
                .try_extend_from_slice(&[expr.0, (op as u32) | ((prec as u32) << 8)])
                .map_err(|e| self.fail_mem(e))?;
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }

        if self.arith_bin.len() > bbase {
            self.arith_reduce_bin(bbase, 0, false, &mut expr)?;
        }

        self.arith_finish_bin(f, expr, err_pos)
    }

    fn arith_finish_bin(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
        err_pos: Pos,
    ) -> PRes<Reduction> {
        let tbase = self.aux(f.save_idx as usize + SAVE_TERNARY);
        if self.arith_is_syntax_error(expr) {
            self.arith_ternary.truncate(tbase);
            return self.arith_finish_ternary(f, expr, err_pos);
        }
        let mut at = f.at as usize;
        skip_ws(self.slice(f.src), &mut at);
        f.at = at as u32;
        if self.slice(f.src).get(at) == Some(&b'?') {
            self.step(err_pos)?;
            f.at += 1;
            self.enter_depth(err_pos)?;
            self.arith_ternary.try_push(expr.0).map_err(|e| self.fail_mem(e))?;
            f.phase = ArithPhase::AfterTernaryCons;
            return Ok(Reduction::Suspended);
        }
        while self.arith_ternary.len() > tbase {
            let consequent = ArithId(self.arith_ternary.pop().unwrap_or(0));
            let cond = ArithId(self.arith_ternary.pop().unwrap_or(0));
            expr = self.push_arith(ArithExpr::Ternary {
                cond,
                consequent,
                alternate: expr,
            })?;
        }
        self.arith_finish_ternary(f, expr, err_pos)
    }

    fn arith_finish_ternary(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
        err_pos: Pos,
    ) -> PRes<Reduction> {
        let abase = self.aux(f.save_idx as usize + SAVE_ASSIGN);
        if self.arith_is_syntax_error(expr) {
            if self.arith_assign.len() > abase {
                if let Some(&ArithExpr::Assign { op, .. }) = self.arith_assign.last() {
                    self.arith_patch_err_tok(expr, nth_tok(ASSIGN_TOKS, op as usize))?;
                }
                self.arith_assign.truncate(abase);
            }
            return self.arith_finish_assign(f, expr, err_pos);
        }
        let mut at = f.at as usize;
        skip_ws(self.slice(f.src), &mut at);
        f.at = at as u32;
        if let Some((op, len)) = peek_assign_op(self.slice(f.src).get(at..).unwrap_or(b"")) {
            let target = self.ast.arith_nodes.get(expr.0 as usize).copied();
            let (var, subscript, string_key) = match target {
                Some(ArithExpr::Var { name, has_dollar: false }) => (name, None, None),
                Some(ArithExpr::ArrayElement { array, index, string_key }) => (array, index, string_key),
                _ => {
                    let rest = f.src.sub(at, f.src.len());
                    let err = self.arith_syntax_error_slice(
                        b"attempted assignment to non-variable",
                        rest,
                    )?;
                    self.arith_assign.truncate(abase);
                    return self.arith_finish_assign(f, err, err_pos);
                }
            };
            self.step(err_pos)?;
            f.at += len as u32;
            self.arith_assign
                .try_push(ArithExpr::Assign {
                    op,
                    var,
                    subscript,
                    string_key,
                    value: ArithId(0),
                })
                .map_err(|e| self.fail_mem(e))?;
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }
        while self.arith_assign.len() > abase {
            if let Some(ArithExpr::Assign { op, var, subscript, string_key, .. }) =
                self.arith_assign.pop()
            {
                expr = self.push_arith(ArithExpr::Assign {
                    op,
                    var,
                    subscript,
                    string_key,
                    value: expr,
                })?;
            }
        }
        self.arith_finish_assign(f, expr, err_pos)
    }

    fn arith_finish_assign(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
        err_pos: Pos,
    ) -> PRes<Reduction> {
        if self.arith_is_syntax_error(expr) {
            if f.comma_left != NONE_U32 {
                self.arith_patch_err_tok(expr, b",")?;
            }
            return self.arith_finish_frame(f, expr);
        }
        if let Some(left) = opt_u32(f.comma_left) {
            f.comma_left = NONE_U32;
            expr = self.push_arith(ArithExpr::Binary {
                op: ArithBinOp::Comma,
                left: ArithId(left),
                right: expr,
            })?;
        }
        let mut at = f.at as usize;
        skip_ws(self.slice(f.src), &mut at);
        f.at = at as u32;
        if self.slice(f.src).get(at) == Some(&b',') {
            self.step(err_pos)?;
            f.at += 1;
            f.comma_left = expr.0;
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }
        self.arith_finish_frame(f, expr)
    }

    fn arith_finish_frame(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> PRes<Reduction> {
        self.tmp_aux.truncate(f.save_idx as usize);
        if f.mode == ArithMode::Root {
            let mut at = f.at as usize;
            skip_ws(self.slice(f.src), &mut at);
            f.at = at as u32;
            if at < f.src.len() {
                let rest = f.src.sub(at, f.src.len());
                expr = self.arith_syntax_error_slice(b"syntax error in expression", rest)?;
            }
            self.set_u32(expr.0);
        } else {
            self.set_u32_pair(expr.0, f.at);
        }
        Ok(Reduction::Done)
    }

    fn arith_scan_escaped_delim(
        &self,
        f: &mut ArithExprFrame,
        origin: OriginInfo,
        delim: u8,
    ) -> (SliceRef, OriginInfo) {
        let mut at = f.at as usize + 1;
        let start = at;
        let bytes = self.slice(f.src);
        while at < bytes.len() && bytes.get(at) != Some(&delim) {
            if bytes.get(at) == Some(&b'\\') && at + 1 < bytes.len() {
                at += 2;
            } else {
                at += 1;
            }
        }
        let end = at;
        if at < bytes.len() {
            at += 1;
        }
        f.at = at as u32;
        (f.src.sub(start, end), origin.sub(start, end))
    }

    fn arith_parse_single_quote(&mut self, f: &mut ArithExprFrame) -> PRes<ArithId> {
        let start = f.at as usize + 1;
        let rel_end = self.slice(f.src).get(start..).unwrap_or(b"").iter().position(|&c| c == b'\'');
        if let Some(rel_end) = rel_end {
            let val = parse_signed_base10_prefix(
                self.slice(f.src).get(start..start + rel_end).unwrap_or(b""),
            );
            let content = self.push_slice_bytes(f.src.sub(start, start + rel_end))?;
            f.at = (start + rel_end + 1) as u32;
            return self.push_arith(ArithExpr::SingleQuote { content, value: val });
        }
        let rest = f.src.sub(f.at as usize, f.src.len());
        self.arith_syntax_error_slice(b"unclosed single quote", rest)
    }

    fn arith_parse_dollar_leaf(&mut self, f: &mut ArithExprFrame, origin: OriginInfo) -> PRes<ArithId> {
        let mut at = f.at as usize + 1; // skip '$'
        f.at = at as u32;
        match self.slice(f.src).get(at).copied() {
            Some(b'{') => {
                let (start, end) = scan_delimited(self.slice(f.src), &mut at, b'{', b'}');
                f.at = at as u32;
                let span = self.push_slice_bytes(f.src.sub(start, end))?;
                self.push_arith(ArithExpr::BracedExp(span))
            }
            Some(c) if ident_start(c) => {
                let start = at;
                let bytes = self.slice(f.src);
                while bytes.get(at).is_some_and(|&x| ident_byte(x)) {
                    at += 1;
                }
                f.at = at as u32;
                let name = self.push_slice_bytes(f.src.sub(start, at))?;
                self.push_arith(ArithExpr::Var { name, has_dollar: true })
            }
            Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                let start = at;
                f.at = (at + 1) as u32;
                let name = self.push_slice_bytes(f.src.sub(start, start + 1))?;
                self.push_arith(ArithExpr::SpecialVar { name })
            }
            Some(b'\'') => {
                at += 1;
                let mut decoded = KVec::new_in(self.budget);
                let bytes = self.slice(f.src);
                while let Some(&c) = bytes.get(at) {
                    if c == b'\'' {
                        break;
                    }
                    if c == b'\\' && at + 1 < bytes.len() {
                        let esc = match bytes.get(at + 1).copied().unwrap_or(0) {
                            b'n' => b'\n',
                            b't' => b'\t',
                            b'r' => b'\r',
                            other => other,
                        };
                        if let Err(e) = decoded.try_push(esc) {
                            return Err(self.fail_mem(e));
                        }
                        at += 2;
                    } else {
                        if let Err(e) = decoded.try_push(c) {
                            return Err(self.fail_mem(e));
                        }
                        at += 1;
                    }
                }
                if at < bytes.len() {
                    at += 1;
                }
                f.at = at as u32;
                let val = parse_signed_base10_prefix(&decoded);
                self.push_arith(ArithExpr::Number(val))
            }
            Some(b'"') => {
                let _ = self.arith_scan_escaped_delim(f, origin, b'"');
                self.push_arith(ArithExpr::Number(0))
            }
            _ => self.arith_syntax_error(b"operand expected", b"$"),
        }
    }

    fn arith_parse_number(&mut self, f: &mut ArithExprFrame) -> PRes<ArithId> {
        let start = f.at as usize;
        let mut at = start;
        let bytes = self.slice(f.src);
        while bytes.get(at).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_') {
            at += 1;
        }
        let (base, digits_ref, err_msg, err_ref) = if bytes.get(at) == Some(&b'#') {
            let base_end = at;
            at += 1;
            let digits_start = at;
            while bytes
                .get(at)
                .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'@' || c == b'_')
            {
                at += 1;
            }
            f.at = at as u32;
            let full = f.src.sub(start, at);
            let Some(base) = parse_decimal_u32(bytes.get(start..base_end).unwrap_or(b"")) else {
                return self.arith_syntax_error_slice(b"invalid arithmetic base", full);
            };
            if !(2..=64).contains(&base) || digits_start == at {
                return self.arith_syntax_error_slice(b"invalid arithmetic base", full);
            }
            (base, f.src.sub(digits_start, at), b"value too great for base".as_slice(), full)
        } else {
            let tok_end = at;
            let tok_ref = f.src.sub(start, tok_end);

            if bytes.get(at) == Some(&b'$') {
                let suffix_start = at;
                while bytes
                    .get(at)
                    .is_some_and(|&c| c == b'$' || c == b'{' || c == b'}' || ident_byte(c))
                {
                    at += 1;
                }
                f.at = at as u32;
                let prefix = self.push_slice_bytes(tok_ref)?;
                let suffix = self.push_slice_bytes(f.src.sub(suffix_start, at))?;
                return self.push_arith(ArithExpr::DynamicNumber { prefix, suffix });
            }

            if bytes.get(f.at) == Some(&b'[') {
                let err_start = f.at;
                let _ = scan_delimited(bytes, &mut f.at, b'[', b']');
                let number = self.push_slice_bytes(tok_ref)?;
                let error_token = self.push_slice_bytes(f.src.sub(err_start, f.at))?;
                return self.push_arith(ArithExpr::NumberSubscript { number, error_token });
            }

            let token = &bytes[start..tok_end];
            if token.len() >= 2 && token[0] == b'0' && matches!(token[1], b'x' | b'X') {
                if token.len() == 2 {
                    return self.arith_syntax_error_slice(b"invalid hex constant", tok_ref);
                }
                (16, f.src.sub(start + 2, tok_end), b"invalid hex constant".as_slice(), tok_ref)
            } else if token.len() >= 2 && token[0] == b'0' {
                (8, f.src.sub(start + 1, tok_end), b"value too great for base".as_slice(), tok_ref)
            } else {
                (10, tok_ref, b"invalid number".as_slice(), tok_ref)
            }
        };
        match parse_base_digits(base, self.slice(digits_ref)) {
            BaseResult::Ok(n) => self.push_arith(ArithExpr::Number(n)),
            BaseResult::InvalidDigit => self.arith_syntax_error_slice(err_msg, err_ref),
        }
    }

    fn extract_dynamic_base_span(&self, id: ArithId) -> Option<Span> {
        match self.ast.arith_nodes[id.0 as usize] {
            ArithExpr::Var { name, .. } => Some(name),
            ArithExpr::BracedExp(s) => Some(s),
            _ => None,
        }
    }

    #[cold]
    #[inline(never)]
    fn arith_syntax_error(&mut self, msg: &[u8], tok: &[u8]) -> PRes<ArithId> {
        let message = self.push_bytes(msg)?;
        let error_token = self.push_bytes(tok)?;
        self.push_arith(ArithExpr::SyntaxError { message, error_token })
    }

    #[cold]
    #[inline(never)]
    fn arith_syntax_error_slice(&mut self, msg: &[u8], tok: SliceRef) -> PRes<ArithId> {
        let message = self.push_bytes(msg)?;
        let error_token = self.push_slice_bytes(tok)?;
        self.push_arith(ArithExpr::SyntaxError { message, error_token })
    }

    fn arith_is_syntax_error(&self, id: ArithId) -> bool {
        matches!(self.ast.arith_nodes[id.0 as usize], ArithExpr::SyntaxError { .. })
    }

    #[cold]
    #[inline(never)]
    fn arith_patch_err_tok(&mut self, id: ArithId, tok: &[u8]) -> PRes {
        if let ArithExpr::SyntaxError { message, error_token } = self.ast.arith_nodes[id.0 as usize] {
            if error_token.is_empty() && self.ast.bytes(message) == b"operand expected" {
                let sp = self.push_bytes(tok)?;
                self.ast.arith_nodes[id.0 as usize] = ArithExpr::SyntaxError {
                    message,
                    error_token: sp,
                };
            }
        }
        Ok(())
    }
}

#[inline(never)]
fn skip_ws(src: &[u8], at: &mut usize) {
    while *at < src.len() {
        match src[*at] {
            b' ' | b'\t' | b'\r' | b'\n' => *at += 1,
            b'\\' if src.get(*at + 1) == Some(&b'\n') => *at += 2,
            _ => break,
        }
    }
}

#[inline(never)]
fn peek_assign_op(rest: &[u8]) -> Option<(ArithAssignOp, usize)> {
    match rest {
        [b'<', b'<', b'=', ..] => Some((ArithAssignOp::Shl, 3)),
        [b'>', b'>', b'=', ..] => Some((ArithAssignOp::Shr, 3)),
        [b'+', b'=', ..] => Some((ArithAssignOp::Add, 2)),
        [b'-', b'=', ..] => Some((ArithAssignOp::Sub, 2)),
        [b'*', b'=', ..] => Some((ArithAssignOp::Mul, 2)),
        [b'/', b'=', ..] => Some((ArithAssignOp::Div, 2)),
        [b'%', b'=', ..] => Some((ArithAssignOp::Mod, 2)),
        [b'&', b'=', ..] => Some((ArithAssignOp::BitAnd, 2)),
        [b'|', b'=', ..] => Some((ArithAssignOp::BitOr, 2)),
        [b'^', b'=', ..] => Some((ArithAssignOp::BitXor, 2)),
        [b'=', next, ..] if *next != b'=' => Some((ArithAssignOp::Assign, 1)),
        [b'='] => Some((ArithAssignOp::Assign, 1)),
        _ => None,
    }
}

#[inline(never)]
fn peek_bin_op(rest: &[u8]) -> Option<(ArithBinOp, u8, usize)> {
    match rest {
        [b'|', b'|', ..] => Some((ArithBinOp::LogOr, 1, 2)),
        [b'&', b'&', ..] => Some((ArithBinOp::LogAnd, 2, 2)),
        [b'|', b'=', ..] => None,
        [b'|', ..] => Some((ArithBinOp::BitOr, 3, 1)),
        [b'^', b'=', ..] => None,
        [b'^', ..] => Some((ArithBinOp::BitXor, 4, 1)),
        [b'&', b'=', ..] => None,
        [b'&', ..] => Some((ArithBinOp::BitAnd, 5, 1)),
        [b'=', b'=', ..] => Some((ArithBinOp::Eq, 6, 2)),
        [b'!', b'=', ..] => Some((ArithBinOp::Ne, 6, 2)),
        [b'<', b'<', b'=', ..] => None,
        [b'>', b'>', b'=', ..] => None,
        [b'<', b'<', ..] => Some((ArithBinOp::Shl, 8, 2)),
        [b'>', b'>', ..] => Some((ArithBinOp::Shr, 8, 2)),
        [b'<', b'=', ..] => Some((ArithBinOp::Le, 7, 2)),
        [b'>', b'=', ..] => Some((ArithBinOp::Ge, 7, 2)),
        [b'<', ..] => Some((ArithBinOp::Lt, 7, 1)),
        [b'>', ..] => Some((ArithBinOp::Gt, 7, 1)),
        [b'+', b'+' | b'=', ..] => None,
        [b'+', ..] => Some((ArithBinOp::Add, 9, 1)),
        [b'-', b'-' | b'=', ..] => None,
        [b'-', ..] => Some((ArithBinOp::Sub, 9, 1)),
        [b'*', b'*', ..] => Some((ArithBinOp::Pow, 11, 2)),
        [b'*', b'=', ..] => None,
        [b'*', ..] => Some((ArithBinOp::Mul, 10, 1)),
        [b'/', b'=', ..] => None,
        [b'/', ..] => Some((ArithBinOp::Div, 10, 1)),
        [b'%', b'=', ..] => None,
        [b'%', ..] => Some((ArithBinOp::Mod, 10, 1)),
        _ => None,
    }
}

#[inline(never)]
fn peek_unary_op(rest: &[u8]) -> Option<(ArithUnaryOp, usize)> {
    match rest {
        [b'+', b'+', ..] => Some((ArithUnaryOp::Inc, 2)),
        [b'-', b'-', ..] => Some((ArithUnaryOp::Dec, 2)),
        [b'+', ..] => Some((ArithUnaryOp::Pos, 1)),
        [b'-', ..] => Some((ArithUnaryOp::Neg, 1)),
        [b'!', ..] => Some((ArithUnaryOp::LogNot, 1)),
        [b'~', ..] => Some((ArithUnaryOp::BitNot, 1)),
        _ => None,
    }
}

fn scan_nested_dparen(src: &[u8], at: &mut usize) -> (usize, usize) {
    *at += 2; // skip '(('
    let start = *at;
    let mut depth = 2u32;
    while *at < src.len() {
        match src[*at] {
            b'(' => {
                depth += 1;
                *at += 1;
            }
            b')' => {
                if depth == 2 && src.get(*at + 1) == Some(&b')') {
                    let end = *at;
                    *at += 2;
                    return (start, end);
                }
                depth = depth.saturating_sub(1);
                *at += 1;
            }
            _ => *at += 1,
        }
    }
    (start, *at)
}

#[inline(never)]
fn scan_delimited(src: &[u8], at: &mut usize, open: u8, close: u8) -> (usize, usize) {
    *at += 1; // skip open
    let start = *at;
    let mut depth = 1u32;
    while *at < src.len() && depth > 0 {
        let c = src[*at];
        if c == b'\\' && *at + 1 < src.len() {
            *at += 2;
            continue;
        }
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            if depth == 0 {
                let end = *at;
                *at += 1;
                return (start, end);
            }
        }
        *at += 1;
    }
    (start, *at)
}

fn trim_ascii_bounds(src: &[u8], mut s: usize, mut e: usize) -> (usize, usize) {
    while s < e && matches!(src[s], b' ' | b'\t' | b'\r' | b'\n') {
        s += 1;
    }
    while e > s && matches!(src[e - 1], b' ' | b'\t' | b'\r' | b'\n') {
        e -= 1;
    }
    (s, e)
}

fn is_quoted_key(trimmed: &[u8]) -> bool {
    (trimmed.starts_with(b"'") && trimmed.ends_with(b"'") && trimmed.len() >= 2)
        || (trimmed.starts_with(b"\"") && trimmed.ends_with(b"\"") && trimmed.len() >= 2)
}

enum BaseResult {
    Ok(i64),
    InvalidDigit,
}

fn parse_decimal_u32(s: &[u8]) -> Option<u32> {
    if s.is_empty() {
        return None;
    }
    let mut n: u32 = 0;
    for &b in s {
        if !b.is_ascii_digit() {
            return None;
        }
        n = n.checked_mul(10)?.checked_add((b - b'0') as u32)?;
    }
    Some(n)
}

fn digit_value(base: u32, b: u8) -> Option<u32> {
    let v = match b {
        b'0'..=b'9' => (b - b'0') as u32,
        b'a'..=b'z' => (b - b'a') as u32 + 10,
        b'A'..=b'Z' => {
            if base <= 36 {
                (b - b'A') as u32 + 10
            } else {
                (b - b'A') as u32 + 36
            }
        }
        b'@' => 62,
        b'_' => 63,
        _ => return None,
    };
    (v < base).then_some(v)
}

fn parse_signed_base10_prefix(mut s: &[u8]) -> i64 {
    while let Some(&b) = s.first() {
        if matches!(b, b' ' | b'\t' | b'\r' | b'\n' | 0x0b | 0x0c) {
            s = &s[1..];
        } else {
            break;
        }
    }
    let neg = match s.first() {
        Some(b'-') => {
            s = &s[1..];
            true
        }
        Some(b'+') => {
            s = &s[1..];
            false
        }
        _ => false,
    };
    let max = crate::num::MAX_SAFE_INT;
    let mut acc: u64 = 0;
    let mut any = false;
    for &b in s {
        if !b.is_ascii_digit() {
            break;
        }
        any = true;
        acc = acc.saturating_mul(10).saturating_add((b - b'0') as u64).min(max);
    }
    if !any {
        return 0;
    }
    if neg { -(acc as i64) } else { acc as i64 }
}

fn parse_base_digits(base: u32, digits: &[u8]) -> BaseResult {
    let max = crate::num::MAX_SAFE_INT;
    let mut acc: u64 = 0;
    let base64 = base as u64;
    for &b in digits {
        let Some(d) = digit_value(base, b) else {
            return BaseResult::InvalidDigit;
        };
        acc = acc.saturating_mul(base64).saturating_add(d as u64).min(max);
    }
    BaseResult::Ok(acc as i64)
}
