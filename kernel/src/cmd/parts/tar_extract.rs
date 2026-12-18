//! One extraction per archive. A20 checks the wire ranges, including padding
//! and unselected entries. Here we bound the cumulative selected payload too.
use super::tar_args::Options;
use super::tar_header::Header;
use super::tar_target::{Error, Progress, Target};
use crate::cmd::{support::write_stderr_parts, CmdCtx};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::fs::Code;
use crate::limits;
use crate::mem::{KBytes, MemError};

pub(crate) struct Extract {
    entries: u64,
    bytes: u64,
    target: Option<Target>,
    written: usize,
    dotted: KBytes,
}

fn check(ctx: &CmdCtx<'_>, name: &str, size: Option<u64>) -> Result<u64, Error> {
    let i = limits::index_of(name).ok_or(Code::Invalid)?;
    let cap = ctx.limits().vals.get(i).ok_or(Code::Invalid)?;
    size.filter(|n| n <= cap).ok_or_else(|| MemError::Limit(limits::id_of_index(i)).into())
}

impl Extract {
    // A17 normalizes away dots for writes. Only a retained dot component
    // after --strip requires a separate display buffer.
    fn log_name<'a>(&'a self, opts: &Options, h: &'a Header) -> &'a [u8] {
        if opts.strip == 0 { &h.name }
        else if !self.dotted.is_empty() { &self.dotted }
        else { self.target.as_ref().map_or(&[], Target::relative) }
    }

    /// Call before decoding, with zero compressed bytes for a plain archive.
    /// The decoder must also cap its output at maxArchiveBytes.
    pub(crate) fn new(ctx: &CmdCtx<'_>, compressed: u64) -> Result<Self, Error> {
        check(ctx, "maxArchiveCompressedBytes", Some(compressed))?;
        Ok(Self { entries: 0, bytes: 0, target: None, written: 0, dotted: KBytes::new_in(ctx.live_budget()) })
    }

    /// Pass the same options, effective header and unpadded data until true.
    /// False yields to the VM. Refusals and typed limits are terminal.
    #[inline(never)]
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, opts: &Options, h: &Header, data: &[u8],
    ) -> Result<bool, Error> {
        if self.target.is_none() {
            if ctx.should_yield() { return Ok(false); }
            ctx.charge_work(1).map_err(Error::Limit)?;
            self.entries = check(ctx, "maxArchiveEntries", self.entries.checked_add(1))?;
            check(ctx, "maxArchiveEntryBytes", Some(h.size))?;
            self.bytes = check(ctx, "maxArchiveBytes", self.bytes.checked_add(h.size))?;
            if h.size != data.len() as u64 || (h.kind == b'5' && h.size != 0) {
                return Err(Code::Invalid.into());
            }

            // Validate even for -O and before stripping. A17 alone resolves
            // paths and checks the volume immediately before each mutation.
            let root = opts.directory.as_deref().unwrap_or(b".");
            let strip = usize::try_from(opts.strip).unwrap_or(usize::MAX);
            let target = Target::new(ctx, root, &h.name, strip, h.kind, opts.keep)?;
            if opts.stdout && h.kind == b'5' { return Ok(true); }
            self.target = target;
            self.dotted.clear();
            if opts.verbose && strip > 0 && h.name.contains(&b'.') {
                let parts = h.name.split(|&b| b == b'/').filter(|p| !p.is_empty()).skip(strip);
                if parts.clone().any(|p| p == b".") {
                    for part in parts {
                        if !self.dotted.is_empty() { self.dotted.try_push(b'/')?; }
                        self.dotted.try_extend_from_slice(part)?;
                    }
                }
            }
            if self.target.is_none() {
                // A directory denoting the root still logs. Fully stripped names do not.
                let name = self.log_name(opts, h);
                if opts.verbose && h.kind == b'5' && !name.is_empty() {
                    write_stderr_parts(ctx, &[name, b"\n"]).map_err(Error::Limit)?;
                }
                return Ok(true);
            }
            let log = if opts.verbose { self.log_name(opts, h).len() as u64 + 1 } else { 0 };
            let body = if opts.stdout { h.size } else { 0 };
            if !ctx.fiber.out_len_ok(body.saturating_add(log)) {
                return Err(Error::Limit(Fail::Output));
            }
        }

        let target = self.target.as_mut().ok_or(Code::Invalid)?;
        let suffix: &[u8] = if opts.stdout {
            while self.written < data.len() {
                if ctx.should_yield() { return Ok(false); }
                ctx.charge_work(1).map_err(Error::Limit)?;
                let end = self.written.saturating_add(BYTE_CHUNK).min(data.len());
                ctx.stdout(data.get(self.written..end).ok_or(Code::Invalid)?).map_err(Error::Limit)?;
                self.written = end;
            }
            b"\n"
        } else {
            let mode = opts.preserve.then_some(h.mode);
            let time = if opts.touch {
                None
            } else {
                Some(h.mtime.checked_mul(1000).and_then(|t| i64::try_from(t).ok())
                    .ok_or(Code::Invalid)?)
            };
            match target.poll(ctx, data, mode, time)? {
                Progress::Yield => return Ok(false),
                Progress::Kept if h.kind != b'5' => b": not overwritten, file exists\n",
                Progress::Kept | Progress::Written => b"\n",
            }
        };
        if opts.verbose {
            write_stderr_parts(ctx, &[self.log_name(opts, h), suffix]).map_err(Error::Limit)?;
        }
        self.target = None;
        self.written = 0;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::tar_args::{Parsed, Parser};
    use super::super::tar_header::{emit, parse};
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, wf, TRes};
    use crate::cmd::{CmdFrame, CmdPoll};
    use crate::fiber::{Fiber, Opts, Outcome};
    use crate::fs::{Kind, Ok_, Op, Vfs};
    use crate::util::bytes_in;

    struct Frame {
        opts: Options,
        members: Vec<(Header, &'static [u8])>,
        compressed: u64,
        extract: Option<Extract>,
        index: usize,
    }

    impl Frame {
        fn poll(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Error> {
            if self.extract.is_none() {
                self.extract = Some(Extract::new(ctx, self.compressed)?);
            }
            let x = self.extract.as_mut().ok_or(Code::Invalid)?;
            while let Some((h, data)) = self.members.get(self.index) {
                if !x.poll(ctx, &self.opts, h, data)? { return Ok(CmdPoll::Yield); }
                self.index += 1;
            }
            Ok(CmdPoll::Done(0))
        }
    }

    impl CmdFrame for Frame {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            match self.poll(ctx) {
                Ok(p) => Ok(p),
                Err(Error::Refused(_)) => Ok(CmdPoll::Done(2)),
                Err(Error::Limit(e)) => Err(e),
            }
        }
    }

    fn frame(f: &Fiber, flags: &str, rows: &[(&str, &'static [u8])]) -> Result<Frame, String> {
        let b = f.live_budget();
        let mut opts = Options::new(b, 100);
        let mut args = flags.split_whitespace().map(|s| bytes_in(s.as_bytes(), b))
            .collect::<Result<Vec<_>, _>>().map_err(|_| "arguments")?;
        chk(matches!(Parser::default().poll(&mut args, &mut opts, &mut 1024), Ok(Parsed::Ready)), flags)?;
        let mut members = Vec::new();
        for &(name, data) in rows {
            let h = Header {
                name: bytes_in(name.as_bytes(), b).map_err(|_| "name")?,
                kind: if name.ends_with('/') { b'5' } else { b'0' },
                mode: 0o4751, mtime: 946684800, size: data.len() as u64, link: KBytes::new_in(b),
            };
            let block = emit(&h).map_err(|_| "emit")?;
            let checked = parse(&block, b).map_err(|_| "parse")?.ok_or("empty block")?;
            members.push((checked, data));
        }
        Ok(Frame { opts, members, compressed: 0, extract: None, index: 0 })
    }

    fn output(f: &mut Fiber, err: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        f.drain_output(err, usize::MAX, |part| bytes.extend_from_slice(part));
        bytes
    }

    fn file(v: &Vfs, path: &[u8], expected: &[u8]) -> TRes {
        let result = v.op(Op::ReadFile { path, offset: 0, len: u32::MAX });
        chk(matches!(result, Ok(Ok_::Data(data)) if data.as_slice() == expected), "content")
    }

    fn setup(v: &Vfs) -> Result<(), Code> {
        v.op(Op::Mkdir { path: b"/out", recursive: false, mode: None })?;
        Ok(())
    }

    #[test]
    fn case_24_strip_and_26_source_link_content() -> TRes {
        for links in [false, true] {
            let mut f = fiber_with(0, &[], |v| {
                setup(v)?;
                wf(v, b"/d/a", b"A")?;
                if links { v.op(Op::Symlink { source: b"a", target: b"/d/link" })?; }
                Ok(())
            })?;
            let mut rows = vec![("d/", b"".as_slice()), ("d/a", b"A"), ("d/b.txt", b"beta")];
            // A18 follows source links. Extraction receives a regular file header.
            if links { rows.push(("d/link", b"A")); }
            rows.extend([("d/n/", b"".as_slice()), ("d/n/i", b"I")]);
            let flags = if links { "-xf t -C out" } else { "-xvf t -C out --strip=1" };
            let job = frame(&f, flags, &rows)?;
            let (exit, ..) = run_frame(&mut f, job, 1)?;
            chk(exit == 0 && output(&mut f, false).is_empty(), "extract")?;
            let log = if links { b"".as_slice() } else { b"a\nb.txt\nn\nn/i\n" };
            chk(output(&mut f, true) == log, "verbose paths")?;
            let v = &f.shell.root;
            for (name, data) in rows {
                let mut path = b"/out/".to_vec();
                let rel = if links { name } else { name.strip_prefix("d/").ok_or("prefix")? };
                path.extend_from_slice(rel.trim_end_matches('/').as_bytes());
                let dir = name.ends_with('/');
                let want = if dir { (Kind::Dir, 0o755) } else { (Kind::File, 0o644) };
                chk(matches!(v.op(Op::Lstat(&path)), Ok(Ok_::Info(s)) if (s.kind, s.mode) == want), name)?;
                if !dir { file(v, &path, data)?; }
            }
            if links {
                chk(matches!(v.op(Op::ReadLink(b"/d/link")), Ok(Ok_::Path(p)) if p.as_slice() == b"a"),
                    "source link")?;
            }
        }
        Ok(())
    }

    #[test]
    fn case_25_keep_then_verbose_stdout() -> TRes {
        let mut f = fiber_with(0, &[], |v| wf(v, b"/d/a", b"changed\n"))?;
        let rows = [("d/a", b"A".as_slice())];
        let job = frame(&f, "-xkf t", &rows)?;
        chk(run_frame(&mut f, job, 1)?.0 == 0, "keep")?;
        chk(output(&mut f, true).is_empty(), "quiet keep")?;
        file(&f.shell.root, b"/d/a", b"changed\n")?;
        let mut next = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"exit $?", ..Opts::default() })
            .map_err(|_| "second extraction")?;
        let job = frame(&next, "-xOvf t d/a", &rows)?;
        chk(run_frame(&mut next, job, 1)?.0 == 0, "stdout")?;
        chk(output(&mut next, false) == b"A" && output(&mut next, true) == b"d/a\n", "channels")?;
        file(&next.shell.root, b"/d/a", b"changed\n")
    }

    #[test]
    fn verbose_keep_distinguishes_directory_and_file_records() -> TRes {
        for (flags, existing, expected) in [
            ("-xkvf t", "/d/n/i", "d/\nd/n/\nd/n/i: not overwritten, file exists\n"),
            ("-xkvf t -C out --strip=1", "/out/n/i", "n\nn/i: not overwritten, file exists\n"),
        ] {
            let mut f = fiber_with(0, &[("maxOutputSize", expected.len() as u64)],
                |v| wf(v, existing.as_bytes(), b"old"))?;
            let job = frame(&f, flags, &[("d/", b""), ("d/n/", b""), ("d/n/i", b"I")])?;
            chk(run_frame(&mut f, job, 1)?.0 == 0, flags)?;
            chk(output(&mut f, true) == expected.as_bytes(), "existing directories")?;
            file(&f.shell.root, existing.as_bytes(), b"old")?;
        }
        Ok(())
    }

    #[test]
    fn verbose_directory_budget_precedes_creation() -> TRes {
        for (flags, name, expected) in [
            ("-xvf t", "d/n/", "d/n/\n"),
            ("-xkvf t --strip=0", "./d//n/", "./d//n/\n"),
            ("-xvf t --strip=1", "top/d//n/", "d/n\n"),
        ] {
            for over in [false, true] {
                let cap = expected.len() as u64 - u64::from(over);
                let mut f = fiber_with(0, &[("maxOutputSize", cap)], |_| Ok(()))?;
                let job = frame(&f, flags, &[(name, b"")])?;
                let (exit, _, limit, _) = run_frame(&mut f, job, 1)?;
                let stderr = output(&mut f, true);
                let stat = f.shell.root.op(Op::Lstat(b"/d/n"));
                if over {
                    chk(exit == 126 && limit.as_deref() == Some("maxOutputSize"), flags)?;
                    chk(matches!(stat, Err(Code::NotFound)), "directory created before limit")?;
                    chk(!stderr.starts_with(name.as_bytes()), "partial directory log")?;
                } else {
                    chk(exit == 0 && stderr == expected.as_bytes(), flags)?;
                    chk(matches!(stat, Ok(Ok_::Info(s)) if s.kind == Kind::Dir), name)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn verbose_names_keep_dots_separate_from_destination_paths() -> TRes {
        for (flags, expected) in [
            ("-xvf t -C out", "./\nd/./\nd/.//n/\nd/.//n/i\nd/no-slash\n"),
            ("-xkvf t -C out --strip=1", ".\n./n\n./n/i\nno-slash\n"),
            ("-xvf t -C out --strip=2", "n\nn/i\n"),
            ("-xOkvf t -C out --strip=1", "./n/i\n"),
        ] {
            let mut f = fiber_with(0, &[], setup)?;
            let mut job = frame(&f, flags, &[
                ("./", b""), ("d/./", b""), ("d/.//n/", b""), ("d/.//n/i", b"I"), ("d/no-slash", b""),
            ])?;
            job.members.last_mut().ok_or("directory")?.0.kind = b'5';
            chk(run_frame(&mut f, job, 1)?.0 == 0, flags)?;
            chk(output(&mut f, true) == expected.as_bytes(), flags)?;
        }
        Ok(())
    }

    #[test]
    fn verbose_keep_uses_relative_destination() -> TRes {
        for (flags, path, log) in [
            ("-xkvf t", "/d/a", "d/a: not overwritten, file exists\n"),
            ("-xkvf t -C out --strip=1", "/out/a", "a: not overwritten, file exists\n"),
        ] {
            for over in [false, true] {
                let cap = log.len() as u64 - u64::from(over);
                let mut f = fiber_with(0, &[("maxOutputSize", cap)], |v| wf(v, path.as_bytes(), b"new"))?;
                let job = frame(&f, flags, &[("d/a", b"old")])?;
                let (exit, _, limit, _) = run_frame(&mut f, job, 1)?;
                let stderr = output(&mut f, true);
                if over {
                    chk(exit == 126 && limit.as_deref() == Some("maxOutputSize"), "keep limit")?;
                    chk(!stderr.starts_with(b"d/a") && !stderr.starts_with(b"a"), "partial keep log")?;
                } else {
                    chk(exit == 0 && stderr == log.as_bytes(), flags)?;
                }
                chk(output(&mut f, false).is_empty(), "keep stdout")?;
                file(&f.shell.root, path.as_bytes(), b"new")?;
            }
        }
        Ok(())
    }

    #[test]
    fn verbose_stdout_skips_directories_but_logs_empty_files() -> TRes {
        let mut f = fiber_with(0, &[("maxOutputSize", 2)], |_| Ok(()))?;
        let job = frame(&f, "-xOvf t", &[("a", b""), ("d/", b"")])?;
        chk(run_frame(&mut f, job, 1)?.0 == 0, "directory needs no output budget")?;
        chk(output(&mut f, false).is_empty(), "empty stdout")?;
        chk(output(&mut f, true) == b"a\n", "only the empty file")
    }

    static LARGE: [u8; 8193] = [0xff; 8193];

    #[test]
    fn duplicate_binary_stdout_at_one_fuel() -> TRes {
        let mut f = fiber_with(0, &[("maxArchiveEntries", 4)], |_| Ok(()))?;
        let job = frame(&f, "-xOvf t --strip=1", &[
            ("d/", b""), ("d/f", &LARGE), ("d/f", b"\0\xfe"), ("d/empty", b""),
        ])?;
        let (exit, _, _, yields) = run_frame(&mut f, job, 1)?;
        chk(exit == 0 && yields >= 2, "resumed bytes")?;
        let mut expected = LARGE.to_vec();
        expected.extend_from_slice(b"\0\xfe");
        chk(output(&mut f, false) == expected, "duplicate records")?;
        chk(output(&mut f, true) == b"f\nf\nempty\n", "one log per record")?;
        chk(matches!(f.shell.root.op(Op::Lstat(b"/f")), Err(Code::NotFound)), "stdout wrote file")
    }

    #[test]
    fn exact_and_over_archive_caps() -> TRes {
        use crate::fiber::Status;
        for (name, exact, first) in [
            ("maxArchiveCompressedBytes", 12, false),
            ("maxArchiveEntryBytes", 3, false),
            ("maxArchiveBytes", 5, true),
            ("maxArchiveEntries", 2, true),
            ("maxOutputSize", 9, true),
        ] {
            for over in [false, true] {
                let mut f = fiber_with(0, &[(name, exact - u64::from(over))], |_| Ok(()))?;
                let mut job = frame(&f, "-xOvf t", &[("a", b"ABC"), ("b", b"DE")])?;
                job.compressed = 12;
                let (exit, status, id, _) = run_frame(&mut f, job, 1)?;
                let stdout = output(&mut f, false);
                let stderr = output(&mut f, true);
                if over {
                    chk(exit == 126 && status == Status::LimitExceeded && id.as_deref() == Some(name), name)?;
                    let prefix = if first { b"ABC".as_slice() } else { b"" };
                    chk(stdout == prefix, "partial member")?;
                    chk(!stderr.starts_with(b"b\n") && !stderr.starts_with(b"a\nb\n"), "partial log")?;
                } else {
                    chk(exit == 0 && stdout == b"ABCDE" && stderr == b"a\nb\n", name)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn metadata_for_files_and_directories() -> TRes {
        for preserve in [false, true] {
            for touch in [false, true] {
                let mut f = fiber_with(0, &[], setup)?;
                let mut job = frame(&f, "-xf t -C out", &[("d/", b""), ("d/f", &LARGE), ("e", b"")])?;
                job.opts.preserve = preserve;
                job.opts.touch = touch;
                let (exit, _, _, yields) = run_frame(&mut f, job, 1)?;
                chk(exit == 0 && yields >= 2, "file resumption")?;
                for (path, default) in [(b"/out/d".as_slice(), 0o755), (b"/out/d/f", 0o644), (b"/out/e", 0o644)] {
                    let mode = if preserve { 0o751 } else { default };
                    let time = if touch { 0 } else { 946684800000 };
                    chk(matches!(f.shell.root.op(Op::Lstat(path)), Ok(Ok_::Info(s))
                        if (s.mode, s.mtime_ms) == (mode, time)), "mode and timestamp")?;
                }
                file(&f.shell.root, b"/out/d/f", &LARGE)?;
                file(&f.shell.root, b"/out/e", b"")?;
            }
        }
        Ok(())
    }

    #[test]
    fn malformed_entries_before_side_effects() -> TRes {
        for flags in ["-xPvf t", "-xOPvf t"] {
            for bad in 0..6 {
                let mut f = fiber_with(0, &[], |v| wf(v, b"/f", b"old"))?;
                let mut job = frame(&f, flags, &[("f", b"new")])?;
                let (h, _) = job.members.first_mut().ok_or("missing header")?;
                match bad {
                    0 => h.size = 2,
                    1 => h.size = 4,
                    2 => h.kind = b'5',
                    3 => h.kind = b'2',
                    4 => h.kind = b'3',
                    _ if !job.opts.stdout => h.mtime = u64::MAX,
                    _ => h.kind = b'1',
                }
                chk(run_frame(&mut f, job, 1)?.0 == 2, "malformed member")?;
                chk(output(&mut f, false).is_empty() && output(&mut f, true).is_empty(), "output")?;
                file(&f.shell.root, b"/f", b"old")?;
            }
        }
        Ok(())
    }

    #[test]
    fn reject_before_strip_and_before_stdout() -> TRes {
        for flags in ["-xPvf t --strip=1", "-xOPvf t --strip=1"] {
            for name in ["../f", "/d/f", "d/../f", "D:/f", "d/..\\f"] {
                let mut f = fiber_with(0, &[], |_| Ok(()))?;
                let job = frame(&f, flags, &[(name, b"bad")])?;
                chk(run_frame(&mut f, job, 1)?.0 == 2, name)?;
                chk(output(&mut f, false).is_empty() && output(&mut f, true).is_empty(), "output")?;
                chk(matches!(f.shell.root.op(Op::Lstat(b"/f")), Err(Code::NotFound)), "escape")?;
            }
        }
        let mut f = fiber_with(0, &[], |_| Ok(()))?;
        let mut job = frame(&f, "-xOvf t", &[("d/f", b"bad")])?;
        job.opts.strip = u64::MAX;
        chk(run_frame(&mut f, job, 1)?.0 == 0, "strip overflow")?;
        chk(output(&mut f, false).is_empty() && output(&mut f, true).is_empty(), "stripped entry")
    }

    #[test]
    fn conflicts_and_granted_mount() -> TRes {
        use crate::shell::G_HOST_FS;
        for mount in [false, true] {
            let mut f = fiber_with(G_HOST_FS, &[], |v| {
                setup(v)?;
                if mount { v.mount_host(b"/out/d", 9)?; }
                Ok(())
            })?;
            let job = frame(&f, "-xf t -C out", &[("d", b"first"), ("d/f", b"second")])?;
            chk(run_frame(&mut f, job, 1)?.0 == 2, "conflicting targets")?;
            if mount {
                f.shell.root.unmount(b"/out/d").map_err(|_| "unmount")?;
                chk(matches!(f.shell.root.op(Op::Lstat(b"/out/d")), Err(Code::NotFound)), "host write")?;
            } else {
                file(&f.shell.root, b"/out/d", b"first")?;
            }
        }
        Ok(())
    }

    #[test]
    fn cancel_or_substitute_after_first_block() -> TRes {
        use crate::cmd::dyn_frame;
        use crate::fiber::{CancelReason, Status, Step};
        use crate::mem::KBox;
        use crate::shell::G_HOST_FS;
        for action in 0..3 {
            let mut f = fiber_with(G_HOST_FS, &[], |v| {
                setup(v)?;
                wf(v, b"/other/f", b"unchanged")
            })?;
            let job = frame(&f, "-xvf t -C out", &[("d/f", &LARGE)])?;
            let job = KBox::try_new_in(job, f.live_budget()).map_err(|_| "frame")?;
            f.active = Some(dyn_frame(job));
            let v = f.shell.root.clone();
            for _ in 0..8 {
                chk(matches!(f.run(1), Step::OutOfFuel), "pause")?;
                if v.op(Op::Lstat(b"/out/d/f")).is_ok() { break; }
            }
            let partial = LARGE.get(..16 * BYTE_CHUNK).ok_or("block")?;
            file(&v, b"/out/d/f", partial)?;
            if action == 0 {
                chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel")?;
                chk(matches!(f.run(1), Step::Done(_)), "continued after cancellation")?;
                file(&v, b"/out/d/f", partial)?;
            } else {
                v.op(Op::Rename { source: b"/out/d", target: b"/old" }).map_err(|_| "move")?;
                if action == 1 {
                    v.op(Op::Symlink { source: b"/other", target: b"/out/d" }).map_err(|_| "substitute")?;
                } else {
                    v.mount_host(b"/out/d", 9).map_err(|_| "mount")?;
                }
                chk(matches!(f.run(1000), Step::Done(r) if r.exit == 2), "resumed across change")?;
                file(&v, b"/old/f", partial)?;
            }
            file(&v, b"/other/f", b"unchanged")?;
            let diagnostic = if action == 0 { b"bash: execution aborted\n".as_slice() } else { b"" };
            chk(output(&mut f, true) == diagnostic, "logged incomplete extraction")?;
        }
        Ok(())
    }
}
