//! An invocation keeps its PC until the command and any host exchange finish.
use super::*;
use super::code::{Fault::Invalid, Insn, ITER, JUMP, JNZ, JZ, MARK, M_FOR, M_IF, M_POP, M_SAVE, M_STMT, M_TOP, NOT, QUOTED, QVAR, SET, STATUS, VAR};
use crate::fiber::array::I_LOOP_ITER;
use crate::fiber::expand::{Delimiters, Expander, Fields, Piece};
use crate::fiber::param::{Kind, Seg};

const COVER: [&str; 4] = ["bash:cmd:If", "bash:cmd:While", "bash:cmd:Until", "bash:cmd:For"];

// One open loop: its kind, last body status, iteration count and list cursor.
struct Loop { kind: u32, status: i32, iter: u64, at: usize }

// Field assembly of a split word, resumed one piece per tick.
struct Asm { fields: Fields, delims: Delimiters, split: bool, seg: usize, off: usize }

struct Call {
    name: KBytes,
    args: KVec<KBytes>,
    search: vm::PathSearch,
}

enum Phase {
    Ready,
    Lookup(KBox<Call>),
    Waiting,
}

pub(super) struct Run {
    pc: u32,
    off: usize,
    phase: Phase,
    last: Option<KRc<KBytes>>,
    field: KBytes,
    values: KVec<KBytes>,
    // Runtime start of each completed static word. Splitting decouples the two counts.
    marks: KVec<usize>,
    segs: KVec<Seg>,
    held: Option<KBytes>,
    param: usize,
    split: bool,
    present: bool,
    open: bool,
    start: usize,
    meta: bool,
    asm: Option<Asm>,
    started: bool,
    loops: KVec<Loop>,
}

impl Run {
    pub(super) fn new(live: &Budget) -> Self {
        Self { pc: 0, off: 0, phase: Phase::Ready, last: None, field: KBytes::new_in(live), values: KVec::new_in(live),
            marks: KVec::new_in(live), segs: KVec::new_in(live), held: None, param: 0, split: false,
            present: false, open: false, start: 0, meta: false, asm: None, started: false, loops: KVec::new_in(live) }
    }
}

impl Fiber {
    fn start_call(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        if i.a != 0 || i.b == 0 || i.b as usize != r.values.len() {
            return Err(Invalid.into());
        }
        let len = u64::from(i.b - 1).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
        if len > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Arguments); }
        let last_src = self.args.last().or_else(|| r.values.last()).ok_or(Invalid)?;
        if !last_src.is_empty() {
            let end = r.off.saturating_add(BYTE_CHUNK).min(last_src.len());
            r.field.try_extend_from_slice(last_src.get(r.off..end).ok_or(Invalid)?)?;
            if end < last_src.len() { r.off = end; return Ok(()); }
            r.off = 0;
        }
        let last = if r.field.is_empty() { None } else {
            let copy = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
            Some(KRc::try_new_in(copy, &self.live).map_err(|(_, e)| e)?)
        };
        let mut args = core::mem::replace(&mut r.values, KVec::new_in(&self.live));
        let name = args.remove(0);
        for value in self.args.as_mut_slice() {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        self.args.clear();
        self.bc_builtin_hit(&name)?;
        let call = Call { name, args, search: vm::PathSearch::default() };
        let call = KBox::try_new_in(call, &self.live).map_err(|(_, e)| e)?;
        self.vm.bc.run.phase = Phase::Lookup(call);
        self.vm.bc.run.last = last;
        Ok(())
    }

    fn poll_call(&mut self, mut call: KBox<Call>) -> Result<Option<Step>, Fail> {
        let Call { name, args, search } = &mut *call;
        let flow = self.bc_lookup(name, args, search)?;
        match flow {
            None => {
                self.vm.bc.run.phase = Phase::Lookup(call);
                Ok(Some(Step::OutOfFuel))
            }
            Some(Flow::Host(pending, req)) => {
                if matches!(pending, Pending::ResolveStat) {
                    self.vm.bc.run.phase = Phase::Lookup(call);
                }
                Ok(Some(self.host(pending, req)))
            }
            Some(Flow::Next) => Ok(None),
            Some(Flow::Yield) if self.has_active_cmd() => Ok(Some(Step::OutOfFuel)),
            Some(Flow::Exit) => Ok(Some(self.unsupported())),
            Some(Flow::Fail(f)) => Err(f),
            _ => Err(Invalid.into()),
        }
    }
}

impl Fiber {
    #[inline(never)]
    pub(in crate::fiber) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        if let Some(step) = self.prepare_chunk()? { return Ok(Some(step)); }
        loop {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            let m = &mut self.vm.bc;
            let i = m.chunk.as_ref().ok_or(Invalid)?.at(m.run.pc)?;
            if matches!(m.run.phase, Phase::Lookup(_)) {
                let Phase::Lookup(call) = core::mem::replace(&mut m.run.phase, Phase::Waiting)
                    else { return Err(Invalid.into()) };
                // Poll entry consumes no ticks. A host exchange or native yield keeps
                // this instruction parked. The shared driver resumes active frames.
                if let Some(step) = self.poll_call(call)? { return Ok(Some(step)); }
                continue;
            }
            self.charge_work(1)?;
            let r = &mut self.vm.bc.run;
            let mut next = i.next;
            match i.op {
                LIT | QUOTED => {
                    let off = r.off;
                    if off == 0 && r.values.is_empty() {
                        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
                        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
                        self.work.cmds.set(count);
                        self.hit_coverage("bash:cmd:SimpleCommand")?;
                    } else if off == 0 { self.hit_coverage("bash:expansion:word_glob")?; }
                    let m = &mut self.vm.bc;
                    let span = m.source.get(i.a as usize..i.b as usize).ok_or(Invalid)?;
                    if off == 0 {
                        let len = m.run.field.len().checked_add(span.len()).ok_or(Fail::StringLength)?;
                        if len as u64 > self.shell.lim.vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
                    }
                    let end = off.saturating_add(BYTE_CHUNK).min(span.len());
                    m.run.field.try_extend_from_slice(span.get(off..end).ok_or(Invalid)?)?;
                    if end < span.len() { m.run.off = end; continue; }
                    m.run.off = 0;
                }
                END_WORD => {
                    let word = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
                    r.values.try_push(word)?;
                }
                INVOKE if matches!(r.phase, Phase::Waiting) => {
                    r.phase = Phase::Ready;
                    self.last_arg = r.last.take();
                    self.update_status()?;
                }
                INVOKE => {
                    self.start_call(&i)?;
                    continue;
                }
                JUMP => next = i.a,
                JZ | JNZ => {
                    if (self.last_exit == 0) == (i.op == JZ) { next = i.a; }
                }
                STATUS => self.last_exit = i.a as i32,
                NOT => self.last_exit = i32::from(self.last_exit == 0),
                RETURN if i.a == EXIT => return Ok(None),
                _ => return Err(Invalid.into()),
            }
            self.vm.bc.run.pc = next;
        }
    }
}

impl Fiber {
    fn bc_count(&mut self, feature: &str) -> Result<(), Fail> {
        let count = self.work.cmds.get().checked_add(1).ok_or(Fail::CommandCount)?;
        if count > self.shell.lim.vals[I_COMMAND_COUNT] { return Err(Fail::CommandCount); }
        self.work.cmds.set(count);
        self.hit_coverage(feature)
    }

    fn bc_mark(&mut self, op: u32) -> Result<(), Fail> {
        if op <= M_FOR {
            self.bc_count(COVER.get(op as usize).ok_or(Invalid)?)?;
            let r = &mut self.vm.bc.run;
            r.started = op == M_FOR;
            if op != M_IF { r.loops.try_push(Loop { kind: op, status: 0, iter: 0, at: 0 })?; }
            return Ok(());
        }
        // Only a completed top-level statement publishes its status variable.
        if op == M_STMT { return self.update_status(); }
        let r = &mut self.vm.bc.run;
        let l = r.loops.last_mut().ok_or(Invalid)?;
        match op {
            M_TOP => {
                l.iter += 1;
                if l.iter > self.shell.lim.vals[I_LOOP_ITER] {
                    return Err(Fail::LoopLimit(if l.kind == 2 { "until" } else { "while" }));
                }
            }
            M_SAVE => l.status = self.last_exit,
            M_POP => {
                self.last_exit = l.status;
                r.loops.pop();
            }
            _ => return Err(Invalid.into()),
        }
        Ok(())
    }

    fn bc_assemble(&self, asm: &mut Option<Asm>, segs: &[Seg], values: &mut KVec<KBytes>) -> Result<bool, Fail> {
        let ast = Ast::new_in(&self.live);
        let ex = Expander { fiber: self, ast: &ast };
        let a = match asm {
            Some(a) => a,
            None => {
                let split = self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty());
                let mut delims = Delimiters::new();
                delims.fill(&ex)?;
                let mut fields = Fields::new(&ex, split);
                fields.begin(values);
                asm.insert(Asm { fields, delims, split, seg: 0, off: 0 })
            }
        };
        let Some(seg) = segs.get(a.seg) else {
            a.fields.finish(&ex, values)?;
            return Ok(true);
        };
        let piece = Piece {
            bytes: seg.bytes.get(a.off..).ok_or(Invalid)?, quoted: seg.kind == Kind::Quoted,
            split: a.split && seg.kind == Kind::Split, separate: seg.kind == Kind::Break, start: a.off == 0,
        };
        a.off += a.fields.add(&ex, values, &a.delims, piece)?;
        if a.off >= seg.bytes.len() { (a.seg, a.off) = (a.seg + 1, 0); }
        Ok(false)
    }
}
