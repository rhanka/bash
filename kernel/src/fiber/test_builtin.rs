//! Iterative, host-suspendable evaluator for the `test` and `[` builtins.
use super::file_pred::{file_bin_op_of, FileBinProbe};
use super::predicate::{binary_op_of_arg, cmp_utf16_bytes, eval_binary_simple, is_char_device, parse_test_int, test_op_of_arg, test_predicate, TestOp};
use super::syntax::CondBinOp;
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use core::cmp::Ordering;

#[derive(Clone, Copy)]
enum UnKind { Z, N, Opt, Var, File(TestOp) }

#[derive(Clone, Copy)]
enum NodeKind {
    False,
    Missing,
    Str(usize),
    Unary(UnKind, usize),
    Binary(CondBinOp, usize, usize, bool),
    Not(usize),
    And(usize, usize),
    Or(usize, usize),
    Group(usize),
}

struct Node { kind: NodeKind }

enum ParseErr { TooMany, MissingParen }

enum Probe { Stat(TestOp, VfsAccess), Bin(FileBinProbe) }

#[derive(Clone, Copy)]
enum PTask { Or, And, Unary, ContOr(Option<usize>), ContAnd(Option<usize>), ContGroup, ApplyNot }

fn push_node(nodes: &mut KVec<Node>, budget: &Budget, kind: NodeKind) -> Result<usize, Fail> {
    let id = nodes.len();
    nodes.try_push(Node { kind })?;
    Ok(id)
}

fn arg_is(args: &[KBytes], i: usize, w: &[u8]) -> bool { args.get(i).is_some_and(|a| a.as_slice() == w) }

fn follow_ok(args: &[KBytes], i: usize) -> bool { i >= args.len() || arg_is(args, i, b"-a") || arg_is(args, i, b"-o") || arg_is(args, i, b")") }

fn unary_kind(w: &[u8]) -> Option<UnKind> {
    Some(match w {
        b"-z" => UnKind::Z,
        b"-n" => UnKind::N,
        b"-o" => UnKind::Opt,
        b"-v" => UnKind::Var,
        _ => UnKind::File(test_op_of_arg(w)?),
    })
}

fn parse_primary(args: &[KBytes], nodes: &mut KVec<Node>, budget: &Budget, pos: &mut usize) -> Result<usize, Fail> {
    if let Some(u) = unary_kind(args[*pos].as_slice()) {
        if *pos + 1 < args.len() && follow_ok(args, *pos + 2) {
            let arg = *pos + 1;
            *pos += 2;
            return push_node(nodes, budget, NodeKind::Unary(u, arg));
        }
    }
    if *pos + 2 < args.len() {
        if let Some(op) = binary_op_of_arg(args[*pos + 1].as_slice()) {
            let (l, r) = (*pos, *pos + 2);
            *pos += 3;
            return push_node(nodes, budget, NodeKind::Binary(op, l, r, false));
        }
    }
    let i = *pos;
    *pos += 1;
    push_node(nodes, budget, NodeKind::Str(i))
}

fn parse_unary(ctx: &mut CmdCtx<'_>, args: &[KBytes], nodes: &mut KVec<Node>, stack: &mut KVec<PTask>, pos: &mut usize, val: &mut Option<usize>) -> Result<(), Fail> {
    let budget = ctx.live_budget().clone();
    let mut flip = false;
    while *pos < args.len() && args[*pos].as_slice() == b"!" { flip = !flip; *pos += 1; }
    if *pos >= args.len() || args[*pos].as_slice() == b")" {
        let m = push_node(nodes, &budget, NodeKind::Missing)?;
        *val = Some(if flip { push_node(nodes, &budget, NodeKind::Not(m))? } else { m });
        return Ok(());
    }
    if args[*pos].as_slice() == b"(" {
        *pos += 1;
        if flip { stack.try_push(PTask::ApplyNot)?; }
        stack.try_push(PTask::ContGroup)?;
        stack.try_push(PTask::Or)?;
        return Ok(());
    }
    ctx.fiber.charge_work(1)?;
    let node = parse_primary(args, nodes, &budget, pos)?;
    *val = Some(if flip { push_node(nodes, &budget, NodeKind::Not(node))? } else { node });
    Ok(())
}

fn parse_descent(ctx: &mut CmdCtx<'_>, args: &[KBytes], nodes: &mut KVec<Node>) -> Result<Result<usize, ParseErr>, Fail> {
    let budget = ctx.live_budget().clone();
    let mut stack: KVec<PTask> = KVec::new_in(&budget);
    stack.try_push(PTask::Or)?;
    let (mut pos, mut val) = (0usize, None::<usize>);
    while let Some(task) = stack.pop() {
        match task {
            PTask::Or => { stack.try_push(PTask::ContOr(None))?; stack.try_push(PTask::And)?; }
            PTask::And => { stack.try_push(PTask::ContAnd(None))?; stack.try_push(PTask::Unary)?; }
            PTask::Unary => parse_unary(ctx, args, nodes, &mut stack, &mut pos, &mut val)?,
            PTask::ContAnd(lhs) => {
                let v = val.take();
                let combined = match (lhs, v) {
                    (Some(l), Some(r)) => push_node(nodes, &budget, NodeKind::And(l, r))?,
                    (_, x) => match x { Some(x) => x, None => push_node(nodes, &budget, NodeKind::Missing)? },
                };
                if arg_is(args, pos, b"-a") { pos += 1; stack.try_push(PTask::ContAnd(Some(combined)))?; stack.try_push(PTask::And)?; }
                else { val = Some(combined); }
            }
            PTask::ContOr(lhs) => {
                let v = val.take();
                let combined = match (lhs, v) {
                    (Some(l), Some(r)) => push_node(nodes, &budget, NodeKind::Or(l, r))?,
                    (_, x) => match x { Some(x) => x, None => push_node(nodes, &budget, NodeKind::Missing)? },
                };
                if arg_is(args, pos, b"-o") { pos += 1; stack.try_push(PTask::ContOr(Some(combined)))?; stack.try_push(PTask::And)?; }
                else { val = Some(combined); }
            }
            PTask::ContGroup => {
                let v = val.take();
                let v = match v { Some(v) => v, None => push_node(nodes, &budget, NodeKind::Missing)? };
                if matches!(nodes[v].kind, NodeKind::Missing) || !arg_is(args, pos, b")") { return Ok(Err(ParseErr::MissingParen)); }
                pos += 1;
                val = Some(push_node(nodes, &budget, NodeKind::Group(v))?);
            }
            PTask::ApplyNot => {
                let v = val.take();
                let v = match v { Some(v) => v, None => push_node(nodes, &budget, NodeKind::Missing)? };
                val = Some(push_node(nodes, &budget, NodeKind::Not(v))?);
            }
        }
    }
    let root = match val { Some(v) => v, None => push_node(nodes, &budget, NodeKind::False)? };
    if pos < args.len() {
        if pos == args.len() - 1 && arg_is(args, pos, b")") { return Ok(Ok(push_node(nodes, &budget, NodeKind::False)?)); }
        return Ok(Err(ParseErr::TooMany));
    }
    Ok(Ok(root))
}

enum TestTask { Eval(usize, usize), EvalNode(usize), Not, Logic { and: bool, rhs: (usize, usize) }, LogicNode { and: bool, rhs: usize } }

fn unary2_node(args: &[KBytes], nodes: &mut KVec<Node>, budget: &Budget) -> Result<usize, Fail> {
    let a0 = args[0].as_slice();
    if a0 == b"!" {
        let s = push_node(nodes, budget, NodeKind::Str(1))?;
        return push_node(nodes, budget, NodeKind::Not(s));
    }
    if a0.len() == 2 && a0[0] == b'-' {
        if let Some(u) = unary_kind(a0) { return push_node(nodes, budget, NodeKind::Unary(u, 1)); }
    }
    push_node(nodes, budget, NodeKind::False)
}

fn parse_entry(ctx: &mut CmdCtx<'_>, args: &[KBytes], nodes: &mut KVec<Node>) -> Result<Result<usize, ParseErr>, Fail> {
    let budget = ctx.live_budget().clone();
    let n = args.len();
    if n == 0 { return Ok(Ok(push_node(nodes, &budget, NodeKind::False)?)); }
    if n == 1 { return Ok(Ok(push_node(nodes, &budget, NodeKind::Str(0))?)); }
    if n == 2 && args[0].as_slice() != b"(" { return Ok(Ok(unary2_node(args, nodes, &budget)?)); }
    if n == 3 {
        if let Some(op) = binary_op_of_arg(args[1].as_slice()) { return Ok(Ok(push_node(nodes, &budget, NodeKind::Binary(op, 0, 2, true))?)); }
    }
    if n == 4 && args[0].as_slice() == b"!" {
        if let Some(op) = binary_op_of_arg(args[2].as_slice()) {
            let b = push_node(nodes, &budget, NodeKind::Binary(op, 1, 3, true))?;
            return Ok(Ok(push_node(nodes, &budget, NodeKind::Not(b))?));
        }
    }
    parse_descent(ctx, args, nodes)
}

struct TestFrame {
    args: KVec<KBytes>,
    nodes: KVec<Node>,
    tasks: KVec<TestTask>,
    vals: KVec<bool>,
    probe: Option<Probe>,
    parsed: bool,
    done: Option<i32>,
}

fn is_unary_flag(arg: &[u8]) -> bool {
    matches!(arg, b"-z" | b"-n" | b"-v" | b"-t") || test_op_of_arg(arg).is_some()
}

fn wrapped_in_parens(s: &[KBytes]) -> bool {
    if s.len() < 2 || s[0].as_slice() != b"(" || s[s.len() - 1].as_slice() != b")" { return false; }
    let mut depth = 0usize;
    for a in &s[1..s.len() - 1] {
        match a.as_slice() {
            b"(" => depth += 1,
            b")" => if let Some(d) = depth.checked_sub(1) { depth = d; } else { return false; }
            _ => {}
        }
    }
    depth == 0
}

/// Finds the first top-level `-o` or `-a` in operator position by walking primaries left-to-right.
fn split_logic(s: &[KBytes], op: &[u8]) -> Option<usize> {
    let (mut i, mut depth, mut expect, mut found) = (0usize, 0usize, true, None);
    while i < s.len() {
        if expect {
            while i + 1 < s.len()
                && s[i].as_slice() == b"!"
                && !(depth > 0 && s[i + 1].as_slice() == b")")
                && !(i + 2 < s.len() && binary_op_of_arg(&s[i + 1]).is_some())
            {
                i += 1;
            }
            if i >= s.len() || (depth > 0 && s[i].as_slice() == b")") { return None; }
            if i + 2 < s.len() && binary_op_of_arg(&s[i + 1]).is_some() {
                i += 3;
                expect = false;
            } else if s[i].as_slice() == b"(" {
                depth += 1;
                i += 1;
            } else if i + 1 < s.len() && !(depth > 0 && s[i + 1].as_slice() == b")") && is_unary_flag(&s[i]) {
                i += 2;
                expect = false;
            } else {
                i += 1;
                expect = false;
            }
        } else if depth > 0 && s[i].as_slice() == b")" {
            depth -= 1;
            i += 1;
        } else if matches!(s[i].as_slice(), b"-a" | b"-o") {
            if depth == 0 && s[i].as_slice() == op && i + 1 < s.len() {
                found.get_or_insert(i);
            }
            i += 1;
            expect = true;
        } else {
            return None;
        }
    }
    found.filter(|_| depth == 0 && !expect)
}

impl TestFrame {
    fn abort(&mut self, code: i32) {
        self.done = Some(code);
        self.tasks.clear();
    }

    fn eval_node(&mut self, ctx: &mut CmdCtx<'_>, id: usize) -> Result<(), Fail> {
        match self.nodes[id].kind {
            NodeKind::False | NodeKind::Missing => self.vals.try_push(false)?,
            NodeKind::Str(i) => { let v = !self.args[i].is_empty(); self.vals.try_push(v)?; }
            NodeKind::Group(c) => self.tasks.try_push(TestTask::EvalNode(c))?,
            NodeKind::Not(c) => { self.tasks.try_push(TestTask::Not)?; self.tasks.try_push(TestTask::EvalNode(c))?; }
            NodeKind::And(l, r) => { self.tasks.try_push(TestTask::LogicNode { and: true, rhs: r })?; self.tasks.try_push(TestTask::EvalNode(l))?; }
            NodeKind::Or(l, r) => { self.tasks.try_push(TestTask::LogicNode { and: false, rhs: r })?; self.tasks.try_push(TestTask::EvalNode(l))?; }
            NodeKind::Unary(u, ai) => match u {
                UnKind::Z => { let v = self.args[ai].is_empty(); self.vals.try_push(v)?; }
                UnKind::N => { let v = !self.args[ai].is_empty(); self.vals.try_push(v)?; }
                UnKind::Opt => { let v = ctx.fiber.eval_cond_option(&self.args[ai]); self.vals.try_push(v)?; }
                UnKind::Var => match ctx.fiber.eval_cond_var_set(&self.args[ai]) {
                    Ok(v) => self.vals.try_push(v)?,
                    Err(e) if e.is_limit() => return Err(e),
                    Err(Fail::Arith(m)) => { ctx.fiber.diag(&[b"conditional expression: ", &m], 1)?; self.abort(1); }
                    Err(Fail::Nounset(n)) => { ctx.fiber.diag(&[b"conditional expression: ", &n, b": unbound variable"], 2)?; self.abort(2); }
                    Err(Fail::BadSubstitution(t)) => { ctx.fiber.diag(&[b"conditional expression: ", &t], 2)?; self.abort(2); }
                    Err(Fail::ParamExit(_)) => { ctx.fiber.diag(&[b"conditional expression: exit"], 2)?; self.abort(2); }
                    Err(Fail::IndirectUnset(n)) => { ctx.fiber.diag(&[b"conditional expression: ", &n, b": invalid variable name"], 2)?; self.abort(2); }
                    Err(other) => return Err(other),
                },
                UnKind::File(TestOp::CharDevice) => { let v = is_char_device(ctx.vfs(), ctx.cwd(), &self.args[ai]); self.vals.try_push(v)?; }
                UnKind::File(TestOp::NotStored) => self.vals.try_push(false)?,
                UnKind::File(op) => {
                    if self.args[ai].contains(&0) { self.vals.try_push(false)?; }
                    else { let access = VfsAccess::stat(ctx, &self.args[ai], op.follow())?; self.probe = Some(Probe::Stat(op, access)); }
                }
            },
            NodeKind::Binary(op, l, r, entry) => {
                if let Some(fop) = file_bin_op_of(op) {
                    let lhs = bytes_in(&self.args[l], ctx.live_budget())?;
                    let rhs = bytes_in(&self.args[r], ctx.live_budget())?;
                    self.probe = Some(Probe::Bin(FileBinProbe::new(fop, lhs, rhs)));
                    return Ok(());
                }
                let v = match op {
                    CondBinOp::StrEq => self.args[l].as_slice() == self.args[r].as_slice(),
                    CondBinOp::StrNe => self.args[l].as_slice() != self.args[r].as_slice(),
                    CondBinOp::StrLt => cmp_utf16_bytes(&self.args[l], &self.args[r]) == Ordering::Less,
                    CondBinOp::StrGt => cmp_utf16_bytes(&self.args[l], &self.args[r]) == Ordering::Greater,
                    CondBinOp::Eq | CondBinOp::Ne | CondBinOp::Lt | CondBinOp::Le | CondBinOp::Gt | CondBinOp::Ge => {
                        match (parse_test_int(&self.args[l]), parse_test_int(&self.args[r])) {
                            (Some(a), Some(b)) => match op {
                                CondBinOp::Eq => a == b, CondBinOp::Ne => a != b, CondBinOp::Lt => a < b,
                                CondBinOp::Le => a <= b, CondBinOp::Gt => a > b, _ => a >= b,
                            },
                            _ => {
                                if entry { self.abort(2); } else { self.vals.try_push(false)?; }
                                return Ok(());
                            }
                        }
                    }
                    _ => false,
                };
                self.vals.try_push(v)?;
            }
        }
        Ok(())
    }

    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some(code) = self.done { return Ok(CmdPoll::Done(code)); }
            if let Some(probe) = self.probe.take() {
                match probe {
                    Probe::Stat(op, mut access) => match access.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => { self.probe = Some(Probe::Stat(op, access)); return Ok(poll); }
                        VfsPoll::Ready(res) => {
                            let info = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                            self.vals.try_push(test_predicate(op, info))?;
                        }
                    },
                    Probe::Bin(mut probe) => match probe.poll_step(ctx, outcome.take())? {
                        VfsPoll::Pending(poll) => { self.probe = Some(Probe::Bin(probe)); return Ok(poll); }
                        VfsPoll::Ready(res) => { let v = match res { Ok(b) => b, Err(_) => false }; self.vals.try_push(v)?; }
                    },
                }
            }
            if !self.parsed {
                self.parsed = true;
                match parse_entry(ctx, &self.args, &mut self.nodes)? {
                    Ok(root) => self.tasks.try_push(TestTask::EvalNode(root))?,
                    Err(ParseErr::TooMany) => { ctx.fiber.write_out(Chan::Stderr, b"test: too many arguments\n")?; return Ok(CmdPoll::Done(2)); }
                    Err(ParseErr::MissingParen) => { ctx.fiber.write_out(Chan::Stderr, b"test: '(' without matching ')'\n")?; return Ok(CmdPoll::Done(2)); }
                }
            }
            let Some(task) = self.tasks.pop() else {
                return Ok(CmdPoll::Done(i32::from(!self.vals.pop().unwrap_or(false))));
            };
            if !ctx.fiber.tick() { self.tasks.try_push(task)?; return Ok(CmdPoll::Yield); }
            match task {
                TestTask::Not => if let Some(v) = self.vals.last_mut() { *v = !*v; }
                TestTask::EvalNode(id) => self.eval_node(ctx, id)?,
                TestTask::LogicNode { and, rhs } => {
                    let lhs = self.vals.pop().unwrap_or(false);
                    if (and && !lhs) || (!and && lhs) { self.vals.try_push(lhs)?; }
                    else { self.tasks.try_push(TestTask::EvalNode(rhs))?; }
                }
                TestTask::Logic { and, rhs } => {
                    let lhs = self.vals.pop().unwrap_or(false);
                    if (and && !lhs) || (!and && lhs) { self.vals.try_push(lhs)?; }
                    else { self.tasks.try_push(TestTask::Eval(rhs.0, rhs.1))?; }
                }
                TestTask::Eval(mut start, end) => {
                    let s = &self.args[start..end];
                    match s.len() {
                        0 => self.vals.try_push(false)?,
                        1 => self.vals.try_push(!s[0].is_empty())?,
                        2 => match s[0].as_slice() {
                            b"!" | b"-z" => self.vals.try_push(s[1].is_empty())?,
                            b"-n" => self.vals.try_push(!s[1].is_empty())?,
                            b"-v" => self.vals.try_push(ctx.fiber.env.get(&s[1]).is_some() || ctx.fiber.arrays.arrays.contains_key(&s[1]))?,
                            b"-t" => self.vals.try_push(false)?,
                            flag => match test_op_of_arg(flag) {
                                Some(TestOp::NotStored) => self.vals.try_push(false)?,
                                Some(_) if s[1].is_empty() || s[1].contains(&0) => self.vals.try_push(false)?,
                                Some(op) => self.probe = Some(Probe::Stat(op, VfsAccess::stat(ctx, &s[1], op.follow())?)),
                                None => return Ok(CmdPoll::Done(2)),
                            },
                        },
                        3 => if let Some(op) = binary_op_of_arg(&s[1]) {
                            self.vals.try_push(eval_binary_simple(op, &s[0], &s[2]))?;
                        } else if s[0].as_slice() == b"!" {
                            self.tasks.try_push(TestTask::Not)?;
                            self.tasks.try_push(TestTask::Eval(start + 1, end))?;
                        } else if s[0].as_slice() == b"(" && s[2].as_slice() == b")" {
                            self.tasks.try_push(TestTask::Eval(start + 1, end - 1))?;
                        } else if matches!(s[1].as_slice(), b"-a" | b"-o") {
                            self.tasks.try_push(TestTask::Logic { and: s[1].as_slice() == b"-a", rhs: (start + 2, end) })?;
                            self.tasks.try_push(TestTask::Eval(start, start + 1))?;
                        } else { return Ok(CmdPoll::Done(2)); }
                        4 if s[0].as_slice() == b"!" => {
                            self.tasks.try_push(TestTask::Not)?;
                            self.tasks.try_push(TestTask::Eval(start + 1, end))?;
                        }
                        4 if s[0].as_slice() == b"(" && s[3].as_slice() == b")" => {
                            self.tasks.try_push(TestTask::Eval(start + 1, end - 1))?;
                        }
                        _ => if let Some(i) = split_logic(s, b"-o").or_else(|| split_logic(s, b"-a")) {
                            self.tasks.try_push(TestTask::Logic { and: s[i].as_slice() == b"-a", rhs: (start + i + 1, end) })?;
                            self.tasks.try_push(TestTask::Eval(start, start + i))?;
                        } else if wrapped_in_parens(s) {
                            self.tasks.try_push(TestTask::Eval(start + 1, end - 1))?;
                        } else if s[0].as_slice() == b"!" {
                            let mut flip = false;
                            while start + 1 < end && self.args[start].as_slice() == b"!" { start += 1; flip = !flip; }
                            if flip { self.tasks.try_push(TestTask::Not)?; }
                            self.tasks.try_push(TestTask::Eval(start, end))?;
                        } else { return Ok(CmdPoll::Done(2)); }
                    }
                }
            }
        }
    }
}

impl CmdFrame for TestFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        self.step(ctx, outcome)
    }
}

impl Fiber {
    pub(super) fn exec_test_builtin(&mut self, raw: &[KBytes]) -> Result<Flow, Fail> {
        let mut args = KVec::with_capacity_in(raw.len(), &self.live)?;
        for a in raw { args.try_push(bytes_in(a, &self.live)?)?; }
        let tasks = KVec::new_in(&self.live);
        let mut frame = TestFrame { args, nodes: KVec::new_in(&self.live), tasks, vals: KVec::new_in(&self.live), probe: None, parsed: false, done: None };
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }
}
