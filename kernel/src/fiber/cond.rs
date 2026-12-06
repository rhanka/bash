//! Iterative, host-suspendable evaluator for `[[ ... ]]` (`Command::Conditional`).
use super::super::param::{Src, WordEval};
use super::super::predicate::{eval_binary_simple, test_op_of_unary, test_predicate, StatProbe, TestOp};
use super::super::syntax::{CondBinOp, CondExpr, CondId, CondUnaryOp, WordId, WordPart};
use super::super::*;
use super::Frame;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::limits::I_CALL_DEPTH;
use crate::regex::{CompileLimits, CompiledRegex, MatchError, RegexError, RegexFlags, RegexMode};

const PATTERN_META: &[u8] = b"*?[]()|\\";
const REGEX_META: &[u8] = b"\\^$.*+?()[]{}|";

fn rhs_escape_meta(op: CondBinOp, part: &WordPart) -> Option<&'static [u8]> {
    match op {
        CondBinOp::StrEq | CondBinOp::StrNe
            if matches!(
                part,
                WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) | WordPart::DoubleQuoted(_) | WordPart::Escaped(_)
            ) =>
        {
            Some(PATTERN_META)
        }
        CondBinOp::RegexMatch if matches!(part, WordPart::Escaped(_) | WordPart::TildeExpand { .. }) => {
            Some(REGEX_META)
        }
        _ => None,
    }
}

enum CondTask {
    Eval(CondId),
    Not,
    Logic { and: bool, rhs: CondId },
    WaitStat(TestOp),
    BinaryRhs { op: CondBinOp, lhs: KBytes, rhs: WordId },
    BinaryRhsEsc { op: CondBinOp, lhs: KBytes, rhs: WordId, idx: u32, buf: KBytes, units: u64 },
}

pub(super) struct CondState { tasks: KVec<CondTask>, vals: KVec<bool>, ev: Option<KBox<WordEval>> }

impl Fiber {
    pub(super) fn start_conditional(&mut self, expr: CondId) -> Result<(), Fail> {
        let mut tasks = KVec::new_in(&self.live);
        tasks.try_push(CondTask::Eval(expr))?;
        let st = CondState { tasks, vals: KVec::new_in(&self.live), ev: None };
        self.vm.frames.try_push(Frame::Conditional(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))?;
        Ok(())
    }

    fn suspend_cond(&mut self, ast: &Ast, mut st: KBox<CondState>, task: CondTask) -> Result<Option<Step>, Fail> {
        let req = self.vm.subst_req.take();
        st.tasks.try_push(task)?;
        self.vm.frames.try_push(Frame::Conditional(st))?;
        let Some(part) = req else { return Ok(Some(Step::OutOfFuel)) };
        if let Err(e) = self.start_subst(ast, part, 1) {
            self.vm.frames.pop();
            return Err(e);
        }
        Ok(None)
    }

    pub(super) fn step_conditional(&mut self, program: &Program, st: KBox<CondState>) -> Result<Option<Step>, Fail> {
        match self.step_conditional_inner(program, st) {
            Err(Fail::Arith(m)) => {
                self.write_arith_error(&m, false)?;
                Ok(None)
            }
            res => res,
        }
    }

    fn step_conditional_inner(&mut self, program: &Program, mut st: KBox<CondState>) -> Result<Option<Step>, Fail> {
        let ast = &program.ast;
        loop {
            let Some(task) = st.tasks.pop() else {
                self.last_exit = i32::from(!st.vals.pop().unwrap_or(false));
                return Ok(None);
            };
            if st.ev.is_none() && !matches!(task, CondTask::WaitStat(_)) && !self.tick() {
                st.tasks.try_push(task)?;
                self.vm.frames.try_push(Frame::Conditional(st))?;
                return Ok(Some(Step::OutOfFuel));
            }
            match task {
                CondTask::Not => if let Some(v) = st.vals.last_mut() { *v = !*v; }
                CondTask::Logic { and, rhs } => {
                    let lhs = st.vals.pop().unwrap_or(false);
                    if (and && !lhs) || (!and && lhs) { st.vals.try_push(lhs)?; }
                    else { st.tasks.try_push(CondTask::Eval(rhs))?; }
                }
                CondTask::WaitStat(op) => st.vals.try_push(test_predicate(op, self.vm.stat_reply.take().flatten()))?,
                CondTask::BinaryRhs { op, lhs, rhs } => {
                    let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(rhs), false, false))? else {
                        return self.suspend_cond(ast, st, CondTask::BinaryRhs { op, lhs, rhs });
                    };
                    let r = done.take_scalar(self);
                    let Some(ok) = self.eval_cond_binary(op, &lhs, &r)? else { return Ok(None); };
                    st.vals.try_push(ok)?;
                }
                CondTask::BinaryRhsEsc { op, lhs, rhs, mut idx, mut buf, mut units } => {
                    let parts = &ast.parts[ast.words[rhs.0 as usize].parts.range()];
                    while let Some(&part) = parts.get(idx as usize) {
                        let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::One(part, false), false, false))? else {
                            return self.suspend_cond(ast, st, CondTask::BinaryRhsEsc { op, lhs, rhs, idx, buf, units });
                        };
                        let val = done.take_scalar(self);
                        self.charge_work(1 + (val.len() / BYTE_CHUNK) as u64)?;
                        units += utf16_len(&val);
                        if units > self.shell.lim.vals[I_STRING_LENGTH] {
                            return Err(Fail::StringLength);
                        }
                        if let Some(meta) = rhs_escape_meta(op, &part) {
                            for &c in val.iter() {
                                if meta.contains(&c) {
                                    buf.try_push(b'\\')?;
                                }
                                buf.try_push(c)?;
                            }
                        } else {
                            buf.try_extend_from_slice(&val)?;
                        }
                        idx += 1;
                    }
                    let Some(ok) = self.eval_cond_binary(op, &lhs, &buf)? else { return Ok(None); };
                    st.vals.try_push(ok)?;
                }
                CondTask::Eval(id) => match ast.cond_nodes[id.0 as usize] {
                    CondExpr::Not(mut inner) => {
                        let mut flip = true;
                        while let CondExpr::Not(next) = ast.cond_nodes[inner.0 as usize] { flip = !flip; inner = next; }
                        if flip { st.tasks.try_push(CondTask::Not)?; }
                        st.tasks.try_push(CondTask::Eval(inner))?;
                    }
                    CondExpr::Group(inner) => st.tasks.try_push(CondTask::Eval(inner))?,
                    CondExpr::And { left, right } => {
                        st.tasks.try_push(CondTask::Logic { and: true, rhs: right })?;
                        st.tasks.try_push(CondTask::Eval(left))?;
                    }
                    CondExpr::Or { left, right } => {
                        st.tasks.try_push(CondTask::Logic { and: false, rhs: right })?;
                        st.tasks.try_push(CondTask::Eval(left))?;
                    }
                    CondExpr::Word(w) | CondExpr::Binary { left: w, .. } | CondExpr::Unary { operand: w, .. } => {
                        let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(w), false, false))? else {
                            return self.suspend_cond(ast, st, CondTask::Eval(id));
                        };
                        let v = done.take_scalar(self);
                        match ast.cond_nodes[id.0 as usize] {
                            CondExpr::Word(_) => st.vals.try_push(!v.is_empty())?,
                            CondExpr::Binary { op, right, .. } => {
                                let task = if matches!(op, CondBinOp::StrEq | CondBinOp::StrNe | CondBinOp::RegexMatch) {
                                    CondTask::BinaryRhsEsc { op, lhs: v, rhs: right, idx: 0, buf: KBytes::new_in(&self.live), units: 0 }
                                } else {
                                    CondTask::BinaryRhs { op, lhs: v, rhs: right }
                                };
                                st.tasks.try_push(task)?;
                            }
                            CondExpr::Unary { op, .. } => {
                                if let Some(pred) = test_op_of_unary(op) {
                                    if pred == TestOp::NotStored || v.is_empty() || v.contains(&0) {
                                        st.vals.try_push(false)?;
                                    } else if let Some(step) = self.probe_cond_stat(pred, &v, &mut st)? {
                                        self.vm.frames.try_push(Frame::Conditional(st))?;
                                        return Ok(Some(step));
                                    }
                                } else {
                                    st.vals.try_push(match op {
                                        CondUnaryOp::EmptyZ => v.is_empty(),
                                        CondUnaryOp::NonEmptyN => !v.is_empty(),
                                        CondUnaryOp::VarSetV => self.env.get(&v).is_some() || self.arrays.arrays.contains_key(&v),
                                        _ => false,
                                    })?;
                                }
                            }
                            _ => unreachable!(),
                        }
                    }
                },
            }
        }
    }

    fn probe_cond_stat(&mut self, pred: TestOp, path: &[u8], st: &mut CondState) -> Result<Option<Step>, Fail> {
        let mut ctx = CmdCtx { fiber: self, xpg_echo: false };
        let mut access = VfsAccess::stat(&ctx, path, pred.follow())?;
        match access.poll(&mut ctx, None)? {
            VfsPoll::Ready(res) => {
                let info = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                st.vals.try_push(test_predicate(pred, info))?;
                Ok(None)
            }
            VfsPoll::Pending(poll) => {
                drop(ctx);
                st.tasks.try_push(CondTask::WaitStat(pred))?;
                let probe = KBox::try_new_in(StatProbe { access }, &self.live).map_err(|(_, e)| e)?;
                self.active = Some(crate::kbox_unsize!(probe, dyn CmdFrame));
                Ok(Some(match poll {
                    CmdPoll::Host(req) => self.host(Pending::Kernel, req),
                    CmdPoll::Yield | CmdPoll::Done(_) => Step::OutOfFuel,
                }))
            }
        }
    }

    fn eval_cond_binary(&mut self, op: CondBinOp, l: &[u8], r: &[u8]) -> Result<Option<bool>, Fail> {
        match op {
            CondBinOp::StrEq | CondBinOp::StrNe => {
                let depth = self.shell.lim.vals[I_CALL_DEPTH].min(u32::MAX as u64) as u32;
                let opts = GlobOptions {
                    extglob: true,
                    nocase: self.shopt.nocasematch,
                    pathname: false,
                    dotglob: true,
                    max_extglob_depth: depth,
                };
                let g = match CompiledGlob::compile(r, opts, &self.scratch) {
                    Ok(g) => g,
                    Err(GlobError::Mem(e)) => return Err(e.into()),
                    Err(_) => return Ok(Some(op == CondBinOp::StrNe)),
                };
                let mut work = |u: u64| self.charge_work(u).map_err(|_| ());
                let matched = match g.is_match(l, &self.scratch, &mut work) {
                    Ok(m) => m,
                    Err(GlobError::Mem(e)) => return Err(e.into()),
                    Err(GlobError::FuelExhausted) => return Err(Fail::Work),
                    Err(_) => false,
                };
                Ok(Some(if op == CondBinOp::StrEq { matched } else { !matched }))
            }
            CondBinOp::RegexMatch => {
                let flags = RegexFlags { ignore_case: self.shopt.nocasematch, ..RegexFlags::default() };
                let mut re = match CompiledRegex::compile(r, RegexMode::Extended, flags, CompileLimits::default(), &self.live) {
                    Ok(re) => re,
                    Err(RegexError::Mem(m)) => return Err(Fail::Mem(m)),
                    Err(_) => {
                        self.write_out(Chan::Stderr, b"bash: conditional binary operator expected\n")?;
                        self.last_exit = 2;
                        return Ok(None);
                    }
                };
                let mut work = |u: u64| self.charge_work(u).map_err(|_| ());
                match re.is_match(l, &self.live, &mut work) {
                    Ok(v) => Ok(Some(v)),
                    Err(MatchError::Mem(e)) => Err(Fail::Mem(e)),
                    Err(_) => Err(Fail::Work),
                }
            }
            CondBinOp::Eq | CondBinOp::Ne | CondBinOp::Lt | CondBinOp::Le | CondBinOp::Gt | CondBinOp::Ge => {
                let a = crate::num::f64_trunc(self.eval_arith_str(l)?) as i64;
                let b = crate::num::f64_trunc(self.eval_arith_str(r)?) as i64;
                Ok(Some(match op {
                    CondBinOp::Eq => a == b,
                    CondBinOp::Ne => a != b,
                    CondBinOp::Lt => a < b,
                    CondBinOp::Le => a <= b,
                    CondBinOp::Gt => a > b,
                    CondBinOp::Ge => a >= b,
                    _ => unreachable!(),
                }))
            }
            _ => Ok(Some(eval_binary_simple(op, l, r))),
        }
    }
}
