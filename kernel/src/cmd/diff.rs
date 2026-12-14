// Resumable `diff` command: option scan, frame orchestration, and command registration.
use super::diff::{
    edit::{chg_count, DiffEdit},
    input::{DiffAcquire, DiffPrep, DiffSide, DiffStreamEq, STEP_BYTES},
    render::{DiffRender, RenderOpts, Style},
};
use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail};
use crate::fiber::{Outcome, BYTE_CHUNK};
use crate::mem::{headroom, KBytes, KVec, TryClone};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "diff",
    kind: CommandKind::Standard,
    flags: &["--normal", "-u", "--unified", "-c", "--context", "-q", "--brief", "-s", "--report-identical-files", "-i", "--ignore-case", "--help", "--version"],
    start,
}];

const HELP: &str = "diff - compare files line by line\n\nUsage: diff [OPTION]... FILE1 FILE2\n\nOptions:\n      --normal      output a normal diff (default)\n  -u, --unified     output a unified diff\n  -c, --context     output a context diff\n  -q, --brief       report only whether files differ\n  -s, --report-identical-files  report when files are the same\n  -i, --ignore-case  ignore case differences\n      --version     output version information and exit\n      --help        display this help and exit\n";
const VERSION: &str = "diff (just-bash)\n";
const CONFLICT: &[u8] = b"conflicting output style options\ndiff: Try 'diff --help' for more information.";

/// Every buffer a `diff` run acquires, plus its resume cursor. The frame keeps them in
/// `ManuallyDrop` so that it needs no drop glue of its own (rule R10) and gives them back through
/// `CmdFrame::release`, which the fibre calls before discarding a frame it will never resume
/// (§4.1); `release` in `resume` only frees them earlier on the Done and Err paths.
struct DiffOwned {
    /// The argv words, scanned by the options phase and given back once the operands are copied.
    args: KVec<KBytes>,
    sides: [DiffSide; 2], acq: DiffAcquire, prep: DiffPrep, stream: DiffStreamEq, edit: DiffEdit, render: DiffRender,
}

impl DiffOwned {
    #[inline(never)]
    fn release(&mut self) {
        // The containers own cloned `Budget` handles, so they are replaced, not cleared: see
        // `DiffSide::release`.
        self.args = KVec::new_in(&headroom());
        self.sides[0].release(); self.sides[1].release();
        self.acq.release(); self.prep.release(); self.edit.release(); self.render.release();
    }
}

/// The option scan's cursor and accumulated switches (§5.1). It lives in the frame so that a cluster
/// longer than one step stops at the byte it reached and resumes there (§4.3).
struct OptScan {
    arg: usize, pos: usize, style: u8, flags: u8, count: usize, op_idx: [usize; 2], conflict: bool, after_dd: bool,
}

impl OptScan {
    fn new() -> Self {
        Self { arg: 0, pos: 0, style: 0, flags: 0, count: 0, op_idx: [0; 2], conflict: false, after_dd: false }
    }
}

struct DiffFrame { owned: ManuallyDrop<DiffOwned>, phase: u8, fold: bool, opts: OptScan, opts_done: bool }

impl DiffFrame {
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if !self.opts_done {
            if let Some(poll) = scan_options(ctx, &mut self.owned, &mut self.opts)? { return Ok(poll); }
            let o = &mut *self.owned;
            o.render.opts = RenderOpts {
                style: match self.opts.style { 2 => Style::Unified, 3 => Style::Context, _ => Style::Normal },
                brief: self.opts.flags & 1 != 0, report_identical: self.opts.flags & 2 != 0, equal: false,
            };
            self.fold = self.opts.flags & 4 != 0;
            self.opts_done = true;
        }
        let o = &mut *self.owned;
        loop {
            match self.phase {
                0 => {
                    if let Some(p) = o.acq.poll(ctx, &mut o.sides, outcome.take())? { return Ok(p); }
                    if o.acq.write_failure(ctx, &o.sides)? { return Ok(CmdPoll::Done(2)); }
                    if o.acq.same_stdin { o.render.opts.equal = true; self.phase = 4; }
                    else { self.phase = if self.fold { 2 } else { 1 }; }
                }
                1 => {
                    let Some(eq) = o.stream.poll(ctx, &o.sides, self.fold)? else { return Ok(CmdPoll::Yield); };
                    if eq || o.render.opts.brief {
                        o.render.opts.equal = eq;
                        self.phase = 4;
                    } else {
                        self.phase = if self.fold { 3 } else { 2 };
                    }
                }
                2 => {
                    if !o.prep.poll(ctx, &mut o.sides, self.fold)? { return Ok(CmdPoll::Yield); }
                    self.phase = if self.fold { 1 } else { 3 };
                }
                3 => {
                    if !o.edit.poll(ctx, &o.sides, self.fold)? { return Ok(CmdPoll::Yield); }
                    o.render.opts.equal = chg_count(&o.edit.changes) == 0;
                    self.phase = 4;
                }
                _ => {
                    o.sides[0].release_keys(); o.sides[1].release_keys();
                    return o.render.poll(ctx, &o.sides, &o.edit.changes);
                }
            }
        }
    }
}

impl CmdFrame for DiffFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let res = self.drive(ctx, outcome);
        if matches!(res, Ok(CmdPoll::Done(_)) | Err(_)) { self.owned.release(); }
        res
    }

    #[inline(never)]
    fn release(&mut self) {
        self.owned.release();
    }
}

const LONG_OPTS: &[(&[u8], u8)] = &[
    (b"normal", 1), (b"unified", 2), (b"context", 3), (b"brief", 4),
    (b"report-identical-files", 5), (b"ignore-case", 6), (b"version", 7),
];
const SHORT_OPTS: &[u8] = b"ucqsi";

fn apply_opt(tag: u8, style: &mut u8, conflict: &mut bool, flags: &mut u8) {
    if tag <= 3 {
        if *style != 0 && *style != tag { *conflict = true; }
        *style = tag;
    } else {
        *flags |= 1 << (tag - 4);
    }
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let frame = build(ctx, args);
    finish_frame(ctx, frame)
}

/// The frame of one run: the operands and the renderer's switches come from the options phase, which
/// the frame runs on its first resume so that a long word suspends instead of blocking (§4.3).
#[inline(never)]
fn build(ctx: &CmdCtx<'_>, args: KVec<KBytes>) -> DiffFrame {
    let budget = ctx.live_budget();
    let owned = DiffOwned {
        args,
        sides: [DiffSide::new(budget, KBytes::new_in(budget)), DiffSide::new(budget, KBytes::new_in(budget))],
        acq: DiffAcquire::new(), prep: DiffPrep::new(budget), stream: DiffStreamEq::new(), edit: DiffEdit::new(budget),
        render: DiffRender::new(budget, RenderOpts { style: Style::Normal, brief: false, report_identical: false, equal: false }),
    };
    DiffFrame { owned: ManuallyDrop::new(owned), phase: 0, fold: false, opts: OptScan::new(), opts_done: false }
}

/// Charges the bytes of the current word the scan does not read letter by letter (`--`, a lone `-`,
/// an operand, or the tail of a long option) in `STEP_BYTES` windows. `s.pos` is one past the bytes
/// already paid for, so a word of any length suspends on fuel and resumes where it stopped without
/// paying twice; a word with no bytes still costs its one unit, so no step of the scan is free.
#[inline(never)]
fn charge_word(ctx: &mut CmdCtx<'_>, s: &mut OptScan, len: usize) -> Result<Option<CmdPoll>, Fail> {
    if s.pos == 0 {
        ctx.charge_work(1)?;
        s.pos = 1;
    }
    while s.pos < len {
        let end = s.pos.saturating_add(STEP_BYTES).min(len);
        ctx.charge_work((end - s.pos) as u64)?;
        ctx.fiber.burn_ticks(((end - s.pos) as u64).div_ceil(BYTE_CHUNK as u64).max(1));
        s.pos = end;
        if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
    }
    Ok(None)
}

/// Scans the option words (§5.1) in bounded windows: at most `STEP_BYTES` bytes of a short-option
/// cluster before the next fuel checkpoint, with the word index and the byte position kept in `s`,
/// so a cluster of any length suspends and resumes where it stopped (§4.3). Every word pays one
/// work unit per byte, once, whatever slice the scan is resumed in. `Some` is the command's answer
/// (help, version or an option/operand error) or a yield; `None` means the scan reached the operands
/// and left them in the sides.
#[inline(never)]
fn scan_options(ctx: &mut CmdCtx<'_>, o: &mut DiffOwned, s: &mut OptScan) -> Result<Option<CmdPoll>, Fail> {
    while let Some(arg) = o.args.get(s.arg) {
        let w = arg.as_slice();
        if s.after_dd || w == b"-" || !w.starts_with(b"-") {
            // A word is recorded when it is entered; a resumed one is inside its charge.
            if s.pos == 0 {
                if s.count < 2 { s.op_idx[s.count] = s.arg; }
                s.count += 1;
            }
            if let Some(poll) = charge_word(ctx, s, w.len())? { return Ok(Some(poll)); }
            s.arg += 1;
            s.pos = 0;
            continue;
        }
        if w == b"--" {
            // The delimiter is charged before it takes effect, so a resumed charge still sees it.
            if let Some(poll) = charge_word(ctx, s, w.len())? { return Ok(Some(poll)); }
            s.after_dd = true;
            s.arg += 1;
            s.pos = 0;
            continue;
        }
        if s.pos == 0 {
            // The leading `-` is not an option letter but it is a byte of the word: charging it here
            // leaves the windows below to charge exactly what they scan, so a cluster of any length
            // stays bounded by `maxWorkUnits` (§4.3) and a resumed one charges only the rest.
            ctx.charge_work(1)?;
            s.pos = 1;
        }
        if let Some(rest) = w.strip_prefix(b"--") {
            let mut hit = 0u8;
            // The table match compares at most the longest spelling: it stops at `=` or on the first
            // byte no accepted name continues, so an arbitrary long word is never walked (§4.3).
            for &(name, tag) in LONG_OPTS {
                let n = name.len();
                if rest.len() >= n && rest.get(..n) == Some(name) && rest.get(n).is_none_or(|&b| b == b'=') { hit = tag; break; }
            }
            if hit == 0 { return Ok(Some(support::unknown_option(ctx, "diff", w)?)); }
            apply_opt(hit, &mut s.style, &mut s.conflict, &mut s.flags);
            // The name match never walks a long word; the bytes it does not read are charged anyway.
            if let Some(poll) = charge_word(ctx, s, w.len())? { return Ok(Some(poll)); }
            s.arg += 1;
            s.pos = 0;
            continue;
        }
        let start = s.pos;
        let end = start.saturating_add(STEP_BYTES).min(w.len());
        let mut invalid = false;
        while s.pos < end {
            let Some(&c) = w.get(s.pos) else { break };
            let mut hit = 0u8;
            for (pos, &opt) in SHORT_OPTS.iter().enumerate() { if opt == c { hit = pos as u8 + 2; break; } }
            if hit == 0 { invalid = true; break; }
            apply_opt(hit, &mut s.style, &mut s.conflict, &mut s.flags);
            s.pos += 1;
        }
        // The window's bytes are charged once scanned, the window that ends the word included, so a
        // long cluster pays for every byte and takes its checkpoint before the scan moves on (§4.3).
        // A window that stops on an invalid letter is charged and checkpointed the same way before the
        // diagnostic: the word pays for its slice whether or not the scan accepts it (review r4 B2).
        ctx.charge_work((end - start) as u64)?;
        ctx.fiber.burn_ticks(((end - start) as u64).div_ceil(BYTE_CHUNK as u64).max(1));
        if invalid { return Ok(Some(support::invalid_bundle_opt(ctx, "diff", w.get(s.pos..).unwrap_or(b""))?)); }
        if s.pos == w.len() {
            s.arg += 1;
            s.pos = 0;
        }
        if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
    }
    if s.flags & 8 != 0 { return Ok(Some(support::help(ctx, VERSION)?)); }
    if s.conflict { return Ok(Some(support::usage_error(ctx, "diff", CONFLICT, 2)?)); }
    let (Some(a), Some(b)) = (
        o.args.get(s.op_idx[0]).filter(|_| s.count >= 2),
        o.args.get(s.op_idx[1]).filter(|_| s.count >= 2),
    ) else {
        return Ok(Some(support::usage_error(ctx, "diff", b"missing operand", 2)?));
    };
    let (a, b) = (a.try_clone()?, b.try_clone()?);
    o.sides[0].operand = a;
    o.sides[1].operand = b;
    // The words are dead once the operands are copied: the scan gives them back before comparing.
    o.args = KVec::new_in(&headroom());
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::super::diff::input::tests::{chk, fiber_with, wf, TRes};
    use super::super::{CmdCtx, CmdFrame};
    use crate::fiber::{Fiber, Step};
    use crate::mem::{KBytes, KVec, LimitId};
    use crate::util::bytes_in;
    use std::{format, string::String, vec::Vec};

    fn run_diff(f: &mut Fiber, argv: &[&[u8]], stdin: Option<&[u8]>) -> Result<(Vec<u8>, Vec<u8>, i32), String> {
        if let Some(d) = stdin { f.write_stdin(d, true).map_err(|e| format!("{e:?}"))?; }
        let b = f.live_budget().clone();
        let mut args: KVec<KBytes> = KVec::new_in(&b);
        for &a in argv { args.try_push(bytes_in(a, &b).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?; }
        let poll = { let mut ctx = CmdCtx { fiber: f, xpg_echo: false }; super::start(&mut ctx, args).map_err(|e| format!("{e:?}"))? };
        let exit = if let super::CmdPoll::Done(e) = poll { e } else {
            loop { match f.run(10_000) { Step::Done(r) => break r.exit, Step::OutOfFuel => {} Step::Host { .. } => return Err("host".into()) } }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        f.drain_output(false, 4096, |c| out.extend_from_slice(c));
        f.drain_output(true, 4096, |c| err.extend_from_slice(c));
        Ok((out, err, exit))
    }

    #[test]
    fn options_precedence_and_byte_stdin() -> TRes {
        for (argv, stdin, want_out, want_err, want_exit) in [
            (&[b"--bad".as_slice(), b"--version", b"--", b"--help"][..], None, super::HELP.as_bytes(), b"".as_slice(), 0),
            (&[b"-uc".as_slice(), b"--version"][..], None, b"diff (just-bash)\n".as_slice(), b"".as_slice(), 0),
            (&[b"--help=x".as_slice(), b"--version"][..], None, b"".as_slice(), b"diff: unrecognized option '--help=x'\n".as_slice(), 1),
            (&[b"-uc".as_slice()][..], None, b"".as_slice(), b"diff: conflicting output style options\ndiff: Try 'diff --help' for more information.\n".as_slice(), 2),
            (&[b"-s".as_slice(), b"-", b"-"][..], Some(b"\xff\n".as_slice()), b"Files - and - are identical\n".as_slice(), b"".as_slice(), 0),
            (&[b"-".as_slice(), b"/b"][..], Some(b"\xff\n".as_slice()), b"1c1\n< \xff\n---\n> \xfe\n".as_slice(), b"".as_slice(), 1),
        ] {
            let mut f = fiber_with(0, &[], |v| wf(v, b"/b", &[0xfe, 0x0a]))?;
            let (out, err, exit) = run_diff(&mut f, argv, stdin)?;
            chk((out.as_slice(), err.as_slice(), exit) == (want_out, want_err, want_exit), &format!("{out:?} {err:?} {exit}"))?;
        }
        Ok(())
    }

    /// §4.1: a fibre that resets or is dropped while a command frame is suspended must leak nothing.
    /// Every run uses the same 40 000-byte pair and stops on the frame's first slice; the endings are
    /// the completed run, `Fiber::cancel` (the reset path through `Fiber::finish`) and a dropped
    /// fibre. Neither cancelled run may end above what the completed run leaves behind, which a
    /// frame that holds its buffers without the release hook does not meet.
    #[test]
    fn cancellation_reclaims_the_suspended_frame() -> TRes {
        let big: Vec<u8> = (0..40_000usize).map(|i| b'a' + (i % 23) as u8).collect();
        let mut seen = [0u64; 3];
        for (slot, ending) in seen.iter_mut().zip(0..3u8) {
            let mut f = fiber_with(0, &[], |v| { wf(v, b"/big1", &big)?; wf(v, b"/big2", &big) })?;
            let live = f.live_budget().clone();
            let base = live.used();
            let b = f.live_budget().clone();
            let mut args: KVec<KBytes> = KVec::new_in(&b);
            for a in [b"/big1".as_slice(), b"/big2".as_slice()] {
                args.try_push(bytes_in(a, &b).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?;
            }
            let poll = { let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false }; super::start(&mut ctx, args).map_err(|e| format!("{e:?}"))? };
            chk(matches!(poll, super::CmdPoll::Yield), "suspended on the first slice")?;
            if ending != 0 {
                let _ = f.run(4);
                chk(f.active.is_some(), "still suspended after the first slice")?;
            }
            if ending == 2 {
                drop(f);
            } else {
                if ending == 1 { let _ = f.cancel(crate::fiber::CancelReason::Aborted); }
                let mut step = f.run(10_000);
                for _ in 0..1_000 {
                    if matches!(step, Step::Done(_)) { break; }
                    step = f.run(10_000);
                }
                chk(matches!(step, Step::Done(_)), "the fibre reaches Done")?;
            }
            *slot = live.used().saturating_sub(base);
        }
        let [completed, cancelled, dropped] = seen;
        chk(completed > 0 && cancelled <= completed && dropped <= completed,
            &format!("completed {completed} cancelled {cancelled} dropped {dropped}"))
    }

    /// §4.1: `release` gives the containers themselves back, not only their capacity. A container owns a
    /// cloned `Budget` handle, so a hook that stops at `clear`/`shrink_to_fit` leaves that handle behind
    /// the discarded frame and keeps the fibre's live node alive; every container must end on the
    /// transfer account instead, and the run must leave the live total where it found it.
    #[test]
    fn release_returns_the_container_budget_handles() -> TRes {
        let mut f = fiber_with(0, &[], |v| { wf(v, b"/a", b"x\n")?; wf(v, b"/b", b"y\n") })?;
        let live = f.live_budget().clone();
        let b = f.live_budget().clone();
        let mut args: KVec<KBytes> = KVec::new_in(&b);
        for a in [b"-".as_slice(), b"/b".as_slice()] {
            args.try_push(bytes_in(a, &b).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?;
        }
        let base = live.used();
        let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        let mut frame = super::build(&ctx, args);
        let poll = frame.drive(&mut ctx, None).map_err(|e| format!("{e:?}"))?;
        chk(matches!(poll, super::CmdPoll::Yield), "the acquisition suspends on its first slice")?;
        CmdFrame::release(&mut frame);
        let o = &*frame.owned;
        let mut withheld = Vec::new();
        for h in [
            o.args.budget(), o.sides[0].operand.budget(), o.sides[0].key_chunks(false).budget(),
            o.sides[0].key_chunks(true).budget(), o.sides[1].operand.budget(),
            o.sides[1].key_chunks(false).budget(), o.sides[1].key_chunks(true).budget(),
        ] {
            if h.limit() != LimitId::HEADROOM { withheld.push(h.limit()); }
        }
        chk(withheld.is_empty(), &format!("still on the live budget: {withheld:?}"))?;
        // The fibre's own buffers are on the same budget, so the exact total is not the point here: the
        // frame's own charges, the words and the acquisition, must have come back below where they were.
        chk(live.used() < base, &format!("live {} base {base}", live.used()))
    }

    /// §4.1: when the frame cannot be boxed after its first resume, the acquisition is still given back.
    /// The live budget has room for the words the frame holds but not for the box, which is the shape a
    /// `maxLiveBytes` limit hits once a slice has acquired input: the resumed frame is dropped instead of
    /// reaching `Fiber::active`, so nothing else can run its release hook. Two identical runs on one
    /// fibre must leave the same total behind; a dropped frame that skips the hook adds its words again.
    #[test]
    fn a_frame_that_cannot_be_boxed_releases_its_acquisition() -> TRes {
        let mut f = fiber_with(0, &[("maxWorkUnits", 1_000_000)], |v| wf(v, b"/b", b"x\n"))?;
        let live = f.live_budget().clone();
        let mut cluster = std::vec![b'i'; 20_000];
        cluster.insert(0, b'-');
        let mut seen = [0u64; 2];
        for slot in seen.iter_mut() {
            let b = f.live_budget().clone();
            let mut args: KVec<KBytes> = KVec::new_in(&b);
            for a in [cluster.as_slice(), b"/b".as_slice()] {
                args.try_push(bytes_in(a, &b).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?;
            }
            live.set_cap(live.used() + (core::mem::size_of::<super::DiffFrame>() / 2) as u64);
            let res = { let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false }; super::start(&mut ctx, args) };
            live.set_cap(1 << 30);
            chk(matches!(res, Err(super::Fail::Mem(_))), "the frame box does not fit")?;
            *slot = live.used();
        }
        chk(seen[1] == seen[0], &format!("first {} second {}", seen[0], seen[1]))
    }

    fn word(w: &[u8]) -> Vec<u8> { w.to_vec() }

    fn cluster(n: usize) -> Vec<u8> { let mut c = std::vec![b'i'; n]; c.insert(0, b'-'); c }

    /// Runs one `diff` argv with `fuel` per slice: the answer, the work the whole run charged and the
    /// number of slices that ran out of fuel.
    fn run_charged(argv: &[Vec<u8>], fuel: u64) -> Result<(Vec<u8>, Vec<u8>, i32, u64, u32), String> {
        let mut f = fiber_with(0, &[("maxWorkUnits", 1_000_000)], |_| Ok(()))?;
        let b = f.live_budget().clone();
        let mut args: KVec<KBytes> = KVec::new_in(&b);
        for a in argv { args.try_push(bytes_in(a, &b).map_err(|e| format!("{e:?}"))?).map_err(|e| format!("{e:?}"))?; }
        let before = f.work.get();
        let mut yields = 0u32;
        let poll = { let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false }; super::start(&mut ctx, args).map_err(|e| format!("{e:?}"))? };
        let exit = if let super::CmdPoll::Done(e) = poll { e } else {
            loop {
                match f.run(fuel) {
                    Step::Done(r) => break r.exit,
                    Step::OutOfFuel => yields += 1,
                    Step::Host { .. } => return Err("host".into()),
                }
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        f.drain_output(false, 4096, |c| out.extend_from_slice(c));
        f.drain_output(true, 4096, |c| err.extend_from_slice(c));
        Ok((out, err, exit, f.work.get() - before, yields))
    }

    /// B2 (round 3): every step of the option scan pays for its own bytes, once, whatever slice the
    /// fibre runs with, so fuel can never buy uncharged work. Both inputs the review failed on must
    /// answer and charge the same at fuel 1 and in one large slice, an option word must cost exactly
    /// its own bytes (so the word after a long option is charged too), and a word must take its own
    /// checkpoint (so a word that fits in one window is not scanned for free).
    #[test]
    fn option_scan_work_is_invariant_to_the_fuel_slice() -> TRes {
        let long = std::vec![word(b"--ignore-case"), cluster(20_000), word(b"--version")];
        let wide = cluster(16_000);
        for (argv, short, bytes) in [
            (long, std::vec![word(b"--ignore-case"), word(b"-i"), word(b"--version")], 19_999u64),
            (std::vec![wide.clone(), wide, word(b"--version")], std::vec![word(b"-i"), word(b"-i"), word(b"--version")], 31_998),
        ] {
            let (out, err, exit, work, yields) = run_charged(&argv, 1)?;
            let (lout, lerr, lexit, lwork, lyields) = run_charged(&argv, 1 << 20)?;
            chk((&out, &err, exit) == (&lout, &lerr, lexit), &format!("{out:?} {exit} then {lout:?} {lexit}"))?;
            chk(out == b"diff (just-bash)\n" && err.is_empty() && exit == 0, &format!("{out:?} {err:?} {exit}"))?;
            chk(work == lwork, &format!("work {work} at fuel 1, {lwork} in one slice"))?;
            let (_, _, _, short_work, _) = run_charged(&short, 1 << 20)?;
            chk(work == short_work + bytes, &format!("work {work}, short words {short_work}, bytes {bytes}"))?;
            chk(yields >= 2, &format!("{yields} slices at fuel 1"))?;
            chk(lyields == 0, &format!("{lyields} slices in one large slice"))?;
        }
        Ok(())
    }

    /// B2 (round 4): the window that stops on an invalid letter is charged and checkpointed before the
    /// diagnostic, so `diff -iz` can no longer answer having paid only its dash. The review repros are
    /// here at fuel 1 and in one large slice — the two-letter bundle and a cluster longer than a window
    /// — and every run must answer the same and charge the same. The charges encode §4.3: a word pays
    /// one unit per byte of the window it scans, the bytes after the offending letter included, so `-z`
    /// is 2 (start) + 1 (dash) + 1 (window) + 1 (diagnostic), a bundle one unit per letter, and a
    /// cluster whose letter sits in a later window the whole of that window.
    #[test]
    fn an_invalid_letter_charges_its_window_before_the_error() -> TRes {
        let shapes = [
            word(b"-z"), word(b"-iz"), word(b"-iiz"),
            { let mut w = cluster(5_000); w[1] = b'z'; w },
            { let mut w = cluster(16_400); w.push(b'z'); w },
            { let mut w = cluster(16_500); w.push(b'z'); w },
        ];
        let mut work = [0u64; 6];
        let mut slices = [0u32; 6];
        for (slot, shape) in shapes.into_iter().enumerate() {
            let argv = std::vec![shape];
            let (out, err, exit, charged, yields) = run_charged(&argv, 1)?;
            let (lout, lerr, lexit, lwork, lyields) = run_charged(&argv, 1 << 20)?;
            chk(out.is_empty() && err == b"diff: invalid option -- 'z'\n" && exit == 1, &format!("{out:?} {err:?} {exit}"))?;
            chk((out, err, exit) == (lout, lerr, lexit), "one large slice answers the same")?;
            chk(charged == lwork, &format!("work {charged} at fuel 1, {lwork} in one slice"))?;
            chk(lyields == 0, &format!("{lyields} slices in one large slice"))?;
            work[slot] = charged;
            slices[slot] = yields;
        }
        let [dash, bundle, bundle2, early, deep, deeper] = work;
        chk(dash == 5, &format!("-z charged {dash}"))?;
        chk(bundle == dash + 1, &format!("-iz {bundle}, -z {dash}"))?;
        chk(bundle2 == bundle + 1, &format!("-iiz {bundle2}, -iz {bundle}"))?;
        chk(early == dash + 4_999, &format!("4 999 bytes after the letter cost {}, the word {}", early - dash, early))?;
        chk(deeper == deep + 100, &format!("100 more bytes in the window cost {}, the word {}", deeper - deep, deeper))?;
        chk(slices[4] >= 1 && slices[5] >= 1, &format!("{slices:?} slices at fuel 1"))?;
        Ok(())
    }
}
