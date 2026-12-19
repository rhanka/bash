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
struct Asm { fields: Fields, delims: Delimiters, ready: bool, split: bool, seg: usize, off: usize }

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
        let base = *r.marks.get(i.a as usize).ok_or(Invalid)?;
        if i.b == 0 || i.a as usize + i.b as usize != r.marks.len() || base >= r.values.len() {
            return Err(Invalid.into());
        }
        let len = ((r.values.len() - base - 1) as u64).checked_add(self.args.len() as u64).ok_or(Fail::Arguments)?;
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
        let mut args = KVec::with_capacity_in(r.values.len() - base, &self.live)?;
        for value in r.values.as_mut_slice().get_mut(base..).ok_or(Invalid)? {
            args.try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
        }
        r.values.truncate(base);
        r.marks.truncate(i.a as usize);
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
            // Opening a split word charges for its delimiter load instead.
            let r = &self.vm.bc.run;
            if i.op != END_WORD || !r.split || r.asm.is_some() { self.charge_work(1)?; }
            let r = &mut self.vm.bc.run;
            let mut next = i.next;
            match i.op {
                LIT | QUOTED | VAR | QVAR => if self.bc_piece(&i)? { continue; },
                END_WORD => if !self.bc_end_word()? { continue; },
                SET => {
                    let base = r.marks.pop().ok_or(Invalid)?;
                    if r.values.len() != base + 1 { return Err(Invalid.into()); }
                    let value = r.values.pop().ok_or(Invalid)?;
                    let src = core::mem::replace(&mut self.vm.bc.source, KBytes::new_in(&self.live));
                    let done = match src.get(i.a as usize..i.b as usize) {
                        Some(name) => self.assign_param(name, value).map(drop),
                        None => Err(Invalid.into()),
                    };
                    self.vm.bc.source = src;
                    done?;
                }
                ITER => {
                    let base = *r.marks.get(i.a as usize).ok_or(Invalid)?;
                    let l = r.loops.last_mut().ok_or(Invalid)?;
                    l.at = l.at.max(base);
                    r.started = false;
                    if let Some(v) = r.values.get_mut(l.at) {
                        l.iter += 1;
                        if l.iter > self.shell.lim.vals[I_LOOP_ITER] { return Err(Fail::LoopLimit("for")); }
                        l.at += 1;
                        let v = core::mem::replace(v, KBytes::new_in(&self.live));
                        r.marks.try_push(r.values.len())?;
                        r.values.try_push(v)?;
                    } else {
                        r.values.truncate(base);
                        r.marks.truncate(i.a as usize);
                        next = i.b;
                    }
                }
                MARK => self.bc_mark(i.a)?,
                INVOKE if matches!(r.phase, Phase::Waiting) => {
                    r.phase = Phase::Ready;
                    self.last_arg = r.last.take();
                    r.started = false;
                }
                INVOKE => {
                    self.start_call(&i)?;
                    continue;
                }
                JUMP => next = i.a,
                JZ | JNZ => {
                    if (self.last_exit == 0) == (i.op == JZ) { next = i.a; }
                }
                STATUS => {
                    if i.a == code::ASSIGNED { self.last_arg = None; }
                    (self.last_exit, r.started) = (if i.a == code::ASSIGNED { 0 } else { i.a as i32 }, false);
                }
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
            if op != M_IF { r.loops.try_push(Loop { kind: op, status: 0, iter: 0, at: r.values.len() })?; }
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

    // A piece fetches its value once, then copies one block per tick into the
    // open field. An empty unquoted literal opens a word that splits and globs.
    fn bc_piece(&mut self, i: &Insn) -> Result<bool, Fail> {
        let r = &mut self.vm.bc.run;
        let at = r.param;
        if r.off == 0 && r.held.is_none() {
            // Coverage follows words: the command name counts the command and an
            // assignment value (an empty quote after its sign) records nothing.
            if !r.open {
                (r.open, r.start) = (true, r.values.len());
                let asg = i.op == QUOTED && i.a == i.b && i.a > 0 && self.vm.bc.source.get(i.a as usize - 1) == Some(&b'=');
                if !r.started { r.started = true; self.bc_count("bash:cmd:SimpleCommand")?; }
                else if !asg { self.hit_coverage("bash:expansion:word_glob")?; }
                if i.op == LIT && i.a == i.b {
                    self.vm.bc.run.split = true;
                    if self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty()) { self.hit_coverage("bash:expansion:word_split")?; }
                    return Ok(false);
                }
            }
            let m = &mut self.vm.bc;
            let name = m.source.get(i.a as usize..i.b as usize).ok_or(Invalid)?;
            if i.op == QVAR && name == b"@" {
                let Some(v) = self.params.get(at) else { return Ok(false) };
                let v = bytes_in(v, &self.live)?;
                let r = &mut self.vm.bc.run;
                if at > 0 && r.split { r.segs.try_push(Seg { kind: Kind::Break, bytes: KBytes::new_in(&self.live) })?; }
                if at > 0 && !r.split { r.values.try_push(core::mem::replace(&mut r.field, KBytes::new_in(&self.live)))?; }
                r.held = Some(v);
            } else if matches!(i.op, VAR | QVAR) {
                let src = core::mem::replace(&mut m.source, KBytes::new_in(&self.live));
                let v = src.get(i.a as usize..i.b as usize).ok_or(Invalid.into()).and_then(|n| self.scalar(n));
                self.vm.bc.source = src;
                self.vm.bc.run.held = Some(v?.unwrap_or_else(|| KBytes::new_in(&self.live)));
            }
            let m = &mut self.vm.bc;
            let len = m.run.held.as_ref().map_or(i.b - i.a, |v| v.len() as u32) as usize;
            if m.run.split {
                let kind = match i.op { LIT => Kind::Text, VAR => Kind::Split, _ => Kind::Quoted };
                m.run.segs.try_push(Seg { kind, bytes: KBytes::new_in(&self.live) })?;
            } else {
                m.run.present |= matches!(i.op, QUOTED | QVAR);
                // UTF-16 units never exceed bytes: count them only past the byte limit.
                let lim = self.shell.lim.vals[I_STRING_LENGTH];
                if m.run.field.len().saturating_add(len) as u64 > lim {
                    let piece = match &m.run.held { Some(v) => v.as_slice(), None => m.source.get(i.a as usize..i.b as usize).ok_or(Invalid)? };
                    if syntax::utf16_len(&m.run.field).saturating_add(syntax::utf16_len(piece)) > lim { return Err(Fail::StringLength); }
                }
            }
        }
        let m = &mut self.vm.bc;
        let r = &mut m.run;
        let src = match &r.held { Some(v) => v.as_slice(), None => m.source.get(i.a as usize..i.b as usize).ok_or(Invalid)? };
        let off = r.off;
        let end = off.saturating_add(BYTE_CHUNK).min(src.len());
        let part = src.get(off..end).ok_or(Invalid)?;
        let out = if r.split { &mut r.segs.last_mut().ok_or(Invalid)?.bytes } else { &mut r.field };
        out.try_extend_from_slice(part)?;
        r.meta |= r.split && matches!(i.op, LIT | VAR) && part.iter().any(|c| b"*?[(".contains(c));
        if end < src.len() { r.off = end; return Ok(true); }
        (r.off, r.held) = (0, None);
        if i.op == QVAR && src_is_at(&m.source, i) {
            r.param = at + 1;
            if r.param < self.params.len() { return Ok(true); }
            r.param = 0;
        }
        Ok(false)
    }

    // A glob candidate uses the shared one-shot expansion. Otherwise fields are
    // assembled one piece per tick. Returns false while the word is incomplete.
    fn bc_end_word(&mut self) -> Result<bool, Fail> {
        let r = &mut self.vm.bc.run;
        if r.split {
            let segs = core::mem::replace(&mut r.segs, KVec::new_in(&self.live));
            let mut values = core::mem::replace(&mut r.values, KVec::new_in(&self.live));
            let mut asm = r.asm.take();
            let done = if r.meta { self.finish_fields(&Ast::new_in(&self.live), &segs, &mut values, false).map(|_| true) }
                else { self.bc_assemble(&mut asm, &segs, &mut values) };
            let r = &mut self.vm.bc.run;
            r.values = values;
            if !done? { (r.segs, r.asm) = (segs, asm); return Ok(false); }
            (r.split, r.meta) = (false, false);
        } else if r.present || !r.field.is_empty() {
            let word = core::mem::replace(&mut r.field, KBytes::new_in(&self.live));
            r.values.try_push(word)?;
        }
        let r = &mut self.vm.bc.run;
        (r.present, r.open) = (false, false);
        // A list still expanding obeys the argument element limit at each field.
        if r.loops.last().is_some_and(|l| l.kind == M_FOR && l.iter == 0 && r.values.len().saturating_sub(l.at) as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS]) {
            return Err(Fail::Arguments);
        }
        r.marks.try_push(r.start)?;
        Ok(true)
    }

    fn bc_assemble(&self, asm: &mut Option<Asm>, segs: &[Seg], values: &mut KVec<KBytes>) -> Result<bool, Fail> {
        let ast = Ast::new_in(&self.live);
        let ex = Expander { fiber: self, ast: &ast };
        let open = asm.is_none();
        let a = match asm {
            Some(a) => a,
            None => {
                let split = self.env.get(b"IFS").is_none_or(|e| !e.value.is_empty());
                let mut fields = Fields::new(&ex, split);
                fields.begin(values);
                asm.insert(Asm { fields, delims: Delimiters::new(), ready: false, split, seg: 0, off: 0 })
            }
        };
        // One delimiter chunk per tick: a one-tick credit makes the shared
        // loader stop after a single chunk. The opening tick is charged here.
        if !a.ready {
            let saved = (self.fuel.get(), self.fuel_credit.get());
            (self.fuel.set(0), self.fuel_credit.set(1));
            let done = a.delims.prepare(&ex);
            let used = self.fuel_credit.get() == 0;
            (self.fuel.set(saved.0), self.fuel_credit.set(saved.1));
            if used && open { self.charge_work(1)?; }
            a.ready = done?;
            if !a.ready { return Ok(false); }
        }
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

fn src_is_at(source: &[u8], i: &Insn) -> bool {
    source.get(i.a as usize..i.b as usize) == Some(b"@")
}
