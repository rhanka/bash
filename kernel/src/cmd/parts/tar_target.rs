//! Tar extraction on the shell volume. A path is never evidence that a write
//! is safe: the actual no-follow checks belong in the same turn as the write.
use crate::cmd::{CmdCtx, VfsAccess, VfsPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::fs::{Code, Kind, Ok_, Op, Stat, Vfs};
use crate::limits::{self, I_FS_BYTES, I_STRING_LENGTH, I_TRAVERSAL_DEPTH};
use crate::mem::{KBytes, MemError};
use crate::util::bytes_in;

// The final walk cannot suspend. Bound even a long-name extension or a
// caller-supplied -C before normalizing it or allocating a path buffer.
const PATH_BYTES: usize = 4096;

#[derive(Debug)]
pub(crate) enum Error {
    Refused(Code),
    Limit(Fail),
}

impl From<MemError> for Error {
    fn from(e: MemError) -> Self { Self::Limit(e.into()) }
}

impl From<Code> for Error {
    fn from(e: Code) -> Self {
        match e {
            Code::NoSpace => MemError::Limit(limits::id_of_index(I_FS_BYTES)).into(),
            _ => Self::Refused(e),
        }
    }
}

pub(crate) struct Target {
    path: KBytes,
    root_len: usize,
    directory: bool,
    keep: bool,
    offset: usize,
    inode: Option<u64>,
    volume: Option<u64>,
}

impl Target {
    /// Pass the original member name even with --strip and -P. None means
    /// stripping removed the entire member, or the directory denotes ".".
    pub(crate) fn new(
        ctx: &mut CmdCtx<'_>, root: &[u8], name: &[u8], mut strip: usize,
        typeflag: u8, keep: bool,
    ) -> Result<Option<Self>, Error> {
        let directory = match typeflag {
            0 | b'0' => false,
            b'5' => true,
            // Includes devices, FIFOs, hard links and symbolic links.
            _ => return Err(Code::Unsupported.into()),
        };
        let cwd_len = if root.starts_with(b"/") { 0 } else { ctx.cwd().len() };
        let base_len = cwd_len.saturating_add(root.len());
        if name.len() > PATH_BYTES || base_len > PATH_BYTES {
            return Err(Code::TooLarge.into());
        }
        let work = (base_len + name.len()).div_ceil(BYTE_CHUNK) as u64 + 1;
        ctx.charge_work(work).map_err(Error::Limit)?;
        ctx.fiber.burn_ticks(work);
        if name.is_empty() || name.starts_with(b"/") || root.contains(&0)
            || name.iter().any(|b| matches!(b, 0 | b'\\' | b':'))
            || (!directory && (name.ends_with(b"/") || name.ends_with(b"/.")))
        {
            return Err(Code::Invalid.into());
        }
        let base = ctx.vfs().resolve(ctx.cwd(), root)?;
        let mut path = bytes_in(&base, ctx.live_budget())?;
        let root_len = path.len();
        let mut depth = 0u64;
        for part in name.split(|&b| b == b'/') {
            match part {
                b"" => continue,
                b".." => return Err(Code::Invalid.into()),
                // Count dots for --strip before normalizing the remaining path.
                _ if strip > 0 => { strip -= 1; continue; }
                b"." => continue,
                _ => {}
            }
            depth += 1;
            if depth > ctx.limits().vals[I_TRAVERSAL_DEPTH] {
                return Err(MemError::Limit(limits::id_of_index(I_TRAVERSAL_DEPTH)).into());
            }
            if path.len() > 1 { path.try_push(b'/')?; }
            let len = path.len() + part.len();
            if len > PATH_BYTES { return Err(Code::TooLarge.into()); }
            if len as u64 > ctx.limits().vals[I_STRING_LENGTH] {
                return Err(Error::Limit(Fail::StringLength));
            }
            path.try_extend_from_slice(part)?;
        }
        if depth == 0 {
            return Ok(None);
        }
        if path.contains(&0) || matches!(path.as_slice(), b"/dev" | b"/proc")
            || path.starts_with(b"/dev/") || path.starts_with(b"/proc/")
        {
            return Err(Code::Permission.into());
        }
        Ok(Some(Self { path, root_len, directory, keep, offset: 0, inode: None, volume: None }))
    }

    /// For -v only. Never pass this to a separate filesystem operation.
    pub(crate) fn relative(&self) -> &[u8] {
        let suffix = self.path.get(self.root_len..).unwrap_or_default();
        suffix.strip_prefix(b"/").unwrap_or(suffix)
    }
}

/// L7b has no atomic confined host write. Never start a host request, even
/// for a granted mount or a lazy stub. Kernel mounts change device at their
/// mount point, including when intermediate directories are absent.
fn local_stat(vfs: &Vfs, path: &[u8]) -> Result<Option<Stat>, Error> {
    if vfs.resolve_host_mount(path).is_some() {
        return Err(Code::Unsupported.into());
    }
    match vfs.op_detailed(Op::Lstat(path)) {
        Ok(Ok_::Info(s)) if s.kind == Kind::Symlink => Err(Code::Permission.into()),
        Ok(Ok_::Info(s)) => Ok(Some(s)),
        Ok(_) => Err(Code::Io.into()),
        Err((Code::NotFound, _)) => {
            // L7a permits removing a mounted volume's own /. Such a mount
            // has no stat.dev to check. The router still returns Busy for
            // its mount point before the same-key rename (a guaranteed
            // no-op even for a missing key, L7a §5.1) reaches the volume.
            vfs.op(Op::Rename { source: path, target: path })?;
            Ok(None)
        }
        Err((e, _)) => Err(e.into()),
    }
}

impl Target {
    /// Called afresh immediately before each mutation. Lstat follows
    /// ancestors, so inspect them in order, starting above the -C root.
    /// Missing parents below that root may be created by the write itself.
    fn check(&mut self, ctx: &mut CmdCtx<'_>) -> Result<bool, Error> {
        let root = local_stat(ctx.vfs(), b"/")?.ok_or(Code::NotFound)?;
        if root.kind != Kind::Dir { return Err(Code::NotDirectory.into()); }
        if self.volume.is_some_and(|dev| dev != root.dev) {
            return Err(Code::CrossDevice.into());
        }
        self.volume = Some(root.dev);
        let mut depth = 0u64;
        let mut missing = false;
        let path = self.path.as_slice();
        for end in (1..path.len()).filter(|&i| path.get(i) == Some(&b'/')).chain([path.len()]) {
            // Each lstat walks from / again. Account for that repeated work
            // without allowing another fiber to run inside this critical section.
            depth += 1;
            let work = depth + end.div_ceil(BYTE_CHUNK) as u64;
            ctx.charge_work(work).map_err(Error::Limit)?;
            ctx.fiber.burn_ticks(work);
            let prefix = path.get(..end).ok_or(Code::Invalid)?;
            let Some(s) = local_stat(ctx.vfs(), prefix)? else {
                if end <= self.root_len || self.inode.is_some() {
                    return Err(Code::NotFound.into());
                }
                missing = true;
                continue;
            };
            if s.dev != root.dev { return Err(Code::CrossDevice.into()); }
            if missing { return Err(Code::Invalid.into()); }
            if end < path.len() {
                if s.kind != Kind::Dir { return Err(Code::NotDirectory.into()); }
                continue;
            }
            match (self.directory, s.kind) {
                (true, Kind::Dir) => {}
                (true, _) => return Err(Code::NotDirectory.into()),
                (false, Kind::File) => {}
                (false, _) => return Err(Code::IsDirectory.into()),
            }
            // Identity and length cannot detect same-size in-place edits between blocks.
            if let Some(ino) = self.inode {
                if s.ino != ino || s.size != self.offset as u64 {
                    return Err(Code::Busy.into());
                }
            }
            return Ok(true);
        }
        Ok(false)
    }
}

#[derive(PartialEq, Eq)]
pub(crate) enum Progress {
    Yield,
    Written,
    Kept,
}

// One fiber fuel unit of data per checked write.
const BLOCK: usize = 16 * BYTE_CHUNK;

impl Target {
    /// A8 supplies the same member slice on resume and selects mode and
    /// mtime according to -p and -m. Only Yield permits another poll.
    pub(crate) fn poll(
        &mut self, ctx: &mut CmdCtx<'_>, data: &[u8], mode: Option<u32>, mtime_ms: Option<i64>,
    ) -> Result<Progress, Error> {
        if self.directory && !data.is_empty() { return Err(Code::Invalid.into()); }
        let idx = limits::index_of("maxArchiveEntryBytes").ok_or(Code::Invalid)?;
        if data.len() as u64 > ctx.limits().vals[idx] {
            return Err(MemError::Limit(limits::id_of_index(idx)).into());
        }
        let mode = mode.map(|m| m & 0o777);
        loop {
            if ctx.should_yield() { return Ok(Progress::Yield); }
            let end = self.offset.saturating_add(BLOCK).min(data.len());
            let bytes = data.get(self.offset..end).ok_or(Code::Invalid)?;
            let work = bytes.len().div_ceil(BYTE_CHUNK) as u64 + 1;
            ctx.charge_work(work).map_err(Error::Limit)?;
            ctx.fiber.burn_ticks(work);
            let exists = self.check(ctx)?;
            if exists && self.keep && self.offset == 0 { return Ok(Progress::Kept); }
            let path = self.path.as_slice();
            if self.directory {
                if !exists {
                    apply(ctx, VfsAccess::mkdir(ctx, path, true, mode)?)?;
                } else if let Some(m) = mode {
                    apply(ctx, VfsAccess::chmod(ctx, path, m)?)?;
                }
                if let Some(t) = mtime_ms {
                    apply(ctx, VfsAccess::utimes(ctx, path, t, t)?)?;
                }
                return Ok(Progress::Written);
            }

            let append = self.offset != 0;
            let write = VfsAccess::write_all(ctx, path, bytes, append, true, mode, mtime_ms)?;
            if !append { ctx.vfs().reserve_write(data.len() as u64); }
            let result = apply(ctx, write);
            if !append { ctx.vfs().reserve_write(u64::MAX); }
            result?;
            if end == data.len() { return Ok(Progress::Written); }
            // Whole writes and appends assign a fresh identity in this VFS.
            let s = local_stat(ctx.vfs(), path)?.ok_or(Code::NotFound)?;
            self.inode = Some(s.ino);
            self.offset = end;
        }
    }
}

fn apply(ctx: &mut CmdCtx<'_>, mut op: VfsAccess) -> Result<(), Error> {
    match op.poll(ctx, None).map_err(Error::Limit)? {
        VfsPoll::Ready(result) => { result?; Ok(()) }
        VfsPoll::Pending(_) => Err(Code::Unsupported.into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cmd::diff::input::tests::{chk, fiber_with, run_frame, wf, TRes};
    use crate::cmd::{dyn_frame, CmdFrame, CmdPoll};
    use crate::fiber::{CancelReason, Fiber, Opts, Outcome, Status, Step};
    use crate::mem::{KBox, KRc};
    use crate::shell::G_HOST_FS;

    struct Write(Target, &'static [u8], Option<u32>, Option<i64>);

    impl CmdFrame for Write {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            Ok(match self.0.poll(ctx, self.1, self.2, self.3) {
                Ok(Progress::Yield) => CmdPoll::Yield,
                Ok(Progress::Written) => CmdPoll::Done(0),
                Ok(Progress::Kept) => CmdPoll::Done(3),
                Err(Error::Refused(_)) => CmdPoll::Done(2),
                Err(Error::Limit(e)) => return Err(e),
            })
        }
    }

    fn plan(f: &mut Fiber, name: &[u8], flag: u8, keep: bool) -> Result<Target, String> {
        let mut ctx = CmdCtx { fiber: f, xpg_echo: false };
        Target::new(&mut ctx, b"o", name, 0, flag, keep)
            .map_err(|_| "target rejected")?.ok_or_else(|| "target skipped".into())
    }

    fn setup(v: &Vfs) -> Result<(), Code> {
        v.op(Op::Mkdir { path: b"/o", recursive: false, mode: None })?;
        Ok(())
    }

    fn contents(v: &Vfs, path: &[u8], expected: &[u8]) -> TRes {
        let data = v.op(Op::ReadFile { path, offset: 0, len: u32::MAX });
        chk(matches!(data, Ok(Ok_::Data(d)) if d.as_slice() == expected), "wrong file content")
    }

    #[test]
    fn case_36_parents() -> TRes {
        let mut f = fiber_with(0, &[], |v| { setup(v)?; wf(v, b"/d/f", b"safe") })?;
        let dir = plan(&mut f, b"d/", b'5', false)?;
        chk(dir.relative() == b"d", "directory display")?;
        let (exit, ..) = run_frame(&mut f, Write(dir, b"", None, None), 1)?;
        chk(exit == 0, "directory status")?;
        let mut next = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"exit $?", ..Opts::default() })
            .map_err(|_| "file fiber")?;
        let file = plan(&mut next, b"d/f", b'0', false)?;
        chk(file.relative() == b"d/f", "file display")?;
        let (exit, ..) = run_frame(&mut next, Write(file, b"safe", None, None), 1)?;
        chk(exit == 0, "file status")?;
        let v = &f.shell.root;
        for path in [b"/o".as_slice(), b"/o/d"] {
            chk(matches!(v.op(Op::Lstat(path)), Ok(Ok_::Info(s))
                if s.kind == Kind::Dir && s.mode == 0o755), "directory mode")?;
        }
        chk(matches!(v.op(Op::Lstat(b"/o/d/f")), Ok(Ok_::Info(s))
            if s.kind == Kind::File && s.mode == 0o644), "file mode")?;
        contents(v, b"/d/f", b"safe")?;
        contents(v, b"/o/d/f", b"safe")
    }

    #[test]
    fn names_before_and_after_strip() -> TRes {
        let mut f = fiber_with(0, &[], setup)?;
        let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        for name in [b"".as_slice(), b"/abs", b"//host/share", b"..", b"../d/f", b"d/../f",
            b"a/b/..", b"C:drive", b"d/c:/abs", b"d/..\\f", b"\\\\server", b"a\0b", b"d/f/", b"d/f/."]
        {
            for strip in [0, 1, 9] {
                chk(matches!(Target::new(&mut ctx, b"/", name, strip, 0, false),
                    Err(Error::Refused(Code::Invalid))), "escaping member")?;
            }
        }
        for flag in b"123467x" {
            chk(matches!(Target::new(&mut ctx, b"/", b"f", 0, *flag, false),
                Err(Error::Refused(Code::Unsupported))), "special member")?;
        }
        for name in [b"dev/fd/1".as_slice(), b"proc/self/fd/2", b"dev/null"] {
            chk(Target::new(&mut ctx, b"/", name, 0, 0, false).is_err(), "virtual namespace")?;
        }
        chk(matches!(Target::new(&mut ctx, b"/", b"d/", 1, b'5', false), Ok(None)), "strip all")?;
        chk(matches!(Target::new(&mut ctx, b"/", b"./x", 2, 0, false), Ok(None)), "strip dot and file")?;
        chk(matches!(Target::new(&mut ctx, b"/", b"./../x", 2, 0, false),
            Err(Error::Refused(Code::Invalid))), "stripped parent")?;
        chk(matches!(Target::new(&mut ctx, b"/", b"./dev/null", 1, 0, false),
            Err(Error::Refused(Code::Permission))), "virtual path after strip")
    }

    #[test]
    fn strip_counts_dots_but_not_empty_components() -> TRes {
        for (name, strip, expected) in [
            ("./x", 1, "/o/x"),
            ("./d/n/i", 1, "/o/d/n/i"),
            ("d/./f", 2, "/o/f"),
            ("./d//./n/i", 1, "/o/d/n/i"),
            ("./d//./n/i", 2, "/o/n/i"),
            ("d//n/i", 2, "/o/i"),
            ("./d//./n/i", 0, "/o/d/n/i"),
        ] {
            let mut f = fiber_with(0, &[], setup)?;
            let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
            let t = Target::new(&mut ctx, b"/o", name.as_bytes(), strip, 0, false)
                .map_err(|_| "member refused")?.ok_or(name)?;
            chk(expected.as_bytes().strip_prefix(b"/o/") == Some(t.relative()), name)?;
            let (exit, ..) = run_frame(&mut f, Write(t, b"X", None, None), 1)?;
            chk(exit == 0, "extraction status")?;
            contents(&f.shell.root, expected.as_bytes(), b"X")?;
        }
        Ok(())
    }

    #[test]
    fn no_follow_including_root_and_dangling_leaf() -> TRes {
        for target in [b"/o".as_slice(), b"/o/d", b"/o/d/f"] {
            let mut f = fiber_with(0, &[], |v| {
                wf(v, b"/outside/f", b"safe")?;
                if target != b"/o" { setup(v)?; }
                let source = if target == b"/o/d/f" { b"/missing".as_slice() } else { b"/outside" };
                v.op(Op::Symlink { source, target })?;
                Ok(())
            })?;
            let mut t = plan(&mut f, b"d/f", 0, true)?;
            let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
            ctx.vfs().limit_link_hops(0);
            chk(matches!(t.check(&mut ctx), Err(Error::Refused(Code::Permission))), "link accepted")?;
            chk(ctx.vfs().take_link_hops() == (0, false), "followed link")?;
            let (exit, ..) = run_frame(&mut f, Write(t, b"x", None, None), 1)?;
            chk(exit == 2, "link status")?;
            contents(&f.shell.root, b"/outside/f", b"safe")?;
            chk(matches!(f.shell.root.op(Op::Lstat(b"/missing")), Err(Code::NotFound)), "dangling target")?;
        }
        Ok(())
    }

    #[test]
    fn conflicting_members_and_keep() -> TRes {
        for (name, flag) in [(b"a/b".as_slice(), b'0'), (b"a/", b'5'), (b"d", b'0')] {
            let mut f = fiber_with(0, &[], |v| {
                wf(v, b"/o/a", b"old")?;
                wf(v, b"/o/d/b", b"child")
            })?;
            let t = plan(&mut f, name, flag, false)?;
            let (exit, ..) = run_frame(&mut f, Write(t, b"", None, None), 1)?;
            chk(exit == 2, "type conflict")?;
            contents(&f.shell.root, b"/o/a", b"old")?;
            contents(&f.shell.root, b"/o/d/b", b"child")?;
        }
        for keep in [true, false] {
            let mut f = fiber_with(0, &[], |v| wf(v, b"/o/a", b"old"))?;
            let t = plan(&mut f, b"a", 0, keep)?;
            let (exit, ..) = run_frame(&mut f, Write(t, b"\0", Some(0o4777), Some(99)), 1)?;
            chk(exit == if keep { 3 } else { 0 }, "keep policy")?;
            contents(&f.shell.root, b"/o/a", if keep { b"old" } else { b"\0" })?;
            let st = f.shell.root.op(Op::Lstat(b"/o/a"));
            chk(matches!(st, Ok(Ok_::Info(s)) if (s.mode, s.mtime_ms) ==
                if keep { (0o644, 0) } else { (0o777, 99) }), "metadata")?;
        }
        Ok(())
    }

    #[test]
    fn mount_refusal_precedes_parent_creation() -> TRes {
        for host in [true, false] {
            let mut f = fiber_with(G_HOST_FS, &[], setup)?;
            let t = plan(&mut f, b"a/m/f", 0, false)?;
            let v = f.shell.root.clone();
            let volume = Vfs::create(1 << 20, limits::id_of_index(I_FS_BYTES)).map_err(|_| "volume")?;
            let volume = KRc::try_new_in(volume, f.live_budget()).map_err(|_| "volume allocation")?;
            if host {
                v.mount_host(b"/o/a/m", 1).map_err(|_| "host mount")?;
            } else {
                v.mount_vfs(b"/o/a/m", volume.clone()).map_err(|_| "kernel mount")?;
            }
            let (exit, ..) = run_frame(&mut f, Write(t, b"data", None, None), 1)?;
            chk(exit == 2, "mounted destination")?;
            chk(matches!(v.op(Op::Lstat(b"/o/a")), Err(Code::NotFound)), "created ancestor")?;
            chk(matches!(volume.op(Op::Lstat(b"/f")), Err(Code::NotFound)), "mounted file")?;
        }
        Ok(())
    }

    static DATA: [u8; 2 * BLOCK + 1] = [0xff; 2 * BLOCK + 1];

    fn paused() -> Result<Fiber, String> {
        let mut f = fiber_with(G_HOST_FS, &[], setup)?;
        let t = plan(&mut f, b"d/f", 0, false)?;
        let w = KBox::try_new_in(Write(t, &DATA, None, None), f.live_budget())
            .map_err(|_| "frame allocation")?;
        f.active = Some(dyn_frame(w));
        for _ in 0..8 {
            chk(matches!(f.run(1), Step::OutOfFuel), "expected suspension")?;
            if let Ok(Ok_::Info(s)) = f.shell.root.op(Op::Lstat(b"/o/d/f")) {
                chk(s.size == BLOCK as u64, "one block per fuel unit")?;
                return Ok(f);
            }
        }
        Err("write did not start".into())
    }

    #[test]
    fn substitution_between_writes() -> TRes {
        for change in 0..4 {
            let mut f = paused()?;
            let v = f.shell.root.clone();
            wf(&v, b"/outside/f", b"safe").map_err(|_| "outside")?;
            match change {
                0 => {
                    v.op(Op::Rename { source: b"/o/d", target: b"/old" }).map_err(|_| "move")?;
                    v.op(Op::Symlink { source: b"/outside", target: b"/o/d" }).map_err(|_| "link")?;
                }
                1 => wf(&v, b"/o/d/f", &[5; BLOCK]).map_err(|_| "replace")?,
                2 => v.mount_host(b"/o/d", 7).map_err(|_| "late mount")?,
                _ => v.mount_host(b"/o/d/f", 8).map_err(|_| "late leaf mount")?,
            }
            chk(matches!(f.run(1000), Step::Done(r) if r.exit == 2), "write resumed or host called")?;
            contents(&v, b"/outside/f", b"safe")?;
            match change {
                0 => contents(&v, b"/old/f", &[0xff; BLOCK])?,
                1 => contents(&v, b"/o/d/f", &[5; BLOCK])?,
                _ => {
                    v.unmount(if change == 2 { b"/o/d" } else { b"/o/d/f" }).map_err(|_| "unmount")?;
                    contents(&v, b"/o/d/f", &[0xff; BLOCK])?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn cancelled_and_resumed() -> TRes {
        {
            let mut f = paused()?;
            chk(f.cancel(CancelReason::Aborted).status == Status::Aborted, "cancel status")?;
            chk(matches!(f.run(1), Step::Done(_)), "cancelled fiber resumed")?;
            contents(&f.shell.root, b"/o/d/f", &[0xff; BLOCK])?;
        }
        let mut f = fiber_with(0, &[], setup)?;
        let t = plan(&mut f, b"d/f", 0, true)?;
        let (exit, _, _, yields) = run_frame(&mut f, Write(t, &DATA, None, None), 1)?;
        chk(exit == 0 && yields >= 2, "one-unit resumes with keep")?;
        contents(&f.shell.root, b"/o/d/f", &DATA)
    }

    #[test]
    fn entry_and_volume_caps_before_truncation() -> TRes {
        for entry in [true, false] {
            for over in [false, true] {
                let cap = (DATA.len() - usize::from(over)) as u64;
                let limit = if entry { "maxArchiveEntryBytes" } else { "maxFileSystemBytes" };
                let overrides = [("maxArchiveEntryBytes", cap)];
                let mut f = fiber_with(0, if entry { &overrides } else { &[] }, |v| {
                    wf(v, b"/o/f", b"old")?;
                    Ok(())
                })?;
                if !entry {
                    let v = &f.shell.root;
                    v.set_content_cap(v.retained_content_bytes() - 3 + cap);
                }
                let t = plan(&mut f, b"f", 0, false)?;
                let (exit, status, id, _) = run_frame(&mut f, Write(t, &DATA, None, None), 1)?;
                if over {
                    chk(exit == 126 && status == Status::LimitExceeded && id.as_deref() == Some(limit),
                        "limit result")?;
                    contents(&f.shell.root, b"/o/f", b"old")?;
                } else {
                    chk(exit == 0, "exact cap")?;
                    contents(&f.shell.root, b"/o/f", &DATA)?;
                }
            }
        }
        Ok(())
    }

    #[test]
    fn bounded_paths_and_depth() -> TRes {
        let mut f = fiber_with(0, &[("maxTraversalDepth", 3)], setup)?;
        let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        chk(matches!(Target::new(&mut ctx, b"/o", b"a/b/c", 0, 0, false), Ok(Some(_))), "depth")?;
        let mut deep = b"d/".repeat(1500);
        deep.push(b'f');
        for name in [b"a/b/c/d".as_slice(), deep.as_slice()] {
            chk(matches!(Target::new(&mut ctx, b"/o", name, 0, 0, false),
                Err(Error::Limit(Fail::Mem(MemError::Limit(id))))
                    if id == limits::id_of_index(I_TRAVERSAL_DEPTH)), "depth limit")?;
        }
        let name = [b'f'; PATH_BYTES - 1];
        chk(matches!(Target::new(&mut ctx, b"/", &name, 0, 0, false), Ok(Some(_))), "path cap")?;
        chk(matches!(Target::new(&mut ctx, b"/", &[b'f'; PATH_BYTES], 0, 0, false),
            Err(Error::Refused(Code::TooLarge))), "long path")
    }

    #[test]
    fn kernel_mount_with_removed_root() -> TRes {
        let mut f = fiber_with(0, &[], setup)?;
        let t = plan(&mut f, b"m/f", 0, false)?;
        let v = Vfs::create(1 << 20, limits::id_of_index(I_FS_BYTES)).map_err(|_| "volume")?;
        let v = KRc::try_new_in(v, f.live_budget()).map_err(|_| "volume allocation")?;
        v.op(Op::Remove { path: b"/", recursive: true, force: false }).map_err(|_| "remove root")?;
        f.shell.root.mount_vfs(b"/o/m", v.clone()).map_err(|_| "mount")?;
        let (exit, ..) = run_frame(&mut f, Write(t, b"data", None, None), 1)?;
        chk(exit == 2, "rootless mount")?;
        chk(matches!(v.op(Op::Lstat(b"/f")), Err(Code::NotFound)), "wrote on mount")
    }

    #[test]
    fn granted_mount_conflicts_never_request_host_io() -> TRes {
        for (name, flag) in [(b"m/file".as_slice(), 0), (b"m/file/", b'5'), (b"m/file/sub", 0)] {
            let mut f = fiber_with(G_HOST_FS, &[], |v| {
                wf(v, b"/o/m/file", b"old")?;
                v.mount_host(b"/o/m", 3)
            })?;
            let t = plan(&mut f, name, flag, false)?;
            let (exit, ..) = run_frame(&mut f, Write(t, b"", None, None), 1)?;
            chk(exit == 2, "granted mount conflict")?;
            f.shell.root.unmount(b"/o/m").map_err(|_| "unmount")?;
            contents(&f.shell.root, b"/o/m/file", b"old")?;
        }
        Ok(())
    }
}
