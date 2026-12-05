//! Iterative, host-suspendable evaluator for the `test` and `[` builtins.
use super::predicate::{binary_op_of_arg, eval_binary_simple, test_op_of_arg, test_predicate, TestOp};
use super::*;
use crate::cmd::{VfsAccess, VfsPoll, VfsReply};

enum TestTask { Eval(usize, usize), Not, Logic { and: bool, rhs: (usize, usize) } }

struct TestFrame {
    args: KVec<KBytes>,
    tasks: KVec<TestTask>,
    vals: KVec<bool>,
    probe: Option<(TestOp, VfsAccess)>,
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
    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((op, mut access)) = self.probe.take() {
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => { self.probe = Some((op, access)); return Ok(poll); }
                    VfsPoll::Ready(res) => {
                        let info = match res { Ok(VfsReply::Info(s)) => Some(s), _ => None };
                        self.vals.try_push(test_predicate(op, info))?;
                    }
                }
            }
            let Some(task) = self.tasks.pop() else {
                return Ok(CmdPoll::Done(i32::from(!self.vals.pop().unwrap_or(false))));
            };
            if !ctx.fiber.tick() { self.tasks.try_push(task)?; return Ok(CmdPoll::Yield); }
            match task {
                TestTask::Not => if let Some(v) = self.vals.last_mut() { *v = !*v; }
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
                                Some(op) => self.probe = Some((op, VfsAccess::stat(ctx, &s[1], op.follow())?)),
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
        let mut tasks = KVec::new_in(&self.live);
        tasks.try_push(TestTask::Eval(0, args.len()))?;
        let mut frame = TestFrame { args, tasks, vals: KVec::new_in(&self.live), probe: None };
        let poll = frame.step(&mut CmdCtx { fiber: self, xpg_echo: false }, None)?;
        Ok(match poll {
            CmdPoll::Done(code) => { self.last_exit = code; Flow::Next }
            CmdPoll::Yield | CmdPoll::Host(_) => {
                self.active = Some(crate::kbox_unsize!(KBox::try_new_in(frame, &self.live).map_err(|(_, e)| e)?, dyn CmdFrame));
                match poll { CmdPoll::Host(req) => Flow::Host(Pending::Kernel, req), _ => Flow::Yield }
            }
        })
    }
}
