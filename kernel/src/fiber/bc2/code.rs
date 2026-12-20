//! Checked chunk-local bytecode. Only the emitter owns writable instruction bytes.
use super::{Budget, Fail, KBytes, KVec, MemError};

pub(super) const LIT: u8 = 1;
pub(super) const VAR: u8 = 2;
pub(super) const SET: u8 = 3;
pub(super) const INVOKE: u8 = 4;
pub(super) const JUMP: u8 = 5;
pub(super) const JZ: u8 = 6;
pub(super) const JNZ: u8 = 7;
pub(super) const CHILD: u8 = 8;
pub(super) const REDIRECT: u8 = 9;
pub(super) const ITER: u8 = 10;
pub(super) const QUOTED: u8 = 11;
pub(super) const QVAR: u8 = 12;
pub(super) const END_WORD: u8 = 13;
pub(super) const STATUS: u8 = 14;
pub(super) const RETURN: u8 = 15;
pub(super) const NOT: u8 = 16;
pub(super) const MARK: u8 = 17;
pub(super) const STAGE: u8 = 18;
pub(super) const TEST: u8 = 19;
// A definition names its body, which starts after the jump that skips it. A loop jump
// keeps `a & 0xFFFF` slots, drops `a >> 16` loop entries and lands at `b`.
pub(super) const DEF: u8 = 20;
pub(super) const BRK: u8 = 21;
// A compound redirect entry saves its descriptors and runs the compound at `a`.
pub(super) const RSAVE: u8 = 22;
pub(super) const ASET: u8 = 23; pub(super) const ASETA: u8 = 24; pub(super) const AEND: u8 = 25;
pub(super) const ELEM: u8 = 26; pub(super) const APND: u8 = 27; pub(super) const DECL: u8 = 28;

// MARK operands: compound starts, loop condition ticks, loop status slot and pipelines.
pub(super) const M_IF: u32 = 0;
pub(super) const M_FOR: u32 = 3;
pub(super) const M_TOP: u32 = 4;
pub(super) const M_SAVE: u32 = 5;
pub(super) const M_POP: u32 = 6;
pub(super) const M_STMT: u32 = 7;
pub(super) const M_PIPE: u32 = 8;
pub(super) const M_STAGE_END: u32 = 9;
pub(super) const M_PIPE_END: u32 = 10;
pub(super) const M_PIPE_ONE: u32 = 11;
pub(super) const M_COND: u32 = 12;
// Condition end, pattern and literal regex operands, arithmetic command start.
pub(super) const M_CEND: u32 = 13;
pub(super) const M_PAT: u32 = 14;
pub(super) const M_RELIT: u32 = 15;
pub(super) const M_ARITH: u32 = 16;
// Subshell start (its isolated stage follows) and group start.
pub(super) const M_SUB: u32 = 17;
pub(super) const M_GROUP: u32 = 18;
// Case start, a body entry, a ran or empty body end, a pattern or arithmetic part start, C-style for start.
pub(super) const M_CASE: u32 = 19;
pub(super) const M_BODY: u32 = 20;
pub(super) const M_RAN: u32 = 21;
pub(super) const M_EMPTY: u32 = 22;
pub(super) const M_ARM: u32 = 23;
pub(super) const M_CFOR: u32 = 24;
// Compound redirect words start, compound redirects restore.
pub(super) const M_RENTRY: u32 = 25;
pub(super) const M_RREST: u32 = 26;
pub(super) const M_DECL: u32 = 27;
// A word that globs without splitting, and a brace word evaluated at once.
pub(super) const M_GLOB: u32 = 28;
pub(super) const M_BRACE: u32 = 29;
pub(super) const M_LINE: u32 = 30;
// Errexit/ERR check, dynamic in_cond push/pop, and short-circuit errexit-safe mark.
pub(super) const M_CHECK: u32 = 31;
pub(super) const M_C_PUSH: u32 = 32;
pub(super) const M_C_POP: u32 = 33;
pub(super) const M_SAFE: u32 = 34;
// Command word and first argument word are bare unquoted literals (exec-time alias candidates).
pub(super) const M_ALIAS: u32 = 35;
pub(super) const M_ALIAS_ARG: u32 = 36;
// A packed declare mark always has this bit above the low M_DECL byte; a bare M_DECL stays invalid.
const M_DECL_PACK: u32 = 0x100;
pub(super) fn pack_decl(flags: u16) -> u32 { M_DECL | M_DECL_PACK | (u32::from(flags) << 9) }
pub(super) fn decl_mark_flags(a: u32) -> Option<u16> {
    if a & 0xFF == M_DECL && a & M_DECL_PACK != 0 { Some((a >> 9) as u16) } else { None }
}
pub(super) fn decl_mark_wg(a: u32) -> u8 { (a >> 25) as u8 }
pub(super) fn pack_line(line: u32) -> u32 { M_LINE | M_DECL_PACK | (line << 9) }
pub(super) fn line_mark(a: u32) -> Option<u32> {
    if a & 0xFF == M_LINE && a & M_DECL_PACK != 0 { Some(a >> 9) } else { None }
}

// TEST operand: operand count in the low two bits, then the operation. Binary
// operations index the shared condition table; unary ones take one operand.
pub(super) const T_Z: u32 = 11;
pub(super) const T_N: u32 = 12;
pub(super) const T_ARITH: u32 = 13;
// A case pattern pops only itself and keeps the subject; the subject drop ends the case.
// A C-style for part fails only on an arithmetic error.
pub(super) const T_CASE: u32 = 14;
pub(super) const T_DROP: u32 = 15;
pub(super) const T_CINIT: u32 = 16;

// STATUS operand of a bare assignment: status 0 and an unset last argument.
pub(super) const ASSIGNED: u32 = u32::MAX;
// STATUS operand of a decl-only command: keep the status its DECL op already set.
pub(super) const KEEP: u32 = u32::MAX - 1;

pub(super) const SHELL: u8 = 0;
pub(super) const EXIT: u32 = 0;
pub(super) const CAPTURE: u32 = 1;
pub(super) const FUNC: u32 = 2;
const NONE: u32 = u32::MAX;

#[derive(Clone, Copy)]
pub(super) struct Entry {
    pub domain: u8,
    pub result: u32,
}

pub(super) const ROOT: Entry = Entry { domain: SHELL, result: EXIT };

pub(super) enum Fault {
    Invalid,
    Memory(MemError),
}
use Fault::Invalid;

impl From<MemError> for Fault {
    fn from(error: MemError) -> Self { Self::Memory(error) }
}

impl From<Fault> for Fail {
    fn from(error: Fault) -> Self {
        match error {
            Fault::Invalid => Fail::Unsupported("invalid shell chunk"),
            Fault::Memory(e) => Fail::Mem(e),
        }
    }
}

fn arity(op: u8) -> Result<usize, Fault> {
    match op {
        END_WORD | NOT => Ok(0),
        JUMP | JZ | JNZ | RETURN | STATUS | MARK | RSAVE | AEND => Ok(1),
        LIT | VAR | QUOTED | QVAR | SET | INVOKE | CHILD | REDIRECT | ITER | STAGE | TEST | DEF | BRK => Ok(2),
        ASET | ASETA | ELEM | APND | DECL => Ok(2),
        _ => Err(Invalid),
    }
}

pub(super) struct Insn {
    pub op: u8,
    pub a: u32,
    pub b: u32,
    pub next: u32,
}

fn read(bytes: &[u8], at: u32) -> Result<u32, Fault> {
    let word = bytes.get(at as usize..).and_then(|s| s.first_chunk::<4>()).ok_or(Invalid)?;
    Ok(u32::from_le_bytes(*word))
}

fn decode(bytes: &[u8], pc: u32) -> Result<Insn, Fault> {
    let op = *bytes.get(pc as usize).ok_or(Invalid)?;
    let count = arity(op)?;
    let next = pc.checked_add(1 + 4 * count as u32).ok_or(Invalid)?;
    let a = if count > 0 { read(bytes, pc + 1)? } else { 0 };
    let b = if count > 1 { read(bytes, pc + 5)? } else { 0 };
    Ok(Insn { op, a, b, next })
}

pub(super) struct Patch(u32);

struct Mark {
    pc: u32,
    depth: u32,
    link: u32,
}

pub(super) struct Emitter {
    bytes: KBytes,
    marks: KVec<Mark>,
}

impl Emitter {
    pub(super) fn new(live: &Budget) -> Self {
        Self { bytes: KBytes::new_in(live), marks: KVec::new_in(live) }
    }

    pub(super) fn pc(&self) -> Result<u32, Fault> {
        u32::try_from(self.bytes.len()).map_err(|_| Invalid)
    }

    pub(super) fn emit(&mut self, op: u8, args: &[u32]) -> Result<(), Fault> {
        if args.len() != arity(op)? { return Err(Invalid); }
        let size = 1 + 4 * args.len();
        let pc = self.pc()?;
        if pc.checked_add(size as u32).is_none_or(|end| end == NONE) { return Err(Invalid); }
        self.bytes.try_reserve(size)?;
        self.marks.try_push(Mark { pc, depth: NONE, link: NONE })?;
        self.bytes.try_push(op)?;
        for arg in args {
            self.bytes.try_extend_from_slice(&arg.to_le_bytes())?;
        }
        Ok(())
    }
}

// A patch can name only the last operand of an emitted branch. It is consumed
// once. Forward targets at the current end still need a real instruction.
impl Emitter {
    fn index(&self, pc: u32) -> Result<usize, Fault> {
        self.marks.binary_search_by_key(&pc, |m| m.pc).map_err(|_| Invalid)
    }

    pub(super) fn branch(&mut self, op: u8, slot: u32) -> Result<Patch, Fault> {
        let site = self.pc()?;
        match op {
            JUMP | JZ | JNZ if slot == 0 => self.emit(op, &[NONE])?,
            CHILD => self.emit(op, &[CAPTURE | slot, NONE])?,
            ITER | STAGE | BRK => self.emit(op, &[slot, NONE])?,
            _ => return Err(Invalid),
        }
        Ok(Patch(site))
    }

    pub(super) fn patch(&mut self, site: Patch, target: u32) -> Result<(), Fault> {
        self.index(site.0)?;
        if target != self.pc()? { self.index(target)?; }
        let i = decode(&self.bytes, site.0)?;
        match i.op {
            JUMP | JZ | JNZ if i.a == NONE => {}
            ITER | CHILD | STAGE | BRK if i.b == NONE => {}
            _ => return Err(Invalid),
        }
        let end = i.next as usize;
        let start = end.checked_sub(4).ok_or(Invalid)?;
        let bytes = self.bytes.get_mut(start..end).ok_or(Invalid)?;
        bytes.copy_from_slice(&target.to_le_bytes());
        Ok(())
    }

    pub(super) fn set_decl_wg(&mut self, pc: u32, wg: u8) -> Result<(), Fault> {
        let i = decode(&self.bytes, pc)?;
        if i.op != MARK || decl_mark_flags(i.a).is_none() || wg > 127 { return Err(Invalid); }
        let a = (i.a & 0x01FF_FFFF) | (u32::from(wg) << 25);
        let bytes = self.bytes.get_mut(pc as usize + 1..pc as usize + 5).ok_or(Invalid)?;
        bytes.copy_from_slice(&a.to_le_bytes());
        Ok(())
    }
}

pub(super) struct Chunk(Emitter);

impl Chunk {
    pub(super) fn at(&self, pc: u32) -> Result<Insn, Fault> {
        self.0.index(pc)?;
        decode(&self.0.bytes, pc)
    }
}

// Depth is twice the number of completed values plus one for an open word.
// A join must agree on both. The linked work list reuses the boundary marks.
pub(super) struct Check {
    code: Emitter,
    entry: Entry,
    pool: u32,
    head: u32,
    left: usize,
    returned: bool,
}

impl Check {
    pub(super) fn begin(code: Emitter, entry: Entry, pool: usize) -> Result<Self, Fault> {
        if entry.domain != SHELL || entry.result > CAPTURE { return Err(Invalid); }
        let pool = u32::try_from(pool).map_err(|_| Invalid)?;
        let left = code.marks.len();
        let mut check = Self { code, entry, pool, head: NONE, left, returned: false };
        check.join(0, 0)?;
        Ok(check)
    }

    fn join(&mut self, pc: u32, depth: u32) -> Result<(), Fault> {
        if depth == NONE { return Err(Invalid); }
        let index = self.code.index(pc)?;
        let mark = self.code.marks.get_mut(index).ok_or(Invalid)?;
        if mark.depth == NONE {
            mark.depth = depth;
            mark.link = self.head;
            self.head = pc;
        } else if mark.depth != depth {
            return Err(Invalid);
        }
        Ok(())
    }

    pub(super) fn finish(self) -> Result<Chunk, Fault> {
        if self.head != NONE || self.left != 0 || !self.returned { return Err(Invalid); }
        Ok(Chunk(self.code))
    }
}

impl Check {
    // Each successful poll examines exactly one instruction. After an error a
    // partially enqueued edge must never make the chunk executable.
    pub(super) fn step(&mut self) -> Result<bool, Fault> {
        let left = self.left.checked_sub(1).ok_or(Invalid)?;
        self.left = usize::MAX;
        let pc = self.head;
        let index = self.code.index(pc)?;
        let mark = self.code.marks.get(index).ok_or(Invalid)?;
        self.head = mark.link;
        let depth = mark.depth;
        let i = decode(&self.code.bytes, pc)?;
        let end = match self.code.marks.get(index + 1) {
            Some(next) => next.pc,
            None => self.code.pc()?,
        };
        if i.next != end { return Err(Invalid); }
        self.edges(&i, depth)?;
        self.left = left;
        if self.head == NONE && (left != 0 || !self.returned) { return Err(Invalid); }
        Ok(self.head == NONE)
    }

    fn edges(&mut self, i: &Insn, depth: u32) -> Result<(), Fault> {
        let (a, b) = (i.a, i.b);
        let open = depth & 1 != 0;
        let slots = depth / 2;
        let out = match i.op {
            LIT | QUOTED | VAR | QVAR => {
                if b > self.pool || a > b || (a == b && !matches!(i.op, LIT | QUOTED)) {
                    return Err(Invalid);
                }
                depth | 1
            }
            SET | APND | DECL => {
                if open || b > self.pool || a >= b { return Err(Invalid); }
                depth.checked_sub(2).ok_or(Invalid)?
            }
            // One array literal element: a key span, or (NONE, auto index).
            ELEM => {
                if open || !(a == NONE || (b <= self.pool && a <= b)) { return Err(Invalid); }
                depth.checked_sub(2).ok_or(Invalid)?
            }
            END_WORD if open => depth.checked_add(1).ok_or(Invalid)?,
            // An inline substitution runs its body from depth zero to the stage end at `b`.
            // Its capture return resumes ten bytes later at the parent depth.
            // Flags: `CAPTURE` (`$(...)`), `CAPTURE | 2` (`<(...)`), `CAPTURE | 4` (`>(...)`).
            CHILD if a == CAPTURE || a == CAPTURE | 2 || a == CAPTURE | 4 => {
                let at = b.checked_add(5).ok_or(Invalid)?;
                let (end, ret) = (decode(&self.code.bytes, b)?, decode(&self.code.bytes, at)?);
                if (end.op, end.a, end.next, ret.op, ret.a) != (MARK, M_STAGE_END, at, RETURN, CAPTURE) { return Err(Invalid); }
                self.join(b, 0)?;
                self.join(b.checked_add(10).ok_or(Invalid)?, depth)?;
                0
            }
            _ if open => return Err(Invalid),
            ASET | ASETA => depth,
            AEND if a <= slots => a * 2,
            INVOKE if b != 0 && a.checked_add(b) == Some(slots) => a * 2,
            TEST if (b & 3) == 1 + u32::from(b >> 2 < T_Z || b >> 2 == T_CASE) && b >> 2 <= T_CINIT && a.checked_add(b & 3) == Some(slots) => (a + u32::from(b >> 2 == T_CASE)) * 2,
            REDIRECT if a < 208 && b.checked_add(1) == Some(slots) => b * 2,
            ITER if a <= slots => {
                // The iterator retains its list and pushes one element, popping the list at exhaustion.
                self.join(b, a * 2)?;
                depth.checked_add(2).ok_or(Invalid)?
            }
            STAGE if a <= 2 => {
                self.join(b, depth)?;
                depth
            }
            JUMP => return self.join(a, depth),
            JZ | JNZ => {
                self.join(a, depth)?;
                depth
            }
            NOT | STATUS => depth,
            DEF if a < b && b <= self.pool => {
                let j = decode(&self.code.bytes, i.next)?;
                if j.op != JUMP { return Err(Invalid); }
                self.join(j.next, 0)?;
                depth
            }
            // Its fall-through is never taken: it keeps the code after it reachable.
            BRK if a & 0xFFFF <= slots => {
                self.join(b, (a & 0xFFFF) * 2)?;
                depth
            }
            MARK if (a <= M_ALIAS_ARG && a != M_DECL && a != M_LINE) || decl_mark_flags(a).is_some() || line_mark(a).is_some() => depth,
            RSAVE => {
                self.join(a, depth)?;
                depth
            }
            RETURN if a == self.entry.result && depth == 0 => {
                self.returned = true;
                return Ok(());
            }
            RETURN if (a == CAPTURE || a == FUNC) && depth == 0 => return Ok(()),
            _ => return Err(Invalid),
        };
        self.join(i.next, out)
    }
}

#[cfg(test)]
mod tests;
