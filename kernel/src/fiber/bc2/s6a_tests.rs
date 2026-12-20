use super::s4a_tests::out;
use super::*;
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code, HostKind, HostStat, Op, Vfs};
use crate::mem::testing;
use crate::shell::{Config, G_CUSTOM, G_HOST_FS};
use std::collections::BTreeMap;
use std::vec::Vec;

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];
enum Reply { None, Stat(u64), Data(Vec<u8>), Err(Code) }
struct Replies(Vec<Reply>);
impl<'a> BatchList<'a, BatchResult<'a>> for Replies {
    fn len(&self) -> usize { self.0.len() }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
        self.0.get(i).map(|r| match r {
            Reply::None => Ok(BatchOk::None),
            Reply::Stat(sz) => Ok(BatchOk::Info(HostStat { kind: HostKind::File, size: *sz, mode: 0o644, mtime_ms: 0, dev: 1, ino: 1 })),
            Reply::Data(d) => Ok(BatchOk::Data(d.as_slice())),
            Reply::Err(c) => Err((*c, b"".as_slice())),
        })
    }
}

struct HostMem { files: BTreeMap<Vec<u8>, Vec<u8>>, fail_open: Option<Vec<u8>>, fail_write: Option<Vec<u8>>, calls: usize }
impl HostMem {
    fn new() -> Self { Self { files: BTreeMap::new(), fail_open: None, fail_write: None, calls: 0 } }
    fn exec(&mut self, ops: &[BatchOp]) -> Replies {
        self.calls += 1;
        Replies(ops.iter().map(|op| match op {
            BatchOp::Stat(p) => self.files.get(p.as_slice()).map_or(Reply::Err(Code::NotFound), |d| Reply::Stat(d.len() as u64)),
            BatchOp::ReadFile { path, offset, len } => self.files.get(path.as_slice()).map_or(Reply::Err(Code::NotFound), |d| {
                let a = (*offset as usize).min(d.len());
                Reply::Data(d.get(a..a.saturating_add(*len as usize).min(d.len())).unwrap_or(b"").to_vec())
            }),
            BatchOp::WriteFile { path, data, offset, truncate, .. } => {
                if self.fail_open.as_deref() == Some(path.as_slice()) { Reply::Err(Code::ReadOnly) }
                else if self.fail_write.as_deref() == Some(path.as_slice()) && !data.is_empty() { Reply::Err(Code::Io) }
                else {
                    let e = self.files.entry(path.as_slice().to_vec()).or_default();
                    if *truncate { e.clear(); }
                    if let Some(off) = offset {
                        let at = *off as usize;
                        if at + data.len() > e.len() { e.resize(at + data.len(), 0); }
                        if let Some(s) = e.get_mut(at..at + data.len()) { s.copy_from_slice(data); }
                    } else { e.extend_from_slice(data); }
                    Reply::None
                }
            }
            _ => Reply::Err(Code::NotFound),
        }).collect())
    }
}

fn spawn_host(script: &[u8], overrides: &[(&str, u64)]) -> Result<Fiber, &'static str> {
    testing::reset(1 << 30);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId::new(30)).map_err(|_| "vfs")?, &meta).map_err(|_| "vfs")?;
    vfs.mount_host(b"/m", 1).map_err(|_| "mount")?;
    let cfg = Config { profile: 1, grants: G_CUSTOM | G_HOST_FS, custom_commands: &["foo"], overrides, ..Config::default() };
    Fiber::spawn(KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|_| "shell")?, &meta).map_err(|_| "owner")?, None, &Opts { script, ..Opts::default() }).map_err(|_| "fiber")
}

fn run_host(f: &mut Fiber, host: &mut HostMem, fuel: u64, cancel_at: usize) -> Result<ExecResult, &'static str> {
    let mut step = f.run(fuel);
    for _ in 0..8000 {
        match step {
            Step::Done(r) => {
                if f.fds.open_count() != 0 || !f.fds.user.is_empty() || !f.vm.pipes.is_empty() || f.vm.io.has_pending_writes() || f.vm.call_depth != 0 { return Err("fd leak"); }
                return Ok(r);
            }
            Step::OutOfFuel => step = f.run(fuel),
            Step::Host { epoch, req } => {
                if !matches!(f.run(fuel), Step::OutOfFuel) { return Err("pending run"); }
                if !matches!(f.resume(epoch - 1, Outcome::Completed), Err(CallError::StaleEpoch)) { return Err("stale"); }
                if matches!(req, HostReq::Custom { .. }) && !matches!(f.resume(epoch, Outcome::Completed), Err(CallError::BadState)) { return Err("bad reply"); }
                if cancel_at == host.calls + 1 { return Ok(f.cancel(CancelReason::Aborted)); }
                step = match req {
                    HostReq::FsBatch { ops, .. } => { let r = host.exec(ops.as_slice()); f.resume(epoch, Outcome::Fs(&r)).map_err(|_| "fs")? }
                    HostReq::Custom { .. } => f.resume(epoch, Outcome::CommandExit(0)).map_err(|_| "custom")?,
                    _ => return Err("unexpected host req"),
                };
            }
        }
    }
    Err("no progress")
}

#[test]
fn s6a_host_read_write_yields_and_errors() -> Test {
    let big = vec![b'x'; 270_000];
    let cases: &[(&[u8], i32, &[u8], Option<(&[u8], &[u8])>)] = &[
        (b"cat < /m/in > /m/out; cat /m/out", 0, b"hello\n", Some((b"/out", b"hello\n"))),
        (b"{ echo a; echo b; } > /m/out; echo c >> /m/out", 0, b"", Some((b"/out", b"a\nb\nc\n"))),
        (b"echo pipe > /m/out | cat /m/out", 0, b"pipe\n", Some((b"/out", b"pipe\n"))),
        (b"( echo flush; exit 3 ) > /m/out; echo $?", 0, b"3\n", Some((b"/out", b"flush\n"))),
        (b"echo flush > /m/out; exit 3", 3, b"", Some((b"/out", b"flush\n"))),
        (b"echo a > /m/ro; echo $?; echo a > /m/wf; echo $?; echo a > /m/wf 2> /m/wf; echo $?; cat < /m/missing; echo $?; v=$(cat < /m/in); echo \"[$v]\"", 0, b"1\n1\n1\n1\n[hello]\n", None),
    ];
    for &(script, exit, want, check_file) in cases {
        for fuel in FUELS {
            let (mut f, mut h) = (spawn_host(script, &[])?, HostMem::new());
            (h.fail_open, h.fail_write) = (Some(b"/ro".to_vec()), Some(b"/wf".to_vec()));
            h.files.insert(b"/in".to_vec(), b"hello\n".to_vec());
            let r = run_host(&mut f, &mut h, fuel, 0)?;
            if r.exit != exit || out(&f) != want || check_file.is_some_and(|(p, d)| h.files.get(p).map(Vec::as_slice) != Some(d)) { return Err("s6a host"); }
        }
    }
    for fuel in [1, 4096] {
        let (mut f, mut h) = (spawn_host(b"wc -c < /m/big", &[])?, HostMem::new());
        h.files.insert(b"/big".to_vec(), big.clone());
        if run_host(&mut f, &mut h, fuel, 0)?.exit != 0 || out(&f) != b"270000\n" || h.calls < 3 { return Err("s6a multi-chunk"); }
        let (mut f2, mut h2) = (spawn_host(b"cat < /m/big > /m/out", &[])?, HostMem::new());
        h2.files.insert(b"/big".to_vec(), big.clone());
        if run_host(&mut f2, &mut h2, fuel, 2)?.status != Status::Aborted || f2.fds.open_count() != 0 || f2.vm.io.has_pending_writes() { return Err("s6a cancel"); }
    }
    Ok(())
}

#[test]
fn s6a_pipe_subst_dup_and_unwind_no_leaks() -> Test {
    let cases: &[(&[u8], &[(&str, u64)], i32, &[u8])] = &[
        (b"echo a 2>&1 1>&2; echo b 1>&2; echo c 1>&- 2>&-; echo $?", &[], 0, b"a\n1\n"),
        (b"{ echo hi >&3; } 3>&1; echo ok 3>&1 4>&3 4>&-; echo x 1>&9; echo $?", &[], 0, b"hi\nok\n1\n"),
        (b"{ cat; } 3<<< hello 0<&3; { cat; } 3<<< moved 0<&3-", &[], 0, b"hello\nmoved\n"),
        (b"echo hi 3>&1 4>&3", &[("maxFileDescriptors", 1)], 126, b""),
        (b"echo hi 3>&1 4>&3-", &[("maxFileDescriptors", 1)], 0, b"hi\n"),
        (b"( echo a; exit 4 ) > /f; echo $? \"$(cat /f)\"; { echo b > /f; exit 3; } | cat; echo $? \"$(cat /f)\"", &[], 0, b"4 a\n0 b\n"),
        (b"readonly r=1; ( { r=2; } 2> /m/err ) | cat; echo $? \"$(cat /m/err)\"", &[], 0, b"0 bash: r: readonly variable\n"),
        (b"f() { echo $1; return 2; }; f hi > /m/out; echo $? \"$(cat /m/out)\"", &[], 0, b"2 hi\n"),
        (b"echo \"$(echo \"$(echo deep)\")\"", &[("maxSubstitutionDepth", 1)], 126, b""),
        (b"x=\"$(printf 'abcdef')\"; echo $x", &[("maxStringLength", 4)], 126, b""),
    ];
    for &(script, over, exit, want) in cases {
        for fuel in FUELS {
            let (mut f, mut h) = (spawn_host(script, over)?, HostMem::new());
            if run_host(&mut f, &mut h, fuel, 0)?.exit != exit || out(&f) != want { return Err("s6a dup/unwind"); }
        }
    }
    let (mut f1, mut f2) = (spawn_host(b"true < /big", &[])?, spawn_host(b"cat < /big > /o", &[])?);
    for f in [&mut f1, &mut f2] { let _ = f.shell.root.op(Op::WriteFile { path: b"/big", data: &[b'z'; 4096], offset: None, truncate: true, mode: None, mtime_ms: None }); }
    if run_host(&mut f1, &mut HostMem::new(), 1, 0)?.exit != 0 || run_host(&mut f2, &mut HostMem::new(), 1, 0)?.exit != 0 || f1.work.get() + 10 >= f2.work.get() { return Err("s6a builtin stdin"); }
    Ok(())
}
