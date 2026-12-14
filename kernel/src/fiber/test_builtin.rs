//! Iterative, host-suspendable evaluator for the `test` and `[` builtins.
use super::file_pred::{file_bin_op_of, FileBinOp, FileBinProbe};
use super::predicate::{cmp_utf16_bytes, is_char_device, parse_test_int, test_predicate, TestOp};
use super::syntax::CondBinOp;
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};
use core::cmp::Ordering;

#[derive(Clone, Copy)]
enum UnKind { Z, N, Opt, Var, File(TestOp) }

#[derive(Clone, Copy)]
enum NodeKind {
    False,
    Str(usize),
    Unary(UnKind, usize),
    Binary(CondBinOp, usize, usize, bool),
    Not(usize),
    And(usize, usize),
    Or(usize, usize),
}

enum ParseErr { TooMany, MissingParen }

#[derive(Clone, Copy)]
enum PTask { Unary, Bin(bool), Cont(bool, Option<usize>), ContGroup(bool) }

fn push_node(nodes: &mut KVec<NodeKind>, kind: NodeKind) -> Result<usize, Fail> {
    let id = nodes.len();
    nodes.try_push(kind)?;
    Ok(id)
}

fn arg_is(args: &[KBytes], i: usize, w: &[u8]) -> bool { args.get(i).is_some_and(|a| a.as_slice() == w) }

fn binary_op_of_arg(op: &[u8]) -> Option<CondBinOp> {
    Some(match op {
        b"=" | b"==" => CondBinOp::StrEq,
        b"!=" => CondBinOp::StrNe,
        b"<" => CondBinOp::StrLt,
        b">" => CondBinOp::StrGt,
        b"-eq" => CondBinOp::Eq,
        b"-ne" => CondBinOp::Ne,
        b"-lt" => CondBinOp::Lt,
        b"-le" => CondBinOp::Le,
        b"-gt" => CondBinOp::Gt,
        b"-ge" => CondBinOp::Ge,
        b"-nt" => CondBinOp::Nt,
        b"-ot" => CondBinOp::Ot,
        b"-ef" => CondBinOp::Ef,
        _ => return None,
    })
}

fn unary_kind(w: &[u8]) -> Option<UnKind> {
    if w.len() != 2 || w[0] != b'-' { return None; }
    Some(match w[1] {
        b'z' => UnKind::Z,
        b'n' => UnKind::N,
        b'o' => UnKind::Opt,
        b'v' => UnKind::Var,
        b't' | b'b' | b'p' | b'S' => UnKind::File(TestOp::NotStored),
        b'a' | b'e' | b'O' | b'G' | b'N' => UnKind::File(TestOp::Exists),
        b'c' => UnKind::File(TestOp::CharDevice),
        b'd' => UnKind::File(TestOp::Dir),
        b'f' => UnKind::File(TestOp::File),
        b'r' => UnKind::File(TestOp::Perm(0o400)),
        b'w' => UnKind::File(TestOp::Perm(0o200)),
        b'x' => UnKind::File(TestOp::Perm(0o100)),
        b'u' => UnKind::File(TestOp::Perm(0o4000)),
        b'g' => UnKind::File(TestOp::Perm(0o2000)),
        b'k' => UnKind::File(TestOp::Perm(0o1000)),
        b's' => UnKind::File(TestOp::Size),
        b'h' | b'L' => UnKind::File(TestOp::Symlink),
        _ => return None,
    })
}

fn parse_primary(args: &[KBytes], nodes: &mut KVec<NodeKind>, pos: &mut usize) -> Result<usize, Fail> {
    if *pos + 2 < args.len() {
        if let Some(op) = binary_op_of_arg(args[*pos + 1].as_slice()) {
            let (l, r) = (*pos, *pos + 2);
            *pos += 3;
            return push_node(nodes, NodeKind::Binary(op, l, r, false));
        }
    }
    if let Some(u) = unary_kind(args[*pos].as_slice()) {
        if *pos + 1 < args.len() && (*pos + 2 >= args.len() || arg_is(args, *pos + 2, b"-a") || arg_is(args, *pos + 2, b"-o") || arg_is(args, *pos + 2, b")")) {
            let arg = *pos + 1;
            *pos += 2;
            return push_node(nodes, NodeKind::Unary(u, arg));
        }
    }
    let i = *pos;
    *pos += 1;
    push_node(nodes, NodeKind::Str(i))
}

fn parse_unary(args: &[KBytes], nodes: &mut KVec<NodeKind>, stack: &mut KVec<PTask>, pos: &mut usize, val: &mut Option<usize>) -> Result<(), Fail> {
    let mut flip = false;
    while *pos < args.len() && args[*pos].as_slice() == b"!" { flip = !flip; *pos += 1; }
    if *pos >= args.len() || args[*pos].as_slice() == b")" {
        *val = if flip {
            let m = push_node(nodes, NodeKind::False)?;
            Some(push_node(nodes, NodeKind::Not(m))?)
        } else { None };
        return Ok(());
    }
    if args[*pos].as_slice() == b"(" {
        let paren = *pos;
        *pos += 1;
        if *pos >= args.len() || args[*pos].as_slice() == b")" {
            // An empty group `( )` is true; a `(` with nothing after it is false (reference quirks).
            let node = if *pos >= args.len() { push_node(nodes, NodeKind::False)? } else { *pos += 1; push_node(nodes, NodeKind::Str(paren))? };
            *val = Some(if flip { push_node(nodes, NodeKind::Not(node))? } else { node });
            return Ok(());
        }
        stack.try_push(PTask::ContGroup(flip))?;
        stack.try_push(PTask::Bin(false))?;
        return Ok(());
    }
    let node = parse_primary(args, nodes, pos)?;
    *val = Some(if flip { push_node(nodes, NodeKind::Not(node))? } else { node });
    Ok(())
}

fn parse_descent(args: &[KBytes], start: usize, nodes: &mut KVec<NodeKind>) -> Result<Result<usize, ParseErr>, Fail> {
    let mut stack: KVec<PTask> = KVec::new_in(nodes.budget());
    stack.try_push(PTask::Bin(false))?;
    let (mut pos, mut val) = (start, None::<usize>);
    while let Some(task) = stack.pop() {
        match task {
            PTask::Bin(and) => {
                stack.try_push(PTask::Cont(and, None))?;
                stack.try_push(if and { PTask::Unary } else { PTask::Bin(true) })?;
            }
            PTask::Unary => parse_unary(args, nodes, &mut stack, &mut pos, &mut val)?,
            PTask::Cont(and, lhs) => {
                let v = val.take();
                let combined = match (lhs, v) {
                    (Some(l), Some(r)) => Some(push_node(nodes, if and { NodeKind::And(l, r) } else { NodeKind::Or(l, r) })?),
                    (Some(l), None) => {
                        let f = push_node(nodes, NodeKind::False)?;
                        Some(push_node(nodes, if and { NodeKind::And(l, f) } else { NodeKind::Or(l, f) })?)
                    }
                    (_, x) => x,
                };
                if arg_is(args, pos, if and { b"-a" } else { b"-o" }) {
                    pos += 1;
                    stack.try_push(PTask::Cont(and, combined))?;
                    stack.try_push(if and { PTask::Unary } else { PTask::Bin(true) })?;
                } else { val = combined; }
            }
            PTask::ContGroup(flip) => {
                let v = val.take();
                // A `(` without a matching `)` extends to the end of the argument list (reference quirk).
                if arg_is(args, pos, b")") { pos += 1; }
                let node = match v { Some(v) => v, None => push_node(nodes, NodeKind::False)? };
                val = Some(if flip { push_node(nodes, NodeKind::Not(node))? } else { node });
            }
        }
    }
    let root = match val { Some(v) => v, None => push_node(nodes, NodeKind::False)? };
    if pos < args.len() {
        if pos == args.len() - 1 && arg_is(args, pos, b")") { return Ok(Ok(push_node(nodes, NodeKind::False)?)); }
        return Ok(Err(ParseErr::TooMany));
    }
    Ok(Ok(root))
}

enum TestTask { EvalNode(usize), Not, LogicNode { and: bool, rhs: usize } }

/// Reference entry dispatch: arity forms of 1-4 arguments of `args[start..end]`, then the descent.
/// A 2-argument `(` form is the only parse error; `!`-prefixed 3/4 forms negate the inner form.
#[inline(never)]
fn parse_entry(args: &[KBytes], start: usize, end: usize, nodes: &mut KVec<NodeKind>) -> Result<Result<usize, ParseErr>, Fail> {
    let n = end - start;
    if n == 0 { return Ok(Ok(push_node(nodes, NodeKind::False)?)); }
    if n > 4 { return parse_descent(args, start, nodes); }
    let first = args[start].as_slice();
    if n == 1 { return Ok(Ok(push_node(nodes, NodeKind::Str(start))?)); }
    if n == 2 {
        if first == b"!" {
            let s = push_node(nodes, NodeKind::Str(start + 1))?;
            return Ok(Ok(push_node(nodes, NodeKind::Not(s))?));
        }
        if let Some(u) = unary_kind(first) { return Ok(Ok(push_node(nodes, NodeKind::Unary(u, start + 1))?)); }
        return Ok(if first == b"(" { Err(ParseErr::MissingParen) } else { Ok(push_node(nodes, NodeKind::False)?) });
    }
    if n == 3 {
        if let Some(op) = binary_op_of_arg(args[start + 1].as_slice()) {
            return Ok(Ok(push_node(nodes, NodeKind::Binary(op, start, start + 2, true))?));
        }
    }
    if first == b"!" {
        return Ok(match parse_entry(args, start + 1, end, nodes)? {
            Ok(v) => Ok(push_node(nodes, NodeKind::Not(v))?),
            Err(e) => Err(e),
        });
    }
    if first == b"(" && arg_is(args, end - 1, b")") {
        return parse_entry(args, start + 1, end - 1, nodes);
    }
    parse_descent(args, start, nodes)
}

struct TestFrame {
    args: KVec<KBytes>,
    nodes: KVec<NodeKind>,
    tasks: KVec<TestTask>,
    vals: KVec<bool>,
    stat: Option<VfsAccess>,
    stat_op: TestOp,
    binary: FileBinProbe,
    binary_pending: bool,
    parsed: bool,
    bracket: bool,
    done: i32,
}

impl TestFrame {
    // The idle probe holds no path allocations. Only poll it when a binary node activates it.
    fn idle_binary(budget: &Budget) -> FileBinProbe {
        FileBinProbe::new(FileBinOp::Nt, KBytes::new_in(budget), KBytes::new_in(budget))
    }

    fn abort(&mut self, code: i32) {
        self.done = code;
        self.tasks.clear();
    }

    #[inline(never)]
    fn pv(&mut self, v: bool) -> Result<(), Fail> { self.vals.try_push(v)?; Ok(()) }

    #[inline(never)]
    fn pt(&mut self, t: TestTask) -> Result<(), Fail> { self.tasks.try_push(t)?; Ok(()) }

    #[inline(never)]
    fn cond_abort(&mut self, ctx: &mut CmdCtx<'_>, e: Fail) -> Result<(), Fail> {
        let (msg, suffix, code): (&[u8], &[u8], i32) = match &e {
            Fail::Arith(m) => (m, b"", 1),
            Fail::Nounset(n) => (n, b": unbound variable", 2),
            Fail::BadSubstitution(t) => (t, b"", 2),
            Fail::ParamExit(_) => (b"exit", b"", 2),
            Fail::IndirectUnset(n) => (n, b": invalid variable name", 2),
            _ => return Err(e),
        };
        if !ctx.fiber.out_len_ok((31 + msg.len() + suffix.len()) as u64) { return Err(Fail::Output); }
        ctx.fiber.write_out(Chan::Stderr, b"bash: conditional expression: ")?;
        ctx.fiber.write_out(Chan::Stderr, msg)?;
        ctx.fiber.write_out(Chan::Stderr, suffix)?;
        ctx.fiber.write_out(Chan::Stderr, b"\n")?;
        self.abort(code);
        Ok(())
    }

    #[inline(never)]
    fn eval_node(&mut self, ctx: &mut CmdCtx<'_>, id: usize) -> Result<(), Fail> {
        match self.nodes[id] {
            NodeKind::False => self.pv(false)?,
            NodeKind::Str(i) => { let v = !self.args[i].is_empty(); self.pv(v)?; }
            NodeKind::Not(c) => { self.pt(TestTask::Not)?; self.pt(TestTask::EvalNode(c))?; }
            NodeKind::And(l, r) => { self.pt(TestTask::LogicNode { and: true, rhs: r })?; self.pt(TestTask::EvalNode(l))?; }
            NodeKind::Or(l, r) => { self.pt(TestTask::LogicNode { and: false, rhs: r })?; self.pt(TestTask::EvalNode(l))?; }
            NodeKind::Unary(u, ai) => match u {
                UnKind::Z => { let v = self.args[ai].is_empty(); self.pv(v)?; }
                UnKind::N => { let v = !self.args[ai].is_empty(); self.pv(v)?; }
                UnKind::Opt => { let v = ctx.fiber.eval_cond_option(&self.args[ai]); self.pv(v)?; }
                UnKind::Var => match ctx.fiber.test_var_set(&self.args[ai]) {
                    Ok(v) => self.pv(v)?,
                    Err(e) if e.is_limit() => return Err(e),
                    Err(other) => self.cond_abort(ctx, other)?,
                },
                UnKind::File(_) if self.args[ai].is_empty() || self.args[ai].contains(&0) => self.pv(false)?,
                UnKind::File(TestOp::CharDevice) => { let v = is_char_device(ctx.vfs(), ctx.cwd(), &self.args[ai]); self.pv(v)?; }
                UnKind::File(TestOp::NotStored) => self.pv(false)?,
                UnKind::File(op) => {
                    self.stat = Some(VfsAccess::stat(ctx, &self.args[ai], op.follow())?);
                    self.stat_op = op;
                }
            },
            NodeKind::Binary(op, l, r, entry) => {
                if let Some(fop) = file_bin_op_of(op) {
                    let lhs = bytes_in(&self.args[l], ctx.live_budget())?;
                    let rhs = bytes_in(&self.args[r], ctx.live_budget())?;
                    self.binary = FileBinProbe::new(fop, lhs, rhs);
                    self.binary_pending = true;
                    return Ok(());
                }
                let v = match op {
                    CondBinOp::StrEq => self.args[l].as_slice() == self.args[r].as_slice(),
                    CondBinOp::StrNe => self.args[l].as_slice() != self.args[r].as_slice(),
                    CondBinOp::StrLt => cmp_utf16_bytes(&self.args[l], &self.args[r]) == Ordering::Less,
                    CondBinOp::StrGt => cmp_utf16_bytes(&self.args[l], &self.args[r]) == Ordering::Greater,
                    CondBinOp::Eq | CondBinOp::Ne | CondBinOp::Lt | CondBinOp::Le | CondBinOp::Gt | CondBinOp::Ge => {
                        let ord = match (parse_test_int(&self.args[l]), parse_test_int(&self.args[r])) {
                            (Some(a), Some(b)) => a.partial_cmp(&b),
                            _ => None,
                        };
                        let Some(o) = ord else {
                            if entry { self.abort(if self.bracket { 1 } else { 2 }); }
                            else { self.pv(false)?; }
                            return Ok(());
                        };
                        let mask: u8 = match op { CondBinOp::Eq => 2, CondBinOp::Ne => 5, CondBinOp::Lt => 1, CondBinOp::Le => 3, CondBinOp::Gt => 4, _ => 6 };
                        let bit: u8 = match o { Ordering::Less => 1, Ordering::Equal => 2, Ordering::Greater => 4 };
                        mask & bit != 0
                    }
                    _ => false,
                };
                self.pv(v)?;
            }
        }
        Ok(())
    }

    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if self.done != 0 { return Ok(CmdPoll::Done(self.done)); }
            if let Some(access) = &mut self.stat {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(res) => {
                        let info = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                        self.pv(test_predicate(self.stat_op, info))?;
                        self.stat = None;
                    }
                }
            }
            if self.binary_pending {
                match self.binary.poll_step(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(res) => {
                        self.pv(res.unwrap_or(false))?;
                        self.binary = Self::idle_binary(self.args.budget());
                        self.binary_pending = false;
                    }
                }
            }
            if !self.parsed {
                self.parsed = true;
                match parse_entry(&self.args, 0, self.args.len(), &mut self.nodes)? {
                    Ok(root) => self.pt(TestTask::EvalNode(root))?,
                    Err(ParseErr::TooMany) => { ctx.fiber.write_out(Chan::Stderr, b"test: too many arguments\n")?; return Ok(CmdPoll::Done(2)); }
                    Err(ParseErr::MissingParen) => { ctx.fiber.write_out(Chan::Stderr, b"test: '(' without matching ')'\n")?; return Ok(CmdPoll::Done(2)); }
                }
            }
            let Some(task) = self.tasks.pop() else {
                return Ok(CmdPoll::Done(i32::from(!self.vals.pop().unwrap_or(false))));
            };
            if !ctx.fiber.tick() { self.pt(task)?; return Ok(CmdPoll::Yield); }
            match task {
                TestTask::Not => if let Some(v) = self.vals.last_mut() { *v = !*v; }
                TestTask::EvalNode(id) => self.eval_node(ctx, id)?,
                TestTask::LogicNode { and, rhs } => {
                    let lhs = self.vals.pop().unwrap_or(false);
                    if (and && !lhs) || (!and && lhs) { self.pv(lhs)?; }
                    else { self.pt(TestTask::EvalNode(rhs))?; }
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
    /// `test -v <name>`: the shared `[[ -v ]]` helper plus the two answers the S1 snapshots pin
    /// (`-v 0`/`-v 00` false, a dangling nameref true), which keep `[[ -v ]]` at its L5 behaviour.
    fn test_var_set(&mut self, name: &[u8]) -> Result<bool, Fail> {
        let n = crate::util::parse_u64(name);
        if n == Some(0) { return Ok(false); }
        if self.eval_cond_var_set(name)? { return Ok(true); }
        if n.is_some() { return Ok(false); }
        let resolved = self.deref_name(name)?;
        Ok(resolved.as_slice() != name && self.arrays.has_attr(name, VarAttrs::NAMEREF))
    }

    pub(super) fn exec_test_builtin(&mut self, raw: &[KBytes], bracket: bool) -> Result<Flow, Fail> {
        let mut args = KVec::with_capacity_in(raw.len(), &self.live)?;
        // Account for every operand before copying its bytes or parsing its role.
        for a in raw {
            self.charge_work(1 + (a.len() / BYTE_CHUNK) as u64)?;
            args.try_push(bytes_in(a, &self.live)?)?;
        }
        let tasks = KVec::new_in(&self.live);
        let mut frame = TestFrame {
            args,
            nodes: KVec::new_in(&self.live),
            tasks,
            vals: KVec::new_in(&self.live),
            stat: None,
            stat_op: TestOp::NotStored,
            binary: TestFrame::idle_binary(&self.live),
            binary_pending: false,
            parsed: false,
            bracket,
            done: 0,
        };
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Request { argv, stdin } => {
                let boxed = crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?);
                self.park_nested(boxed, argv, stdin)?;
                Flow::Next
            }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::cmd::dyn_frame(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }
}
