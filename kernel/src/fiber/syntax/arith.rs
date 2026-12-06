//! Explicit-stack bash arithmetic expression parser (`$((...))`, `$[...]`, `((...))`, `for ((;;))`).
use super::ast::{ArithAssignOp, ArithBinOp, ArithExpr, ArithId, ArithUnaryOp, Pos, Span};
use super::parser::{
    opt_u32, OriginInfo, PRes, ParseCtx, ParseFrame, ParseResult, SliceRef, NONE_U32,
};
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
        match ctx.run_parse_loop(&[])? {
            ParseResult::Arith(id) => Ok(id),
            _ => unreachable!(),
        }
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
    AfterSubscript1 { array: Span },
    AfterSubscript2 { array: Span, idx1: u32 },
    InConcat,
    AfterConcatNested,
    AfterConcatCmd { backtick: bool },
    AfterTernaryCons { cond: ArithId },
}

#[derive(Clone, Copy)]
pub(super) struct ArithExprFrame {
    mode: ArithMode,
    src: SliceRef,
    at: usize,
    err_pos: Pos,
    origin: OriginInfo,
    comma_left: u32,
    /// Index of 6-u32 `[assign, ternary, bin_vals, bin_ops, unary, concat]` bases in `ctx.tmp_aux`.
    save_idx: u32,
    phase: ArithPhase,
}

const SAVE_ASSIGN: usize = 0;
const SAVE_TERNARY: usize = 1;
const SAVE_BIN_VALS: usize = 2;
const SAVE_BIN_OPS: usize = 3;
const SAVE_UNARY: usize = 4;
const SAVE_CONCAT: usize = 5;

const UNARY_OPS: [(ArithUnaryOp, &[u8]); 6] = [
    (ArithUnaryOp::Neg, b"-"),
    (ArithUnaryOp::Pos, b"+"),
    (ArithUnaryOp::LogNot, b"!"),
    (ArithUnaryOp::BitNot, b"~"),
    (ArithUnaryOp::Inc, b"++"),
    (ArithUnaryOp::Dec, b"--"),
];

const BIN_OPS: [(ArithBinOp, &[u8]); 20] = [
    (ArithBinOp::Add, b"+"),
    (ArithBinOp::Sub, b"-"),
    (ArithBinOp::Mul, b"*"),
    (ArithBinOp::Div, b"/"),
    (ArithBinOp::Mod, b"%"),
    (ArithBinOp::Pow, b"**"),
    (ArithBinOp::Shl, b"<<"),
    (ArithBinOp::Shr, b">>"),
    (ArithBinOp::BitAnd, b"&"),
    (ArithBinOp::BitOr, b"|"),
    (ArithBinOp::BitXor, b"^"),
    (ArithBinOp::Lt, b"<"),
    (ArithBinOp::Le, b"<="),
    (ArithBinOp::Gt, b">"),
    (ArithBinOp::Ge, b">="),
    (ArithBinOp::Eq, b"=="),
    (ArithBinOp::Ne, b"!="),
    (ArithBinOp::LogAnd, b"&&"),
    (ArithBinOp::LogOr, b"||"),
    (ArithBinOp::Comma, b","),
];

fn assign_op_bytes(op: ArithAssignOp) -> &'static [u8] {
    match op {
        ArithAssignOp::Assign => b"=",
        ArithAssignOp::Add => b"+=",
        ArithAssignOp::Sub => b"-=",
        ArithAssignOp::Mul => b"*=",
        ArithAssignOp::Div => b"/=",
        ArithAssignOp::Mod => b"%=",
        ArithAssignOp::Shl => b"<<=",
        ArithAssignOp::Shr => b">>=",
        ArithAssignOp::BitAnd => b"&=",
        ArithAssignOp::BitOr => b"|=",
        ArithAssignOp::BitXor => b"^=",
    }
}

enum Reduction {
    Continue,
    Done,
    Suspended,
}

impl ParseCtx<'_, '_> {
    #[inline(never)]
    fn arith_push_frame(
        &mut self,
        mode: ArithMode,
        src: SliceRef,
        at: usize,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let save_idx = self.push_tmp_aux_slice(&[
            self.arith_assign.len() as u32,
            self.arith_ternary.len() as u32,
            self.arith_bin_vals.len() as u32,
            self.arith_bin_ops.len() as u32,
            self.arith_unary.len() as u32,
            self.arith_concat.len() as u32,
        ])?;
        self.push_frame(ParseFrame::ArithExpr(ArithExprFrame {
            mode,
            src,
            at,
            err_pos,
            origin,
            comma_left: NONE_U32,
            save_idx,
            phase: ArithPhase::ParseUnary,
        }))
    }

    #[inline(never)]
    pub(super) fn start_arith(
        &mut self,
        src: SliceRef,
        err_pos: Pos,
        origin: OriginInfo,
    ) -> PRes {
        let mut at = 0;
        skip_ws(self.slice(src), &mut at);
        if at >= src.len() {
            self.ret = ParseResult::Arith(self.push_arith(ArithExpr::Number(0))?);
            return Ok(());
        }
        self.arith_push_frame(ArithMode::Root, src, at, err_pos, origin)
    }

    #[inline(never)]
    pub(super) fn step_arith_expr(&mut self, mut f: ArithExprFrame) -> PRes {
        loop {
            let mut try_concat = false;
            let primary: ArithId = match f.phase {
                ArithPhase::ParseUnary => {
                    loop {
                        skip_ws(self.slice(f.src), &mut f.at);
                        let Some((op, len)) = peek_unary_op(&self.slice(f.src)[f.at..]) else {
                            break;
                        };
                        self.step(f.err_pos)?;
                        f.at += len;
                        self.arith_unary.try_push(op as u8).map_err(|e| self.fail_mem(e))?;
                    }
                    skip_ws(self.slice(f.src), &mut f.at);
                    self.step(f.err_pos)?;
                    let Some(&b) = self.slice(f.src).get(f.at) else {
                        let err = self.arith_syntax_error(b"operand expected", b"")?;
                        match self.arith_finish_primary(&mut f, err)? {
                            Reduction::Continue => continue,
                            Reduction::Done => return Ok(()),
                            Reduction::Suspended => return self.arith_push_ternary_cons(f),
                        }
                    };
                    match b {
                        b'(' => {
                            f.at += 1;
                            self.enter_depth(f.err_pos)?;
                            let (src, at, err_pos, origin) = (f.src, f.at, f.err_pos, f.origin);
                            f.phase = ArithPhase::AfterGroup;
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.arith_push_frame(ArithMode::Group, src, at, err_pos, origin);
                        }
                        b'\'' => self.arith_parse_single_quote(&mut f)?,
                        b'"' => {
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, b'"');
                            return self.arith_push_sub_arith(f, ArithPhase::AfterDoubleQuote, inner, inner_origin);
                        }
                        b'`' => {
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, b'`');
                            let err_pos = f.err_pos;
                            f.phase = ArithPhase::AfterBacktickFirst;
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.start_sub_script(inner, err_pos, inner_origin);
                        }
                        b'$' => {
                            if self.arith_try_dollar_compound(
                                &mut f,
                                ArithPhase::AfterDollarNestedFirst,
                                ArithPhase::AfterDollarCmdFirst,
                            )? {
                                return Ok(());
                            }
                            let first = self.arith_parse_dollar_leaf(&mut f)?;
                            if self.slice(f.src).get(f.at) == Some(&b'#') {
                                if let Some(base_span) = self.extract_dynamic_base_span(first) {
                                    f.at += 1;
                                    let val_start = f.at;
                                    let bytes = self.slice(f.src);
                                    while bytes
                                        .get(f.at)
                                        .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'@' || c == b'_')
                                    {
                                        f.at += 1;
                                    }
                                    let value = self.push_slice_bytes(f.src.sub(val_start, f.at))?;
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
                            let Some(id) = self.arith_parse_ident(&mut f, &mut try_concat)? else {
                                return Ok(());
                            };
                            id
                        }
                        _ => {
                            let rest = f.src.sub(f.at, f.src.len());
                            self.arith_syntax_error_slice(b"operand expected", rest)?
                        }
                    }
                }
                ArithPhase::AfterGroup => {
                    let ParseResult::ArithAt(inner, new_at) = self.take_ret() else {
                        unreachable!();
                    };
                    f.at = new_at;
                    self.leave_depth();
                    if self.arith_is_syntax_error(inner) {
                        inner
                    } else {
                        skip_ws(self.slice(f.src), &mut f.at);
                        if self.slice(f.src).get(f.at) != Some(&b')') {
                            let rest = f.src.sub(f.at, f.src.len());
                            self.arith_syntax_error_slice(b"missing `)'", rest)?
                        } else {
                            f.at += 1;
                            self.push_arith(ArithExpr::Group(inner))?
                        }
                    }
                }
                ArithPhase::AfterDoubleQuote => {
                    let ParseResult::Arith(res) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    res
                }
                ArithPhase::AfterBacktickFirst | ArithPhase::AfterDollarCmdFirst => {
                    let backtick = matches!(f.phase, ArithPhase::AfterBacktickFirst);
                    let ParseResult::StmtList(body) = self.take_ret() else {
                        unreachable!();
                    };
                    try_concat = true;
                    self.push_arith(ArithExpr::CommandSubst { body, backtick })?
                }
                ArithPhase::AfterDollarNestedFirst => {
                    let ParseResult::Arith(nested) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    try_concat = true;
                    self.push_arith(ArithExpr::Nested(nested))?
                }
                ArithPhase::AfterSubscript1 { array } => {
                    let ParseResult::Arith(idx) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    let Some(id) = self.arith_finish_subscript(&mut f, array, Some(idx), None)? else {
                        return Ok(());
                    };
                    id
                }
                ArithPhase::AfterSubscript2 { array, idx1 } => {
                    let ParseResult::Arith(_) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    let index = match opt_u32(idx1) {
                        Some(id) => ArithId(id),
                        None => self.push_arith(ArithExpr::Number(0))?,
                    };
                    self.push_arith(ArithExpr::DoubleSubscript { array, index })?
                }
                ArithPhase::InConcat => {
                    while let Some(&c) = self.slice(f.src).get(f.at) {
                        if c == b'$' {
                            self.step(f.err_pos)?;
                            if self.arith_try_dollar_compound(
                                &mut f,
                                ArithPhase::AfterConcatNested,
                                ArithPhase::AfterConcatCmd { backtick: false },
                            )? {
                                return Ok(());
                            }
                            let piece = self.arith_parse_dollar_leaf(&mut f)?;
                            self.push_arith_concat(piece)?;
                        } else if c == b'`' {
                            self.step(f.err_pos)?;
                            let (inner, inner_origin) = self.arith_scan_escaped_delim(&mut f, b'`');
                            let err_pos = f.err_pos;
                            f.phase = ArithPhase::AfterConcatCmd { backtick: true };
                            self.push_frame(ParseFrame::ArithExpr(f))?;
                            return self.start_sub_script(inner, err_pos, inner_origin);
                        } else if ident_byte(c) {
                            self.step(f.err_pos)?;
                            let s = f.at;
                            let bytes = self.slice(f.src);
                            while bytes.get(f.at).is_some_and(|&x| ident_byte(x)) {
                                f.at += 1;
                            }
                            let sp = self.push_slice_bytes(f.src.sub(s, f.at))?;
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
                    let base = self.tmp_aux[f.save_idx as usize + SAVE_CONCAT] as usize;
                    for i in base..self.arith_concat.len() {
                        if let Err(e) = self.ast.arith_lists.try_push(ArithId(self.arith_concat[i])) {
                            return Err(self.fail_mem(e));
                        }
                    }
                    self.arith_concat.truncate(base);
                    let span = Span::new(list_start, self.ast.arith_lists.len());
                    self.push_arith(ArithExpr::Concat(span))?
                }
                ArithPhase::AfterConcatNested => {
                    let ParseResult::Arith(nested) = self.take_ret() else {
                        unreachable!();
                    };
                    self.leave_depth();
                    let node = self.push_arith(ArithExpr::Nested(nested))?;
                    self.push_arith_concat(node)?;
                    f.phase = ArithPhase::InConcat;
                    continue;
                }
                ArithPhase::AfterConcatCmd { backtick } => {
                    let ParseResult::StmtList(body) = self.take_ret() else {
                        unreachable!();
                    };
                    let node = self.push_arith(ArithExpr::CommandSubst { body, backtick })?;
                    self.push_arith_concat(node)?;
                    f.phase = ArithPhase::InConcat;
                    continue;
                }
                ArithPhase::AfterTernaryCons { cond } => {
                    let ParseResult::ArithAt(consequent, new_at) = self.take_ret() else {
                        unreachable!();
                    };
                    f.at = new_at;
                    self.leave_depth();
                    let err_opt = if self.arith_is_syntax_error(consequent) {
                        Some(consequent)
                    } else {
                        skip_ws(self.slice(f.src), &mut f.at);
                        if self.slice(f.src).get(f.at) != Some(&b':') {
                            let rest = f.src.sub(f.at, f.src.len());
                            Some(self.arith_syntax_error_slice(
                                b"`:' expected for conditional expression",
                                rest,
                            )?)
                        } else {
                            f.at += 1;
                            self.arith_ternary.try_push(cond.0).map_err(|e| self.fail_mem(e))?;
                            self.arith_ternary.try_push(consequent.0).map_err(|e| self.fail_mem(e))?;
                            f.phase = ArithPhase::ParseUnary;
                            None
                        }
                    };
                    if let Some(err) = err_opt {
                        let tbase = self.tmp_aux[f.save_idx as usize + SAVE_TERNARY] as usize;
                        self.arith_ternary.truncate(tbase);
                        match self.arith_finish_ternary(&mut f, err)? {
                            Reduction::Continue => {}
                            Reduction::Done => return Ok(()),
                            Reduction::Suspended => return self.arith_push_ternary_cons(f),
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
            match self.arith_finish_primary(&mut f, primary)? {
                Reduction::Continue => {}
                Reduction::Done => return Ok(()),
                Reduction::Suspended => return self.arith_push_ternary_cons(f),
            }
        }
    }

    #[inline(never)]
    fn arith_try_dollar_compound(
        &mut self,
        f: &mut ArithExprFrame,
        nested_phase: ArithPhase,
        cmd_phase: ArithPhase,
    ) -> PRes<bool> {
        let next1 = self.slice(f.src).get(f.at + 1).copied();
        let next2 = self.slice(f.src).get(f.at + 2).copied();
        match next1 {
            Some(b'(') if next2 == Some(b'(') => {
                f.at += 1;
                let (start, end) = scan_nested_dparen(self.slice(f.src), &mut f.at);
                let (inner, inner_origin) = (f.src.sub(start, end), f.origin.sub(start, end));
                self.arith_push_sub_arith(*f, nested_phase, inner, inner_origin)?;
                Ok(true)
            }
            Some(b'[') => {
                f.at += 1;
                let (start, end) = scan_delimited(self.slice(f.src), &mut f.at, b'[', b']');
                let (inner, inner_origin) = (f.src.sub(start, end), f.origin.sub(start, end));
                self.arith_push_sub_arith(*f, nested_phase, inner, inner_origin)?;
                Ok(true)
            }
            Some(b'(') => {
                f.at += 1;
                let (start, end) = scan_delimited(self.slice(f.src), &mut f.at, b'(', b')');
                let (inner, inner_origin) = (f.src.sub(start, end), f.origin.sub(start, end));
                let err_pos = f.err_pos;
                f.phase = cmd_phase;
                self.push_frame(ParseFrame::ArithExpr(*f))?;
                self.start_sub_script(inner, err_pos, inner_origin)?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    #[inline(never)]
    fn arith_push_sub_arith(
        &mut self,
        mut f: ArithExprFrame,
        phase: ArithPhase,
        inner: SliceRef,
        origin: OriginInfo,
    ) -> PRes {
        let err_pos = f.err_pos;
        self.enter_depth(err_pos)?;
        f.phase = phase;
        self.push_frame(ParseFrame::ArithExpr(f))?;
        self.start_arith(inner, err_pos, origin)
    }

    #[inline(never)]
    fn arith_push_ternary_cons(&mut self, f: ArithExprFrame) -> PRes {
        let (src, at, err_pos, origin) = (f.src, f.at, f.err_pos, f.origin);
        self.push_frame(ParseFrame::ArithExpr(f))?;
        self.arith_push_frame(ArithMode::TernaryCons, src, at, err_pos, origin)
    }

    #[inline(never)]
    fn arith_parse_ident(
        &mut self,
        f: &mut ArithExprFrame,
        try_concat: &mut bool,
    ) -> PRes<Option<ArithId>> {
        let start = f.at;
        let bytes = self.slice(f.src);
        while bytes.get(f.at).is_some_and(|&x| ident_byte(x)) {
            f.at += 1;
        }
        let ident_slice = f.src.sub(start, f.at);
        if self.slice(f.src).get(f.at) != Some(&b'[') {
            let name = self.push_slice_bytes(ident_slice)?;
            *try_concat = true;
            return Ok(Some(self.push_arith(ArithExpr::Var { name, has_dollar: false })?));
        }
        let array = self.push_slice_bytes(ident_slice)?;
        let (sub_start, sub_end) = scan_delimited(self.slice(f.src), &mut f.at, b'[', b']');
        let (ts, te) = trim_ascii_bounds(self.slice(f.src), sub_start, sub_end);
        let trimmed = &self.slice(f.src)[ts..te];
        if trimmed.is_empty() || is_quoted_key(trimmed) {
            let string_key = if trimmed.is_empty() {
                None
            } else {
                Some(self.push_slice_bytes(f.src.sub(ts + 1, te - 1))?)
            };
            self.arith_finish_subscript(f, array, None, string_key)
        } else {
            let (sub_ref, sub_origin) = (f.src.sub(ts, te), f.origin.sub(ts, te));
            self.arith_push_sub_arith(*f, ArithPhase::AfterSubscript1 { array }, sub_ref, sub_origin)?;
            Ok(None)
        }
    }

    #[inline(never)]
    fn arith_finish_subscript(
        &mut self,
        f: &mut ArithExprFrame,
        array: Span,
        idx1: Option<ArithId>,
        string_key: Option<Span>,
    ) -> PRes<Option<ArithId>> {
        if self.slice(f.src).get(f.at) == Some(&b'[') {
            if let Some((sub_ref, sub_origin)) = self.arith_scan_second_subscript(f) {
                self.arith_push_sub_arith(
                    *f,
                    ArithPhase::AfterSubscript2 { array, idx1: idx1.map_or(NONE_U32, |id| id.0) },
                    sub_ref,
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

    #[inline(never)]
    fn arith_scan_second_subscript(
        &self,
        f: &mut ArithExprFrame,
    ) -> Option<(SliceRef, OriginInfo)> {
        let (sub_start, sub_end) = scan_delimited(self.slice(f.src), &mut f.at, b'[', b']');
        let (ts, te) = trim_ascii_bounds(self.slice(f.src), sub_start, sub_end);
        let trimmed = &self.slice(f.src)[ts..te];
        if trimmed.is_empty() || is_quoted_key(trimmed) {
            return None;
        }
        Some((f.src.sub(ts, te), f.origin.sub(ts, te)))
    }

    fn arith_starts_concat(&self, f: &ArithExprFrame) -> bool {
        let next = self.slice(f.src).get(f.at);
        matches!(next, Some(b'$' | b'`')) || next.is_some_and(|&c| ident_byte(c))
    }

    #[inline(never)]
    fn arith_reduce_bin(&mut self, bbase: usize, min_prec: u8, right_assoc: bool) -> PRes {
        while self.arith_bin_ops.len() > bbase {
            let packed = *self.arith_bin_ops.last().unwrap();
            let top_op = BIN_OPS[(packed & 0xff) as usize].0;
            let top_prec = (packed >> 8) as u8;
            if top_prec > min_prec || (top_prec == min_prec && !right_assoc) {
                self.arith_bin_ops.pop();
                let right = ArithId(self.arith_bin_vals.pop().unwrap());
                let left = ArithId(self.arith_bin_vals.pop().unwrap());
                let node = self.push_arith(ArithExpr::Binary { op: top_op, left, right })?;
                self.arith_bin_vals.try_push(node.0).map_err(|e| self.fail_mem(e))?;
            } else {
                break;
            }
        }
        Ok(())
    }

    #[inline(never)]
    fn arith_finish_primary(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> PRes<Reduction> {
        // Postfix ++/--
        if !self.arith_is_syntax_error(expr) {
            skip_ws(self.slice(f.src), &mut f.at);
            let post_op = match &self.slice(f.src)[f.at..] {
                [b'+', b'+', ..] => Some(ArithUnaryOp::Inc),
                [b'-', b'-', ..] => Some(ArithUnaryOp::Dec),
                _ => None,
            };
            if let Some(op) = post_op {
                self.step(f.err_pos)?;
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
        let ubase = self.tmp_aux[si + SAVE_UNARY] as usize;
        if self.arith_unary.len() > ubase {
            if self.arith_is_syntax_error(expr) {
                let op_idx = *self.arith_unary.last().unwrap() as usize;
                self.arith_patch_err_tok(expr, UNARY_OPS[op_idx].1)?;
                self.arith_unary.truncate(ubase);
            } else {
                while self.arith_unary.len() > ubase {
                    let op = UNARY_OPS[self.arith_unary.pop().unwrap() as usize].0;
                    expr = self.push_arith(ArithExpr::Unary {
                        op,
                        operand: expr,
                        prefix: true,
                    })?;
                }
            }
        }

        // Binary shunting-yard
        let bbase = self.tmp_aux[si + SAVE_BIN_OPS] as usize;
        let vbase = self.tmp_aux[si + SAVE_BIN_VALS] as usize;
        if self.arith_is_syntax_error(expr) {
            if self.arith_bin_ops.len() > bbase {
                let packed = *self.arith_bin_ops.last().unwrap();
                self.arith_patch_err_tok(expr, BIN_OPS[(packed & 0xff) as usize].1)?;
                self.arith_bin_ops.truncate(bbase);
                self.arith_bin_vals.truncate(vbase);
            }
            return self.arith_finish_bin(f, expr);
        }

        skip_ws(self.slice(f.src), &mut f.at);
        if let Some((op, prec, len)) = peek_bin_op(&self.slice(f.src)[f.at..]) {
            f.bin_vals.try_push(expr)?;
            while let Some(&(top_op, top_prec)) = f.bin_ops.last() {
                if top_prec > prec || (top_prec == prec && op != ArithBinOp::Pow) {
                    f.bin_ops.pop();
                    let right = f.bin_vals.pop().unwrap();
                    let left = f.bin_vals.pop().unwrap();
                    let node = self.ast.push_arith(ArithExpr::Binary {
                        op: top_op,
                        left,
                        right,
                    })?;
                    f.bin_vals.try_push(node)?;
                } else {
                    break;
                }
            }
            self.step(f.err_pos)?;
            f.last_bin_op = (f.at, f.at + len);
            f.at += len;
            f.bin_ops.try_push((op, prec))?;
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }

        if !f.bin_ops.is_empty() {
            f.bin_vals.try_push(expr)?;
            while let Some((top_op, _)) = f.bin_ops.pop() {
                let right = f.bin_vals.pop().unwrap();
                let left = f.bin_vals.pop().unwrap();
                let node = self.ast.push_arith(ArithExpr::Binary {
                    op: top_op,
                    left,
                    right,
                })?;
                f.bin_vals.try_push(node)?;
            }
            expr = f.bin_vals.pop().unwrap();
        }

        self.arith_finish_bin(f, expr)
    }

    fn arith_finish_bin(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> Result<Reduction, Error> {
        if self.arith_is_syntax_error(expr) {
            f.ternary_chain.clear();
            return self.arith_finish_ternary(f, expr);
        }
        skip_ws(self.slice(f.src), &mut f.at);
        if self.slice(f.src).get(f.at) == Some(&b'?') {
            self.step(f.err_pos)?;
            f.at += 1;
            self.enter_depth(f.err_pos)?;
            f.phase = ArithPhase::AfterTernaryCons { cond: expr };
            return Ok(Reduction::Suspended);
        }
        if !f.ternary_chain.is_empty() {
            for &(cond, consequent) in f.ternary_chain.iter().rev() {
                expr = self.ast.push_arith(ArithExpr::Ternary {
                    cond,
                    consequent,
                    alternate: expr,
                })?;
            }
            f.ternary_chain.clear();
        }
        self.arith_finish_ternary(f, expr)
    }

    fn arith_finish_ternary(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> Result<Reduction, Error> {
        if self.arith_is_syntax_error(expr) {
            if !f.assign_chain.is_empty() {
                let (s, e) = f.last_assign_op;
                self.arith_patch_err_tok_slice(expr, f.src.sub(s, e))?;
                f.assign_chain.clear();
            }
            return self.arith_finish_assign(f, expr);
        }
        skip_ws(self.slice(f.src), &mut f.at);
        if let Some((op, len)) = peek_assign_op(&self.slice(f.src)[f.at..]) {
            let target = self.ast.arith_nodes[expr.0 as usize];
            let (var, subscript, string_key) = match target {
                ArithExpr::Var { name, has_dollar: false } => (name, None, None),
                ArithExpr::ArrayElement { array, index, string_key } => (array, index, string_key),
                _ => {
                    let rest = f.src.sub(f.at, f.src.len());
                    let err = self.arith_syntax_error_slice(
                        b"attempted assignment to non-variable",
                        rest,
                    )?;
                    f.assign_chain.clear();
                    return self.arith_finish_assign(f, err);
                }
            };
            self.step(f.err_pos)?;
            f.last_assign_op = (f.at, f.at + len);
            f.at += len;
            f.assign_chain.try_push((op, var, subscript, string_key))?;
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }
        if !f.assign_chain.is_empty() {
            for &(op, var, subscript, string_key) in f.assign_chain.iter().rev() {
                expr = self.ast.push_arith(ArithExpr::Assign {
                    op,
                    var,
                    subscript,
                    string_key,
                    value: expr,
                })?;
            }
            f.assign_chain.clear();
        }
        self.arith_finish_assign(f, expr)
    }

    fn arith_finish_assign(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> Result<Reduction, Error> {
        if self.arith_is_syntax_error(expr) {
            if f.comma_left.is_some() {
                self.arith_patch_err_tok(expr, b",")?;
            }
            return self.arith_finish_frame(f, expr);
        }
        if let Some(left) = f.comma_left.take() {
            expr = self.ast.push_arith(ArithExpr::Binary {
                op: ArithBinOp::Comma,
                left,
                right: expr,
            })?;
        }
        skip_ws(self.slice(f.src), &mut f.at);
        if self.slice(f.src).get(f.at) == Some(&b',') {
            self.step(f.err_pos)?;
            f.at += 1;
            f.comma_left = Some(expr);
            f.phase = ArithPhase::ParseUnary;
            return Ok(Reduction::Continue);
        }
        self.arith_finish_frame(f, expr)
    }

    fn arith_finish_frame(
        &mut self,
        f: &mut ArithExprFrame,
        mut expr: ArithId,
    ) -> Result<Reduction, Error> {
        if f.mode == ArithMode::Root {
            skip_ws(self.slice(f.src), &mut f.at);
            if f.at < f.src.len() {
                let rest = f.src.sub(f.at, f.src.len());
                expr = self.arith_syntax_error_slice(b"syntax error in expression", rest)?;
            }
            self.ret = ParseResult::Arith(expr);
        } else {
            self.ret = ParseResult::ArithAt(expr, f.at);
        }
        Ok(Reduction::Done)
    }

    fn arith_scan_backtick(&self, f: &mut ArithExprFrame) -> (SliceRef, OriginInfo) {
        f.at += 1;
        let start = f.at;
        let bytes = self.slice(f.src);
        while f.at < bytes.len() && bytes[f.at] != b'`' {
            if bytes[f.at] == b'\\' && f.at + 1 < bytes.len() {
                f.at += 2;
            } else {
                f.at += 1;
            }
        }
        let end = f.at;
        if f.at < bytes.len() {
            f.at += 1;
        }
        (f.src.sub(start, end), f.origin.sub(start, end))
    }

    #[inline(never)]
    fn arith_parse_single_quote(&mut self, f: &mut ArithExprFrame) -> Result<ArithId, Error> {
        let start = f.at + 1;
        let rel_end = self.slice(f.src)[start..].iter().position(|&c| c == b'\'');
        if let Some(rel_end) = rel_end {
            let val = parse_signed_base10_prefix(&self.slice(f.src)[start..start + rel_end]);
            let content = self.push_slice_bytes(f.src.sub(start, start + rel_end))?;
            f.at = start + rel_end + 1;
            return Ok(self.ast.push_arith(ArithExpr::SingleQuote { content, value: val })?);
        }
        let rest = f.src.sub(f.at, f.src.len());
        self.arith_syntax_error_slice(b"unclosed single quote", rest)
    }

    #[inline(never)]
    fn arith_parse_dollar_leaf(&mut self, f: &mut ArithExprFrame) -> Result<ArithId, Error> {
        f.at += 1; // skip '$'
        match self.slice(f.src).get(f.at).copied() {
            Some(b'{') => {
                let (start, end) = scan_delimited(self.slice(f.src), &mut f.at, b'{', b'}');
                let span = self.push_slice_bytes(f.src.sub(start, end))?;
                Ok(self.ast.push_arith(ArithExpr::BracedExp(span))?)
            }
            Some(c) if ident_start(c) => {
                let start = f.at;
                let bytes = self.slice(f.src);
                while bytes.get(f.at).is_some_and(|&x| ident_byte(x)) {
                    f.at += 1;
                }
                let name = self.push_slice_bytes(f.src.sub(start, f.at))?;
                Ok(self.ast.push_arith(ArithExpr::Var { name, has_dollar: true })?)
            }
            Some(b'?' | b'$' | b'!' | b'#' | b'@' | b'*' | b'-' | b'0'..=b'9') => {
                let start = f.at;
                f.at += 1;
                let name = self.push_slice_bytes(f.src.sub(start, f.at))?;
                Ok(self.ast.push_arith(ArithExpr::SpecialVar { name })?)
            }
            Some(b'\'') => {
                f.at += 1;
                let mut decoded = KVec::new_in(self.budget);
                let bytes = self.slice(f.src);
                while f.at < bytes.len() && bytes[f.at] != b'\'' {
                    if bytes[f.at] == b'\\' && f.at + 1 < bytes.len() {
                        let esc = match bytes[f.at + 1] {
                            b'n' => b'\n',
                            b't' => b'\t',
                            b'r' => b'\r',
                            other => other,
                        };
                        decoded.try_push(esc)?;
                        f.at += 2;
                    } else {
                        decoded.try_push(bytes[f.at])?;
                        f.at += 1;
                    }
                }
                if f.at < bytes.len() {
                    f.at += 1;
                }
                let val = parse_signed_base10_prefix(&decoded);
                Ok(self.ast.push_arith(ArithExpr::Number(val))?)
            }
            Some(b'"') => {
                f.at += 1;
                let bytes = self.slice(f.src);
                while f.at < bytes.len() && bytes[f.at] != b'"' {
                    if bytes[f.at] == b'\\' && f.at + 1 < bytes.len() {
                        f.at += 2;
                    } else {
                        f.at += 1;
                    }
                }
                if f.at < bytes.len() {
                    f.at += 1;
                }
                Ok(self.ast.push_arith(ArithExpr::Number(0))?)
            }
            _ => self.arith_syntax_error(b"operand expected", b"$"),
        }
    }

    #[inline(never)]
    fn arith_parse_number(&mut self, f: &mut ArithExprFrame) -> Result<ArithId, Error> {
        let start = f.at;
        let bytes = self.slice(f.src);
        while bytes.get(f.at).is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'_') {
            f.at += 1;
        }
        if bytes.get(f.at) == Some(&b'#') {
            let base_end = f.at;
            f.at += 1;
            let digits_start = f.at;
            while bytes
                .get(f.at)
                .is_some_and(|&c| c.is_ascii_alphanumeric() || c == b'@' || c == b'_')
            {
                f.at += 1;
            }
            let base_bytes = &bytes[start..base_end];
            let digits = &bytes[digits_start..f.at];
            let full = f.src.sub(start, f.at);
            if let Some(base) = parse_decimal_u32(base_bytes) {
                if (2..=64).contains(&base) && !digits.is_empty() {
                    return match parse_base_digits(base, digits) {
                        BaseResult::Ok(n) => Ok(self.ast.push_arith(ArithExpr::Number(n))?),
                        BaseResult::InvalidDigit => {
                            self.arith_syntax_error_slice(b"value too great for base", full)
                        }
                    };
                }
                return self.arith_syntax_error_slice(b"invalid arithmetic base", full);
            }
            return self.arith_syntax_error_slice(b"invalid arithmetic base", full);
        }

        let tok_end = f.at;
        let tok_ref = f.src.sub(start, tok_end);

        if bytes.get(f.at) == Some(&b'$') {
            let suffix_start = f.at;
            while bytes
                .get(f.at)
                .is_some_and(|&c| c == b'$' || c == b'{' || c == b'}' || ident_byte(c))
            {
                f.at += 1;
            }
            let prefix = self.push_slice_bytes(tok_ref)?;
            let suffix = self.push_slice_bytes(f.src.sub(suffix_start, f.at))?;
            return Ok(self.ast.push_arith(ArithExpr::DynamicNumber { prefix, suffix })?);
        }

        if bytes.get(f.at) == Some(&b'[') {
            let err_start = f.at;
            let _ = scan_delimited(bytes, &mut f.at, b'[', b']');
            let number = self.push_slice_bytes(tok_ref)?;
            let error_token = self.push_slice_bytes(f.src.sub(err_start, f.at))?;
            return Ok(self.ast.push_arith(ArithExpr::NumberSubscript { number, error_token })?);
        }

        let token = &bytes[start..tok_end];
        if token.len() >= 2 && token[0] == b'0' && matches!(token[1], b'x' | b'X') {
            let digits = &token[2..];
            if digits.is_empty() {
                return self.arith_syntax_error_slice(b"invalid hex constant", tok_ref);
            }
            return match parse_base_digits(16, digits) {
                BaseResult::Ok(n) => Ok(self.ast.push_arith(ArithExpr::Number(n))?),
                BaseResult::InvalidDigit => {
                    self.arith_syntax_error_slice(b"invalid hex constant", tok_ref)
                }
            };
        }

        if token.len() >= 2 && token[0] == b'0' {
            return match parse_base_digits(8, &token[1..]) {
                BaseResult::Ok(n) => Ok(self.ast.push_arith(ArithExpr::Number(n))?),
                BaseResult::InvalidDigit => {
                    self.arith_syntax_error_slice(b"value too great for base", tok_ref)
                }
            };
        }

        match parse_base_digits(10, token) {
            BaseResult::Ok(n) => Ok(self.ast.push_arith(ArithExpr::Number(n))?),
            BaseResult::InvalidDigit => self.arith_syntax_error_slice(b"invalid number", tok_ref),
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
    fn arith_syntax_error(&mut self, msg: &[u8], tok: &[u8]) -> Result<ArithId, Error> {
        let message = self.ast.push_bytes(msg)?;
        let error_token = self.ast.push_bytes(tok)?;
        Ok(self.ast.push_arith(ArithExpr::SyntaxError { message, error_token })?)
    }

    #[cold]
    #[inline(never)]
    fn arith_syntax_error_slice(&mut self, msg: &[u8], tok: SliceRef) -> Result<ArithId, Error> {
        let message = self.ast.push_bytes(msg)?;
        let error_token = self.push_slice_bytes(tok)?;
        Ok(self.ast.push_arith(ArithExpr::SyntaxError { message, error_token })?)
    }

    fn arith_is_syntax_error(&self, id: ArithId) -> bool {
        matches!(self.ast.arith_nodes[id.0 as usize], ArithExpr::SyntaxError { .. })
    }

    #[cold]
    #[inline(never)]
    fn arith_patch_err_tok(&mut self, id: ArithId, tok: &[u8]) -> Result<(), Error> {
        if let ArithExpr::SyntaxError { message, error_token } = self.ast.arith_nodes[id.0 as usize] {
            if error_token.is_empty() && self.ast.bytes(message) == b"operand expected" {
                let sp = self.ast.push_bytes(tok)?;
                self.ast.arith_nodes[id.0 as usize] = ArithExpr::SyntaxError {
                    message,
                    error_token: sp,
                };
            }
        }
        Ok(())
    }

    #[cold]
    #[inline(never)]
    fn arith_patch_err_tok_slice(&mut self, id: ArithId, tok: SliceRef) -> Result<(), Error> {
        if let ArithExpr::SyntaxError { message, error_token } = self.ast.arith_nodes[id.0 as usize] {
            if error_token.is_empty() && self.ast.bytes(message) == b"operand expected" {
                let sp = self.push_slice_bytes(tok)?;
                self.ast.arith_nodes[id.0 as usize] = ArithExpr::SyntaxError {
                    message,
                    error_token: sp,
                };
            }
        }
        Ok(())
    }
}

fn skip_ws(src: &[u8], at: &mut usize) {
    while *at < src.len() {
        match src[*at] {
            b' ' | b'\t' | b'\r' | b'\n' => *at += 1,
            b'\\' if src.get(*at + 1) == Some(&b'\n') => *at += 2,
            _ => break,
        }
    }
}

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
