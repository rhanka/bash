// Resumable `diff` command: option scan, frame orchestration, and command registration.
use core::mem::ManuallyDrop;

use super::diff::{
    edit::{chg_count, DiffEdit},
    input::{DiffAcquire, DiffPrep, DiffSide, DiffStreamEq},
    render::{DiffRender, RenderOpts, Style},
};
use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail};
use crate::fiber::Outcome;
use crate::mem::{KBytes, KVec, TryClone};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "diff",
    kind: CommandKind::Standard,
    flags: &["--normal", "-u", "--unified", "-c", "--context", "-q", "--brief", "-s", "--report-identical-files", "-i", "--ignore-case", "--help", "--version"],
    start,
}];

const HELP: &str = "diff - compare files line by line\n\nUsage: diff [OPTION]... FILE1 FILE2\n\nOptions:\n      --normal      output a normal diff (default)\n  -u, --unified     output a unified diff\n  -c, --context     output a context diff\n  -q, --brief       report only whether files differ\n  -s, --report-identical-files  report when files are the same\n  -i, --ignore-case  ignore case differences\n      --version     output version information and exit\n      --help        display this help and exit\n";
const VERSION: &str = "diff (just-bash)\n";

struct DiffOwned { sides: [DiffSide; 2], acq: DiffAcquire, prep: DiffPrep, stream: DiffStreamEq, edit: DiffEdit, render: DiffRender }

impl DiffOwned {
    #[inline(never)]
    fn release(&mut self) {
        self.sides[0].release(); self.sides[1].release();
        self.acq.release(); self.prep.release(); self.edit.release(); self.render.release();
    }
}

struct DiffFrame { owned: ManuallyDrop<DiffOwned>, phase: u8, brief: bool, fold: bool }

impl DiffFrame {
    #[inline(never)]
    fn drive(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let o = &mut *self.owned;
        if self.phase == 0 {
            if let Some(p) = o.acq.poll(ctx, &mut o.sides, outcome.take())? { return Ok(p); }
            if o.acq.write_failure(ctx, &o.sides)? { return Ok(CmdPoll::Done(2)); }
            if o.acq.same_stdin { o.render.opts.equal = true; self.phase = 4; }
            else { self.phase = if self.fold { 2 } else { 1 }; }
        }
        loop {
            match self.phase {
                1 => {
                    let Some(eq) = o.stream.poll(ctx, &o.sides, o.acq.same_stdin, self.fold)? else { return Ok(CmdPoll::Yield); };
                    if eq || self.brief {
                        o.render.opts.equal = eq;
                        o.sides[0].release_keys(); o.sides[1].release_keys();
                        self.phase = 4;
                    } else {
                        self.phase = if self.fold { 3 } else { 2 };
                    }
                }
                2 => {
                    if let Some(p) = o.prep.poll(ctx, &mut o.sides, self.fold)? { return Ok(p); }
                    self.phase = if self.fold { 1 } else { 3 };
                }
                3 => {
                    if let Some(p) = o.edit.poll(ctx, &o.sides, self.fold)? { return Ok(p); }
                    o.render.opts.equal = chg_count(&o.edit.changes) == 0;
                    o.sides[0].release_keys(); o.sides[1].release_keys();
                    self.phase = 4;
                }
                _ => return o.render.poll(ctx, &o.sides, &o.edit.changes),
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
}

fn set_style(cur: &mut Option<Style>, conflict: &mut bool, next: Style) {
    if let Some(prev) = *cur { if prev != next { *conflict = true; } }
    *cur = Some(next);
}

#[inline(never)]
fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let (mut style, mut conflict, mut brief, mut rep_id, mut fold, mut ver, mut after_dd) =
        (None::<Style>, false, false, false, false, false, false);
    let (mut op0, mut op1, mut count) = (None::<KBytes>, None::<KBytes>, 0usize);
    for arg in args.iter() {
        let w = arg.as_slice();
        if after_dd || w == b"-" || !w.starts_with(b"-") {
            if count == 0 { op0 = Some(arg.try_clone()?); } else if count == 1 { op1 = Some(arg.try_clone()?); }
            count += 1;
            continue;
        }
        if w == b"--" { after_dd = true; continue; }
        if w.starts_with(b"--") {
            match w.split(|&b| b == b'=').next().unwrap_or(w) {
                b"--normal" => set_style(&mut style, &mut conflict, Style::Normal),
                b"--unified" => set_style(&mut style, &mut conflict, Style::Unified),
                b"--context" => set_style(&mut style, &mut conflict, Style::Context),
                b"--brief" => brief = true,
                b"--report-identical-files" => rep_id = true,
                b"--ignore-case" => fold = true,
                b"--version" => ver = true,
                _ => return support::unknown_option(ctx, "diff", w),
            }
            continue;
        }
        for (p, &b) in w.iter().enumerate().skip(1) {
            match b {
                b'u' => set_style(&mut style, &mut conflict, Style::Unified),
                b'c' => set_style(&mut style, &mut conflict, Style::Context),
                b'q' => brief = true, b's' => rep_id = true, b'i' => fold = true,
                _ => return support::invalid_bundle_opt(ctx, "diff", w.get(p..).unwrap_or(b"")),
            }
        }
    }
    if ver { return support::help(ctx, VERSION); }
    if conflict {
        support::write_stderr_parts(ctx, &[b"diff: conflicting output style options\ndiff: Try 'diff --help' for more information.\n"])?;
        return Ok(CmdPoll::Done(2));
    }
    let (Some(a), Some(b)) = (op0, op1) else { return support::usage_error(ctx, "diff", b"missing operand", 2); };
    let budget = ctx.live_budget();
    let owned = DiffOwned {
        sides: [DiffSide::new(budget, a), DiffSide::new(budget, b)],
        acq: DiffAcquire::new(), prep: DiffPrep::new(budget), stream: DiffStreamEq::new(), edit: DiffEdit::new(budget),
        render: DiffRender::new(budget, RenderOpts { style: style.unwrap_or(Style::Normal), brief, report_identical: rep_id, equal: false }),
    };
    finish_frame(ctx, DiffFrame { owned: ManuallyDrop::new(owned), phase: 0, brief, fold })
}
