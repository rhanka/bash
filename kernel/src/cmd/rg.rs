use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
    KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::{fiber::BYTE_CHUNK, fs::Code, limits::I_INPUT_BYTES, mem::MemError};
use super::parts::{
    rg_args::{self, Case, Options, Pattern, PatternScan, Scan, Scanner},
    rg_match::{Matcher, Policy},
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

enum Stage { Args, Pattern, Read, Copy, Compile, Walk, Finish, Flush }

struct Search {
    opts: Options,
    scanner: Scanner,
    stage: Stage,
    request: usize,
    scan: PatternScan,
    matcher: Matcher,
    io: Option<VfsAccess>,
    chunks: KChunks,
    remaining: u64,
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
        request: 0, scan: PatternScan::default(), matcher: Matcher::new(Policy::default(), b),
        io: None, chunks: KChunks::new_in(b), remaining: ctx.limits().vals[I_INPUT_BYTES],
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
                    Scan::Ready => {
                        let f = &self.opts.flags;
                        self.matcher = Matcher::new(Policy {
                            fixed: f.fixed, whole_word: f.word, whole_line: f.line, multiline: f.multiline,
                            ignore_case: (f.case != Case::Smart).then_some(f.case == Case::Ignore),
                        }, ctx.live_budget());
                        self.stage = Stage::Pattern;
                    }
                    Scan::Listing(text) => {
                        support::check_out_len(ctx, "rg", text.len() as u64)?;
                        self.out.try_append(text.as_bytes())?;
                        self.hit = true;
                        self.stage = Stage::Flush;
                    }
                },
                Stage::Pattern => {
                    self.scan = PatternScan::default();
                    match self.opts.patterns.get(self.request) {
                        None => return Ok(CmdPoll::Done(1)),
                        Some(Pattern::Text(_)) => self.stage = Stage::Compile,
                        Some(&Pattern::File(loc)) => {
                            let path = self.opts.value(loc);
                            if path.len() > 4096 { return Err(Fail::Work); }
                            self.io = Some(VfsAccess::read_all_metered(ctx, path, self.remaining)?);
                            self.stage = Stage::Read;
                        }
                    }
                }
                Stage::Read => {
                    let io = self.io.as_mut().ok_or(Fail::Input)?;
                    match io.poll(ctx, outcome.take())? {
                        VfsPoll::Pending(p) => return Ok(p),
                        VfsPoll::Ready(Ok(VfsReply::Bytes(data))) => self.chunks = data,
                        VfsPoll::Ready(Err(Code::NoSpace)) => return Err(MemError::Ceiling.into()),
                        VfsPoll::Ready(Err(Code::TooLarge)) => return Err(Fail::Input),
                        _ => return Ok(CmdPoll::Done(2)),
                    }
                    self.io = None;
                    self.stage = Stage::Copy;
                }
                Stage::Copy => {
                    let mut buf = [0; BYTE_CHUNK];
                    let n = self.chunks.read_at(0, &mut buf);
                    self.remaining = self.remaining.checked_sub(n as u64).ok_or(Fail::Input)?;
                    self.input.try_extend_from_slice(buf.get(..n).ok_or(Fail::Input)?)?;
                    self.chunks.drain_front(n, |_| {});
                    if self.chunks.is_empty() { self.stage = Stage::Compile; }
                }
                Stage::Compile => {
                    let pat = self.opts.patterns.get(self.request).ok_or(Fail::Arguments)?;
                    let data = match *pat {
                        Pattern::Text(loc) => self.opts.value(loc),
                        Pattern::File(_) => self.input.as_slice(),
                    };
                    let file = matches!(pat, Pattern::File(_));
                    match self.scan.poll(ctx, data, file, self.opts.flags.case)? {
                        rg_args::Next::Yield => return Ok(CmdPoll::Yield),
                        rg_args::Next::Pattern { bytes, .. } => {
                            if !self.matcher.push(ctx, bytes)? {
                                support::write_stderr_parts(ctx, &[b"rg: invalid regex: ", bytes, b"\n"])?;
                                return Ok(CmdPoll::Done(2));
                            }
                        }
                        rg_args::Next::End => {
                            self.input.clear();
                            self.request += 1;
                            self.stage = Stage::Pattern;
                        }
                    }
                }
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
