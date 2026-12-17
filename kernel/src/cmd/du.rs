use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail,
            KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fiber::io;
use crate::fs::{Code, Kind};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "du", kind: CommandKind::Standard, flags: &["-s", "-a", "-h", "-c", "--max-depth"], start,
}];

const HELP: &str = "du - estimate file space usage\n\nUsage: du [OPTION]... [FILE]...\n\nOptions:\n  -a          write counts for all files, not just directories\n  -h          print sizes in human readable format\n  -s          display only a total for each argument\n  -c          produce a grand total\n  --max-depth=N  print total for directory only if N or fewer levels deep\n      --help  display this help and exit\n";

struct Du {
    args: KVec<KBytes>, scan: usize, flag: usize, literal: bool, roots: usize, next: usize,
    summary: bool, all: bool, human: bool, count: bool, depth: i64,
    label: KBytes, access: Option<VfsAccess>, total: u64, errors: KBytes, out: KChunks, written: u64,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    let b = ctx.live_budget();
    finish_frame(ctx, Du {
        args, scan: 0, flag: 1, literal: false, roots: 0, next: 0,
        summary: false, all: false, human: false, count: false, depth: i64::MAX,
        label: KBytes::new_in(b), access: None, total: 0, errors: KBytes::new_in(b), out: KChunks::new_in(b), written: 0,
    })
}

impl Du {
    fn emit(&mut self, ctx: &CmdCtx<'_>, size: u64) -> Result<(), Fail> {
        let mut buf = [0; 20];
        let mut tail = [b'.', b'0', 0, b'\t'];
        let mut n = size;
        if !self.human {
            n = size.div_ceil(1024).max(1);
        } else if size >= 1024 {
            // At most six binary units. Round once on the original remainder.
            let unit = (63 - size.leading_zeros()) / 10;
            let shift = unit * 10;
            tail[2] = b" KMGTPE".get(unit as usize).copied().unwrap_or(b'E');
            let scale = 1u64 << shift;
            let tenths = ((size & (scale - 1)) * 10 + scale / 2) >> shift;
            n = (size >> shift) + tenths / 10;
            tail[1] += (tenths % 10) as u8;
        }
        let digits = support::fmt_u64(n, &mut buf);
        let suffix: &[u8] = if tail[2] == 0 { b"\t" } else { &tail };
        let len = digits.len() + suffix.len() + self.label.len() + 1;
        ctx.fiber.charge_work((len as u64).div_ceil(crate::fiber::BYTE_CHUNK as u64))?;
        support::check_out_len(ctx, "du", self.out.len().saturating_add(len as u64))?;
        for part in [digits, suffix, &self.label, b"\n"] { self.out.try_append(part)?; }
        Ok(())
    }
}

impl CmdFrame for Du {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        while let Some(arg) = self.args.get(self.scan) {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let w = arg.as_slice();
            if self.literal || !w.starts_with(b"-") || w == b"-" {
                // Move each operand to the consumed prefix, retaining argument order.
                self.args.swap(self.roots, self.scan);
                self.roots += 1;
            } else if w == b"--" {
                self.literal = true;
            } else if let Some(rest) = w.strip_prefix(b"--max-depth") {
                let value = match rest {
                    [b'=', value @ ..] => value,
                    [] => {
                        self.scan += 1;
                        let Some(value) = self.args.get(self.scan) else {
                            return support::usage_error(ctx, "du", b"option '--max-depth' requires an argument", 1);
                        };
                        value.as_slice()
                    }
                    _ => return support::unknown_option(ctx, "du", w),
                };
                self.depth = support::parse_js_int(value).unwrap_or(-1);
            } else if w.starts_with(b"--") {
                return support::unknown_option(ctx, "du", w);
            } else if let Some(rest) = w.get(self.flag..) {
                match rest.first() {
                    Some(b's') => self.summary = true,
                    Some(b'a') => self.all = true,
                    Some(b'h') => self.human = true,
                    Some(b'c') => self.count = true,
                    _ => return support::invalid_bundle_opt(ctx, "du", rest),
                }
                self.flag += 1;
                if self.flag < w.len() { continue; }
                self.flag = 1;
            }
            self.scan += 1;
        }
        loop {
            if let Some(access) = &mut self.access {
                let result = match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => return Ok(p),
                    VfsPoll::Ready(r) => r,
                };
                self.access = None;
                match result {
                    Ok(VfsReply::Info(s)) if s.kind != Kind::Dir => {
                        self.total = self.total.saturating_add(s.size);
                        if !self.summary { self.emit(ctx, s.size)?; }
                    }
                    Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                    other => {
                        support::fs_err::diag_to(&mut self.errors, "du", "access", &self.label, other.err().unwrap_or(Code::Io))?;
                    }
                }
            }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            if self.next >= self.roots.max(1) { break; }
            let path = self.args.get_mut(self.next).filter(|_| self.roots != 0);
            self.label = match path {
                Some(word) => core::mem::replace(word, KBytes::new_in(ctx.live_budget())),
                None => bytes_in(b".", ctx.live_budget())?,
            };
            io::charge_resolve(ctx, &self.label)?;
            self.access = Some(VfsAccess::stat(ctx, &self.label, false)?);
            self.next += 1;
        }
        if self.count {
            self.count = false;
            self.label = bytes_in(b"total", ctx.live_budget())?;
            self.emit(ctx, self.total)?;
        }
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) if !self.errors.is_empty() => {
                support::write_stderr_parts(ctx, &[&self.errors])?;
                Ok(CmdPoll::Done(1))
            }
            p => Ok(p),
        }
    }
}
