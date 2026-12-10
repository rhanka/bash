use super::support::{help, invalid_bundle_opt, unknown_option, wants_help};
use super::{
    CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome,
};
use crate::fiber::{io, BYTE_CHUNK};
use crate::fs::Code;
use crate::mem::MemError;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "cat",
    kind: CommandKind::Standard,
    flags: &["-A", "-b", "-e", "-n", "-s", "-t", "-v"],
    start,
}];

const HELP: &str = "cat - concatenate files and print on the standard output\n\nUsage: cat [OPTION]... [FILE]...\n\nOptions:\n  -A, --show-all         equivalent to -vET\n  -b, --number-nonblank  number nonempty output lines, overrides -n\n  -e                     equivalent to -vE\n  -E, --show-ends        display $ at end of each line\n  -n, --number           number all output lines\n  -s, --squeeze-blank    suppress repeated empty output lines\n  -t                     equivalent to -vT\n  -T, --show-tabs        display TAB characters as ^I\n  -u                     (ignored)\n  -v, --show-nonprinting use ^ and M- notation, except for LFD and TAB\n      --help             display this help and exit\n";

#[derive(Clone, Copy, Default)]
struct Opts {
    number: bool,
    nonblank: bool,
    squeeze: bool,
    ends: bool,
    tabs: bool,
    nonprinting: bool,
}

fn scan(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<Result<(Opts, KVec<KBytes>), CmdPoll>, Fail> {
    let budget = ctx.live_budget().clone();
    let mut opts = Opts::default();
    let mut operands = KVec::new_in(&budget);
    let mut options_done = false;
    let mut i = 0usize;
    while let Some(w) = args.get(i).map(KBytes::as_slice) {
        let mut is_operand = true;
        if !options_done && w == b"--" {
            options_done = true;
            is_operand = false;
        } else if !options_done && w.len() > 1 && w.first() == Some(&b'-') {
            is_operand = false;
            if w.starts_with(b"--") {
                match w {
                    b"--number" => opts.number = true,
                    b"--number-nonblank" => opts.nonblank = true,
                    b"--squeeze-blank" => opts.squeeze = true,
                    b"--show-ends" => opts.ends = true,
                    b"--show-tabs" => opts.tabs = true,
                    b"--show-nonprinting" => opts.nonprinting = true,
                    b"--show-all" => {
                        opts.nonprinting = true;
                        opts.ends = true;
                        opts.tabs = true;
                    }
                    _ => return Ok(Err(unknown_option(ctx, "cat", w)?)),
                }
            } else {
                let mut j = 1usize;
                while let Some(&c) = w.get(j) {
                    match c {
                        b'n' => opts.number = true,
                        b'b' => opts.nonblank = true,
                        b's' => opts.squeeze = true,
                        b'E' => opts.ends = true,
                        b'T' => opts.tabs = true,
                        b'v' => opts.nonprinting = true,
                        b'e' => {
                            opts.nonprinting = true;
                            opts.ends = true;
                        }
                        b't' => {
                            opts.nonprinting = true;
                            opts.tabs = true;
                        }
                        b'A' => {
                            opts.nonprinting = true;
                            opts.ends = true;
                            opts.tabs = true;
                        }
                        b'u' => {}
                        _ => return Ok(Err(invalid_bundle_opt(ctx, "cat", w.get(j..).unwrap_or(b""))?)),
                    }
                    j = j.saturating_add(1);
                }
            }
        }
        if is_operand {
            if let Some(slot) = args.get_mut(i) {
                operands.try_push(core::mem::replace(slot, KBytes::new_in(&budget)))?;
            }
        }
        i = i.saturating_add(1);
    }
    Ok(Ok((opts, operands)))
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if wants_help(&args) {
        return help(ctx, HELP);
    }
    let (opts, operands) = match scan(ctx, args)? {
        Ok(v) => v,
        Err(poll) => return Ok(poll),
    };
    let mut cat = Cat {
        opts,
        operands,
        index: 0,
        path: None,
        offset: 0,
        failed: false,
    };
    let poll = cat.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let frame = KBox::try_new_in(cat, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::kbox_unsize!(frame, dyn CmdFrame));
    }
    Ok(poll)
}

struct Cat {
    opts: Opts,
    operands: KVec<KBytes>,
    index: usize,
    path: Option<KBytes>,
    offset: u64,
    failed: bool,
}

impl Cat {
    fn read_file<'a>(
        &mut self,
        ctx: &CmdCtx<'_>,
        outcome: Option<Outcome<'a>>,
    ) -> Result<io::Read<'a>, Code> {
        if self.path.is_none() {
            self.path = Some(ctx.vfs().resolve(ctx.cwd(), &self.operands[self.index])?);
        }
        let path = self.path.as_deref().expect("resolved path");
        io::read_file(ctx, path, self.offset, outcome)
    }
}

impl CmdFrame for Cat {
    fn resume(
        &mut self,
        ctx: &mut CmdCtx<'_>,
        mut outcome: Option<Outcome<'_>>,
    ) -> Result<CmdPoll, Fail> {
        if self.operands.is_empty() {
            let mut buffer = [0; BYTE_CHUNK];
            while !ctx.stdin().is_empty() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                ctx.charge_work(1)?;
                let len = ctx.stdin().read_at(0, &mut buffer);
                ctx.stdout(&buffer[..len])?;
                ctx.stdin().drain_front(len, |_| {});
            }
            return Ok(CmdPoll::Done(0));
        }

        while let Some(arg) = self.operands.get(self.index) {
            if outcome.is_none() {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                if let Some(path) = &self.path {
                    io::charge_path(ctx, path.len())?;
                } else {
                    io::charge_resolve(ctx, arg)?;
                }
            }
            let read = self.read_file(ctx, outcome.take());
            let bytes = match read {
                Ok(io::Read::Local(ref bytes)) => bytes.as_slice(),
                Ok(io::Read::Mounted(bytes)) => bytes,
                Ok(io::Read::Host(req)) => return Ok(CmdPoll::Host(req)),
                Err(Code::NoSpace) => return Err(MemError::Ceiling.into()),
                Err(_) => {
                    ctx.stderr(b"cat: ")?;
                    ctx.stderr(&self.operands[self.index])?;
                    ctx.stderr(b": No such file or directory\n")?;
                    self.failed = true;
                    &[]
                }
            };
            ctx.stdout(bytes)?;
            if bytes.len() == BYTE_CHUNK {
                self.offset += BYTE_CHUNK as u64;
                continue;
            }
            self.index += 1;
            self.path = None;
            self.offset = 0;
        }
        Ok(CmdPoll::Done(i32::from(self.failed)))
    }
}
