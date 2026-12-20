use super::*;
use crate::mem::{testing, LimitId};

type Test = Result<(), &'static str>;

impl From<Fault> for &'static str {
    fn from(error: Fault) -> Self {
        match error {
            Invalid => "invalid instruction",
            Fault::Memory(_) => "allocation",
        }
    }
}

fn budget(cap: u64) -> Result<Budget, Fault> {
    testing::reset(1 << 26);
    Ok(Budget::root(LimitId::HEADROOM, cap)?)
}

fn validate(code: Emitter, entry: Entry, pool: usize) -> Result<Chunk, Fault> {
    let limit = code.marks.len();
    let mut check = Check::begin(code, entry, pool)?;
    for _ in 0..limit {
        if check.step()? { return check.finish(); }
    }
    Err(Invalid)
}

fn reject(code: Emitter) -> Test {
    if !matches!(validate(code, ROOT, 3), Err(Invalid)) { return Err("accepted corrupt code"); }
    Ok(())
}

#[test]
fn spans_and_immediates_round_trip_without_truncation() -> Test {
    let live = budget(1 << 20)?;
    let mut e = Emitter::new(&live);
    e.emit(LIT, &[0x102, 0x10203])?;
    if !matches!(e.bytes.as_slice(), [LIT, 2, 1, 0, 0, 3, 2, 1, 0]) { return Err("byte order"); }
    e.emit(END_WORD, &[])?;
    e.emit(INVOKE, &[0, 1])?;
    e.emit(RETURN, &[EXIT])?;
    let c = validate(e, ROOT, 0x10203)?;
    let i = c.at(0)?;
    if (i.op, i.a, i.b, i.next) != (LIT, 0x102, 0x10203, 9)
        || c.at(1).is_ok() || c.at(i.next)?.op != END_WORD { return Err("decode"); }
    Ok(())
}

#[test]
fn invalid_arity_opcode_extent_and_budget_are_atomic() -> Test {
    let live = budget(1 << 20)?;
    let mut e = Emitter::new(&live);
    if e.emit(0, &[]).is_ok() || e.emit(VAR, &[0]).is_ok() || e.emit(NOT, &[0]).is_ok()
        || e.pc()? != 0 || !e.marks.is_empty() { return Err("partial instruction"); }
    for n in 0..9 {
        let mut e = Emitter::new(&live);
        e.emit(LIT, &[0, 3])?;
        e.bytes.truncate(n);
        if decode(&e.bytes, 0).is_ok() { return Err("truncated"); }
        reject(e)?;
    }
    e.emit(RETURN, &[EXIT])?;
    *e.bytes.first_mut().ok_or("missing opcode")? = 255;
    reject(e)?;
    let tiny = live.child(LimitId::HEADROOM, 1).map_err(|_| "child")?;
    let mut e = Emitter::new(&tiny);
    if !matches!(e.emit(RETURN, &[EXIT]), Err(Fault::Memory(_))) || e.pc()? != 0 {
        return Err("live cap");
    }
    Ok(())
}

#[test]
fn branches_use_boundaries_and_preserve_stack_shape() -> Test {
    let live = budget(1 << 20)?;
    let mut e = Emitter::new(&live);
    e.emit(QUOTED, &[0, 0])?;
    e.emit(END_WORD, &[])?;
    let top = e.pc()?;
    let exit = e.branch(ITER, 0)?;
    e.emit(SET, &[0, 1])?;
    e.emit(MARK, &[M_SAVE])?;
    e.emit(JUMP, &[top])?;
    e.patch(exit, e.pc()?)?;
    e.emit(RETURN, &[EXIT])?;
    let c = validate(e, ROOT, 1)?;
    let iter = c.at(top)?;
    if c.at(iter.b)?.op != RETURN { return Err("iterator exit"); }

    let mut e = Emitter::new(&live);
    let branch = e.branch(JZ, 0)?;
    if e.patch(branch, 1).is_ok() { return Err("mid operand patch"); }
    e.emit(RETURN, &[EXIT])?;
    reject(e)?;
    for bad in [1, 2, 4, 10, u32::MAX] {
        let mut e = Emitter::new(&live);
        e.emit(JNZ, &[bad])?;
        e.emit(RETURN, &[EXIT])?;
        reject(e)?;
    }
    Ok(())
}

#[test]
fn joins_reject_partial_words_and_different_heights_even_on_back_edges() -> Test {
    let live = budget(1 << 20)?;
    for back in [false, true] {
        for open in [false, true] {
            let mut e = Emitter::new(&live);
            let branch = e.branch(JZ, 0)?;
            e.emit(LIT, &[0, 1])?;
            if !open { e.emit(END_WORD, &[])?; }
            if back { e.emit(JUMP, &[0])?; }
            e.patch(branch, e.pc()?)?;
            e.emit(RETURN, &[EXIT])?;
            reject(e)?;
        }
    }
    Ok(())
}

#[test]
fn every_successor_and_return_must_be_provable() -> Test {
    let live = budget(1 << 20)?;
    for (op, args) in [
        (RETURN, &[CAPTURE][..]), (JUMP, &[0]), (STATUS, &[42]), (LIT, &[1, 0]),
        (VAR, &[0, 4]), (QVAR, &[1, 1]), (END_WORD, &[]), (INVOKE, &[0, 0]),
        (INVOKE, &[u32::MAX, 1]), (SET, &[0, 1]), (REDIRECT, &[1, 0]), (ITER, &[1, 0]),
        (STAGE, &[3, 0]), (STAGE, &[0, 1]), (MARK, &[M_BRACE + 1]), (TEST, &[0, 1]),
    ] {
        let mut e = Emitter::new(&live);
        e.emit(op, args)?;
        if !matches!(op, RETURN | STATUS) { e.emit(RETURN, &[EXIT])?; }
        reject(e)?;
    }
    let mut e = Emitter::new(&live);
    e.emit(RETURN, &[EXIT])?;
    e.emit(RETURN, &[EXIT])?;
    reject(e)?;
    let mut e = Emitter::new(&live);
    e.emit(NOT, &[])?;
    e.emit(RETURN, &[EXIT])?;
    let mut v = Check::begin(e, ROOT, 0)?;
    if v.step()? || v.finish().is_ok() { return Err("early publication"); }
    Ok(())
}

#[test]
fn child_requires_the_declared_domain_and_return_destination() -> Test {
    let live = budget(1 << 20)?;
    // The body leaves depth zero at its stage end; the capture resumes at the parent depth.
    // The target must be the stage end mark followed by the capture return.
    let ok = (CAPTURE, 14, 0, M_STAGE_END, CAPTURE);
    for (kind, end, body, mark, ret) in [ok, (CAPTURE | 2, 14, 0, M_STAGE_END, CAPTURE), (CAPTURE | 4, 14, 0, M_STAGE_END, CAPTURE),
        (CAPTURE | 6, 14, 0, M_STAGE_END, CAPTURE), (EXIT, 14, 0, M_STAGE_END, CAPTURE), (CAPTURE, 9, 0, M_STAGE_END, CAPTURE),
        (CAPTURE, 14, 1, M_STAGE_END, CAPTURE), (CAPTURE, 14, 0, M_STAGE_END, EXIT), (CAPTURE, 14, 0, M_STMT, CAPTURE)] {
        let mut e = Emitter::new(&live);
        e.emit(CHILD, &[kind, end])?;
        if body == 0 { e.emit(STATUS, &[0])?; } else { e.emit(LIT, &[0, 1])?; }
        e.emit(MARK, &[mark])?;
        e.emit(RETURN, &[ret])?;
        e.emit(QVAR, &[0, 1])?;
        e.emit(END_WORD, &[])?;
        e.emit(SET, &[0, 1])?;
        e.emit(RETURN, &[EXIT])?;
        let valid = matches!(kind, CAPTURE | 3 | 5) && (end, body, mark, ret) == (14, 0, M_STAGE_END, CAPTURE);
        if validate(e, ROOT, 1).is_ok() != valid { return Err("child signature"); }
    }
    let capture = Entry { result: CAPTURE, ..ROOT };
    let foreign = Entry { domain: 1, ..capture };
    let mut e = Emitter::new(&live);
    e.emit(RETURN, &[CAPTURE])?;
    if Check::begin(e, foreign, 0).is_ok() { return Err("chunk domain"); }
    Ok(())
}

#[test]
fn mixed_word_and_redirection_consume_exactly_their_slots() -> Test {
    let live = budget(1 << 20)?;
    for fd in [2, 207, 208] {
        let mut e = Emitter::new(&live);
        e.emit(VAR, &[0, 1])?;
        e.emit(QUOTED, &[1, 2])?;
        e.emit(QVAR, &[2, 3])?;
        e.emit(END_WORD, &[])?;
        e.emit(LIT, &[0, 2])?;
        e.emit(END_WORD, &[])?;
        e.emit(REDIRECT, &[fd, 1])?;
        e.emit(INVOKE, &[0, 1])?;
        e.emit(RETURN, &[EXIT])?;
        if validate(e, ROOT, 3).is_ok() != (fd < 208) { return Err("redirect"); }
    }
    Ok(())
}

#[test]
fn reversed_or_missing_pool_ranges_fail_before_publication() -> Test {
    let live = budget(1 << 20)?;
    for (op, start, end) in [(LIT, 3, 2), (QVAR, 3, 3), (VAR, 0, 4), (QUOTED, 0, u32::MAX)] {
        let mut e = Emitter::new(&live);
        e.emit(op, &[start, end])?;
        e.emit(END_WORD, &[])?;
        e.emit(INVOKE, &[0, 1])?;
        e.emit(RETURN, &[EXIT])?;
        let mut v = Check::begin(e, ROOT, 3)?;
        if v.step().is_ok() || v.finish().is_ok() { return Err("range"); }
    }
    Ok(())
}

#[test]
fn stage_boundaries_and_empty_iterators_validate_or_reject() -> Test {
    let live = budget(1 << 20)?;
    let mut e = Emitter::new(&live);
    let entry = e.branch(JUMP, 0)?;
    let body = e.pc()?;
    e.emit(STATUS, &[0])?;
    let end = e.pc()?;
    e.emit(MARK, &[M_STAGE_END])?;
    let skip = e.branch(JUMP, 0)?;
    e.patch(entry, e.pc()?)?;
    e.emit(MARK, &[M_PIPE])?;
    e.emit(STAGE, &[0, end])?;
    e.emit(JUMP, &[body])?;
    e.patch(skip, e.pc()?)?;
    e.emit(MARK, &[M_PIPE_END])?;
    let top = e.pc()?;
    let exit = e.branch(ITER, 0)?;
    e.emit(SET, &[0, 1])?;
    e.emit(JUMP, &[top])?;
    e.patch(exit, e.pc()?)?;
    e.emit(RETURN, &[EXIT])?;
    validate(e, ROOT, 1)?;

    let mut e = Emitter::new(&live);
    e.emit(LIT, &[0, 1])?;
    e.emit(STAGE, &[0, 0])?;
    e.emit(END_WORD, &[])?;
    e.emit(RETURN, &[EXIT])?;
    reject(e)
}

#[test]
fn a_long_list_yields_once_per_reachable_instruction() -> Test {
    let live = budget(1 << 20)?;
    let mut e = Emitter::new(&live);
    for _ in 0..4096 { e.emit(STATUS, &[0])?; }
    e.emit(RETURN, &[EXIT])?;
    let mut v = Check::begin(e, ROOT, 0)?;
    for _ in 0..4096 {
        if v.step()? { return Err("premature completion"); }
    }
    if !v.step()? { return Err("missing return"); }
    v.finish()?;
    Ok(())
}
