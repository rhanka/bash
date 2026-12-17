//! File policy for one gzip operand (L16a-1 S19). S5 owns input, codecs and stdout.
use super::gz_options::{Options, Problem, Report};
use crate::cmd::{support, CmdCtx, CmdPoll, VfsAccess, VfsPoll, VfsReply, HOST_REQ_FIXED, VFS_CHUNK};
use crate::fiber::{Fail, Outcome, BYTE_CHUNK};
use crate::fs::{Code, Kind};
use crate::mem::{Budget, KBytes};

enum Phase {
    Name,
    Unknown,
    Check,
    Write,
    Remove,
    Error(Code),
    Done(i32),
}

pub struct FileOutput {
    phase: Phase,
    name: KBytes,
    pos: usize,
    pending: Option<VfsAccess>,
    report: Report,
}

impl FileOutput {
    pub fn new(budget: &Budget) -> Self {
        Self {
            phase: Phase::Name, name: KBytes::new_in(budget), pos: 0,
            pending: None, report: Report::default(),
        }
    }

    /// Report::list takes the operand spelling without the compression suffix.
    pub fn list_name<'a>(operand: &'a [u8], suffix: &[u8]) -> &'a [u8] {
        operand.strip_suffix(suffix).unwrap_or(operand)
    }

    fn unknown(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, src: &[u8])
        -> Result<Option<CmdPoll>, Fail>
    {
        let done = self.report.failure(ctx, opts, src, Problem::Suffix)?;
        self.phase = if done { Phase::Done(1) } else { Phase::Unknown };
        Ok(Some(if done { CmdPoll::Done(1) } else { CmdPoll::Yield }))
    }

    /// Call after opening a file, before coding. None means proceed, Done(1)
    /// skips this operand. Stdin never needs a suffix or a destination.
    pub fn prepare(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, args: &[KBytes], src: &[u8])
        -> Result<Option<CmdPoll>, Fail>
    {
        if matches!(self.phase, Phase::Done(1)) { return Ok(Some(CmdPoll::Done(1))); }
        if matches!(self.phase, Phase::Unknown) {
            return self.unknown(ctx, opts, src);
        }
        if !matches!(self.phase, Phase::Name) { return Ok(None); }
        if src == b"-" || !opts.writes_data() {
            self.phase = Phase::Done(0);
            return Ok(None);
        }
        let suffix = opts.suffix(args);
        // Leave room for a full write chunk in a mounted VFS request. This
        // bounds normalization as well as the two special diagnostics below.
        let cwd = if src.starts_with(b"/") { 0 } else { ctx.cwd().len().saturating_add(1) };
        let len = cwd.saturating_add(src.len()).saturating_add(suffix.len());
        if len > VFS_CHUNK - HOST_REQ_FIXED - BYTE_CHUNK { return Err(Fail::StringLength); }
        // Meter the bounded path work before resolving or allocating a name.
        while self.pos < len {
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            ctx.charge_work(1)?;
            self.pos += BYTE_CHUNK;
        }
        self.pos = 0;
        let matches = src.ends_with(suffix);
        if opts.rejects_suffix(matches) { return self.unknown(ctx, opts, src); }
        if !opts.decompress && matches {
            if !opts.quiet {
                support::write_stderr_parts(ctx, &[
                    opts.dialect.name().as_bytes(), b": ", src, b" already has ",
                    suffix, b" suffix -- unchanged\n",
                ])?;
            }
            self.phase = Phase::Done(1);
            return Ok(Some(CmdPoll::Done(1)));
        }
        if opts.to_stdout(false) {
            self.phase = Phase::Done(0);
        } else if suffix.is_empty() || suffix.contains(&b'/') || suffix.contains(&0) || src.contains(&0) {
            // A suffix must not redirect the write or alias the input.
            self.phase = Phase::Error(Code::Invalid);
        } else {
            if opts.decompress {
                self.name.try_extend_from_slice(Self::list_name(src, suffix))?;
            } else {
                self.name.try_extend_from_slice(src)?;
                self.name.try_extend_from_slice(suffix)?;
            }
            self.phase = Phase::Check;
        }
        Ok(None)
    }
}

impl FileOutput {
    /// Commit only a completed codec result. Pass the same source and bytes
    /// on resumption. Done is the status of this operand, not the whole argv.
    pub fn commit(&mut self, ctx: &mut CmdCtx<'_>, opts: &Options, src: &[u8], data: &[u8],
        mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail>
    {
        loop {
            if let Phase::Done(status) = self.phase { return Ok(CmdPoll::Done(status)); }
            if let Phase::Error(code) = self.phase {
                if code == Code::NoSpace { return Err(support::fs_err::fail_of(code)); }
                if code == Code::Exists {
                    let path = crate::cmd::absolute(ctx, &self.name)?;
                    support::write_stderr_parts(ctx, &[
                        opts.dialect.name().as_bytes(), b": ", &path,
                        b" already exists; not overwritten\n",
                    ])?;
                } else if !self.report.failure(ctx, opts, src, Problem::File(code))? {
                    return Ok(CmdPoll::Yield);
                }
                self.phase = Phase::Done(1);
                continue;
            }
            let end = self.pos.saturating_add(BYTE_CHUNK).min(data.len());
            if self.pending.is_none() {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let dst = self.name.as_slice();
                let units = (dst.len().max(src.len()) as u64).div_ceil(BYTE_CHUNK as u64);
                ctx.charge_work(1 + units)?;
                ctx.fiber.burn_ticks(units);
                self.pending = Some(match self.phase {
                    // Claim the name atomically. With -f still refuse a
                    // directory or a symlink back onto the source.
                    Phase::Check if !opts.force => VfsAccess::create_exclusive(ctx, dst, 0o644, false),
                    Phase::Check => VfsAccess::stat(ctx, dst, false),
                    Phase::Write => {
                        let chunk = data.get(self.pos..end).ok_or(Fail::Output)?;
                        VfsAccess::write_all(ctx, dst, chunk, self.pos != 0, false, None, None)
                    }
                    Phase::Remove => VfsAccess::remove(ctx, src, false, false),
                    _ => return Err(Fail::Output),
                }?);
            }
            let access = self.pending.as_mut().ok_or(Fail::Output)?;
            // Preflight the entire replacement against the root volume quota
            // before truncating. Never leave a reservation across suspension.
            let first = matches!(self.phase, Phase::Write) && self.pos == 0;
            if first { ctx.vfs().reserve_write(data.len() as u64); }
            let reply = access.poll(ctx, outcome.take());
            if first { ctx.vfs().reserve_write(u64::MAX); }
            let result = match reply? {
                VfsPoll::Pending(poll) => return Ok(poll),
                VfsPoll::Ready(result) => result,
            };
            self.pending = None;
            self.phase = match (&self.phase, result) {
                (Phase::Check, Err(Code::NotFound)) if opts.force => Phase::Write,
                (Phase::Check, Ok(VfsReply::Info(st))) if opts.force => match st.kind {
                    Kind::File => Phase::Write,
                    Kind::Dir => Phase::Error(Code::IsDirectory),
                    Kind::Symlink => Phase::Error(Code::LinkLoop),
                },
                (Phase::Check, Ok(VfsReply::None)) if !opts.force => Phase::Write,
                (Phase::Write, Ok(VfsReply::None)) => {
                    self.pos = end;
                    if end < data.len() { Phase::Write }
                    else if opts.keep { Phase::Done(0) }
                    else { Phase::Remove }
                }
                (Phase::Remove, Ok(VfsReply::None)) => Phase::Done(0),
                (_, Err(code)) => Phase::Error(code),
                _ => Phase::Error(Code::Io),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::gz_options::Dialect;
    use crate::base64::{decode, Base64DecodeMode, Base64Limits};
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, wf, TRes};
    use crate::cmd::{dyn_frame, CmdFrame};
    use crate::fiber::{CancelReason, Fiber, HostReq, Opts, Status, Step};
    use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Ok_, Op};
    use crate::mem::{KBox, KVec};
    use crate::shell::G_HOST_FS;
    use crate::util::bytes_in;

    // Supply already coded bytes at the boundary where A5 will hand off.
    struct Probe {
        opts: Options,
        args: KVec<KBytes>,
        file: FileOutput,
        data: KBytes,
    }

    impl CmdFrame for Probe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            if let Some(poll) = self.opts.poll(ctx, &self.args)? { return Ok(poll); }
            let src = self.opts.operands.first().and_then(|&i| self.args.get(i)).ok_or(Fail::Output)?;
            if let Some(poll) = self.file.prepare(ctx, &self.opts, &self.args, src)? {
                // A rejected operand stays rejected without repeating its diagnostic.
                if matches!(poll, CmdPoll::Done(1)) {
                    let again = self.file.prepare(ctx, &self.opts, &self.args, src)?;
                    if !matches!(again, Some(CmdPoll::Done(1))) { return Err(Fail::Output); }
                }
                return Ok(poll);
            }
            if self.opts.list {
                let name = FileOutput::list_name(src, self.opts.suffix(&self.args));
                let n = self.data.len();
                let last = self.data.get(n.saturating_sub(4)..).ok_or(Fail::Input)?;
                let size = u32::from_le_bytes(last.try_into().map_err(|_| Fail::Input)?);
                let done = self.file.report.list(ctx, true, name, n as u64, u64::from(size))?;
                return Ok(if done { CmdPoll::Done(0) } else { CmdPoll::Yield });
            }
            self.file.commit(ctx, &self.opts, src, &self.data, outcome)
        }
    }

    fn probe(f: &Fiber, command: &str, result: &[u8]) -> Result<Probe, String> {
        let mut words = command.split_ascii_whitespace();
        let dialect = match words.next() {
            Some("gzip") => Dialect::Gzip,
            Some("gunzip") => Dialect::Gunzip,
            Some("zcat") => Dialect::Zcat,
            _ => return Err("command".into()),
        };
        let budget = f.live_budget();
        let mut args = KVec::new_in(budget);
        for arg in words {
            args.try_push(bytes_in(arg.as_bytes(), budget).map_err(|_| "arg")?).map_err(|_| "argv")?;
        }
        Ok(Probe {
            opts: Options::new(dialect, budget), args, file: FileOutput::new(budget),
            data: bytes_in(result, budget).map_err(|_| "data")?,
        })
    }

    fn run(f: &Fiber, command: &str, result: &[u8], status: i32, stderr: &[u8]) -> TRes {
        let mut child = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"exit $?", ..Opts::default() })
            .map_err(|_| "spawn")?;
        let frame = probe(&child, command, result)?;
        let (exit, state, _, _) = run_frame(&mut child, frame, 1)?;
        let mut err = Vec::new();
        child.drain_output(true, 65536, |p| err.extend_from_slice(p));
        chk(exit == status && state == Status::Completed && err == stderr, command)
    }

    fn file(f: &Fiber, path: &[u8], want: Option<&[u8]>) -> TRes {
        let root = &f.shell.root;
        match (root.op(Op::ReadFile { path, offset: 0, len: 65536 }), want) {
            (Ok(Ok_::Data(got)), Some(bytes)) if got.as_slice() == bytes => Ok(()),
            (Err(Code::NotFound), None) => Ok(()),
            _ => Err(String::from_utf8_lossy(path).into_owned()),
        }
    }

    const SNAP: &str = include_str!("../../../../test/cases/l16a1-s19/38-files.snap.json");

    fn member(f: &Fiber, text: &str, marker: &str) -> Result<KBytes, String> {
        let encoded = text.split_once(marker).ok_or("marker")?.1
            .split(['"', '\\']).next().ok_or("base64")?;
        let limits = Base64Limits { max_string_length: 64, max_output_size: 64, max_array_elements: 64 };
        decode(encoded.as_bytes(), Base64DecodeMode::Strict, limits, f.live_budget(), &mut |_| Ok(()))
            .map_err(|_| "member".into())
    }

    #[test]
    fn case_38_files() -> TRes {
        const ABC: &str = include_str!("../../../../test/cases/l16a1-s2/11-lengths.snap.json");
        let f = fiber_with(0, &[], |v| { wf(v, b"/a", b"abc")?; wf(v, b"/b", b"bbb") })?;
        let stdout = |i| -> Result<String, String> {
            SNAP.split("\"stdout\": \"").nth(i).and_then(|t| t.split_once('"'))
                .map(|(s, _)| s.replace("\\n", "\n")).ok_or_else(|| "stdout".into())
        };
        let mut listing = Vec::new();
        let mut ls = || -> TRes {
            let mut child = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"ls", ..Opts::default() })
                .map_err(|_| "spawn")?;
            loop {
                match child.run(1) {
                    Step::OutOfFuel => continue,
                    Step::Done(r) if r.exit == 0 => break,
                    _ => return Err("ls".into()),
                }
            }
            child.drain_output(false, 1024, |p| listing.extend_from_slice(p));
            Ok(())
        };
        let a = member(&f, ABC, "\"stdout\": \"")?;
        let b = member(&f, SNAP, "\"base64\": \"")?;
        run(&f, "gzip a", &a, 0, b"")?;
        file(&f, b"/a", None)?;
        file(&f, b"/a.gz", Some(&a))?;
        ls()?;
        run(&f, "gunzip a.gz", b"abc", 0, b"")?;
        file(&f, b"/a", Some(b"abc"))?;
        file(&f, b"/a.gz", None)?;
        ls()?;
        chk(listing == stdout(1)?.as_bytes(), "ls after each replacement")?;
        run(&f, "gzip -k b", &b, 0, b"")?;
        file(&f, b"/b.gz", Some(&b))?;
        run(&f, "gzip -fk b", &b, 0, b"")?;
        let mut child = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"exit $?", ..Opts::default() })
            .map_err(|_| "spawn")?;
        let frame = probe(&child, "gzip -l b.gz", &b)?;
        chk(run_frame(&mut child, frame, 1)?.0 == 0, "gzip -l")?;
        let mut list = Vec::new();
        child.drain_output(false, 1024, |p| list.extend_from_slice(p));
        chk(list == stdout(2)?.as_bytes(), "list report")?;
        file(&f, b"/b", Some(b"bbb"))?;
        file(&f, b"/b.gz", Some(&b))?;
        chk(matches!(f.shell.root.op(Op::Stat(b"/b.gz")), Ok(Ok_::Info(s)) if s.mode == 0o644), "mode")
    }

    #[test]
    fn suffix_keep_and_overwrite() -> TRes {
        let f = fiber_with(0, &[], |v| wf(v, b"/d/x", b"raw"))?;
        run(&f, "gzip -k -S .Z d/x", b"packed", 0, b"")?;
        run(&f, "gunzip -c -S .Z d/x.Z", b"raw", 0, b"")?;
        run(&f, "gzip -kS.Z ./d/x", b"new", 1,
            b"gzip: /d/x.Z already exists; not overwritten\n")?;
        file(&f, b"/d/x.Z", Some(b"packed"))?;
        run(&f, "gunzip -fk --suffix=.Z d/x.Z", b"new", 0, b"")?;
        file(&f, b"/d/x", Some(b"new"))?;
        file(&f, b"/d/x.Z", Some(b"packed"))?;
        run(&f, "gzip -f -S .Z d/x.Z", b"", 1,
            b"gzip: d/x.Z already has .Z suffix -- unchanged\n")?;
        run(&f, "zcat -f d/x", b"", 1, b"zcat: d/x: unknown suffix -- ignored\n")?;
        run(&f, "gunzip -c d/x", b"", 1, b"gunzip: d/x: unknown suffix -- ignored\n")?;
        for cmd in ["gzip -t d/x", "gzip -c d/x", "gzip -", "gunzip -"] {
            run(&f, cmd, b"ignored", 0, b"")?;
        }
        file(&f, b"/d/x", Some(b"new"))?;
        file(&f, b"/d/x.gz", None)?;
        file(&f, b"/-.gz", None)
    }

    #[test]
    fn quiet_reports_overwrite_but_silences_suffix_errors() -> TRes {
        let f = fiber_with(0, &[], |v| { wf(v, b"/a", b"abc")?; wf(v, b"/a.gz", b"old") })?;
        run(&f, "gzip -q a", b"packed", 1, b"gzip: /a.gz already exists; not overwritten\n")?;
        run(&f, "gzip -q a.gz", b"", 1, b"")?;
        run(&f, "gunzip -q a", b"", 1, b"")?;
        file(&f, b"/a", Some(b"abc"))?;
        file(&f, b"/a.gz", Some(b"old"))?;

        let packed = member(&f, SNAP, "\"base64\": \"")?;
        let g = fiber_with(0, &[], |v| { wf(v, b"/a", b"abc")?; wf(v, b"/a.gz", &packed) })?;
        run(&g, "gunzip -q a.gz", b"bbb", 1, b"gunzip: /a already exists; not overwritten\n")?;
        file(&g, b"/a", Some(b"abc"))?;
        file(&g, b"/a.gz", Some(&packed))
    }

    #[test]
    fn exact_quota_and_one_over() -> TRes {
        let data = [0xff; 8193];
        for extra in [0, 1] {
            let mut f = fiber_with(0, &[], |v| { wf(v, b"/x", b"abc")?; wf(v, b"/x.gz", b"old") })?;
            let root = f.shell.root.clone();
            root.set_content_cap(root.retained_content_bytes() - 3 + data.len() as u64 - extra);
            let frame = probe(&f, "gzip -f x", &data)?;
            let (exit, state, _, yields) = run_frame(&mut f, frame, 1)?;
            if extra == 0 {
                chk(exit == 0 && yields > 0, "bounded writes")?;
                file(&f, b"/x.gz", Some(&data))?;
                file(&f, b"/x", None)?;
            } else {
                chk(exit == 126 && state == Status::LimitExceeded, "volume limit")?;
                file(&f, b"/x.gz", Some(b"old"))?;
                file(&f, b"/x", Some(b"abc"))?;
            }
        }
        Ok(())
    }

    #[test]
    fn refuse_directory_and_link_even_with_force() -> TRes {
        let f = fiber_with(0, &[], |v| {
            wf(v, b"/a", b"a")?;
            wf(v, b"/b", b"b")?;
            wf(v, b"/a.gz/k", b"k")?;
            v.op(Op::Symlink { source: b"/b", target: b"/b.gz" })?;
            Ok(())
        })?;
        run(&f, "gzip -f a", b"", 1, b"gzip: a: Is a directory\n")?;
        run(&f, "gzip -f b", b"", 1, b"gzip: b: Too many levels of symbolic links\n")?;
        file(&f, b"/a.gz/k", Some(b"k"))?;
        file(&f, b"/a", Some(b"a"))?;
        file(&f, b"/b", Some(b"b"))
    }

    #[test]
    fn empty_output_and_work_limit() -> TRes {
        let f = fiber_with(0, &[], |v| wf(v, b"/a.gz", b"compressed"))?;
        run(&f, "gunzip a.gz", b"", 0, b"")?;
        file(&f, b"/a", Some(b""))?;
        file(&f, b"/a.gz", None)?;
        drop(f);
        let mut f = fiber_with(0, &[("maxWorkUnits", 25)], |v| wf(v, b"/a", b"source"))?;
        let frame = probe(&f, "gzip a", &[42; 8192])?;
        let (exit, status, limit, _) = run_frame(&mut f, frame, 1)?;
        chk(exit == 126 && status == Status::LimitExceeded && limit.as_deref() == Some("maxWorkUnits"),
            "work limit")?;
        file(&f, b"/a", Some(b"source"))
    }

    #[test]
    fn long_operand_resumes_and_missing_parent_fails() -> TRes {
        let name = "x".repeat(12_000);
        let mut f = fiber_with(0, &[], |v| wf(v, ["/", &name].concat().as_bytes(), b"x"))?;
        let frame = probe(&f, &["gunzip ", &name].concat(), b"")?;
        let (code, _, _, yields) = run_frame(&mut f, frame, 1)?;
        let mut err = Vec::new();
        f.drain_output(true, 65536, |p| err.extend_from_slice(p));
        let expected = ["gunzip: ", &name, ": unknown suffix -- ignored\n"].concat();
        chk(code == 1 && yields >= 4 && err == expected.as_bytes(), "suffix report")?;
        run(&f, "gzip missing/f", b"x", 1, b"gzip: missing/f: No such file or directory\n")?;
        file(&f, b"/missing/f.gz", None)
    }

    struct Reply(Option<Code>);
    impl<'a> BatchList<'a, BatchResult<'a>> for Reply {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            (i == 0).then(|| match self.0 {
                Some(c) => Err((c, b"".as_slice())),
                None => Ok(BatchOk::None),
            })
        }
    }

    #[test]
    fn mounted_writes_resume_before_unlink() -> TRes {
        // At each host boundary either acknowledge, fail, or cancel the operation.
        for stop in [0, 1, 2, 3, 4, 5] {
            let mut f = fiber_with(G_HOST_FS, &[], |v| v.mount_host(b"/m", 1))?;
            let input = [0xab; BYTE_CHUNK + 1];
            let frame = probe(&f, "gzip /m/a", &input)?;
            f.active = Some(dyn_frame(KBox::try_new_in(frame, f.live_budget()).map_err(|_| "box")?));
            let mut step = f.run(1);
            let mut calls = 0;
            loop {
                match step {
                    Step::OutOfFuel => step = f.run(1),
                    Step::Done(r) => {
                        chk((calls, r.exit) == if stop == 0 { (4, 0) } else { (stop, 1) }, "host status")?;
                        break;
                    }
                    Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                        calls += 1;
                        match (calls, ops.as_slice()) {
                            (1, [BatchOp::CreateExclusive { path, mode: 0o644, directory: false }]) =>
                                chk(path.as_slice() == b"/a.gz", "claim")?,
                            (2 | 3, [BatchOp::WriteFile { path, data, offset, truncate, .. }]) => {
                                let first = calls == 2;
                                let bytes = if first { BYTE_CHUNK } else { 1 };
                                chk(path.as_slice() == b"/a.gz" && data.len() == bytes
                                    && data.iter().all(|b| *b == 0xab) && *truncate == first
                                    && *offset == first.then_some(0), "chunk")?;
                            }
                            (4, [BatchOp::Remove { path, recursive: false, force: false }]) =>
                                chk(path.as_slice() == b"/a", "unlink")?,
                            _ => return Err("unexpected VFS operation".into()),
                        }
                        if stop == 5 && calls == 3 {
                            chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
                            break;
                        }
                        let reply = Reply((calls == stop).then_some(Code::Permission));
                        step = f.resume(epoch, Outcome::Fs(&reply)).map_err(|_| "resume")?;
                    }
                    _ => return Err("unexpected host call".into()),
                }
            }
        }
        Ok(())
    }
}
