use super::tests::{setup_fiber, CEIL};
use crate::fiber::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchResult, Code, Op, Vfs};
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::string::String;
use std::vec::Vec;

fn run_vfs(
    script: &str, files: &[(&[u8], &[u8])], overrides: &[(&str, u64)], fuel: u64,
) -> (i32, Status, Option<String>, Vec<u8>, Vec<u8>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    for &(path, data) in files {
        vfs.op(Op::WriteFile { path, data, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    }
    let cfg = Config { profile: 1, overrides, cwd: Some(b"/"), coverage: true, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(fuel) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    (res.exit, res.status, res.limit_name.as_ref().map(|s| String::from(s.as_str())), out, err)
}

#[test]
fn head_and_tail_options_selections_and_limits() {
    let files: &[(&[u8], &[u8])] = &[
        (b"/a.txt", b"l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nl12\n"),
        (b"/b.txt", b"b1\nb2\nb3"),
    ];
    for (script, want) in [
        ("head -n 2 a.txt; head -n2 a.txt; head -1 a.txt; head --lines=1 a.txt", b"l1\nl2\nl1\nl2\nl1\nl1\n".as_slice()),
        ("head -c 4 a.txt; head -c4 b.txt; head --bytes=2 b.txt", b"l1\nlb1\nbb1".as_slice()),
        ("head -c 4 -n 1 a.txt; head -v -q -n 1 a.txt", b"l1\nl1\n".as_slice()),
        ("head -v -n 1 a.txt; head -q -n 1 a.txt b.txt", b"==> a.txt <==\nl1\nl1\nb1\n".as_slice()),
        ("tail -n 2 b.txt; tail -n2 b.txt; tail -1 b.txt; tail --lines=1 b.txt", b"b2\nb3b2\nb3b3b3".as_slice()),
        ("tail -c 3 b.txt; tail -c3 a.txt; tail --bytes=2 b.txt", b"\nb312\nb3".as_slice()),
        ("tail -n +2 b.txt; tail -n+11 a.txt; tail -c +3 b.txt; tail --bytes=+7 b.txt", b"b2\nb3l11\nl12\n\nb2\nb3b3".as_slice()),
        ("tail -n +2 -n 1 a.txt; tail -q -v -n 1 b.txt; tail --silent -n 1 a.txt b.txt", b"l12\n==> b.txt <==\nb3l12\nb3".as_slice()),
    ] {
        let (c, _, _, o, e) = run_vfs(script, files, &[], 100_000);
        assert_eq!((c, e.as_slice(), o.as_slice()), (0, b"".as_slice(), want), "{script}");
    }
    for (script, want_err) in [
        ("head -n", "head: invalid number of lines\n"),
        ("head -c", "head: invalid number of bytes\n"),
        ("head -n abc -c xyz a.txt", "head: invalid number of bytes\n"),
        ("head -n abc -c 1 a.txt", "head: invalid number of lines\n"),
        ("head -qv a.txt", "head: invalid option -- 'qv'\n"),
        ("head -- a.txt", "head: unrecognized option '--'\n"),
        ("tail -f a.txt", "tail: invalid option -- 'f'\n"),
        ("tail --follow a.txt", "tail: unrecognized option '--follow'\n"),
        ("tail -n + a.txt", "tail: invalid number of lines\n"),
    ] {
        let (c, _, _, o, e) = run_vfs(script, files, &[], 100_000);
        assert_eq!((c, o.as_slice(), String::from_utf8_lossy(&e).as_ref()), (1, b"".as_slice(), want_err), "{script}");
    }
    let (c, st, lim, o, e) = run_vfs("echo pre; head -n 3 a.txt a.txt", files, &[("maxOutputSize", 24)], 100_000);
    assert_eq!((c, st, lim.as_deref(), o.as_slice()), (126, Status::LimitExceeded, Some("maxOutputSize"), b"pre\n".as_slice()));
    assert_eq!(e, b"bash: head: output size limit exceeded (24 bytes)\n");

    let (c, st, lim, o, e) = run_vfs("echo pre; tail -c 25 a.txt", files, &[("maxStringLength", 24)], 100_000);
    assert_eq!((c, st, lim.as_deref(), o.as_slice()), (126, Status::LimitExceeded, Some("maxStringLength"), b"pre\n".as_slice()));
    assert_eq!(e, b"bash: tail: output size limit exceeded (24 bytes)\n");

    let (c, st, lim, o, e) = run_vfs("echo pre; head -n 1 a.txt b.txt", files, &[("maxInputBytes", 40)], 100_000);
    assert_eq!((c, st, lim.as_deref(), o.as_slice()), (126, Status::LimitExceeded, Some("maxInputBytes"), b"pre\n".as_slice()));
    assert_eq!(e, b"bash: head: aggregate input size limit exceeded (40 bytes)\n");
}

struct HostRes(Result<&'static [u8], Code>);
impl<'a> BatchList<'a, BatchResult<'a>> for HostRes {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
        (i == 0).then(|| self.0.map(BatchOk::Data).map_err(|c| (c, b"".as_slice())))
    }
}

#[test]
fn head_and_tail_resumption_yield_and_host_pending() {
    let mut big = Vec::with_capacity(70_000);
    for i in 0..7_000 { big.extend_from_slice(std::format!("{i:09}\n").as_bytes()); }
    let files: &[(&[u8], &[u8])] = &[(b"/big.txt", &big), (b"/s.txt", b"x\ny\nz\n")];
    for script in [
        "head -n 6500 /big.txt /s.txt",
        "tail -n 6500 /big.txt /s.txt",
        "tail -n +6500 /big.txt /s.txt",
        "head -c 66000 /big.txt",
        "tail -c 66000 /big.txt",
    ] {
        assert_eq!(run_vfs(script, files, &[], 1), run_vfs(script, files, &[], 10_000_000), "{script}");
    }

    let f = setup_fiber(Some(b"/"), G_HOST_FS, &[], |v| { v.mount_host(b"/host", 1).unwrap(); });
    let mut fh = Fiber::spawn(f.shell.clone(), None, &Opts { script: b"head -n 1 /host/a /host/miss /host/b; tail -n 1 /host/a /host/b", ..Opts::default() }).unwrap();
    let answers = [Ok(b"h1\nh2\n".as_slice()), Err(Code::NotFound), Ok(b"b1\nb2".as_slice()), Ok(b"h1\nh2\n".as_slice()), Ok(b"b1\nb2".as_slice())];
    let mut ai = 0usize;
    let mut step = fh.run(10_000);
    let res = loop {
        step = match step {
            Step::Done(r) => break r,
            Step::OutOfFuel => fh.run(10_000),
            Step::Host { epoch, req: HostReq::FsBatch { .. } } => {
                let r = HostRes(answers[ai]);
                ai += 1;
                fh.resume(epoch, Outcome::Fs(&r)).unwrap()
            }
            Step::Host { .. } => panic!("unexpected host request"),
        };
    };
    assert_eq!(ai, 5);
    assert_eq!(res.exit, 0);
    let (mut out, mut err) = (Vec::new(), Vec::new());
    fh.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    fh.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    assert_eq!(out, b"==> /host/a <==\nh1\n\n==> /host/b <==\nb1\n==> /host/a <==\nh2\n\n==> /host/b <==\nb2");
    assert_eq!(err, b"head: /host/miss: No such file or directory\n");
}
