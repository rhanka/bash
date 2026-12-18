//! AWK scalar values, record state, FS splitting, regex ops, and rule execution.
use super::regex;
use super::{
    pack_u64, push_u64, raw_limit, unpack_u64, AssignOp, BinOp, Expr, Fail, Func, LValue, Pat, Program,
    Res, SigKind, Stmt, UnOp, VAR_ARGC, VAR_ARGV, VAR_ENVIRON, VAR_FILENAME, VAR_FNR, VAR_FS,
    VAR_NF, VAR_NR, VAR_OFMT, VAR_OFS, VAR_ORS, VAR_RLENGTH, VAR_RSTART,
};
use crate::format::{format_awk_printf, AwkArg, FormatLimitKind};
use crate::limits::{Resolved, I_ARRAY_ELEMENTS, I_CALL_DEPTH, I_FILE_DESC, I_INPUT_BYTES, I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{Budget, KBytes, KChunks, KVec, MemError};
use crate::num::{f64_to_js_text, f64_trunc, next_utf8_recovery, parse_f64_prefix, parse_f64_strict};
use crate::regex::{CompiledRegex, MatchError};
use crate::util::{bytes_in, Env};
use core::cmp::Ordering;

pub(crate) trait Runner {
    fn work(&mut self, u: u64) -> Res<()>;
    fn cov(&mut self, feat: &str) -> Res<()>;
    /// Resolves one redirect path to its stable filesystem identity.
    fn norm(&mut self, path: &[u8], out: &mut KBytes) -> Res<()>;
    /// True when the host slice is spent and execution must suspend at the next
    /// statement-machine checkpoint. The default runner never suspends.
    fn poll_yield(&mut self) -> bool { false }
    /// Synchronous metered read for a first file open while a user call is active
    /// (evaluation cannot suspend there): `Ok(Some)` loaded, `Ok(None)` open failed.
    fn read_file_sync(&mut self, _path: &[u8], _max: u64, _cap: u64) -> Result<Option<KChunks>, Fail> { Ok(None) }
    /// Whether a first open may suspend the evaluator for the frame to poll. The native
    /// entry has no frame, so its runner answers false and opens synchronously instead.
    fn suspends(&self) -> bool { true }
}

#[derive(Clone, Copy)]
pub(crate) enum Val {
    Uninit,
    Num(f64),
    Str(u32),
    Lit(u32),
    Rec(u32, u32),
}

fn raw_slice<'a>(pool: &'a [KBytes], rec0: &'a [u8], strs: &'a [KBytes], v: Val) -> Option<&'a [u8]> {
    match v {
        Val::Str(id) => Some(pool[id as usize].as_slice()),
        Val::Lit(id) => Some(strs[id as usize].as_slice()),
        Val::Rec(s, e) => rec0.get(s as usize..e as usize),
        Val::Uninit | Val::Num(_) => None,
    }
}

fn val_num_slice<'a>(n: f64, budget: &Budget, buf: &'a mut KBytes) -> Res<&'a [u8]> {
    let s = f64_to_js_text(n, budget).map_err(Fail::Mem)?;
    buf.clear(); buf.try_extend_from_slice(s.as_bytes()).map_err(Fail::Mem)?;
    Ok(buf.as_slice())
}

fn val_slice<'a>(pool: &'a [KBytes], rec0: &'a [u8], strs: &'a [KBytes], budget: &Budget, v: Val, buf: &'a mut KBytes) -> Res<&'a [u8]> {
    if let Some(s) = raw_slice(pool, rec0, strs, v) { return Ok(s); }
    match v {
        Val::Uninit => Ok(b""),
        Val::Num(n) => val_num_slice(n, budget, buf),
        _ => Ok(b""),
    }
}

fn to_num(st: &State, prog: &Program, v: Val) -> f64 {
    match v {
        Val::Uninit => 0.0,
        Val::Num(n) => n,
        _ => raw_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), v).and_then(parse_f64_prefix).unwrap_or(0.0),
    }
}

fn is_truthy(st: &State, prog: &Program, v: Val) -> bool {
    match v {
        Val::Uninit => false,
        Val::Num(n) => n != 0.0,
        _ => raw_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), v).is_some_and(|s| !s.is_empty() && s != b"0"),
    }
}

fn is_js_space(cp: u32) -> bool {
    matches!(cp, 0x09..=0x0d | 0x20 | 0xa0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff)
}

fn is_numeric_text(s: &[u8]) -> bool {
    let mut i = 0;
    while i < s.len() {
        let (cp, len) = next_utf8_recovery(&s[i..]);
        if !is_js_space(cp) {
            return parse_f64_strict(s).is_some();
        }
        i += len;
    }
    false
}

fn next_u16(bytes: &[u8], off: &mut usize, pend: &mut Option<u16>) -> Option<u16> {
    if let Some(low) = pend.take() { return Some(low); }
    if *off >= bytes.len() { return None; }
    let (cp, len) = next_utf8_recovery(&bytes[*off..]);
    *off += len;
    if cp <= 0xffff { Some(cp as u16) } else {
        let adj = cp - 0x10000;
        *pend = Some(0xdc00 + ((adj & 0x3ff) as u16));
        Some(0xd800 + ((adj >> 10) as u16))
    }
}

fn cmp_utf16(a: &[u8], b: &[u8]) -> Ordering {
    let (mut ia, mut ib, mut pa, mut pb) = (0, 0, None, None);
    loop {
        match (next_u16(a, &mut ia, &mut pa), next_u16(b, &mut ib, &mut pb)) {
            (Some(ua), Some(ub)) if ua != ub => return ua.cmp(&ub),
            (Some(_), Some(_)) => continue,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (None, None) => return Ordering::Equal,
        }
    }
}

#[inline(never)]
fn cmp_vals(op: BinOp, st: &mut State, prog: &Program, a: Val, b: Val) -> Res<bool> {
    let as_num = |v: Val| match v {
        Val::Num(n) => Some(n),
        _ => raw_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), v)
            .filter(|s| is_numeric_text(s)).map(|s| parse_f64_prefix(s).unwrap_or(0.0)),
    };
    if let (Some(na), Some(nb)) = (as_num(a), as_num(b)) {
        return Ok(match op {
            BinOp::Lt => na < nb, BinOp::Le => na <= nb, BinOp::Eq => na == nb,
            BinOp::Ne => na != nb, BinOp::Ge => na >= nb, _ => na > nb,
        });
    }
    let xa = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), &st.budget, a, &mut st.tmp_a)?;
    let xb = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), &st.budget, b, &mut st.tmp_b)?;
    let ord = cmp_utf16(xa, xb);
    let mask = match op { BinOp::Lt => 1u8, BinOp::Eq => 2, BinOp::Le => 3, BinOp::Gt => 4, BinOp::Ne => 5, _ => 6 };
    let bit = match ord { Ordering::Less => 1u8, Ordering::Equal => 2, Ordering::Greater => 4 };
    Ok((mask & bit) != 0)
}

const LN2_HI: f64 = 0.6931471803691238;
const LN2_LO: f64 = 1.9082149292705877e-10;

fn ln_f64(x: f64) -> f64 {
    let (mut m, mut k) = (x, 0i32);
    if (x.to_bits() >> 52) & 0x7ff == 0 { m *= 1.8014398509481984e16; k -= 54; }
    let bits = m.to_bits();
    k += (((bits >> 52) & 0x7ff) as i32) - 1023;
    let mut m = f64::from_bits((bits & ((1u64 << 52) - 1)) | (1023u64 << 52));
    if m > core::f64::consts::SQRT_2 { m *= 0.5; k += 1; }
    let u = (m - 1.0) / (m + 1.0);
    let u2 = u * u;
    let (mut term, mut sum) = (u, u);
    for d in [3.0, 5.0, 7.0, 9.0, 11.0, 13.0, 15.0, 17.0] { term *= u2; sum += term / d; }
    (k as f64) * LN2_HI + ((k as f64) * LN2_LO + 2.0 * sum)
}

fn exp_f64(x: f64) -> f64 {
    if x > 709.782712893384 { return f64::INFINITY; }
    if x < -745.1332191019412 { return 0.0; }
    let k = f64_trunc(x * core::f64::consts::LOG2_E + if x >= 0.0 { 0.5 } else { -0.5 }) as i32;
    let r = (x - (k as f64) * LN2_HI) - (k as f64) * LN2_LO;
    let (mut term, mut sum) = (1.0, 1.0);
    for d in 1..=12 { term *= r / (d as f64); sum += term; }
    let (sk, tail) = if k < -1022 {
        (k + 54, 5.551115123125783e-17)
    } else if k > 1023 {
        (k - 54, 18014398509481984.0)
    } else {
        (k, 1.0)
    };
    sum * f64::from_bits(((sk + 1023) as u64) << 52) * tail
}

fn pow_f64(base: f64, exp: f64) -> f64 {
    if exp == 0.0 { return 1.0; }
    if base.is_nan() || exp.is_nan() || (base.abs() == 1.0 && exp.is_infinite()) { return f64::NAN; }
    if base == 1.0 { return 1.0; }
    if exp == f64_trunc(exp) && exp.abs() <= (u64::MAX as f64) {
        let (mut n, mut b, mut acc) = (exp.abs() as u64, base, 1.0f64);
        while n > 0 {
            if n & 1 != 0 { acc *= b; }
            n >>= 1;
            if n > 0 { b *= b; }
        }
        return if exp < 0.0 { 1.0 / acc } else { acc };
    }
    if base == 0.0 { return if exp > 0.0 { 0.0 } else { f64::INFINITY }; }
    if base < 0.0 { return if base.is_infinite() && exp > 0.0 { f64::INFINITY } else if base.is_infinite() { 0.0 } else { f64::NAN }; }
    if base.is_infinite() { return if exp > 0.0 { f64::INFINITY } else { 0.0 }; }
    if exp.is_infinite() { return if (base > 1.0) == (exp > 0.0) { f64::INFINITY } else { 0.0 }; }
    exp_f64(exp * ln_f64(base))
}

fn apply_arith(op: BinOp, a: f64, b: f64) -> f64 {
    match op {
        BinOp::Add => a + b, BinOp::Sub => a - b, BinOp::Mul => a * b,
        BinOp::Div => if b == 0.0 { 0.0 } else { a / b },
        BinOp::Mod => if b == 0.0 { 0.0 } else { a % b },
        BinOp::Pow => pow_f64(a, b),
        _ => 0.0,
    }
}

const VIEW_BIT: u32 = 1 << 31;

/// Set in a queued write offset: the write appends instead of truncating.
pub(crate) const WQ_APPEND: u32 = 1 << 31;

#[derive(Clone, Copy)]
enum Task {
    Eval(u32), Unary(UnOp), BinaryRhs(BinOp, u32), BinaryApply(BinOp),
    MatchLit(BinOp, u32), ToBool, FieldRead, ArrRead(u32),
    InKey(u32), InTuple(u32, u16), TupleKeep(u16), TernaryBranch(u32, u32),
    AssignVar(AssignOp, u32), AssignFieldRhs(AssignOp, u32), AssignFieldVal(AssignOp),
    AssignArrRhs(AssignOp, u32, u32), AssignArrApply(AssignOp, u32),
    IncField(bool, bool), IncArr(u32, bool, bool),
    Call(u32, u32, u16),
    GetlineSrc(u32, bool),
    GetlineResume(u32),
}

#[derive(Clone, Copy)]
struct ArrEnt { aid: u32, key: u32, seq: u32, next: u32, val: Val }
/// One cached explicit-file cursor: normalized path, captured bytes, byte position.
struct Cursor { pipe: bool, norm: KBytes, chunks: KChunks, pos: u64 }
// A suspended function keeps its bindings and control frames in place. Its
// caller resumes at the Call task, with the actual arguments already evaluated.
struct ParkedCall {
    boundary: usize, synth: u32, child: Option<Sig>, skip: bool,
    vals: KVec<Val>, tasks: KVec<Task>, print: KVec<Val>, data: Option<KBytes>,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sig { None, Break, Continue, Return }

/// Outcome of one statement-machine pump: the control stack emptied, or the
/// host slice ended with the stack preserved in `State` for a later resume.
pub(crate) enum RunOut { Done, Yield }

/// Heap control frames for statement execution. Loop, `for-in`, `delete` and
/// record-rule state lives here (never on the native stack), so a pump can
/// suspend at any checkpoint and resume without replaying side effects.
#[derive(Clone, Copy)]
enum Ctrl {
    Slice { start: u32, idx: u16, count: u16 },
    Rules { ri: u32 },
    Loop { body: u32, cond: u32, step: u32, kind: u8, await_body: bool, iters: u64 },
    ForIn { var: u32, arr: u32, body: u32, start: u32, len: u32, pos: u32, phase: u8 },
    Delete { vid: u32, single: bool, bucket: u32, idx: u32, prev: u32 },
}

const COV_NAMES: &str = "expr_stmt\0print\0printf\0if\0while\0do_while\0for\0for_in\0break\0continue\0next\0nextfile\0exit\0return\0delete\0block\0number\0string\0regex\0field\0variable\0array_access\0binary\0unary\0ternary\0assignment\0pre_increment\0pre_decrement\0post_increment\0post_decrement\0in\0tuple\0call\0getline";
#[repr(u8)] #[derive(Clone, Copy)]
enum Cov { ExprStmt, Print, Prtf, If, While, DoWhile, For, ForIn, Break, Del = 14, Block, Num, Str, Regex, Field, Var, Arr, Bin, Unary, Tern, Assign, PreInc, PreDec, PostInc, PostDec, In, Tuple, Call, Getline }

#[derive(Clone, Copy)]
pub(crate) struct RunLimits { pub max_iters: u64, pub max_elems: u64, pub max_str: u64, pub max_out: u64, pub max_depth: u64, pub max_fd: u64, pub max_input: u64 }
impl Default for RunLimits { fn default() -> Self { Self { max_iters: u64::MAX, max_elems: u64::MAX, max_str: u64::MAX, max_out: u64::MAX, max_depth: u64::MAX, max_fd: u64::MAX, max_input: u64::MAX } } }
impl RunLimits {
    pub(crate) fn from_limits(lim: &Resolved) -> Self {
        Self {
            max_iters: lim.vals[7], max_elems: lim.vals[I_ARRAY_ELEMENTS], max_str: lim.vals[I_STRING_LENGTH],
            max_out: lim.vals[I_OUTPUT_SIZE], max_depth: lim.vals[I_CALL_DEPTH], max_fd: lim.vals[I_FILE_DESC],
            max_input: lim.vals[I_INPUT_BYTES],
        }
    }
}

pub(crate) struct State {
    budget: Budget,
    pub(crate) vars: KVec<Val>,
    ents: KVec<ArrEnt>,
    arr_buckets: KVec<u32>,
    for_in_keys: KVec<u32>,
    free_head: u32,
    arr_live: u32,
    arr_seq: u32,
    arr_total: u64,
    rec0: KBytes,
    fields: KVec<u64>,
    lit_re: KVec<CompiledRegex>,
    lit_re_idx: KVec<u32>,
    dyn_re: KVec<CompiledRegex>,
    dyn_pat: KBytes,
    dyn_set: bool,
    fs_re: KVec<CompiledRegex>,
    fs_pat: KBytes,
    fs_set: bool,
    range_on: KBytes,
    vals: KVec<Val>,
    tasks: KVec<Task>,
    ctrl: KVec<Ctrl>,
    pub(crate) mid_record: bool,
    pub(crate) blk_ix: usize,
    // In-progress snapshot scratch (collect/sort phases of one for-in). Idle
    // while any for-in body runs, so a nested for-in may reuse it safely.
    snap_scan: u32, snap_gap: u32, snap_si: u32, snap_sj: u32, snap_sv: u64, snap_on: bool,
    print_vals: KVec<Val>,
    str_pool: KVec<KBytes>,
    str_rc: KVec<u32>,
    str_free: KVec<u32>,
    tmp_spans: KVec<u64>,
    tmp_rec: KBytes,
    tmp_a: KBytes,
    tmp_b: KBytes,
    pub(crate) out: KBytes,
    pub(crate) err_msg: KBytes,
    pub(crate) err_code: i32,
    pub(crate) next_rec: bool,
    pub(crate) next_file: bool,
    pub(crate) exiting: bool,
    pub(crate) exit_code: i32,
    loop_sig: Sig,
    limits: RunLimits,
    recs: u64,
    alias: KVec<u64>,
    call_vals: KVec<Val>,
    ret: Val,
    depth: u32,
    synth_next: u32,
    pub(crate) targets: KVec<KBytes>,
    pub(crate) wq: KVec<u64>,
    pub(crate) wbuf: KBytes,
    main_src: KChunks,
    main_pos: u64,
    main_on: bool,
    gl_raw: KBytes,
    cursors: KVec<Cursor>,
    pub(crate) gl_norm: KBytes,
    pub(crate) gl_pipe: bool,
    pub(crate) open_failed: bool,
    pub(crate) rem_input: u64,
    pub(crate) pend_open: bool,
    eval_suspended: bool,
    cov_skip_stmt: bool,
    pump_child: Option<Sig>,
    redirect_data: Option<KBytes>,
    parked: KVec<ParkedCall>,
}

fn cached_regex<'a>(
    re_slot: &'a mut KVec<CompiledRegex>,
    pat_slot: &mut KBytes,
    set: &mut bool,
    pat: &[u8],
    budget: &Budget,
) -> Res<Option<&'a mut CompiledRegex>> {
    if !*set || pat_slot.as_slice() != pat {
        re_slot.clear();
        pat_slot.clear();
        pat_slot.try_extend_from_slice(pat).map_err(Fail::Mem)?;
        *set = true;
        if let Some(re) = regex::compile_awk(pat, budget)? {
            re_slot.try_push(re).map_err(Fail::Mem)?;
        }
    }
    Ok(re_slot.get_mut(0))
}

#[inline(never)]
fn field_limit(max_e: u64, budget: &Budget) -> Fail {
    raw_limit(budget, b"awk: field element", max_e, false, "maxArrayElements")
}

fn push_span(fields: &mut KVec<u64>, a: usize, b: usize, max_e: u64, budget: &Budget) -> Res<()> {
    if (fields.len() as u64) >= max_e { return Err(field_limit(max_e, budget)); }
    fields.try_push(pack_u64(a as u32, b as u32)).map_err(Fail::Mem)
}

fn push_out(out: &mut KBytes, s: &[u8], max_out: u64) -> Res<()> {
    if (out.len() as u64).saturating_add(s.len() as u64) > max_out { return Err(Fail::Output); }
    out.try_extend_from_slice(s).map_err(Fail::Mem)
}

fn check_str(len: usize, max_str: u64, budget: &Budget) -> Res<()> {
    if (len as u64) > max_str {
        return Err(raw_limit(budget, b"awk: awk: string concatenation size", max_str, true, "maxStringLength"));
    }
    Ok(())
}

/// The float-precision row ends in `digits`, so it does not fit the shared `bytes` builder.
fn float_precision_limit(budget: &Budget, limit: &'static str) -> Fail {
    match bytes_in(b"awk: printf floating-point precision limit exceeded (100 digits)", budget) {
        Ok(text) => Fail::RawLimit { text, limit },
        Err(m) => Fail::Mem(m),
    }
}

/// `awk: awk: <what><tail>(<cap>)`: the shared builder for the caps that phrase the
/// exceeded bound as a `maximum` instead of a `limit`.
#[inline(never)]
fn max_phrase(budget: &Budget, what: &[u8], tail: &[u8], cap: u64, limit: &'static str) -> Fail {
    let (mut text, mut buf) = (KBytes::new_in(budget), [0u8; 20]);
    let num = super::super::support::fmt_u64(cap, &mut buf);
    for s in [b"awk: awk: ".as_slice(), what, tail, b"(", num, b")"] {
        if let Err(m) = text.try_extend_from_slice(s) { return Fail::Mem(m); }
    }
    Fail::RawLimit { text, limit }
}

#[inline(never)]
fn loop_limit(budget: &Budget, kind: &[u8], cap: u64) -> Fail {
    max_phrase(budget, kind, b" loop exceeded maximum iterations ", cap, "maxAwkIterations")
}

#[inline(never)]
fn recursion_limit(budget: &Budget, cap: u64) -> Fail {
    max_phrase(budget, b"recursion depth exceeded maximum", b" ", cap, "maxCallDepth")
}

fn f64_floor_i32(n: f64) -> i32 {
    if n.is_nan() { return 0; }
    let t = f64_trunc(n); let f = if n < t { t - 1.0 } else { t };
    if f >= i32::MAX as f64 { i32::MAX } else if f <= i32::MIN as f64 { i32::MIN } else { f as i32 }
}

#[inline(never)]
pub(crate) fn rel_bytes(b: &mut KBytes) { b.clear(); b.shrink_to_fit(); }


impl State {
    #[inline(never)]
    pub(crate) fn idle(budget: &Budget) -> Self {
        Self {
            budget: budget.clone(), vars: KVec::new_in(budget),
            ents: KVec::new_in(budget), arr_buckets: KVec::new_in(budget),
            for_in_keys: KVec::new_in(budget), free_head: u32::MAX, arr_live: 0, arr_seq: 0, arr_total: 0,
            rec0: KBytes::new_in(budget), fields: KVec::new_in(budget),
            lit_re: KVec::new_in(budget), lit_re_idx: KVec::new_in(budget), dyn_re: KVec::new_in(budget),
            dyn_pat: KBytes::new_in(budget), dyn_set: false, fs_re: KVec::new_in(budget),
            fs_pat: KBytes::new_in(budget), fs_set: false, range_on: KBytes::new_in(budget),
            vals: KVec::new_in(budget), tasks: KVec::new_in(budget), ctrl: KVec::new_in(budget), mid_record: false, blk_ix: 0,
            snap_scan: 0, snap_gap: 0, snap_si: 0, snap_sj: 0, snap_sv: 0, snap_on: false,
            print_vals: KVec::new_in(budget),
            str_pool: KVec::new_in(budget), str_rc: KVec::new_in(budget), str_free: KVec::new_in(budget),
            tmp_spans: KVec::new_in(budget), tmp_rec: KBytes::new_in(budget), tmp_a: KBytes::new_in(budget),
            tmp_b: KBytes::new_in(budget), out: KBytes::new_in(budget), err_msg: KBytes::new_in(budget),
            err_code: 0, next_rec: false, next_file: false, exiting: false, exit_code: 0, loop_sig: Sig::None,
            limits: RunLimits::default(), recs: 0,
            alias: KVec::new_in(budget), call_vals: KVec::new_in(budget),
            ret: Val::Uninit, depth: 0, synth_next: SYNTH_AID, targets: KVec::new_in(budget),
            wq: KVec::new_in(budget), wbuf: KBytes::new_in(budget),
            main_src: KChunks::new_in(budget), main_pos: 0, main_on: false, gl_raw: KBytes::new_in(budget),
            cursors: KVec::new_in(budget), gl_norm: KBytes::new_in(budget), gl_pipe: false, open_failed: false, rem_input: u64::MAX,
            pend_open: false, eval_suspended: false, cov_skip_stmt: false, pump_child: None,
            redirect_data: None, parked: KVec::new_in(budget),
        }
    }
    pub(crate) fn release(&mut self) {
        self.vars.clear(); self.vars.shrink_to_fit();
        for v in [&mut self.arr_buckets, &mut self.for_in_keys, &mut self.lit_re_idx, &mut self.str_rc, &mut self.str_free] {
            v.clear(); v.shrink_to_fit();
        }
        self.ents.clear(); self.ents.shrink_to_fit();
        self.fields.clear(); self.fields.shrink_to_fit(); self.lit_re.clear(); self.lit_re.shrink_to_fit();
        self.dyn_re.clear(); self.dyn_re.shrink_to_fit(); self.fs_re.clear(); self.fs_re.shrink_to_fit();
        self.vals.clear(); self.vals.shrink_to_fit(); self.tasks.clear(); self.tasks.shrink_to_fit();
        self.ctrl.clear(); self.ctrl.shrink_to_fit(); self.mid_record = false;
        self.print_vals.clear(); self.print_vals.shrink_to_fit();
        self.pend_open = false; self.eval_suspended = false; self.pump_child = None; self.redirect_data = None;
        while let Some(mut s) = self.str_pool.pop() { rel_bytes(&mut s); core::mem::forget(s); }
        self.str_pool.shrink_to_fit();
        self.tmp_spans.clear(); self.tmp_spans.shrink_to_fit();
        self.alias.clear(); self.alias.shrink_to_fit();
        self.call_vals.clear(); self.call_vals.shrink_to_fit();
        self.wq.clear(); self.wq.shrink_to_fit();
        while let Some(mut t) = self.targets.pop() { rel_bytes(&mut t); core::mem::forget(t); }
        self.targets.shrink_to_fit();
        self.parked.clear(); self.parked.shrink_to_fit();
        self.main_src.clear(); self.main_on = false; self.main_pos = 0;
        self.clear_cursors();
        for b in [&mut self.rec0, &mut self.dyn_pat, &mut self.fs_pat, &mut self.range_on, &mut self.tmp_rec, &mut self.tmp_a, &mut self.tmp_b, &mut self.out, &mut self.err_msg, &mut self.wbuf, &mut self.gl_raw, &mut self.gl_norm] {
            rel_bytes(b);
        }
    }
    fn alloc_slot(&mut self, bytes: &[u8]) -> Res<u32> {
        let id = if let Some(ix) = self.str_free.pop() { ix } else {
            let ix = u32::try_from(self.str_pool.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
            self.str_pool.try_push(KBytes::new_in(&self.budget)).map_err(Fail::Mem)?;
            self.str_rc.try_push(0).map_err(Fail::Mem)?;
            ix
        };
        let slot = &mut self.str_pool[id as usize];
        slot.clear(); slot.try_extend_from_slice(bytes).map_err(Fail::Mem)?;
        self.str_rc[id as usize] = 1;
        Ok(id)
    }
    #[inline(never)]
    fn free_slot(&mut self, id: u32) {
        let rc = &mut self.str_rc[id as usize];
        if *rc > 1 { *rc -= 1; } else if *rc == 1 { *rc = 0; self.str_pool[id as usize].clear(); let _ = self.str_free.try_push(id); }
    }
    #[inline(never)]
    pub(crate) fn init(&mut self, prog: &Program, args: &[KBytes], env: &Env, limits: RunLimits) -> Res<()> {
        self.limits = limits; self.recs = 0; self.err_code = 0; self.out.clear(); self.err_msg.clear();
        self.ctrl.clear(); self.mid_record = false; self.blk_ix = 0;
        self.next_rec = false; self.next_file = false; self.exiting = false; self.exit_code = 0; self.loop_sig = Sig::None;
        self.vars.clear(); self.ents.clear(); self.arr_buckets.clear(); self.for_in_keys.clear();
        self.free_head = u32::MAX; self.arr_live = 0; self.arr_seq = 0; self.arr_total = 0;
        self.lit_re_idx.clear(); self.range_on.clear(); self.str_free.clear();
        self.alias.clear(); self.call_vals.clear(); self.ret = Val::Uninit; self.depth = 0; self.synth_next = SYNTH_AID;
        for t in self.targets.as_mut_slice() { t.clear(); }
        self.targets.clear(); self.wq.clear(); self.wbuf.clear();
        self.main_src.clear(); self.main_pos = 0; self.main_on = false; self.gl_raw.clear();
        self.parked.clear(); self.clear_cursors(); self.gl_norm.clear(); self.open_failed = false; self.rem_input = limits.max_input;
        self.pend_open = false; self.eval_suspended = false; self.cov_skip_stmt = false; self.pump_child = None;
        self.redirect_data = None;
        for ix in 0..self.str_rc.len() { self.str_rc[ix] = 0; self.str_pool[ix].clear(); let _ = self.str_free.try_push(ix as u32); }
        let init_strs: [&[u8]; 5] = [b" ", b"\n", b"%.6g", b" ", b"\x1c"];
        for i in 0..prog.var_count as usize {
            let v = match i {
                0..=4 => Val::Str(self.alloc_slot(init_strs[i])?),
                VAR_RSTART | VAR_NR | VAR_FNR | VAR_NF => Val::Num(0.0),
                VAR_RLENGTH => Val::Num(-1.0),
                VAR_ARGC => Val::Num((args.len() + 1) as f64),
                VAR_FILENAME => Val::Str(self.alloc_slot(b"")?),
                _ => Val::Uninit,
            };
            self.vars.try_push(v).map_err(Fail::Mem)?;
        }
        let mut nbuf = [0u8; 20];
        for ix in 0..=args.len() {
            let v = if ix == 0 { b"awk".as_slice() } else { args[ix - 1].as_slice() };
            self.arr_insert_raw(VAR_ARGV as u32 | VIEW_BIT, super::super::support::fmt_u64(ix as u64, &mut nbuf), v)?;
        }
        for (name, entry) in env.iter() { self.arr_insert_raw(VAR_ENVIRON as u32 | VIEW_BIT, name.bytes(), entry.value.as_slice())?; }
        for _ in 0..prog.regexes.len() { self.lit_re_idx.try_push(u32::MAX).map_err(Fail::Mem)?; }
        for _ in 0..prog.rules.len() { self.range_on.try_push(0).map_err(Fail::Mem)?; }
        Ok(())
    }
    #[inline(never)]
    fn retain_val(&mut self, v: Val) -> Res<Val> {
        match v {
            Val::Str(id) => { self.str_rc[id as usize] += 1; Ok(v) }
            Val::Rec(s, e) => {
                let id = self.alloc_slot(b"")?;
                if let Err(err) = self.str_pool[id as usize].try_extend_from_slice(self.rec0.as_slice().get(s as usize..e as usize).unwrap_or_default()) {
                    self.free_slot(id);
                    return Err(Fail::Mem(err));
                }
                Ok(Val::Str(id))
            }
            _ => Ok(v),
        }
    }
    fn drop_val(&mut self, v: Val) { if let Val::Str(id) = v { self.free_slot(id); } }
    fn set_ret(&mut self, v: Val) {
        let old = core::mem::replace(&mut self.ret, v);
        self.drop_val(old);
    }
    // Pin one caller-owned value only when it is a record span. Every other value is
    // already owned once and dropped once by its consumer, so retaining it would leak
    // one pooled-string reference per operation.
    fn pin_one(&mut self, v: Val) -> Res<Val> {
        if matches!(v, Val::Rec(_, _)) { self.retain_val(v) } else { Ok(v) }
    }
    fn pin_recs(&mut self, vals: &mut [Val]) -> Res<()> {
        for v in vals { *v = self.pin_one(*v)?; }
        Ok(())
    }
    pub(crate) fn set_var_bytes(&mut self, vid: usize, bytes: &[u8]) -> Res<()> {
        while self.vars.len() <= vid { self.vars.try_push(Val::Uninit).map_err(Fail::Mem)?; }
        let old = self.vars[vid]; self.vars[vid] = Val::Str(self.alloc_slot(bytes)?); self.drop_val(old); Ok(())
    }
    pub(crate) fn set_filename(&mut self, name: &[u8]) -> Res<()> {
        self.set_var_bytes(VAR_FILENAME, name)?;
        let old = self.vars[VAR_FNR]; self.vars[VAR_FNR] = Val::Num(0.0); self.drop_val(old);
        Ok(())
    }
    fn set_oob_err(&mut self) -> Res<()> {
        let (mut count, mut i, s) = (1u64, 0usize, self.rec0.as_slice());
        while i < s.len() { let (cp, len) = next_utf8_recovery(&s[i..]); count += if cp > 0xffff { 2 } else { 1 }; i += len; }
        self.err_msg.clear();
        self.err_msg.try_extend_from_slice(b"awk: start index out of bounds: ").map_err(Fail::Mem)?;
        push_u64(&mut self.err_msg, count)?;
        self.err_msg.try_push(b'\n').map_err(Fail::Mem)?;
        self.err_code = 2;
        Ok(())
    }
    fn split_fields(&mut self, prog: &Program, work: &mut dyn FnMut(u64) -> Res<()>) -> Res<()> {
        self.fields.clear();
        let (b, max_e) = (self.budget.clone(), self.limits.max_elems);
        if !self.rec0.is_empty() {
            let fs = val_slice(self.str_pool.as_slice(), self.rec0.as_slice(), prog.strs.as_slice(), &b, self.vars[VAR_FS], &mut self.tmp_a)?;
            if fs.is_empty() { return self.set_oob_err(); }
            if fs == b" " {
                let (s, mut i, mut in_w, mut start) = (self.rec0.as_slice(), 0usize, false, 0usize);
                while i < s.len() {
                    let (cp, len) = if s[i] < 0x80 { (s[i] as u32, 1) } else { next_utf8_recovery(&s[i..]) };
                    if is_js_space(cp) {
                        if in_w { push_span(&mut self.fields, start, i, max_e, &b)?; in_w = false; }
                    } else if !in_w { start = i; in_w = true; }
                    i += len;
                }
                if in_w { push_span(&mut self.fields, start, s.len(), max_e, &b)?; }
            } else if let Some(re) = cached_regex(&mut self.fs_re, &mut self.fs_pat, &mut self.fs_set, fs, &b)? {
                let (mut last_end, mut search_at, mut werr) = (0usize, 0usize, None);
                let mut fwork = |u| match work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
                loop {
                    let hay = self.rec0.as_slice();
                    if search_at > hay.len() { return self.set_oob_err(); }
                    match re.find_at(hay, search_at, &b, &mut fwork) {
                        Err(e) => return Err(werr.unwrap_or_else(|| match e { MatchError::Mem(m) => Fail::Mem(m), _ => Fail::Work })),
                        Ok(None) => { push_span(&mut self.fields, last_end, hay.len(), max_e, &b)?; break; }
                        Ok(Some(sp)) => {
                            search_at = if sp.end > sp.start { sp.end }
                                else if sp.end == hay.len() { hay.len() + 1 }
                                else { sp.end + next_utf8_recovery(&hay[sp.end..]).1 };
                            push_span(&mut self.fields, last_end, sp.start, max_e, &b)?;
                            last_end = sp.end;
                        }
                    }
                }
            } else {
                let mut start = 0usize;
                while let Some(pos) = self.rec0.as_slice()[start..].windows(fs.len()).position(|w| w == fs) {
                    push_span(&mut self.fields, start, start + pos, max_e, &b)?;
                    start += pos + fs.len();
                }
                push_span(&mut self.fields, start, self.rec0.len(), max_e, &b)?;
            }
        }
        let old = self.vars[VAR_NF]; self.vars[VAR_NF] = Val::Num(self.fields.len() as f64); self.drop_val(old);
        Ok(())
    }
    fn rebuild_fields(&mut self, prog: &Program, new_len: usize, replace_idx: Option<usize>) -> Res<()> {
        let ofs = val_slice(self.str_pool.as_slice(), self.rec0.as_slice(), prog.strs.as_slice(), &self.budget, self.vars[VAR_OFS], &mut self.tmp_b)?;
        self.tmp_rec.clear(); self.tmp_spans.clear();
        for k in 0..new_len {
            if k > 0 { self.tmp_rec.try_extend_from_slice(ofs).map_err(Fail::Mem)?; }
            let s = u32::try_from(self.tmp_rec.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
            match replace_idx {
                Some(idx) if k == idx => self.tmp_rec.try_extend_from_slice(self.tmp_a.as_slice()).map_err(Fail::Mem)?,
                _ => if let Some(&p) = self.fields.get(k) {
                    let (fs, fe) = unpack_u64(p);
                    self.tmp_rec.try_extend_from_slice(&self.rec0.as_slice()[fs as usize..fe as usize]).map_err(Fail::Mem)?;
                }
            }
            let e = u32::try_from(self.tmp_rec.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
            self.tmp_spans.try_push(pack_u64(s, e)).map_err(Fail::Mem)?;
        }
        core::mem::swap(&mut self.rec0, &mut self.tmp_rec);
        core::mem::swap(&mut self.fields, &mut self.tmp_spans);
        Ok(())
    }
    fn read_field(&self, idx: f64) -> Val {
        let t = f64_trunc(idx);
        if t.is_nan() || t < 0.0 { return Val::Uninit; }
        if t == 0.0 { return Val::Rec(0, self.rec0.len() as u32); }
        if t > (usize::MAX as f64) { return Val::Uninit; }
        match self.fields.get((t as usize) - 1) { Some(&p) => { let (s, e) = unpack_u64(p); Val::Rec(s, e) } None => Val::Uninit }
    }
    fn write_field(&mut self, prog: &Program, idx: f64, val: Val, work: &mut dyn FnMut(u64) -> Res<()>) -> Res<()> {
        let t = f64_trunc(idx);
        if t.is_nan() || t < 0.0 { return Ok(()); }
        self.tmp_a.clear();
        if let Some(xs) = raw_slice(self.str_pool.as_slice(), self.rec0.as_slice(), prog.strs.as_slice(), val) {
            self.tmp_a.try_extend_from_slice(xs).map_err(Fail::Mem)?;
        } else {
            let _ = val_slice(self.str_pool.as_slice(), self.rec0.as_slice(), prog.strs.as_slice(), &self.budget, val, &mut self.tmp_a)?;
        }
        if t == 0.0 {
            core::mem::swap(&mut self.rec0, &mut self.tmp_a);
            return self.split_fields(prog, work);
        }
        if t > (usize::MAX as f64) { return Err(Fail::Mem(MemError::Overflow)); }
        let (n, new_len) = (t as usize, (t as usize).max(self.fields.len()));
        if (new_len as u64) > self.limits.max_elems { return Err(field_limit(self.limits.max_elems, &self.budget)); }
        self.rebuild_fields(prog, new_len, Some(n - 1))?;
        let old = self.vars[VAR_NF]; self.vars[VAR_NF] = Val::Num(self.fields.len() as f64); self.drop_val(old);
        Ok(())
    }
    fn write_var(&mut self, prog: &Program, vid: usize, val: Val) -> Res<()> {
        if vid != VAR_NF {
            let kept = self.retain_val(val)?;
            let old = self.vars[vid]; self.vars[vid] = kept; self.drop_val(old); return Ok(());
        }
        let t = f64_trunc(to_num(self, prog, val));
        let t = if t.is_nan() { 0.0 } else { t };
        let (keep, nf_out) = if t < 0.0 {
            let drop_n = if -t >= self.fields.len() as f64 { self.fields.len() } else { (-t) as usize };
            (self.fields.len() - drop_n, t)
        } else {
            if t > (usize::MAX as f64) { return Err(Fail::Mem(MemError::Overflow)); }
            (t as usize, (t as usize) as f64)
        };
        if (keep as u64) > self.limits.max_elems { return Err(field_limit(self.limits.max_elems, &self.budget)); }
        self.rebuild_fields(prog, keep, None)?;
        let old = self.vars[VAR_NF]; self.vars[VAR_NF] = Val::Num(nf_out); self.drop_val(old);
        Ok(())
    }
    fn arr_hash(aid: u32, key: &[u8]) -> u32 {
        key.iter().fold(2166136261u32 ^ aid.wrapping_mul(16777619), |h, &b| (h ^ u32::from(b)).wrapping_mul(16777619))
    }
    #[inline(never)]
    fn arr_find(&self, aid: u32, key: &[u8]) -> Option<usize> {
        if self.arr_buckets.is_empty() { return None; }
        let mut idx = self.arr_buckets[Self::arr_hash(aid, key) as usize & (self.arr_buckets.len() - 1)];
        while idx != u32::MAX {
            let e = self.ents[idx as usize];
            if e.aid == aid && self.str_pool[e.key as usize].as_slice() == key { return Some(idx as usize); }
            idx = e.next;
        }
        None
    }
    #[inline(never)]
    fn arr_rehash(&mut self, new_cap: usize) -> Res<()> {
        self.arr_buckets.clear();
        for _ in 0..new_cap { self.arr_buckets.try_push(u32::MAX).map_err(Fail::Mem)?; }
        for i in 0..self.ents.len() {
            let aid = self.ents[i].aid;
            if aid == u32::MAX { continue; }
            let b = Self::arr_hash(aid, self.str_pool[self.ents[i].key as usize].as_slice()) as usize & (new_cap - 1);
            self.ents[i].next = self.arr_buckets[b]; self.arr_buckets[b] = i as u32;
        }
        Ok(())
    }
    #[inline(never)]
    fn arr_put(&mut self, aid: u32, key: &[u8], val: Val, counted: bool) -> Res<()> {
        if let Some(i) = self.arr_find(aid, key) {
            let (kept, old) = (self.retain_val(val)?, self.ents[i].val); self.ents[i].val = kept; self.drop_val(old); return Ok(());
        }
        if counted && self.arr_total >= self.limits.max_elems { return Err(raw_limit(&self.budget, b"awk: array element", self.limits.max_elems, false, "maxArrayElements")); }
        if (self.arr_live as usize) * 2 >= self.arr_buckets.len() { self.arr_rehash((self.arr_buckets.len() * 2).max(32))?; }
        let kept = self.retain_val(val)?;
        let kid = match self.alloc_slot(key) { Ok(k) => k, Err(e) => { self.drop_val(kept); return Err(e); } };
        let seq = self.arr_seq; self.arr_seq = seq.checked_add(1).ok_or(Fail::Mem(MemError::Overflow))?;
        let ent = ArrEnt { aid, key: kid, seq, next: u32::MAX, val: kept };
        let idx = if self.free_head != u32::MAX {
            let i = self.free_head; self.free_head = self.ents[i as usize].next; self.ents[i as usize] = ent; i
        } else {
            let i = u32::try_from(self.ents.len()).map_err(|_| Fail::Mem(MemError::Overflow))?; self.ents.try_push(ent).map_err(Fail::Mem)?; i
        };
        let b = Self::arr_hash(aid, key) as usize & (self.arr_buckets.len() - 1);
        self.ents[idx as usize].next = self.arr_buckets[b]; self.arr_buckets[b] = idx;
        self.arr_live += 1; if counted { self.arr_total += 1; }
        Ok(())
    }
    fn arr_insert_raw(&mut self, aid: u32, key: &[u8], val: &[u8]) -> Res<()> {
        let sid = self.alloc_slot(val)?; let r = self.arr_put(aid, key, Val::Str(sid), false); self.drop_val(Val::Str(sid)); r
    }
    fn view_aid(vid: u32) -> u32 { if vid == VAR_ARGV as u32 || vid == VAR_ENVIRON as u32 { vid | VIEW_BIT } else { vid } }
    /// The array identity a name currently stands for: an array formal aliases its
    /// caller's array, every other name is its own array.
    fn aid(&self, vid: u32) -> u32 {
        for i in (0..self.alias.len()).rev() {
            let (f, a) = unpack_u64(self.alias[i]);
            if f == vid { return a; }
        }
        vid
    }
    #[inline(never)]
    fn arr_get_tmp(&mut self, vid: u32) -> Res<Val> { match self.arr_find(Self::view_aid(self.aid(vid)), self.tmp_rec.as_slice()) { Some(i) => self.retain_val(self.ents[i].val), None => Ok(Val::Uninit) } }
    fn arr_has(&self, vid: u32, key: &[u8]) -> bool { self.arr_find(Self::view_aid(self.aid(vid)), key).is_some() }
    fn arr_set_tmp(&mut self, vid: u32, val: Val) -> Res<()> {
        let key = core::mem::replace(&mut self.tmp_rec, KBytes::new_in(&self.budget));
        let r = self.arr_put(self.aid(vid), key.as_slice(), val, true); self.tmp_rec = key; r
    }
    #[inline(never)]
    fn arr_del(&mut self, vid: u32, single: bool) {
        let vid = self.aid(vid);
        if self.arr_live == 0 || self.arr_buckets.is_empty() { return; }
        let (b0, b1) = if single { let b = Self::arr_hash(vid, self.tmp_rec.as_slice()) as usize & (self.arr_buckets.len() - 1); (b, b + 1) } else { (0, self.arr_buckets.len()) };
        for b in b0..b1 {
            let (mut prev, mut idx) = (None::<usize>, self.arr_buckets[b]);
            while idx != u32::MAX {
                let (i, e) = (idx as usize, self.ents[idx as usize]);
                if e.aid == vid && (!single || self.str_pool[e.key as usize].as_slice() == self.tmp_rec.as_slice()) {
                    match prev { Some(p) => self.ents[p].next = e.next, None => self.arr_buckets[b] = e.next }
                    self.free_slot(e.key); self.drop_val(e.val);
                    self.ents[i] = ArrEnt { aid: u32::MAX, key: 0, seq: 0, next: self.free_head, val: Val::Uninit };
                    self.free_head = idx; self.arr_live -= 1; self.arr_total -= 1; if single { return; }
                } else { prev = Some(i); }
                idx = e.next;
            }
        }
    }
    fn canonical_u32(s: &[u8]) -> Option<u32> {
        if s == b"0" { return Some(0); }
        if s.is_empty() || s[0] < b'1' || s[0] > b'9' || s.len() > 10 { return None; }
        let mut n = 0u64; for &b in s { if !b.is_ascii_digit() { return None; } n = n * 10 + u64::from(b - b'0'); }
        (n < u64::from(u32::MAX)).then_some(n as u32)
    }
    fn pop_for_in(&mut self, start: usize, len: usize) { for i in start..start + len { self.free_slot(self.for_in_keys[i]); } self.for_in_keys.truncate(start); }
    /// Installs one main source: strips a leading BOM and marks the cursor current.
    pub(crate) fn set_main_source(&mut self, mut chunks: KChunks) {
        strip_bom_chunks(&mut chunks);
        self.main_src = chunks; self.main_pos = 0; self.main_on = true;
    }
    /// Pulls the next raw LF record of the current main source into `out`.
    pub(crate) fn main_next(&mut self, out: &mut KBytes, runner: &mut dyn Runner) -> Res<bool> {
        if !self.main_on { return Ok(false); }
        next_line(&self.main_src, &mut self.main_pos, out, runner)
    }
    #[inline(never)]
    fn do_main_getline(&mut self, dest: u32, prog: &Program, runner: &mut dyn Runner, vals: &mut KVec<Val>) -> Res<f64> {
        if !self.main_on { return Ok(-1.0); }
        if !next_line(&self.main_src, &mut self.main_pos, &mut self.gl_raw, runner)? { return Ok(0.0); }
        self.apply_getline_record(dest, prog, runner, vals, true)
    }
    #[inline(never)]
    fn clear_cursors(&mut self) {
        while let Some(mut c) = self.cursors.pop() { rel_bytes(&mut c.norm); c.chunks.release(); core::mem::forget(c); }
    }
    fn cursor_ix(&self, norm: &[u8]) -> Option<usize> {
        self.cursors.iter().position(|c| c.pipe == self.gl_pipe && c.norm.as_slice() == norm)
    }
    /// Caches one opened file under its normalized path, stripping a leading BOM.
    #[inline(never)]
    pub(crate) fn install_cursor(&mut self, norm: &[u8], mut chunks: KChunks) -> Res<()> {
        strip_bom_chunks(&mut chunks);
        let mut key = KBytes::new_in(&self.budget);
        key.try_extend_from_slice(norm).map_err(Fail::Mem)?;
        self.cursors.try_push(Cursor { pipe: self.gl_pipe, norm: key, chunks, pos: 0 }).map_err(Fail::Mem)
    }
    #[inline(never)]
    fn cursor_next(&mut self, ix: usize, runner: &mut dyn Runner) -> Res<bool> {
        let c = &mut self.cursors[ix];
        next_line(&c.chunks, &mut c.pos, &mut self.gl_raw, runner)
    }
    /// Delivers the record in `gl_raw`: `$0` plus fields for a bare getline, else the variable.
    /// Only a main-input read advances NR; explicit files leave the counters unchanged.
    #[inline(never)]
    fn apply_getline_record(&mut self, dest: u32, prog: &Program, runner: &mut dyn Runner, vals: &mut KVec<Val>, bump_nr: bool) -> Res<f64> {
        if dest == u32::MAX {
            self.pin_recs(vals)?;
            decode_into(&mut self.rec0, self.gl_raw.as_slice())?;
            check_str(self.rec0.len(), self.limits.max_str, &self.budget)?;
        } else {
            decode_into(&mut self.tmp_rec, self.gl_raw.as_slice())?;
            check_str(self.tmp_rec.len(), self.limits.max_str, &self.budget)?;
            let key = core::mem::replace(&mut self.tmp_rec, KBytes::new_in(&self.budget));
            let v = match self.alloc_slot(key.as_slice()) { Ok(id) => Val::Str(id), Err(e) => { self.tmp_rec = key; return Err(e); } };
            self.tmp_rec = key;
            let r = self.write_var(prog, dest as usize, v);
            self.drop_val(v);
            r?;
        }
        if dest == u32::MAX { self.split_fields(prog, &mut |u| runner.work(u))?; }
        if bump_nr {
            let old = self.vars[VAR_NR]; self.vars[VAR_NR] = Val::Num(to_num(self, prog, old) + 1.0); self.drop_val(old);
        }
        Ok(1.0)
    }
    fn print_rec0(&mut self, prog: &Program) -> Res<()> {
        let ors = val_slice(self.str_pool.as_slice(), self.rec0.as_slice(), prog.strs.as_slice(), &self.budget, self.vars[VAR_ORS], &mut self.tmp_a)?;
        push_out(&mut self.out, self.rec0.as_slice(), self.limits.max_out)?;
        push_out(&mut self.out, ors, self.limits.max_out)
    }
}

type ERes<T> = Result<T, ()>;

impl State {
    #[inline(never)]
    pub(crate) fn run_blocks(&mut self, prog: &Program, blocks: &[u64], runner: &mut dyn Runner, cov_on: bool) -> Res<RunOut> {
        let (b, mut fail) = (self.budget.clone(), Fail::Output);
        let mut cx = Ctx { st: self, prog, budget: &b, runner, cov_on, fail: &mut fail };
        while cx.st.blk_ix < blocks.len() {
            if cx.st.ctrl.is_empty() {
                // Phase-local signals never cross a block boundary (B4).
                cx.st.next_rec = false; cx.st.next_file = false;
                cx.st.loop_sig = Sig::None;
                cx.st.set_ret(Val::Uninit);
                let (s, c) = unpack_u64(blocks[cx.st.blk_ix]);
                if cx.push_ctrl(Ctrl::Slice { start: s, idx: 0, count: c as u16 }).is_err() { return Err(fail); }
            }
            match cx.pump() {
                Err(()) => return Err(fail),
                Ok(RunOut::Yield) => return Ok(RunOut::Yield),
                Ok(RunOut::Done) => { cx.st.blk_ix += 1; }
            }
            if cx.err_code != 0 || cx.exiting { break; }
        }
        cx.st.next_rec = false; cx.st.next_file = false;
        Ok(RunOut::Done)
    }
    #[inline(never)]
    pub(crate) fn step_record(&mut self, prog: &Program, raw_rec: &[u8], runner: &mut dyn Runner, cov_on: bool) -> Res<RunOut> {
        if self.recs >= self.limits.max_iters {
            return Err(raw_limit(&self.budget, b"awk: record", self.limits.max_iters, false, "maxAwkIterations"));
        }
        self.recs += 1;
        let b = self.budget.clone();
        decode_into(&mut self.rec0, raw_rec)?;
        check_str(self.rec0.len(), self.limits.max_str, &b)?;
        let old = self.vars[VAR_NR]; self.vars[VAR_NR] = Val::Num(to_num(self, prog, old) + 1.0); self.drop_val(old);
        let old = self.vars[VAR_FNR]; self.vars[VAR_FNR] = Val::Num(to_num(self, prog, old) + 1.0); self.drop_val(old);
        self.split_fields(prog, &mut |u| runner.work(u))?;
        if self.err_code != 0 { return Ok(RunOut::Done); }
        self.next_rec = false; self.next_file = false;
        self.ctrl.try_push(Ctrl::Rules { ri: 0 }).map_err(Fail::Mem)?;
        self.mid_record = true;
        self.pump_record(prog, runner, cov_on)
    }
    /// Resumes record rules suspended mid-record by an earlier pump.
    #[inline(never)]
    pub(crate) fn resume_record(&mut self, prog: &Program, runner: &mut dyn Runner, cov_on: bool) -> Res<RunOut> {
        self.pump_record(prog, runner, cov_on)
    }
    #[inline(never)]
    fn pump_record(&mut self, prog: &Program, runner: &mut dyn Runner, cov_on: bool) -> Res<RunOut> {
        let b = self.budget.clone();
        let mut fail = Fail::Output;
        let r = { let mut cx = Ctx { st: self, prog, budget: &b, runner, cov_on, fail: &mut fail }; cx.pump() };
        match r {
            Err(()) => Err(fail),
            Ok(RunOut::Yield) => Ok(RunOut::Yield),
            Ok(RunOut::Done) => { self.mid_record = false; self.next_rec = false; Ok(RunOut::Done) }
        }
    }
}

struct Ctx<'a> { st: &'a mut State, prog: &'a Program, budget: &'a Budget, runner: &'a mut dyn Runner, cov_on: bool, fail: &'a mut Fail }
impl<'a> core::ops::Deref for Ctx<'a> { type Target = State; fn deref(&self) -> &State { self.st } }
impl<'a> core::ops::DerefMut for Ctx<'a> { fn deref_mut(&mut self) -> &mut State { self.st } }

impl<'a> Ctx<'a> {
    #[inline(never)]
    fn set_fail(&mut self, f: Fail) { *self.fail = f; }
    fn work_u(&mut self, u: u64) -> ERes<()> { let r = self.runner.work(u); self.res(r) }
    /// Emits one coverage hit. A cold, out-of-line call: the ~35 statement and expression
    /// sites stay a single call each instead of an inlined table walk apiece.
    #[inline(never)]
    fn hit(&mut self, idx: u8) -> ERes<()> {
        if !self.cov_on { return Ok(()); }
        let (bytes, mut i, mut pos) = (COV_NAMES.as_bytes(), 0u8, 0usize);
        while pos < bytes.len() && i < idx { if bytes[pos] == 0 { i += 1; } pos += 1; }
        let end = bytes[pos..].iter().position(|&b| b == 0).map_or(bytes.len(), |d| pos + d);
        let pfx = if idx < Cov::Num as u8 { b"awk:stmt:".as_slice() } else { b"awk:expr:".as_slice() };
        let (mut buf, len) = ([0u8; 32], pfx.len() + (end - pos));
        buf[..pfx.len()].copy_from_slice(pfx); buf[pfx.len()..len].copy_from_slice(&bytes[pos..end]);
        match core::str::from_utf8(&buf[..len]) {
            Ok(s) => match self.runner.cov(s) { Ok(()) => Ok(()), Err(f) => { *self.fail = f; Err(()) } },
            Err(_) => Ok(()),
        }
    }
    /// Statement hit that tolerates one re-dispatch after a file-open suspend.
    fn hit_stmt(&mut self, idx: u8) -> ERes<()> {
        if self.st.cov_skip_stmt { self.st.cov_skip_stmt = false; return Ok(()); }
        self.hit(idx)
    }
    fn mem<T>(&mut self, r: Result<T, MemError>) -> ERes<T> { r.map_err(|e| self.set_fail(Fail::Mem(e))) }
    fn res<T>(&mut self, r: Res<T>) -> ERes<T> { r.map_err(|f| self.set_fail(f)) }
    fn pop_v(&mut self, vals: &mut KVec<Val>) -> ERes<Val> {
        match vals.pop() { Some(v) => Ok(v), None => { self.set_fail(Fail::Mem(MemError::Overflow)); Err(()) } }
    }
    fn push_v(&mut self, vals: &mut KVec<Val>, v: Val) -> ERes<()> { let r = vals.try_push(v); self.mem(r) }
    fn push_t(&mut self, tasks: &mut KVec<Task>, t: Task) -> ERes<()> { let r = tasks.try_push(t); self.mem(r) }
    fn push_eval(&mut self, tasks: &mut KVec<Task>, t: Task, eid: u32) -> ERes<()> {
        self.push_t(tasks, t)?;
        self.push_t(tasks, Task::Eval(eid))
    }
    #[inline(never)]
    fn pop_num(&mut self, vals: &mut KVec<Val>) -> ERes<f64> {
        let v = self.pop_v(vals)?;
        let n = to_num(&self.st, self.prog, v);
        self.st.drop_val(v);
        Ok(n)
    }
    #[inline(never)]
    fn pop_bool(&mut self, vals: &mut KVec<Val>) -> ERes<bool> {
        let v = self.pop_v(vals)?;
        let b = is_truthy(&self.st, self.prog, v);
        self.st.drop_val(v);
        Ok(b)
    }
    fn push_bool(&mut self, vals: &mut KVec<Val>, b: bool) -> ERes<()> { self.push_v(vals, Val::Num(b as u8 as f64)) }
    fn match_lit(&mut self, rid: u32, use_tmp: bool) -> ERes<bool> {
        let idx = rid as usize;
        if self.st.lit_re_idx[idx] == u32::MAX {
            let r = regex::compile_awk(self.prog.regexes[idx].as_slice(), self.budget);
            if let Some(re) = self.res(r)? {
                let pos = self.mem(u32::try_from(self.st.lit_re.len()).map_err(|_| MemError::Overflow))?;
                let r = self.st.lit_re.try_push(re); self.mem(r)?;
                self.st.lit_re_idx[idx] = pos;
            } else { self.st.lit_re_idx[idx] = u32::MAX - 1; }
        }
        let target = if use_tmp { self.st.tmp_rec.as_slice() } else { self.st.rec0.as_slice() };
        let ri = self.st.lit_re_idx[idx];
        if ri < u32::MAX - 1 { let r = regex::is_match(&mut self.st.lit_re[ri as usize], target, self.budget, &mut |u| self.runner.work(u)); self.res(r) } else { Ok(false) }
    }
    fn write_field_val(&mut self, idx: f64, val: Val) -> ERes<()> { let r = self.st.write_field(self.prog, idx, val, &mut |u| self.runner.work(u)); self.res(r) }
    /// `print`/`printf`: arguments evaluate first (inner prints reach stdout), the result
    /// formats into stdout or a redirect buffer, then the target evaluates and queues.
    #[inline(never)]
    fn run_out(&mut self, printf: bool, pstart: u32, pcount: u16, target: u32, append: bool) -> ERes<()> {
        let redirect = target != u32::MAX;
        let mut evaluated = core::mem::replace(&mut self.st.print_vals, KVec::new_in(self.budget));
        let mut path: Option<KBytes> = None;
        let mut data = KBytes::new_in(self.budget);
        let r = (|| -> ERes<()> {
            for j in evaluated.len()..pcount as usize {
                let v = eval_expr(self, self.prog.print_args.as_slice()[pstart as usize + j])?;
                if self.err_code != 0 { self.st.drop_val(v); return Ok(()); }
                let r = self.st.pin_one(v); let v = self.res(r)?;
                let r = evaluated.try_push(v); self.mem(r)?;
            }
            if self.err_code == 0 {
                let fr = if let Some(buf) = self.st.redirect_data.take() {
                    data = buf;
                    Ok(())
                } else {
                let saved = if redirect { Some(core::mem::replace(&mut self.st.out, KBytes::new_in(self.budget))) } else { None };
                let fr = (|| -> ERes<()> {
            if printf {
                let (prog, runner) = (self.prog, &mut *self.runner);
                let r = fmt_printf(&mut self.st, prog, runner, evaluated.as_slice());
                let out = self.res(r)?;
                let r = push_out(&mut self.st.out, out.as_slice(), self.st.limits.max_out);
                self.res(r)
            } else if pcount == 0 { let r = self.st.print_rec0(self.prog); self.res(r) } else {
            let (strs, b, s) = (self.prog.strs.as_slice(), self.budget, &mut *self.st);
            let ofmt = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, b, s.vars[VAR_OFMT], &mut s.tmp_b);
            let ofmt = match ofmt { Ok(x) => x, Err(f) => { *self.fail = f; return Err(()); } };
            for (idx, &v) in evaluated.iter().enumerate() {
                if idx > 0 {
                    let r = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, b, s.vars[VAR_OFS], &mut s.tmp_a)
                        .and_then(|ofs| push_out(&mut s.out, ofs, s.limits.max_out));
                    if let Err(f) = r { *self.fail = f; return Err(()); }
                }
                let r = print_val(s.str_pool.as_slice(), s.rec0.as_slice(), strs, &mut s.out, s.limits, b, v, ofmt, &mut |u| self.runner.work(u));
                if let Err(f) = r { *self.fail = f; return Err(()); }
            }
            let r = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, b, s.vars[VAR_ORS], &mut s.tmp_a)
                .and_then(|ors| push_out(&mut s.out, ors, s.limits.max_out));
            if let Err(f) = r { *self.fail = f; return Err(()); }
            Ok(())
            }
                })();
                if let Some(sv) = saved { data = core::mem::replace(&mut self.st.out, sv); }
                fr
                };
                if fr.is_ok() && self.err_code == 0 && redirect {
                    let v = match eval_expr(self, target) {
                        Ok(v) => v,
                        Err(()) => {
                            if self.st.pend_open { self.st.redirect_data = Some(core::mem::replace(&mut data, KBytes::new_in(self.budget))); }
                            return Err(());
                        }
                    };
                    let r = path_bytes(&mut self.st, self.prog, v);
                    self.st.drop_val(v);
                    path = Some(self.res(r)?);
                }
                return fr;
            }
            Ok(())
        })();
        // On suspension, the prefix length is the next argument index. A parked
        // redirect also retains the bytes formatted before its target ran.
        if !self.st.pend_open {
            for &v in evaluated.iter() { self.st.drop_val(v); }
            evaluated.clear();
        }
        // The displaced buffer is dropped, not forgotten: a print inside a call argument
        // swaps a deeper one in, and forgetting it would leak its block on every call.
        drop(core::mem::replace(&mut self.st.print_vals, evaluated));
        r?;
        if self.err_code == 0 {
            if let Some(p) = path {
                let r = queue_write(&mut self.st, self.runner, p.as_slice(), data.as_slice(), append);
                return self.res(r);
            }
        }
        Ok(())
    }
    fn push_ctrl(&mut self, c: Ctrl) -> ERes<()> { let r = self.st.ctrl.try_push(c); self.mem(r) }
    fn set_top(&mut self, c: Ctrl) { if let Some(top) = self.st.ctrl.last_mut() { *top = c; } }
    // nextfile stops statement lists and record rules. The oracle still
    // advances a surrounding loop and enters the next body, unlike next.
    fn stop_loop(&self) -> bool { self.err_code != 0 || self.exiting || self.next_rec }
    fn stop_flags(&self) -> bool { self.stop_loop() || self.next_file }
    // A break is consumed by the nearest loop. Continue lasts until the
    // next iteration actually starts, including through the final condition.
    fn loop_body(&mut self, body: u32) -> ERes<()> {
        if self.loop_sig == Sig::Continue { self.loop_sig = Sig::None; }
        self.push_ctrl(Ctrl::Slice { start: body, idx: 0, count: 1 })
    }
    fn loop_signal(&mut self, child: Sig) -> Sig {
        if child == Sig::Return { return child; }
        if child != Sig::None { self.loop_sig = child; }
        let sig = self.loop_sig;
        if sig != Sig::Continue { self.loop_sig = Sig::None; }
        sig
    }
    #[inline(never)]
    fn step_loop(&mut self, frame: Ctrl, child: Option<Sig>) -> ERes<Option<Sig>> {
        let Ctrl::Loop { body, cond, step, kind, await_body, iters } = frame else { return Ok(None) };
        if await_body {
            let Some(sig) = child else { return Ok(Some(Sig::None)) };
            match self.loop_signal(sig) {
                Sig::Break => return Ok(Some(Sig::None)),
                Sig::Return => return Ok(Some(Sig::Return)),
                Sig::None | Sig::Continue => {
                    if self.stop_loop() { return Ok(Some(Sig::None)); }
                    if step != u32::MAX { let v = eval_expr(self, step)?; self.st.drop_val(v); }
                    self.set_top(Ctrl::Loop { body, cond, step, kind: kind & 0x7f, await_body: false, iters });
                    return Ok(None);
                }
            }
        }
        if kind & 0x80 == 0 && cond != u32::MAX && !self.eval_cond(cond)? { return Ok(Some(Sig::None)); }
        if iters >= self.limits.max_iters {
            let name = [b"while".as_slice(), b"do-while".as_slice(), b"for".as_slice()][(kind & 0x7f) as usize];
            return Err(self.set_fail(loop_limit(self.budget, name, self.limits.max_iters)));
        }
        self.set_top(Ctrl::Loop { body, cond, step, kind: kind & 0x7f, await_body: true, iters: iters + 1 });
        self.loop_body(body)?;
        Ok(None)
    }
    /// One record-pattern evaluation per step; a matched action is pushed as a
    /// child slice (or prints directly) and the next rule follows its completion.
    #[inline(never)]
    fn step_rules(&mut self, frame: Ctrl, child: Option<Sig>) -> ERes<Option<Sig>> {
        let Ctrl::Rules { ri } = frame else { return Ok(None) };
        if child.is_some() { return Ok(None); }
        self.loop_sig = Sig::None;
        if self.stop_flags() || ri as usize >= self.prog.rules.len() { return Ok(Some(Sig::None)); }
        let rule = self.prog.rules[ri as usize];
        let matched = match rule.pat {
            Pat::All => true,
            Pat::Expr(eid) => self.eval_cond(eid)?,
            Pat::Range(s_eid, e_eid) => if self.range_on[ri as usize] == 0 {
                let hit = self.eval_cond(s_eid)?;
                if hit {
                    self.range_on[ri as usize] = 1;
                    if self.eval_cond(e_eid)? { self.range_on[ri as usize] = 0; }
                }
                hit
            } else {
                if self.eval_cond(e_eid)? { self.range_on[ri as usize] = 0; }
                true
            },
        };
        if self.stop_flags() { return Ok(Some(Sig::None)); }
        self.set_top(Ctrl::Rules { ri: ri + 1 });
        if matched {
            match rule.action {
                Some((s, c)) => self.push_ctrl(Ctrl::Slice { start: s, idx: 0, count: c })?,
                None => { let r = self.st.print_rec0(self.prog); self.res(r)?; }
            }
        }
        Ok(None)
    }
    /// Incremental `for-in` snapshot and traversal. Phases: 0 collect canonical
    /// keys, 1 sort, 2 emit, 3 collect remaining keys, 4 sort, 5 emit,
    /// 6 iterate, 7 await body. Every phase charges work before its chunk and
    /// the pump may suspend between chunks, so no phase runs unbounded.
    #[inline(never)]
    fn step_for_in(&mut self, frame: Ctrl, child: Option<Sig>) -> ERes<Option<Sig>> {
        let Ctrl::ForIn { var, arr, body, start, len, pos, phase } = frame else { return Ok(None) };
        let set = |cx: &mut Self, phase: u8, len: u32, pos: u32| {
            cx.set_top(Ctrl::ForIn { var, arr, body, start, len, pos, phase });
        };
        match phase {
            0 | 3 => {
                let want_num = phase == 0;
                let scan = self.snap_scan as usize;
                let total = self.st.ents.len();
                let end = (scan + 64).min(total);
                if scan < end { self.work_u(1)?; }
                let mut ix = scan;
                while ix < end {
                    let e = self.st.ents[ix]; ix += 1;
                    if e.aid != arr { continue; }
                    let canon = State::canonical_u32(self.st.str_pool[e.key as usize].as_slice());
                    if canon.is_some() != want_num { continue; }
                    let packed = (u64::from(canon.unwrap_or(e.seq)) << 32) | u64::from(e.key);
                    let r = self.st.tmp_spans.try_push(packed); self.mem(r)?;
                }
                self.snap_scan = end as u32;
                if end >= total {
                    let g = (self.st.tmp_spans.len() / 2) as u32;
                    self.snap_gap = g; self.snap_si = g; self.snap_sj = 0; self.snap_sv = 0; self.snap_on = false;
                    set(self, phase + 1, len, 0);
                } else {
                    set(self, phase, len, pos);
                }
                Ok(None)
            }
            1 | 4 => {
                self.work_u(1)?;
                let (mut gap, mut si, mut sj, mut sv, mut on) = (self.snap_gap, self.snap_si, self.snap_sj, self.snap_sv, self.snap_on);
                let a = self.st.tmp_spans.as_mut_slice();
                let n = a.len();
                let mut budget = 64u32;
                loop {
                    if gap == 0 { break; }
                    if !on {
                        if si as usize >= n { gap /= 2; si = gap; continue; }
                        sv = a[si as usize]; sj = si; on = true;
                    }
                    if sj >= gap && a[(sj - gap) as usize] > sv {
                        a[sj as usize] = a[(sj - gap) as usize]; sj -= gap;
                    } else {
                        a[sj as usize] = sv; si += 1; on = false;
                    }
                    budget -= 1;
                    if budget == 0 { break; }
                }
                self.snap_gap = gap; self.snap_si = si; self.snap_sj = sj; self.snap_sv = sv; self.snap_on = on;
                if gap == 0 { set(self, phase + 1, len, 0); } else { set(self, phase, len, pos); }
                Ok(None)
            }
            2 | 5 => {
                let total = self.st.tmp_spans.len();
                let end = (pos as usize + 64).min(total);
                if (pos as usize) < end { self.work_u(1)?; }
                let mut ix = pos as usize;
                while ix < end {
                    let kid = self.st.tmp_spans[ix] as u32; ix += 1;
                    let r = self.st.for_in_keys.try_push(kid); self.mem(r)?;
                    self.st.str_rc[kid as usize] += 1;
                }
                if ix >= total {
                    if phase == 2 {
                        self.st.tmp_spans.clear(); self.snap_scan = 0;
                        set(self, 3, len, 0);
                    } else {
                        let new_len = (self.st.for_in_keys.len() - start as usize) as u32;
                        set(self, 6, new_len, 0);
                    }
                } else {
                    set(self, phase, len, ix as u32);
                }
                Ok(None)
            }
            6 => {
                if pos >= len {
                    self.st.pop_for_in(start as usize, len as usize);
                    return Ok(Some(Sig::None));
                }
                self.work_u(1)?;
                let kid = self.st.for_in_keys[start as usize + pos as usize];
                // Scalar builtins are never bound by for-in (B3): the reference
                // keeps their computed values; ARGV/ENVIRON bind normally.
                if var > VAR_FILENAME as u32 {
                    let r = self.st.write_var(self.prog, var as usize, Val::Str(kid)); self.res(r)?;
                }
                set(self, 7, len, pos);
                self.loop_body(body)?;
                Ok(None)
            }
            _ => {
                let done = |cx: &mut Self, sig: Sig| { cx.st.pop_for_in(start as usize, len as usize); Ok(Some(sig)) };
                match self.loop_signal(child.unwrap_or(Sig::None)) {
                    Sig::Break => done(self, Sig::None),
                    Sig::Return => done(self, Sig::Return),
                    _ => {
                        if self.stop_loop() { done(self, Sig::None) }
                        else { set(self, 6, len, pos + 1); Ok(None) }
                    }
                }
            }
        }
    }
    /// Incremental array deletion: at most 64 chain entries per step, charged
    /// before the chunk. `prev == u32::MAX` tracks unlinking at a bucket head.
    #[inline(never)]
    fn step_delete(&mut self, frame: Ctrl) -> ERes<Option<Sig>> {
        let Ctrl::Delete { vid, single, mut bucket, mut idx, mut prev } = frame else { return Ok(None) };
        if self.st.arr_buckets.is_empty() { return Ok(Some(Sig::None)); }
        self.work_u(1)?;
        let mut budget = 64u32;
        'walk: loop {
            while idx == u32::MAX && !single && (bucket as usize) + 1 < self.st.arr_buckets.len() {
                bucket += 1; idx = self.st.arr_buckets[bucket as usize]; prev = u32::MAX;
            }
            if idx == u32::MAX || budget == 0 { break; }
            let e = self.st.ents[idx as usize];
            budget -= 1;
            if e.aid == vid && (!single || self.st.str_pool[e.key as usize].as_slice() == self.st.tmp_rec.as_slice()) {
                if prev == u32::MAX { self.st.arr_buckets[bucket as usize] = e.next; } else { self.st.ents[prev as usize].next = e.next; }
                self.st.free_slot(e.key); self.st.drop_val(e.val);
                self.st.ents[idx as usize] = ArrEnt { aid: u32::MAX, key: 0, seq: 0, next: self.st.free_head, val: Val::Uninit };
                self.st.free_head = idx; self.st.arr_live -= 1; self.st.arr_total -= 1;
                idx = e.next;
                if single { break 'walk; }
            } else {
                prev = idx; idx = e.next;
            }
        }
        self.set_top(Ctrl::Delete { vid, single, bucket, idx, prev });
        Ok(if idx == u32::MAX && (single || (bucket as usize) + 1 >= self.st.arr_buckets.len()) { Some(Sig::None) } else { None })
    }
    /// Dispatches one statement: leaf statements complete immediately with a
    /// signal; compound statements push a control frame and return `None`.
    #[inline(never)]
    fn dispatch(&mut self, idx: u32) -> ERes<Option<Sig>> {
        self.work_u(1)?;
        Ok(match self.prog.stmts[idx as usize] {
            Stmt::Nop => Some(Sig::None),
            Stmt::Expr(eid) => { self.hit_stmt(Cov::ExprStmt as u8)?; let v = eval_expr(self, eid)?; self.st.drop_val(v); Some(Sig::None) }
            Stmt::Print(ps, pc, tg, ap) => { self.hit_stmt(Cov::Print as u8)?; self.run_out(false, ps, pc, tg, ap)?; Some(Sig::None) }
            Stmt::Printf(ps, pc, tg, ap) => { self.hit_stmt(Cov::Prtf as u8)?; self.run_out(true, ps, pc, tg, ap)?; Some(Sig::None) }
            Stmt::Block(bs, bc) => { self.hit_stmt(Cov::Block as u8)?; self.push_ctrl(Ctrl::Slice { start: bs, idx: 0, count: bc })?; None }
            Stmt::If(c, t, e) => {
                self.hit_stmt(Cov::If as u8)?;
                let sel = if self.eval_cond(c)? { t } else { e };
                if sel == u32::MAX { Some(Sig::None) } else { self.push_ctrl(Ctrl::Slice { start: sel, idx: 0, count: 1 })?; None }
            }
            Stmt::While(c, b) => { self.hit_stmt(Cov::While as u8)?; self.push_ctrl(Ctrl::Loop { body: b, cond: c, step: u32::MAX, kind: 0, await_body: false, iters: 0 })?; None }
            Stmt::DoWhile(b, c) => { self.hit_stmt(Cov::DoWhile as u8)?; self.push_ctrl(Ctrl::Loop { body: b, cond: c, step: u32::MAX, kind: 0x81, await_body: false, iters: 0 })?; None }
            Stmt::For(fidx, b) => {
                self.hit_stmt(Cov::For as u8)?;
                let pa = self.prog.print_args.as_slice();
                let (init, cond, step) = (pa[fidx as usize], pa[fidx as usize + 1], pa[fidx as usize + 2]);
                if init != u32::MAX { let v = eval_expr(self, init)?; self.st.drop_val(v); }
                self.push_ctrl(Ctrl::Loop { body: b, cond, step, kind: 2, await_body: false, iters: 0 })?;
                None
            }
            Stmt::ForIn(var, arr, b) => {
                self.hit_stmt(Cov::ForIn as u8)?;
                self.st.tmp_spans.clear(); self.snap_scan = 0;
                let start = self.st.for_in_keys.len() as u32;
                self.push_ctrl(Ctrl::ForIn { var, arr: self.st.aid(arr), body: b, start, len: 0, pos: 0, phase: 0 })?;
                None
            }
            Stmt::Delete(vid, idx_e) => {
                self.hit_stmt(Cov::Del as u8)?;
                let single = idx_e != u32::MAX;
                if single {
                    let v = eval_expr(self, idx_e)?;
                    let (strs, b) = (self.prog.strs.as_slice(), self.budget);
                    let r = val_to_tmp_rec(&mut self.st, strs, b, v); self.st.drop_val(v); self.res(r)?;
                }
                let vid = self.st.aid(vid);
                let (bucket, head) = if self.st.arr_buckets.is_empty() { (0, u32::MAX) } else {
                    let bkt = if single { State::arr_hash(vid, self.st.tmp_rec.as_slice()) as usize & (self.st.arr_buckets.len() - 1) } else { 0 };
                    (bkt as u32, self.st.arr_buckets[bkt])
                };
                self.push_ctrl(Ctrl::Delete { vid, single, bucket, idx: head, prev: u32::MAX })?;
                None
            }
            Stmt::Signal(sig, e) => {
                self.hit_stmt(Cov::Break as u8 + sig as u8)?;
                if matches!(sig, SigKind::Return) {
                    let v = if e != u32::MAX { eval_expr(self, e)? } else { Val::Uninit };
                    self.st.set_ret(v);
                    return Ok(Some(Sig::Return));
                }
                let code = if e != u32::MAX { let v = eval_expr(self, e)?; let n = to_num(&self.st, self.prog, v); self.st.drop_val(v); f64_floor_i32(n) } else { 0 };
                Some(match sig {
                    SigKind::Break => Sig::Break, SigKind::Continue => Sig::Continue, SigKind::Return => Sig::Return,
                    SigKind::Next => { self.st.next_rec = true; Sig::Return }
                    SigKind::Nextfile => { self.st.next_file = true; Sig::None }
                    _ => { self.st.exiting = true; self.st.exit_code = code; Sig::Return }
                })
            }
        })
    }

    /// Drives the control stack until it empties or the host slice ends. Every
    /// handler step does bounded work and leaves resumable state in `ctrl`, so
    /// a yield never replays a side effect. On error, retained snapshot keys
    /// are released before the failure propagates.
    #[inline(never)]
    fn pump(&mut self) -> ERes<RunOut> {
        match self.pump_until(0) {
            Ok(Some(_)) => Ok(RunOut::Done),
            Ok(None) => Ok(RunOut::Yield),
            Err(()) => { self.unwind(); Err(()) }
        }
    }
    fn unwind(&mut self) {
        while let Some(frame) = self.st.ctrl.pop() {
            if let Ctrl::ForIn { start, phase, len, .. } = frame {
                if phase >= 2 {
                    let emitted = if phase >= 6 { len as usize } else { self.st.for_in_keys.len() - start as usize };
                    self.st.pop_for_in(start as usize, emitted);
                }
            }
        }
    }
    // Re-enter the caller below any suspended function before resuming its body.
    #[inline(never)]
    fn pump_until(&mut self, base: usize) -> ERes<Option<Sig>> {
        let mut child = self.st.pump_child.take();
        loop {
            if self.st.ctrl.len() == base { return Ok(Some(child.unwrap_or(Sig::None))); }
            let top = self.st.parked.last().map_or(self.st.ctrl.len(), |c| c.boundary);
            let Some(frame) = self.st.ctrl.get(top.saturating_sub(1)).copied() else { return Ok(Some(Sig::None)) };
            if base == 0 && child.is_none() && self.runner.poll_yield() { return Ok(None); }
            let res = match frame {
                Ctrl::Slice { .. } => self.step_slice(frame, child),
                Ctrl::Rules { .. } => self.step_rules(frame, child),
                Ctrl::Loop { .. } => self.step_loop(frame, child),
                Ctrl::ForIn { .. } => self.step_for_in(frame, child),
                Ctrl::Delete { .. } => self.step_delete(frame),
            };
            let done = match res {
                Ok(d) => d,
                Err(()) => {
                    if self.st.pend_open {
                        // Slice already consumed its child's signal and advanced idx.
                        self.st.cov_skip_stmt = matches!(frame, Ctrl::Slice { .. });
                        if !self.st.cov_skip_stmt { self.st.pump_child = child; }
                        return Ok(None);
                    }
                    return Err(());
                }
            };
            child = match done {
                Some(sig) => { self.st.ctrl.pop(); Some(sig) }
                None => None,
            };
        }
    }
    #[inline(never)]
    fn step_slice(&mut self, frame: Ctrl, child: Option<Sig>) -> ERes<Option<Sig>> {
        let Ctrl::Slice { start, mut idx, count } = frame else { return Ok(None) };
        if let Some(sig) = child {
            if sig != Sig::None { return Ok(Some(sig)); }
            idx += 1;
        }
        // Signals take effect between statements. A later operand may enter
        // a function and run its first statement, including a direct return.
        if idx >= count || self.err_code != 0 || (idx != 0 && (self.stop_flags() || self.loop_sig != Sig::None)) { return Ok(Some(Sig::None)); }
        if !self.st.eval_suspended { self.set_top(Ctrl::Slice { start, idx, count }); }
        match self.dispatch(start + u32::from(idx))? {
            None => Ok(None),
            Some(Sig::None) => {
                let next = idx + 1;
                if next >= count { Ok(Some(Sig::None)) } else { self.set_top(Ctrl::Slice { start, idx: next, count }); Ok(None) }
            }
            Some(sig) => Ok(Some(sig)),
        }
    }
    fn eval_cond(&mut self, e: u32) -> ERes<bool> {
        let v = eval_expr(self, e)?; let b = is_truthy(&self.st, self.prog, v); self.st.drop_val(v); Ok(b)
    }

}

#[inline(never)]
fn push_rev_args(st: &mut Ctx<'_>, tasks: &mut KVec<Task>, start: u32, count: u16) -> ERes<()> {
    for j in (0..count as usize).rev() { st.push_t(tasks, Task::Eval(st.prog.print_args[start as usize + j]))?; }
    Ok(())
}

#[inline(never)]
fn eval_push(st: &mut Ctx<'_>, vals: &mut KVec<Val>, tasks: &mut KVec<Task>, id: u32) -> ERes<()> {
    let expr = st.prog.exprs[id as usize];
    let (t, next) = match expr {
        Expr::Uninit => return st.push_v(vals, Val::Uninit),
        Expr::Num(n) => { st.hit(Cov::Num as u8)?; return st.push_v(vals, Val::Num(n)); }
        Expr::Str(sid) => { st.hit(Cov::Str as u8)?; return st.push_v(vals, Val::Lit(sid)); }
        Expr::Regex(rid) => { st.hit(Cov::Regex as u8)?; let m = st.match_lit(rid, false)?; return st.push_bool(vals, m); }
        Expr::Var(vid) => { st.hit(Cov::Var as u8)?; let r = st.st.retain_val(st.vars[vid as usize]); let v = st.res(r)?; return st.push_v(vals, v); }
        Expr::Inc(LValue::Var(vid), is_inc, is_post) => {
            let cov = match (is_inc, is_post) { (true, false) => Cov::PreInc, (false, false) => Cov::PreDec, (true, true) => Cov::PostInc, _ => Cov::PostDec };
            st.hit(cov as u8)?;
            let (new_v, ret_v) = inc_step(&st.st, st.prog, st.vars[vid as usize], is_inc, is_post);
            if vid as usize == VAR_NF { let r = st.st.pin_recs(vals.as_mut_slice()); st.res(r)?; }
            let r = st.st.write_var(st.prog, vid as usize, new_v); st.res(r)?; return st.push_v(vals, ret_v);
        }
        Expr::Field(i) => { st.hit(Cov::Field as u8)?; (Task::FieldRead, i) }
        Expr::Arr(vid, i) => { st.hit(Cov::Arr as u8)?; (Task::ArrRead(vid), i) }
        Expr::Unary(op, i) => { st.hit(Cov::Unary as u8)?; (Task::Unary(op), i) }
        Expr::Binary(op @ (BinOp::Match | BinOp::NotMatch), l, r) => { st.hit(Cov::Bin as u8)?; (if let Expr::Regex(rid) = st.prog.exprs[r as usize] { Task::MatchLit(op, rid) } else { Task::BinaryRhs(op, r) }, l) }
        Expr::Binary(op, l, r) => { st.hit(Cov::Bin as u8)?; (Task::BinaryRhs(op, r), l) }
        Expr::In(key_e, arr_vid) => {
            st.hit(Cov::In as u8)?;
            if let Expr::Tuple(start, count) = st.prog.exprs[key_e as usize] { st.hit(Cov::Tuple as u8)?; st.push_t(tasks, Task::InTuple(arr_vid, count))?; return push_rev_args(st, tasks, start, count); }
            (Task::InKey(arr_vid), key_e)
        }
        Expr::Tuple(start, count) => { st.hit(Cov::Tuple as u8)?; st.push_t(tasks, Task::TupleKeep(count))?; return push_rev_args(st, tasks, start, count); }
        Expr::Ternary(c, t, e) => { st.hit(Cov::Tern as u8)?; (Task::TernaryBranch(t, e), c) }
        Expr::Assign(op, LValue::Var(vid), rhs) => { st.hit(Cov::Assign as u8)?; (Task::AssignVar(op, vid), rhs) }
        Expr::Assign(op, LValue::Field(idx_e), rhs) => { st.hit(Cov::Assign as u8)?; (Task::AssignFieldRhs(op, idx_e), rhs) }
        Expr::Assign(op, LValue::Array(vid, idx_e), rhs) => { st.hit(Cov::Assign as u8)?; (Task::AssignArrRhs(op, vid, idx_e), rhs) }
        Expr::Inc(LValue::Field(idx_e), is_inc, is_post) => { st.hit(if is_inc { if is_post { Cov::PostInc } else { Cov::PreInc } } else if is_post { Cov::PostDec } else { Cov::PreDec } as u8)?; (Task::IncField(is_inc, is_post), idx_e) }
        Expr::Inc(LValue::Array(vid, idx_e), is_inc, is_post) => { st.hit(if is_inc { if is_post { Cov::PostInc } else { Cov::PreInc } } else if is_post { Cov::PostDec } else { Cov::PreDec } as u8)?; (Task::IncArr(vid, is_inc, is_post), idx_e) }
        Expr::Getline(dest, src, pipe) => {
            st.hit(Cov::Getline as u8)?;
            if src == u32::MAX {
                let r = st.st.do_main_getline(dest, st.prog, &mut *st.runner, vals);
                let rc = st.res(r)?;
                return st.push_v(vals, Val::Num(rc));
            }
            (Task::GetlineSrc(dest, pipe), src)
        }
        Expr::Call(vid, pstart, pcount) => {
                st.hit(Cov::Call as u8)?;
            // The core reserved names resolve ahead of any user definition.
            let name = var_name(st.prog, vid);
            if name.is_some_and(|n| n == b"system" || n == b"systime" || n == b"strftime" || n == b"mktime") {
                let r = stub_error(&mut st.st, st.prog, vid); st.res(r)?;
                return st.push_v(vals, Val::Uninit);
            }
            if name.is_some_and(|n| matches!(n, b"length"|b"substr"|b"index"|b"split"|b"match"|b"sub"|b"gsub"|b"gensub"|b"tolower"|b"toupper"|b"sprintf"|b"int"|b"sqrt"|b"exp"|b"log"|b"sin"|b"cos"|b"atan2"|b"rand"|b"srand"|b"close"|b"fflush")) {
                return call_builtin(st, vals, tasks, vid, pstart, pcount);
            }
            let mut hit = None;
            for i in 0..st.prog.funcs.len() {
                let f = st.prog.funcs.as_slice()[i];
                if f.name == vid { hit = Some((i as u32, f)); }
            }
            let Some((fi, f)) = hit else { return call_builtin(st, vals, tasks, vid, pstart, pcount) };
            // Extra actuals are never evaluated, so only the bound ones are pushed.
            let n = if u32::from(pcount) < f.pcount { pcount } else { f.pcount as u16 };
            st.push_t(tasks, Task::Call(fi, pstart, n))?;
            return push_rev_args(st, tasks, pstart, n);
        }
    };
    st.push_eval(tasks, t, next)
}

/// The interned name of a user variable (`None` for a builtin slot).
fn var_name<'a>(prog: &'a Program, vid: u32) -> Option<&'a [u8]> {
    let ix = (vid as usize).checked_sub(super::BUILTIN_VARS.len())?;
    prog.vars.get(ix).map(|k| k.as_slice())
}

/// Calls that are neither user functions nor core reserved names: `close` and
/// `fflush` return 0, and anything else returns empty, none evaluating arguments.
fn call_builtin(st: &mut Ctx<'_>, vals: &mut KVec<Val>, _tasks: &mut KVec<Task>, vid: u32, _pstart: u32, _pcount: u16) -> ERes<()> {
    if var_name(st.prog, vid).is_some_and(|n| n == b"close" || n == b"fflush") {
        return st.push_v(vals, Val::Num(0.0));
    }
    st.push_v(vals, Val::Uninit)
}

/// `awk: function 'NAME()' is not implemented`, or the dedicated `system()` refusal.
fn stub_error(st: &mut State, prog: &Program, vid: u32) -> Res<()> {
    let name = var_name(prog, vid).unwrap_or(b"");
    st.err_msg.clear();
    let r = (|| -> Res<()> {
        if name == b"system" {
            return st.err_msg.try_extend_from_slice(
                b"awk: system() is not supported - shell execution not allowed in sandboxed environment\n").map_err(Fail::Mem);
        }
        st.err_msg.try_extend_from_slice(b"awk: function '").map_err(Fail::Mem)?;
        st.err_msg.try_extend_from_slice(name).map_err(Fail::Mem)?;
        st.err_msg.try_extend_from_slice(b"()' is not implemented\n").map_err(Fail::Mem)
    })();
    st.err_code = 2;
    r
}

#[inline(never)]
fn eval_concat(st: &mut State, prog: &Program, lhs: Val, rhs: Val) -> Res<Val> {
    let a = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), &st.budget, lhs, &mut st.tmp_a)?;
    let b = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), &st.budget, rhs, &mut st.tmp_b)?;
    check_str(a.len().saturating_add(b.len()), st.limits.max_str, &st.budget)?;
    st.tmp_rec.clear();
    st.tmp_rec.try_extend_from_slice(a).map_err(Fail::Mem)?;
    st.tmp_rec.try_extend_from_slice(b).map_err(Fail::Mem)?;
    let id = st.alloc_slot(b"")?;
    core::mem::swap(&mut st.str_pool[id as usize], &mut st.tmp_rec);
    Ok(Val::Str(id))
}

#[inline(never)]
fn eval_match_dyn(st: &mut Ctx<'_>, lhs: Val, rhs: Val, neg: bool) -> ERes<Val> {
    let (s, strs, budget) = (&mut *st.st, st.prog.strs.as_slice(), st.budget);
    let r = (|| -> Res<bool> {
        val_to_tmp_rec(s, strs, budget, lhs)?;
        let pat = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, budget, rhs, &mut s.tmp_b)?;
        match cached_regex(&mut s.dyn_re, &mut s.dyn_pat, &mut s.dyn_set, pat, budget)? {
            Some(re) => regex::is_match(re, s.tmp_rec.as_slice(), budget, &mut |u| st.runner.work(u)),
            None => Ok(false),
        }
    })();
    let hit = st.res(r)?;
    Ok(Val::Num((if neg { !hit } else { hit }) as u8 as f64))
}

#[inline(never)]
fn eval_binary(st: &mut Ctx<'_>, op: BinOp, lhs: Val, rhs: Val) -> ERes<Val> {
    let out = match op {
        BinOp::Concat => { let r = eval_concat(&mut st.st, st.prog, lhs, rhs); st.res(r)? }
        BinOp::Match | BinOp::NotMatch => eval_match_dyn(st, lhs, rhs, matches!(op, BinOp::NotMatch))?,
        BinOp::Lt | BinOp::Le | BinOp::Eq | BinOp::Ne | BinOp::Ge | BinOp::Gt => {
            let r = cmp_vals(op, &mut st.st, st.prog, lhs, rhs);
            Val::Num(st.res(r)? as u8 as f64)
        }
        _ => Val::Num(apply_arith(op, to_num(&st.st, st.prog, lhs), to_num(&st.st, st.prog, rhs))),
    };
    st.st.drop_val(lhs); st.st.drop_val(rhs);
    Ok(out)
}

#[inline(never)]
fn eval_expr(st: &mut Ctx<'_>, root: u32) -> ERes<Val> {
    let budget = st.budget;
    let resume = st.st.eval_suspended;
    let mut vals = core::mem::replace(&mut st.st.vals, KVec::new_in(budget));
    let mut tasks = core::mem::replace(&mut st.st.tasks, KVec::new_in(budget));
    if resume {
        st.st.eval_suspended = false;
    } else {
        vals.clear(); tasks.clear();
        st.push_t(&mut tasks, Task::Eval(root))?;
    }
    let r = eval_loop_cont(st, &mut vals, &mut tasks);
    if st.st.pend_open {
        // Suspended for a file open: park the stacks in State for the resume.
        st.st.eval_suspended = true;
        let mut old_v = core::mem::replace(&mut st.st.vals, vals);
        old_v.clear(); old_v.shrink_to_fit(); core::mem::forget(old_v);
        drop(core::mem::replace(&mut st.st.tasks, tasks));
        return r;
    }
    for &v in vals.iter() { st.st.drop_val(v); }
    vals.clear(); tasks.clear();
    // Same rule as `run_out`: the displaced buffers are dropped, because a user call reached
    // from this expression swaps its own in and would otherwise leak one block per call.
    drop(core::mem::replace(&mut st.st.vals, vals));
    drop(core::mem::replace(&mut st.st.tasks, tasks));
    r
}

fn apply_assign(st: &mut State, prog: &Program, op: AssignOp, old: Val, rhs: Val) -> Val {
    match op {
        AssignOp::Eq => rhs,
        AssignOp::Bin(bop) => { let v = Val::Num(apply_arith(bop, to_num(st, prog, old), to_num(st, prog, rhs))); st.drop_val(rhs); v }
    }
}

fn inc_step(st: &State, prog: &Program, old_v: Val, is_inc: bool, is_post: bool) -> (Val, Val) {
    let old = to_num(st, prog, old_v);
    let new = if is_inc { old + 1.0 } else { old - 1.0 };
    (Val::Num(new), Val::Num(if is_post { old } else { new }))
}

/// Materialises `v` as bytes into `tmp_rec` (the key buffer every array operation reads).
#[inline(never)]
fn val_to_tmp_rec(s: &mut State, strs: &[KBytes], budget: &Budget, v: Val) -> Res<()> {
    let k = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, budget, v, &mut s.tmp_a)?;
    s.tmp_rec.clear(); s.tmp_rec.try_extend_from_slice(k).map_err(Fail::Mem)
}

#[inline(never)]
fn pop_key(st: &mut Ctx<'_>, vals: &mut KVec<Val>) -> ERes<()> {
    let v = st.pop_v(vals)?; let (strs, b) = (st.prog.strs.as_slice(), st.budget);
    let r = val_to_tmp_rec(&mut st.st, strs, b, v); st.st.drop_val(v); st.res(r)
}

/// The array identity of a call-local formal whose actual was not a plain variable:
/// distinct per actual, and outside every interned name.
const SYNTH_AID: u32 = 0x4000_0000;

/// Runs one user function: binds the formals, aliases every formal's array to its
/// actual, then runs the body. A formal also keeps a scalar copy, so a scalar actual is
/// untouched by a scalar write while an array write still lands in the caller's array.
#[inline(never)]
fn call_user(st: &mut Ctx<'_>, vals: &KVec<Val>, f: Func, pstart: u32, nargs: u16, base: usize) -> ERes<Val> {
    let depth = st.st.depth;
    // AWK 3.6.0 keeps its 100-frame ceiling even when the shell limit
    // rises. Bound native expression recursion here and honor lower caps.
    const STACK_CALL_LIMIT: u64 = 100;
    let limit = st.st.limits.max_depth.min(STACK_CALL_LIMIT);
    if u64::from(depth) >= limit {
        return Err(st.set_fail(recursion_limit(st.budget, limit)));
    }
    let (synth0, boundary) = if let Some(c) = st.st.parked.pop() {
        st.st.vals = c.vals;
        st.st.tasks = c.tasks;
        st.st.print_vals = c.print;
        st.st.redirect_data = c.data;
        st.st.pump_child = c.child;
        st.st.cov_skip_stmt = c.skip;
        st.st.eval_suspended = true;
        (c.synth, c.boundary)
    } else {
        bind_user(st, vals, f, pstart, nargs, base)?
    };
    st.st.depth = depth + 1;
    let sig = st.pump_until(boundary);
    st.st.depth = depth;
    if st.st.pend_open {
        let s = &mut *st.st;
        let c = ParkedCall {
            boundary, synth: synth0, child: s.pump_child.take(), skip: s.cov_skip_stmt,
            vals: core::mem::replace(&mut s.vals, KVec::new_in(st.budget)),
            tasks: core::mem::replace(&mut s.tasks, KVec::new_in(st.budget)),
            print: core::mem::replace(&mut s.print_vals, KVec::new_in(st.budget)),
            data: s.redirect_data.take(),
        };
        if let Err(e) = s.parked.try_push(c) {
            s.pend_open = false;
            return Err(st.set_fail(Fail::Mem(e)));
        }
        return Err(());
    }
    let out = core::mem::replace(&mut st.st.ret, Val::Uninit);
    if let Some(signal @ (Sig::Break | Sig::Continue)) = sig? {
        st.st.loop_sig = signal;
    }
    for _ in 0..f.pcount {
        let (Some(binding), Some(old)) = (st.st.alias.pop(), st.st.call_vals.pop()) else {
            return Err(st.set_fail(Fail::Mem(MemError::Overflow)));
        };
        let (fvid, aid) = unpack_u64(binding);
        if (fvid as usize) >= super::BUILTIN_VARS.len() {
            let cur = st.st.vars[fvid as usize];
            st.st.vars[fvid as usize] = old;
            st.st.drop_val(cur);
        }
        if (synth0..st.st.synth_next).contains(&aid) { st.st.arr_del(aid, false); }
    }
    Ok(out)
}
#[inline(never)]
fn bind_user(st: &mut Ctx<'_>, vals: &KVec<Val>, f: Func, pstart: u32, nargs: u16, base: usize) -> ERes<(u32, usize)> {
    let synth0 = st.st.synth_next;
    let r = (|| -> Res<()> {
        for i in 0..f.pcount {
            let fvid = st.prog.params.as_slice()[f.pstart as usize + i as usize];
            let arg_e = if i < u32::from(nargs) { st.prog.print_args.as_slice()[pstart as usize + i as usize] } else { u32::MAX };
            let fresh = |st: &mut State| { let a = st.synth_next; st.synth_next = a.wrapping_add(1); a };
            let (aid, val) = match arg_e {
                u32::MAX => (fresh(&mut st.st), Val::Uninit),
                e => {
                    let v = vals[base + i as usize];
                    let kept = st.st.retain_val(v)?;
                    let aid = match st.prog.exprs.as_slice()[e as usize] { Expr::Var(vid) => st.st.aid(vid), _ => fresh(&mut st.st) };
                    (aid, kept)
                }
            };
            if (fvid as usize) < super::BUILTIN_VARS.len() {
                // A special-variable formal never captures the actual: scalar reads
                // keep the global special value, and the exit restore must not undo
                // an assignment the body made to that special.
                st.st.drop_val(val);
                st.st.call_vals.try_push(Val::Uninit).map_err(Fail::Mem)?;
            } else {
                let old = st.st.vars[fvid as usize];
                st.st.vars[fvid as usize] = val;
                st.st.call_vals.try_push(old).map_err(Fail::Mem)?;
            }
            st.st.alias.try_push(pack_u64(fvid, aid)).map_err(Fail::Mem)?;
        }
        Ok(())
    })();
    st.res(r)?;
    st.st.set_ret(Val::Uninit);
    let boundary = st.st.ctrl.len();
    st.push_ctrl(Ctrl::Slice { start: f.bstart, idx: 0, count: f.bcount as u16 })?;
    Ok((synth0, boundary))
}

/// Serves one file `getline` for the normalized path in `gl_norm`: a cached cursor first,
/// then the failed-open marker, then a first open charged to the shared input budget.
#[inline(never)]
fn proceed_file(st: &mut Ctx<'_>, vals: &mut KVec<Val>, tasks: &mut KVec<Task>, dest: u32) -> ERes<f64> {
    if let Some(ix) = st.st.cursor_ix(st.st.gl_norm.as_slice()) {
        return deliver_cursor(st, vals, dest, ix);
    }
    if st.st.open_failed { st.st.open_failed = false; return Ok(-1.0); }
    if st.st.cursors.len() as u64 >= st.st.limits.max_fd {
        return Err(st.set_fail(raw_limit(st.budget, b"awk: file cursor", st.st.limits.max_fd, false, "maxFileDescriptors")));
    }
    if st.runner.suspends() {
        // First open: park the evaluator stacks and let the frame poll
        // the metered read; `Fail::GlobHost` is the internal suspend sentinel here.
        st.push_t(tasks, Task::GetlineResume(dest))?;
        st.st.pend_open = true;
        return Err(st.set_fail(Fail::GlobHost));
    }
    let (max, cap) = (st.st.rem_input, st.st.limits.max_input);
    let r = st.runner.read_file_sync(st.st.gl_norm.as_slice(), max, cap);
    match st.res(r)? {
        None => Ok(-1.0),
        Some(chunks) => {
            st.st.rem_input = st.st.rem_input.saturating_sub(chunks.len());
            let norm = core::mem::replace(&mut st.st.gl_norm, KBytes::new_in(st.budget));
            let r = st.st.install_cursor(norm.as_slice(), chunks);
            st.st.gl_norm = norm;
            st.res(r)?;
            let ix = st.st.cursors.len() - 1;
            deliver_cursor(st, vals, dest, ix)
        }
    }
}

/// Serves one file `getline` whose normalized path is in `gl_norm`, pushing its result.
#[inline(never)]
fn serve_file(st: &mut Ctx<'_>, vals: &mut KVec<Val>, tasks: &mut KVec<Task>, dest: u32) -> ERes<()> {
    let rc = proceed_file(st, vals, tasks, dest)?;
    st.push_v(vals, Val::Num(rc))
}

/// Extracts the next record of one cached cursor and delivers it to the destination.
#[inline(never)]
fn deliver_cursor(st: &mut Ctx<'_>, vals: &mut KVec<Val>, dest: u32, ix: usize) -> ERes<f64> {
    let r = st.st.cursor_next(ix, &mut *st.runner);
    if !st.res(r)? { return Ok(0.0); }
    let r = st.st.apply_getline_record(dest, st.prog, &mut *st.runner, vals, false);
    st.res(r)
}

#[inline(never)]
fn eval_task_slow(st: &mut Ctx<'_>, vals: &mut KVec<Val>, task: Task) -> ERes<()> {
    let budget = st.budget;
    match task {
        Task::Call(fi, pstart, pcount) => {
            let base = vals.len().saturating_sub(pcount as usize);
            let out = call_user(st, vals, st.prog.funcs.as_slice()[fi as usize], pstart, pcount, base)?;
            for _ in 0..pcount { if let Some(v) = vals.pop() { st.st.drop_val(v); } }
            st.push_v(vals, out)
        }
        Task::ArrRead(vid) => { pop_key(st, vals)?; let r = st.st.arr_get_tmp(vid); let out = st.res(r)?; st.push_v(vals, out) }
        Task::InKey(vid) => { pop_key(st, vals)?; let hit = st.st.arr_has(vid, st.st.tmp_rec.as_slice()); st.push_bool(vals, hit) }
        Task::InTuple(vid, count) => {
            let (n, base) = (count as usize, vals.len().saturating_sub(count as usize));
            let r = (|| -> Res<bool> {
                let (s, strs) = (&mut *st.st, st.prog.strs.as_slice()); s.tmp_rec.clear();
                // The SUBSEP join: a separator precedes every key but the first.
                for k in 0..n {
                    if k > 0 {
                        let sl = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, budget, s.vars[super::VAR_SUBSEP], &mut s.tmp_b)?;
                        check_str(s.tmp_rec.len().saturating_add(sl.len()), s.limits.max_str, budget)?;
                        s.tmp_rec.try_extend_from_slice(sl).map_err(Fail::Mem)?;
                    }
                    let sl = val_slice(s.str_pool.as_slice(), s.rec0.as_slice(), strs, budget, vals[base + k], &mut s.tmp_a)?;
                    check_str(s.tmp_rec.len().saturating_add(sl.len()), s.limits.max_str, budget)?;
                    s.tmp_rec.try_extend_from_slice(sl).map_err(Fail::Mem)?;
                }
                Ok(s.arr_has(vid, s.tmp_rec.as_slice()))
            })();
            for _ in 0..n { if let Some(v) = vals.pop() { st.st.drop_val(v); } }
            let hit = st.res(r)?; st.push_bool(vals, hit)
        }
        Task::AssignArrApply(op, vid) => {
            let (idx_v, rhs) = (st.pop_v(vals)?, st.pop_v(vals)?);
            let r = val_to_tmp_rec(&mut st.st, st.prog.strs.as_slice(), budget, idx_v); st.st.drop_val(idx_v);
            if let Err(f) = r { st.st.drop_val(rhs); return Err(st.set_fail(f)); }
            let out = if matches!(op, AssignOp::Eq) { rhs } else {
                let old = match st.st.arr_get_tmp(vid) { Ok(v) => v, Err(f) => { st.st.drop_val(rhs); return Err(st.set_fail(f)); } };
                let v = apply_assign(&mut st.st, st.prog, op, old, rhs); st.st.drop_val(old); v
            };
            if let Err(f) = st.st.arr_set_tmp(vid, out) { st.st.drop_val(out); return Err(st.set_fail(f)); }
            st.push_v(vals, out)
        }
        Task::IncArr(vid, is_inc, is_post) => {
            pop_key(st, vals)?; let r = st.st.arr_get_tmp(vid); let old_v = st.res(r)?;
            let (new_v, ret_v) = inc_step(&st.st, st.prog, old_v, is_inc, is_post); st.st.drop_val(old_v);
            let r = st.st.arr_set_tmp(vid, new_v); st.res(r)?; st.push_v(vals, ret_v)
        }
        Task::MatchLit(op, rid) => { st.hit(Cov::Regex as u8)?; pop_key(st, vals)?; let hit = st.match_lit(rid, true)?; st.push_bool(vals, if matches!(op, BinOp::NotMatch) { !hit } else { hit }) }
        Task::AssignFieldVal(op) => {
            let idx = st.pop_num(vals)?; let rhs = st.pop_v(vals)?; let r = st.st.pin_recs(vals.as_mut_slice()); st.res(r)?;
            let fv = st.read_field(idx); let out = apply_assign(&mut st.st, st.prog, op, fv, rhs);
            // Pin a record-span result: the store rebuilds the record under the span.
            let r = st.st.pin_one(out); let out = st.res(r)?; st.write_field_val(idx, out)?; st.push_v(vals, out)
        }
        Task::IncField(is_inc, is_post) => {
            let idx = st.pop_num(vals)?; let r = st.st.pin_recs(vals.as_mut_slice()); st.res(r)?;
            let (new_v, ret_v) = inc_step(&st.st, st.prog, st.read_field(idx), is_inc, is_post);
            st.write_field_val(idx, new_v)?; st.push_v(vals, ret_v)
        }
        _ => Ok(()),
    }
}

#[inline(never)]
fn eval_loop_cont(st: &mut Ctx<'_>, vals: &mut KVec<Val>, tasks: &mut KVec<Task>) -> ERes<Val> {
    let mut ticks = 0u64;
    while let Some(task) = tasks.pop() {
        ticks += 1;
        if ticks == 64 { st.work_u(64)?; ticks = 0; }
        if st.err_code != 0 { return Ok(Val::Uninit); }
        match task {
            Task::Eval(id) => eval_push(st, vals, tasks, id)?,
            Task::FieldRead => { let n = st.pop_num(vals)?; st.push_v(vals, st.read_field(n))?; }
            Task::Unary(UnOp::Not) => { let b = !st.pop_bool(vals)?; st.push_bool(vals, b)?; }
            Task::Unary(op) => { let n = st.pop_num(vals)?; st.push_v(vals, Val::Num(if matches!(op, UnOp::Neg) { -n } else { n }))?; }
            Task::BinaryRhs(op @ (BinOp::And | BinOp::Or), rhs) => {
                let want = matches!(op, BinOp::Or);
                if st.pop_bool(vals)? == want { st.push_bool(vals, want)?; } else { st.push_eval(tasks, Task::ToBool, rhs)?; }
            }
            Task::BinaryRhs(op, rhs) => st.push_eval(tasks, Task::BinaryApply(op), rhs)?,
            Task::ToBool => { let b = st.pop_bool(vals)?; st.push_bool(vals, b)?; }
            Task::BinaryApply(op) => { let (rhs, lhs) = (st.pop_v(vals)?, st.pop_v(vals)?); let out = eval_binary(st, op, lhs, rhs)?; st.push_v(vals, out)?; }
            Task::TernaryBranch(t, e) => { let b = st.pop_bool(vals)?; st.push_t(tasks, Task::Eval(if b { t } else { e }))?; }
            Task::AssignVar(op, vid) => {
                let (rhs, old) = (st.pop_v(vals)?, st.vars[vid as usize]);
                let mut out = apply_assign(&mut st.st, st.prog, op, old, rhs);
                // An NF store rebuilds the record: pin the result and the live stack first.
                if vid as usize == VAR_NF { let r = st.st.pin_one(out); out = st.res(r)?; let r = st.st.pin_recs(vals.as_mut_slice()); st.res(r)?; }
                let r = st.st.write_var(st.prog, vid as usize, out); st.res(r)?; st.push_v(vals, out)?;
            }
            Task::AssignFieldRhs(op, idx_e) => st.push_eval(tasks, Task::AssignFieldVal(op), idx_e)?,
            Task::AssignArrRhs(op, vid, idx_e) => st.push_eval(tasks, Task::AssignArrApply(op, vid), idx_e)?,
            Task::TupleKeep(c) => { let l = st.pop_v(vals)?; for _ in 1..c { let v = st.pop_v(vals)?; st.st.drop_val(v); } st.push_v(vals, l)?; }
            Task::GetlineSrc(dest, pipe) => {
                let v = st.pop_v(vals)?;
                let r = path_bytes(&mut st.st, st.prog, v);
                st.st.drop_val(v);
                let p = st.res(r)?;
                st.st.gl_pipe = pipe;
                if pipe {
                    st.st.gl_norm = p;
                } else {
                    let r = st.runner.norm(p.as_slice(), &mut st.st.gl_norm);
                    st.res(r)?;
                }
                st.st.open_failed = false;
                serve_file(st, vals, tasks, dest)?;
            }
            Task::GetlineResume(dest) => serve_file(st, vals, tasks, dest)?,
            _ => if eval_task_slow(st, vals, task).is_err() {
                // Popping this task left room to put it back.
                if st.st.pend_open { st.push_t(tasks, task)?; }
                return Err(());
            },
        }
    }
    if ticks > 0 { st.work_u(ticks)?; }
    st.pop_v(vals)
}

fn strip_bom_chunks(chunks: &mut KChunks) {
    let mut bom = [0u8; 3];
    if chunks.read_at(0, &mut bom) == 3 && bom == *b"\xef\xbb\xbf" { chunks.drain_front(3, |_| {}); }
}

/// Extracts one raw LF record from `chunks` at `pos` into `out` (LF excluded, CR kept).
/// Charges one work unit per 256-byte window scanned.
#[inline(never)]
fn next_line(chunks: &KChunks, pos: &mut u64, out: &mut KBytes, runner: &mut dyn Runner) -> Res<bool> {
    out.clear();
    loop {
        let mut buf = [0u8; 256];
        let n = chunks.read_at(*pos, &mut buf);
        if n == 0 { return Ok(!out.is_empty()); }
        runner.work(1)?;
        if let Some(i) = buf[..n].iter().position(|&c| c == b'\n') {
            out.try_extend_from_slice(&buf[..i]).map_err(Fail::Mem)?;
            *pos += (i + 1) as u64;
            return Ok(true);
        }
        out.try_extend_from_slice(&buf[..n]).map_err(Fail::Mem)?;
        *pos += n as u64;
    }
}

fn decode_into(out: &mut KBytes, raw: &[u8]) -> Res<()> {
    out.clear();
    if raw.is_ascii() { return out.try_extend_from_slice(raw).map_err(Fail::Mem); }
    for c in raw.utf8_chunks() {
        out.try_extend_from_slice(c.valid().as_bytes()).map_err(Fail::Mem)?;
        if !c.invalid().is_empty() { out.try_extend_from_slice("\u{fffd}".as_bytes()).map_err(Fail::Mem)?; }
    }
    Ok(())
}

/// Materialises one value as a redirect path in an owned buffer.
#[inline(never)]
fn path_bytes(st: &mut State, prog: &Program, v: Val) -> Res<KBytes> {
    let mut out = KBytes::new_in(&st.budget);
    let s = val_slice(st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice(), &st.budget, v, &mut st.tmp_a)?;
    out.try_extend_from_slice(s).map_err(Fail::Mem)?;
    Ok(out)
}

/// Queues one write to a redirect target: the first write to a path truncates and every
/// later one appends (a `close` does not reset that). The path is resolved once, through
/// the VFS, so aliases of one file share a single target.
#[inline(never)]
fn queue_write(st: &mut State, runner: &mut dyn Runner, path: &[u8], data: &[u8], append: bool) -> Res<()> {
    let mut norm = KBytes::new_in(&st.budget);
    runner.norm(path, &mut norm)?;
    let mut tid = u32::MAX;
    for i in 0..st.targets.len() {
        if st.targets[i].as_slice() == norm.as_slice() { tid = i as u32; break; }
    }
    // A path already in `targets` has been written: later writes append.
    let append = append || tid != u32::MAX;
    if tid == u32::MAX {
        if st.targets.len() as u64 >= st.limits.max_fd {
            return Err(super::cmd_limit(&st.budget, b"redirect target", st.limits.max_fd, "maxFileDescriptors"));
        }
        tid = st.targets.len() as u32;
        st.targets.try_push(norm).map_err(Fail::Mem)?;
    }
    let start = u32::try_from(st.wbuf.len()).map_err(|_| Fail::Mem(MemError::Overflow))?;
    if start >= WQ_APPEND { return Err(super::cmd_limit(&st.budget, b"redirect target", u64::from(WQ_APPEND), "maxFileSystemBytes")); }
    st.wbuf.try_extend_from_slice(data).map_err(Fail::Mem)?;
    st.wq.try_push(pack_u64(tid, start | if append { WQ_APPEND } else { 0 })).map_err(Fail::Mem)
}

/// Formats one `printf` argument list with the shared formatter.
#[inline(never)]
fn fmt_printf(st: &mut State, prog: &Program, runner: &mut dyn Runner, vals: &[Val]) -> Res<KVec<u8>> {
    let budget = st.budget.clone();
    let lim = st.limits;
    let cap = lim.max_str.min(lim.max_out).min(usize::MAX as u64) as usize;
    let fmt_lim = if lim.max_str <= lim.max_out { "maxStringLength" } else { "maxOutputSize" };
    let mut fbuf = KBytes::new_in(&budget);
    let (pool, rec0, strs) = (st.str_pool.as_slice(), st.rec0.as_slice(), prog.strs.as_slice());
    let fmtv = vals.first().copied().unwrap_or(Val::Uninit);
    let fmt = match raw_slice(pool, rec0, strs, fmtv) {
        Some(s) => s,
        None => {
            if let Val::Num(n) = fmtv {
                fbuf.try_extend_from_slice(f64_to_js_text(n, &budget).map_err(Fail::Mem)?.as_bytes()).map_err(Fail::Mem)?;
            }
            fbuf.as_slice()
        }
    };
    let mut args: KVec<AwkArg<'_>> = KVec::new_in(&budget);
    let mut failed = None;
    for &v in vals.iter().skip(1) {
        let a = match v {
            Val::Num(n) => AwkArg::Num(n),
            _ => AwkArg::Str(raw_slice(pool, rec0, strs, v).unwrap_or(b"")),
        };
        if let Err(m) = args.try_push(a) { failed = Some(Fail::Mem(m)); break; }
    }
    let out = match failed {
        Some(f) => Err(f),
        None => {
            let mut werr: Option<Fail> = None;
            let mut work = |u: u64| match runner.work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
            format_awk_printf(fmt, args.as_slice(), cap, &budget, &mut work).map_err(|e| map_fmt_err(e, &budget, werr, fmt_lim))
        }
    };
    // The `State::release` idiom: the block is freed without the `KVec<AwkArg>` drop glue.
    args.clear(); args.shrink_to_fit(); core::mem::forget(args);
    out
}

fn map_fmt_err(e: FormatLimitKind, budget: &Budget, werr: Option<Fail>, fmt_lim: &'static str) -> Fail {
    if let Some(f) = werr { return f; }
    let (what, val, bytes): (&[u8], u64, bool) = match e {
        FormatLimitKind::Mem(m) => return Fail::Mem(m),
        FormatLimitKind::Width { limit_bytes } => (b"awk: printf width", limit_bytes as u64, true),
        FormatLimitKind::Precision { limit_bytes } => (b"awk: printf precision", limit_bytes as u64, true),
        FormatLimitKind::FormattedValueSize { limit_bytes } => (b"awk: formatted string size", limit_bytes as u64, true),
        FormatLimitKind::AwkFloatPrecision => return float_precision_limit(budget, fmt_lim),
        _ => return Fail::Output,
    };
    raw_limit(budget, what, val, bytes, fmt_lim)
}

#[inline(never)]
fn print_val(pool: &[KBytes], rec0: &[u8], strs: &[KBytes], out: &mut KBytes, lim: RunLimits, budget: &Budget, v: Val, ofmt: &[u8], work: &mut dyn FnMut(u64) -> Res<()>) -> Res<()> {
    if let Some(s) = raw_slice(pool, rec0, strs, v) { return push_out(out, s, lim.max_out); }
    let Val::Num(n) = v else { return Ok(()); };
    if n.is_infinite() { return push_out(out, if n > 0.0 { b"Infinity" } else { b"-Infinity" }, lim.max_out); }
    if n == f64_trunc(n) && n.abs() < 1e16 {
        let s = f64_to_js_text(if n == 0.0 { 0.0 } else { n }, budget).map_err(Fail::Mem)?;
        return push_out(out, s.as_bytes(), lim.max_out);
    }
    let cap = lim.max_str.min(lim.max_out).min(usize::MAX as u64) as usize;
    let fmt_lim = if lim.max_str <= lim.max_out { "maxStringLength" } else { "maxOutputSize" };
    let mut werr = None;
    let mut fwork = |u| match work(u) { Ok(()) => Ok(()), Err(e) => { werr = Some(e); Err(()) } };
    let formatted = format_awk_printf(ofmt, &[AwkArg::Num(n)], cap, budget, &mut fwork)
        .map_err(|e| map_fmt_err(e, budget, werr, fmt_lim))?;
    push_out(out, formatted.as_slice(), lim.max_out)
}

/// Native-entry runner: explicit files resolve against the preloaded sources.
#[cfg(test)]
struct SrcRunner<'a> { sources: &'a [(&'a [u8], &'a [u8])], budget: Budget }
#[cfg(test)]
impl Runner for SrcRunner<'_> {
    fn work(&mut self, _: u64) -> Res<()> { Ok(()) }
    fn cov(&mut self, _: &str) -> Res<()> { Ok(()) }
    fn norm(&mut self, path: &[u8], out: &mut KBytes) -> Res<()> {
        out.clear(); out.try_extend_from_slice(path).map_err(Fail::Mem)
    }
    fn suspends(&self) -> bool { false }
    fn read_file_sync(&mut self, path: &[u8], _max: u64, _cap: u64) -> Result<Option<KChunks>, Fail> {
        match self.sources.iter().find(|(n, _)| *n == path) {
            Some((_, data)) => {
                let mut chunks = KChunks::new_in(&self.budget);
                chunks.try_append(data).map_err(Fail::Mem)?;
                Ok(Some(chunks))
            }
            None => Ok(None),
        }
    }
}

#[cfg(test)]
struct NoopRunner;
#[cfg(test)]
impl Runner for NoopRunner {
    fn work(&mut self, _: u64) -> Res<()> { Ok(()) }
    fn cov(&mut self, _: &str) -> Res<()> { Ok(()) }
    fn norm(&mut self, path: &[u8], out: &mut KBytes) -> Res<()> {
        out.clear(); out.try_extend_from_slice(path).map_err(Fail::Mem)
    }
}

#[cfg(test)]
pub(crate) fn execute(budget: &Budget, prog: &Program, sources: &[(&[u8], &[u8])]) -> Res<(i32, KBytes, KBytes)> {
    let mut args = KVec::new_in(budget);
    if !(sources.is_empty() || (sources.len() == 1 && sources[0].0.is_empty())) {
        for &(n, _) in sources { args.try_push(bytes_in(n, budget).map_err(Fail::Mem)?).map_err(Fail::Mem)?; }
    }
    let env = Env::new_in(budget);
    let (mut st, mut noop) = (State::idle(budget), SrcRunner { sources, budget: budget.clone() });
    st.init(prog, args.as_slice(), &env, RunLimits::default())?;
    while matches!(st.run_blocks(prog, prog.begins.as_slice(), &mut noop, false)?, RunOut::Yield) {}
    if st.err_code != 0 { return Ok((st.err_code, st.out, st.err_msg)); }
    if !st.exiting && (!prog.rules.is_empty() || !prog.ends.is_empty()) {
        let empty_stdin: [(&[u8], &[u8]); 1] = [(b"", b"")];
        let mut rec = KBytes::new_in(budget);
        for &(name, raw) in if sources.is_empty() { empty_stdin.as_slice() } else { sources } {
            st.set_filename(name)?;
            let mut chunks = KChunks::new_in(budget);
            chunks.try_append(raw).map_err(Fail::Mem)?;
            st.set_main_source(chunks);
            while st.main_next(&mut rec, &mut noop)? {
                let mut out = st.step_record(prog, rec.as_slice(), &mut noop, false)?;
                while matches!(out, RunOut::Yield) { out = st.resume_record(prog, &mut noop, false)?; }
                if st.err_code != 0 { return Ok((st.err_code, st.out, st.err_msg)); }
                if st.exiting { break; }
                if st.next_file { st.next_file = false; break; }
            }
            if st.exiting { break; }
        }
    }
    st.exiting = false;
    st.blk_ix = 0;
    while matches!(st.run_blocks(prog, prog.ends.as_slice(), &mut noop, false)?, RunOut::Yield) {}
    let code = if st.err_code != 0 { st.err_code } else { st.exit_code };
    Ok((code, st.out, st.err_msg))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exp_f64_high_exponent_k1024() -> Result<(), &'static str> {
        let mid = exp_f64(709.5);
        if !mid.is_finite() || mid <= 1.3e308 || mid >= 1.4e308 {
            return Err("exp_f64(709.5) out of expected finite range");
        }
        let near = exp_f64(709.7827);
        if !near.is_finite() || near <= 1.7e308 {
            return Err("exp_f64(709.7827) should be finite near f64::MAX");
        }
        if !exp_f64(709.7828).is_infinite() {
            return Err("exp_f64(709.7828) should overflow to infinity");
        }
        Ok(())
    }

    #[test]
    fn pin_one_keeps_the_string_pool_bounded_over_10000_operations() -> Result<(), &'static str> {
        let budget = crate::mem::Budget::root(crate::mem::LimitId::HEADROOM, 1 << 30).map_err(|_| "budget")?;
        let mut st = State::idle(&budget);
        let payload = [b'a'; 4096];
        st.rec0.try_extend_from_slice(&payload).map_err(|_| "record bytes")?;
        // Each operation mirrors a pin site: the caller owns one pooled string (or one
        // record span), the site pins it, and the consumer drops the result once. Ten
        // thousand such operations must reuse the same slot instead of leaking one
        // reference (and its 4096 bytes) per operation.
        for _ in 0..10_000 {
            let owned = st.alloc_slot(&payload).map_err(|_| "alloc owned string")?;
            let pinned = st.pin_one(Val::Str(owned)).map_err(|_| "pin owned string")?;
            st.drop_val(pinned);
            let pinned = st.pin_one(Val::Rec(0, payload.len() as u32)).map_err(|_| "pin record span")?;
            st.drop_val(pinned);
        }
        if st.str_pool.len() != 1 {
            return Err("string pool grew over 10000 pin operations");
        }
        for &rc in st.str_rc.iter() {
            if rc != 0 {
                return Err("a pooled string kept a surplus reference over 10000 pin operations");
            }
        }
        Ok(())
    }
    /// A user call binds formals, aliases an array and returns a fresh pooled string on
    /// every iteration: any surplus reference keeps its slot alive, so the same loop with
    /// and without the call must stay within a constant distance.
    #[test]
    fn repeated_calls_release_their_arguments_and_results() -> Result<(), &'static str> {
        let peak = |call: bool| -> Result<u64, &'static str> {
            let budget = crate::mem::Budget::root(crate::mem::LimitId::HEADROOM, 64 << 20).map_err(|_| "budget")?;
            let body = if call { "x = f(arr, i)" } else { "x = i" };
            let src = format!(
                "function f(a, b) {{ a[1] = b; return \"k\" b }} BEGIN {{ for (i = 0; i < 2000; i++) {{ {body}; printf \"%d\", x > \"out\" }} }}"
            );
            let caps = crate::cmd::cmd_awk::Caps::roomy();
            let (code, out, err) = crate::cmd::cmd_awk::core::run_sources(src.as_bytes(), &[], &budget, &caps);
            if code != 0 || !out.is_empty() || !err.is_empty() { return Err("call loop failed"); }
            Ok(budget.used())
        };
        let plain = peak(false)?;
        let called = peak(true)?;
        if called > plain.saturating_add(32 * 1024) {
            return Err("repeated calls kept arguments or results alive");
        }
        Ok(())
    }

    struct YieldRunner { polls: u64, yields: u64 }
    impl Runner for YieldRunner {
        fn work(&mut self, _: u64) -> Res<()> { Ok(()) }
        fn cov(&mut self, _: &str) -> Res<()> { Ok(()) }
        fn norm(&mut self, path: &[u8], out: &mut KBytes) -> Res<()> {
            out.clear(); out.try_extend_from_slice(path).map_err(Fail::Mem)
        }
        fn poll_yield(&mut self) -> bool {
            self.polls += 1;
            if self.polls % 7 == 0 { self.yields += 1; true } else { false }
        }
    }

    fn parse_test_prog(budget: &Budget, src: &[u8]) -> Result<Program, &'static str> {
        let caps = super::super::Caps::roomy();
        let mut prog = Program::empty(budget);
        super::super::parse_program(src, budget, &caps, &mut prog, &mut |_| Ok(()))
            .map_err(|_| "parse")?;
        Ok(prog)
    }

    #[test]
    fn pump_suspends_inside_loops_snapshot_and_delete() -> Result<(), &'static str> {
        let cases: &[(&[u8], &[u8], u64)] = &[
            (b"BEGIN { for(i=0;i<100000;i++); print i }", b"100000\n", 1000),
            (b"BEGIN { for(j=0;j<1000;j++) a[j]=j; s=0; for(k in a) s+=a[k]; delete a; print s, (\"0\" in a) }", b"499500 0\n", 50),
        ];
        for &(src, want, min_yields) in cases {
            let budget = crate::mem::Budget::root(crate::mem::LimitId::HEADROOM, 1 << 30).map_err(|_| "budget")?;
            let prog = parse_test_prog(&budget, src)?;
            let env = Env::new_in(&budget);
            let mut st = State::idle(&budget);
            st.init(&prog, &[], &env, RunLimits::default()).map_err(|_| "init")?;
            let mut runner = YieldRunner { polls: 0, yields: 0 };
            let mut guard = 0u64;
            loop {
                guard += 1;
                if guard > 20_000_000 { return Err("pump did not finish"); }
                match st.run_blocks(&prog, prog.begins.as_slice(), &mut runner, false).map_err(|_| "run")? {
                    RunOut::Done => break,
                    RunOut::Yield => {}
                }
            }
            if st.out.as_slice() != want { return Err("unexpected output"); }
            if runner.yields <= min_yields { return Err("pump barely suspended inside the operations"); }
            if !st.ctrl.is_empty() { return Err("control stack not empty after completion"); }
        }
        Ok(())
    }

    #[test]
    fn counter_overwrite_keeps_the_string_pool_bounded() -> Result<(), &'static str> {
        let budget = crate::mem::Budget::root(crate::mem::LimitId::HEADROOM, 1 << 30).map_err(|_| "budget")?;
        let prog = parse_test_prog(&budget, b"{ NR=$1; FNR=$1 }")?;
        let env = Env::new_in(&budget);
        let mut st = State::idle(&budget);
        st.init(&prog, &[], &env, RunLimits::default()).map_err(|_| "init")?;
        let mut noop = NoopRunner;
        let line = [b'x'; 200];
        for name in [b"a".as_slice(), b"b".as_slice()] {
            st.set_filename(name).map_err(|_| "filename")?;
            for _ in 0..5000 {
                let mut out = st.step_record(&prog, &line, &mut noop, false).map_err(|_| "record")?;
                while matches!(out, RunOut::Yield) {
                    out = st.resume_record(&prog, &mut noop, false).map_err(|_| "resume")?;
                }
            }
        }
        if st.str_pool.len() > 64 { return Err("string pool grew over counter overwrites"); }
        Ok(())
    }
}
