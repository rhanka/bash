// Resumable `diff` command: option scan, frame orchestration, and command registration.
use super::diff::{
    edit::{chg_count, DiffEdit},
    input::{DiffAcquire, DiffPrep, DiffSide, DiffStreamEq},
    render::{DiffRender, RenderOpts, Style},
};
use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail};
use crate::fiber::Outcome;
use crate::mem::{KBytes, KVec, TryClone};
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "diff",
    kind: CommandKind::Standard,
    flags: &["--normal", "-u", "--unified", "-c", "--context", "-q", "--brief", "-s", "--report-identical-files", "-i", "--ignore-case", "--help", "--version"],
    start,
}];

const HELP: &str = "diff - compare files line by line\n\nUsage: diff [OPTION]... FILE1 FILE2\n\nOptions:\n      --normal      output a normal diff (default)\n  -u, --unified     output a unified diff\n  -c, --context     output a context diff\n  -q, --brief       report only whether files differ\n  -s, --report-identical-files  report when files are the same\n  -i, --ignore-case  ignore case differences\n      --version     output version information and exit\n      --help        display this help and exit\n";
const VERSION: &str = "diff (just-bash)\n";

/// Every buffer a `diff` run acquires, plus its resume cursor. The frame keeps them in
/// `ManuallyDrop` so that it needs no drop glue of its own (rule R10) and gives them back through
/// `CmdFrame::release`, which the fibre calls before discarding a frame it will never resume
/// (§4.1); `release` in `resume` only frees them earlier on the Done and Err paths.
struct DiffOwned {
    sides: [DiffSide; 2], acq: DiffAcquire, prep: DiffPrep, stream: DiffStreamEq, edit: DiffEdit, render: DiffRender,
}

impl DiffOwned {
    #[inline(never)]
    fn release(&mut self) {
        self.sides[0].release(); self.sides[1].release();
        self.acq.release(); self.prep.release(); self.edit.release(); self.render.release();
    }
}

struct DiffFrame { owned: ManuallyDrop<DiffOwned>, phase: u8, fold: bool }

impl DiffFrame {
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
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
    let (mut style, mut conflict, mut flags, mut after_dd) = (0u8, false, 0u8, false);
    let (mut op_idx, mut count) = ([0usize; 2], 0usize);
    for (idx, arg) in args.iter().enumerate() {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            if count < 2 { op_idx[count] = idx; }
            count += 1;
            continue;
        }
        if w == b"--" { after_dd = true; continue; }
        // An option word is scanned byte by byte below: charge one work unit per byte before the
        // scan, so a cluster of any length is bounded by `maxWorkUnits` (§4.3) instead of being
        // parsed for free.
        ctx.charge_work(w.len() as u64)?;
        if let Some(rest) = w.strip_prefix(b"--") {
            let name = match rest.iter().position(|&b| b == b'=') { Some(p) => &rest[..p], None => rest };
            let mut hit = 0u8;
            for &(k, tag) in LONG_OPTS { if k == name { hit = tag; break; } }
            if hit == 0 { return support::unknown_option(ctx, "diff", w); }
            apply_opt(hit, &mut style, &mut conflict, &mut flags);
            continue;
        }
        for p in 1..w.len() {
            let mut hit = 0u8;
            for (pos, &c) in SHORT_OPTS.iter().enumerate() { if c == w[p] { hit = pos as u8 + 2; break; } }
            if hit == 0 { return support::invalid_bundle_opt(ctx, "diff", w.get(p..).unwrap_or(b"")); }
            apply_opt(hit, &mut style, &mut conflict, &mut flags);
        }
    }
    if flags & 8 != 0 { return support::help(ctx, VERSION); }
    if conflict {
        return support::usage_error(ctx, "diff", b"conflicting output style options\ndiff: Try 'diff --help' for more information.", 2);
    }
    let (Some(a), Some(b)) = (args.get(op_idx[0]).filter(|_| count >= 2), args.get(op_idx[1]).filter(|_| count >= 2)) else {
        return support::usage_error(ctx, "diff", b"missing operand", 2);
    };
    let (a, b) = (a.try_clone()?, b.try_clone()?);
    let budget = ctx.live_budget();
    let fold = flags & 4 != 0;
    let st = match style { 2 => Style::Unified, 3 => Style::Context, _ => Style::Normal };
    let owned = DiffOwned {
        sides: [DiffSide::new(budget, a), DiffSide::new(budget, b)],
        acq: DiffAcquire::new(), prep: DiffPrep::new(budget), stream: DiffStreamEq::new(), edit: DiffEdit::new(budget),
        render: DiffRender::new(budget, RenderOpts { style: st, brief: flags & 1 != 0, report_identical: flags & 2 != 0, equal: false }),
    };
    finish_frame(ctx, DiffFrame { owned: ManuallyDrop::new(owned), phase: 0, fold })
}

#[cfg(test)]
mod tests {
    use super::super::diff::input::tests::{chk, fiber_with, wf, TRes};
    use super::super::CmdCtx;
    use crate::fiber::{Fiber, Step};
    use crate::mem::{KBytes, KVec};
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
}
