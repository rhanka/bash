//! Iterative, host-suspendable evaluator for `[[ ... ]]` (`Command::Conditional`).
use super::super::file_pred::{file_bin_op_of, FileBinOp, FileBinProbe};
use super::super::param::{Src, WordEval};
use super::super::predicate::{is_char_device, test_op_of_unary, test_predicate, StatProbe, TestOp};
use super::super::syntax::{CondBinOp, CondExpr, CondId, CondUnaryOp, WordId};
use super::super::*;
use super::Frame;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};

enum CondTask { Eval(CondId), Not, Logic { and: bool, rhs: CondId }, ExtglobWord(WordId), WaitStat(TestOp), WaitPred, BinaryRhs { op: CondBinOp, lhs: KBytes, rhs: WordId } }

pub(super) struct CondState { tasks: KVec<CondTask>, vals: KVec<bool>, ev: Option<KBox<WordEval>> }

fn extglob_not_word(ast: &Ast, id: CondId) -> Option<WordId> {
    let CondExpr::Group(inner) = ast.cond_nodes[id.0 as usize] else { return None };
    let CondExpr::Word(w) = ast.cond_nodes[inner.0 as usize] else { return None };
    Some(w)
}

impl Fiber {
    #[inline(never)]
    pub(super) fn start_conditional(&mut self, expr: CondId) -> Result<(), Fail> {
        let mut tasks = KVec::new_in(&self.live);
        tasks.try_push(CondTask::Eval(expr))?;
        let st = CondState { tasks, vals: KVec::new_in(&self.live), ev: None };
        self.vm.frames.try_push(Frame::Conditional(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))?;
        Ok(())
    }

    #[inline(never)]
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

    #[inline(never)]
    pub(super) fn step_conditional(&mut self, program: &Program, st: KBox<CondState>) -> Result<Option<Step>, Fail> {
        match self.step_conditional_inner(&program.ast, st) {
            Ok(step) => Ok(step),
            Err(fail) if fail.is_limit() => Err(fail),
            Err(Fail::Arith(m)) => { self.diag(&[b"conditional expression: ", &m], 1)?; Ok(None) }
            Err(Fail::Nounset(n)) => { self.diag(&[b"conditional expression: ", &n, b": unbound variable"], 2)?; Ok(None) }
            Err(Fail::BadSubstitution(t)) => { self.diag(&[b"conditional expression: ", &t], 2)?; Ok(None) }
            Err(Fail::ParamExit(_)) => { self.diag(&[b"conditional expression: exit"], 2)?; Ok(None) }
            Err(Fail::IndirectUnset(n)) => { self.diag(&[b"conditional expression: ", &n, b": invalid variable name"], 2)?; Ok(None) }
            Err(other) => Err(other),
        }
    }

    fn step_conditional_inner(&mut self, ast: &Ast, mut st: KBox<CondState>) -> Result<Option<Step>, Fail> {
        loop {
            let Some(task) = st.tasks.pop() else {
                self.last_exit = i32::from(!st.vals.pop().unwrap_or(false));
                return Ok(None);
            };
            if st.ev.is_none() && !matches!(task, CondTask::WaitStat(_) | CondTask::WaitPred) && !self.tick() {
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
                CondTask::ExtglobWord(w) => {
                    let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(w), false, false))? else {
                        return self.suspend_cond(ast, st, CondTask::ExtglobWord(w));
                    };
                    let _ = done.take_scalar(self);
                    st.vals.try_push(true)?;
                }
                CondTask::WaitStat(op) => st.vals.try_push(test_predicate(op, self.vm.stat_reply.take().flatten()))?,
                CondTask::WaitPred => st.vals.try_push(self.vm.pred_reply.take().unwrap_or(false))?,
                CondTask::BinaryRhs { op, lhs, rhs } => {
                    let done = match op {
                        CondBinOp::StrEq | CondBinOp::StrNe => self.word_job(ast, &mut st.ev, |f| f.start_pattern_word(ast, rhs))?,
                        CondBinOp::RegexMatch => self.word_job(ast, &mut st.ev, |f| f.start_regex_word(ast, rhs))?,
                        _ => self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(rhs), false, false))?,
                    };
                    let Some(mut done) = done else {
                        return self.suspend_cond(ast, st, CondTask::BinaryRhs { op, lhs, rhs });
                    };
                    let r = done.take_scalar(self);
                    if let Some(fop) = file_bin_op_of(op) {
                        if let Some(step) = self.probe_cond_file_bin(fop, lhs, r, &mut st)? {
                            self.vm.frames.try_push(Frame::Conditional(st))?;
                            return Ok(Some(step));
                        }
                    } else {
                        let Some(ok) = self.eval_cond_binary(op, &lhs, &r)? else { return Ok(None); };
                        st.vals.try_push(ok)?;
                    }
                }
                CondTask::Eval(id) => match ast.cond_nodes[id.0 as usize] {
                    CondExpr::Not(mut inner) => {
                        if self.shopt.extglob {
                            if let Some(w) = extglob_not_word(ast, inner) { st.tasks.try_push(CondTask::ExtglobWord(w))?; continue; }
                        }
                        let mut flip = true;
                        while let CondExpr::Not(next) = ast.cond_nodes[inner.0 as usize] {
                            if self.shopt.extglob && extglob_not_word(ast, next).is_some() { break; }
                            flip = !flip; inner = next;
                        }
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
                            CondExpr::Binary { op, right, .. } => st.tasks.try_push(CondTask::BinaryRhs { op, lhs: v, rhs: right })?,
                            CondExpr::Unary { op, .. } => {
                                if op == CondUnaryOp::CharC {
                                    st.vals.try_push(is_char_device(&self.shell.root, &self.cwd, &v))?;
                                } else if let Some(pred) = test_op_of_unary(op) {
                                    if pred == TestOp::NotStored || v.is_empty() || v.contains(&0) {
                                        st.vals.try_push(false)?;
                                    } else if let Some(step) = self.probe_cond_stat(pred, &v, &mut st)? {
                                        self.vm.frames.try_push(Frame::Conditional(st))?;
                                        return Ok(Some(step));
                                    }
                                } else {
                                    let val = match op {
                                        CondUnaryOp::EmptyZ => v.is_empty(),
                                        CondUnaryOp::NonEmptyN => !v.is_empty(),
                                        CondUnaryOp::VarSetV => self.eval_cond_var_set(&v)?,
                                        CondUnaryOp::OptionO => self.eval_cond_option(&v),
                                        _ => false,
                                    };
                                    st.vals.try_push(val)?;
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
                self.active = Some(crate::cmd::dyn_frame(probe));
                Ok(Some(match poll {
                    CmdPoll::Host(req) => self.host(Pending::Kernel, req),
                    CmdPoll::Request { argv, stdin } => match self.active.take() {
                        Some(frame) => { self.park_nested(frame, argv, stdin)?; Step::OutOfFuel }
                        None => return Err(Fail::Unsupported("nested: no frame")),
                    },
                    CmdPoll::Yield | CmdPoll::Done(_) => Step::OutOfFuel,
                }))
            }
        }
    }

    #[inline(never)]
    fn probe_cond_file_bin(&mut self, fop: FileBinOp, lhs: KBytes, rhs: KBytes, st: &mut CondState) -> Result<Option<Step>, Fail> {
        let mut probe = FileBinProbe::new(fop, lhs, rhs);
        let mut ctx = CmdCtx { fiber: self, xpg_echo: false };
        match probe.poll_step(&mut ctx, None)? {
            VfsPoll::Ready(res) => { st.vals.try_push(res.unwrap_or(false))?; Ok(None) }
            VfsPoll::Pending(poll) => {
                drop(ctx);
                st.tasks.try_push(CondTask::WaitPred)?;
                let boxed = KBox::try_new_in(probe, &self.live).map_err(|(_, e)| e)?;
                self.active = Some(crate::cmd::dyn_frame(boxed));
                Ok(Some(match poll {
                    CmdPoll::Host(req) => self.host(Pending::Kernel, req),
                    CmdPoll::Request { argv, stdin } => match self.active.take() {
                        Some(frame) => { self.park_nested(frame, argv, stdin)?; Step::OutOfFuel }
                        None => return Err(Fail::Unsupported("nested: no frame")),
                    },
                    CmdPoll::Yield | CmdPoll::Done(_) => Step::OutOfFuel,
                }))
            }
        }
    }
}
