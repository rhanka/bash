use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBytes, KChunks, KVec, Outcome};
use super::parts::{
    rg_args::{Options, Scan, Scanner},
    rg_lines::{File, Lines},
    rg_walk::{Next, Walk},
};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "rg",
    kind: CommandKind::Standard,
    flags: &["-i", "-s", "-S", "-F", "-w", "-x", "-v", "-c", "-l", "-o", "-m", "-n",
        "-N", "-A", "-B", "-C", "-g", "-t", "-T", "--hidden", "--no-ignore"],
    start: start_rg,
}];

enum Stage { Args, Walk, Finish, Flush }

struct Search {
    opts: Options,
    scanner: Scanner,
    stage: Stage,
    walk: Walk,
    path: KBytes,
    input: KBytes,
    lines: Lines,
    out: KChunks,
    written: u64,
    hit: bool,
}

fn start_rg(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget();
    let frame = Search {
        opts: Options::new(args), scanner: Scanner::default(), stage: Stage::Args,
        walk: Walk::new(ctx), path: KBytes::new_in(b), input: KBytes::new_in(b),
        lines: Lines::default(), out: KChunks::new_in(b), written: 0, hit: false,
    };
    finish_frame(ctx, frame)
}

impl CmdFrame for Search {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if outcome.is_none() && ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            match self.stage {
                Stage::Args => match self.scanner.poll(ctx, &mut self.opts)? {
                    Scan::Yield => return Ok(CmdPoll::Yield),
                    Scan::Exit(code) => return Ok(CmdPoll::Done(code)),
                    Scan::Ready if self.opts.flags.files => self.stage = Stage::Walk,
                    Scan::Ready => return Ok(CmdPoll::Done(1)),
                    Scan::Listing(text) => {
                        support::check_out_len(ctx, "rg", text.len() as u64)?;
                        self.out.try_append(text.as_bytes())?;
                        self.hit = true;
                        self.stage = Stage::Flush;
                    }
                },
                Stage::Walk => match self.walk.poll(ctx, &self.opts, outcome.take())? {
                    Next::Pending(p) => return Ok(p),
                    Next::End => self.stage = Stage::Flush,
                    Next::File(file) => {
                        self.path = file.display;
                        self.stage = Stage::Finish;
                    }
                },
                Stage::Finish => {
                    let file = File { opts: &self.opts, path: &self.path, input: &self.input,
                        names: false, numbers: false };
                    match self.lines.finish(ctx, &mut self.out, &file, 0, 0)? {
                        CmdPoll::Done(code) => self.hit |= code == 0,
                        pending => return Ok(pending),
                    }
                    self.stage = Stage::Walk;
                }
                Stage::Flush => return match support::flush_chunks(ctx, &self.out, &mut self.written)? {
                    CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(!self.hit))),
                    pending => Ok(pending),
                },
            }
        }
    }
}
