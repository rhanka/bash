use super::cut_list::{parse_cut_list, parse_pos_int, Range};
use super::tests::{drain_bytes, setup_fiber};
use super::tests_wc::run_with_vfs;
use crate::cmd::CmdCtx;
use crate::fiber::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchResult, Op, Vfs};
use crate::shell::G_HOST_FS;
use std::{string::String, vec::Vec};

#[test]
fn cut_list_syntax_and_merging() {
    for (raw, want) in [
        (b"1".as_slice(), Some(1)), (b" 1", Some(1)), (b"1.0", Some(1)), (b"0x2", Some(2)),
        (b"1e0", Some(1)), (b"+2", Some(2)), (b"2 ", Some(2)), (b"9007199254740991", Some(9_007_199_254_740_991)),
        (b"9007199254740992", None), (b"0", None), (b"-1", None), (b"1.5", None), (b"a", None), (b"", None), (b"  ", None),
    ] {
        assert_eq!(parse_pos_int(raw), want, "{:?}", core::str::from_utf8(raw));
    }
    let mut f = setup_fiber(None, 0, &[("maxArrayElements", 4)], |_| {});
    let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
    let Ok(parsed) = parse_cut_list(&mut ctx, b"3-,1,2-2,1-2-3").unwrap() else { panic!("parse") };
    assert_eq!(parsed.raw.len(), 4);
    assert_eq!(parsed.merged.as_slice(), &[Range { start: 1, end: None }]);

    let Ok(m2) = parse_cut_list(&mut ctx, b"4,1").unwrap() else { panic!("parse") };
    assert_eq!(m2.merged.as_slice(), &[Range { start: 1, end: Some(1) }, Range { start: 4, end: Some(4) }]);
    let Ok(m3) = parse_cut_list(&mut ctx, b"-").unwrap() else { panic!("parse") };
    assert_eq!(m3.merged.as_slice(), &[Range { start: 1, end: None }]);

    for bad in [b"3-2".as_slice(), b"0", b"a", b"1,,2", b"1,"] {
        assert!(parse_cut_list(&mut ctx, bad).unwrap().is_err());
    }
    assert!(parse_cut_list(&mut ctx, b"1,2,3,4,0").is_err());
}

#[test]
fn cut_options_modes_limits_and_resumption() {
    let wf = |v: &Vfs, p: &[u8], d: &[u8]| v.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    for (script, want_out, want_err, code) in [
        ("cut -f1 /t", "a\n1\nnotab\nx\n", "", 0),
        ("cut -f 4,1 /t", "a\td\n1\t4\nnotab\nx\t\n", "", 0),
        ("cut -s -f 2 /t", "b\n2\n\n", "", 0),
        ("cut --only-delimited -f 1 /t", "a\n1\nx\n", "", 0),
        ("cut -d '' -f 2 /t", "b\n2\nnotab\n\n", "", 0),
        ("cut -d , -f 2 /c", "b\n", "", 0),
        ("cut -d, -f 2 /c", "b\n", "", 0),
        ("cut -f 2 /t -d", "b\n2\nnotab\n\n", "", 0),
        ("cut -d \u{2603} -f 1,3 /u", "1\u{2603}3\n", "", 0),
        ("cut -c 1 /bom", "a\n", "", 0),
        ("cut -c 2-3,1-2 /b", "b1\nb2\nb3\n", "", 0),
        ("cut -f 2- -c 9 /b", "1\n2\n3\n", "", 0),
        ("cut -sd -f 1 /t", "a\n1\nx\n", "", 0),
        ("cut -sf 1 /t", "", "cut: you must specify a list of bytes, characters, or fields\n", 1),
        ("cut -sx -f 1 /t", "", "cut: invalid option -- 'sx'\n", 1),
        ("cut -- -f 1", "", "cut: unrecognized option '--'\n", 1),
        ("cut -f 0 /nope", "", "cut: invalid range\n", 1),
        ("cut -c 1 /b - /nope", "b\nb\nb\nh\n", "cut: /nope: No such file or directory\n", 1),
    ] {
        let (c, _, _, o, e) = run_with_vfs(script.as_bytes(), b"hi\n", &[], 100_000, |v| {
            wf(v, b"/t", b"a\tb\tc\td\n1\t2\t3\t4\nnotab\nx\t\tz\t\n");
            wf(v, b"/c", b"a,b,c\n");
            wf(v, b"/u", "1\u{2603}2\u{2603}3\n".as_bytes());
            wf(v, b"/bom", b"\xef\xbb\xbfab\n");
            wf(v, b"/b", b"b1\nb2\nb3");
        });
        assert_eq!((c, String::from_utf8_lossy(&o).as_ref(), String::from_utf8_lossy(&e).as_ref()), (code, want_out, want_err), "{script}");
    }

    let (c, st, lim, _, e) = run_with_vfs(b"cut -c 1-2,1-2 /b", b"", &[("maxLoopIterations", 6)], 100_000, |v| { wf(v, b"/b", b"b1\nb2\nb3"); });
    assert_eq!((c, st, lim.as_deref(), e.as_slice()), (126, Status::LimitExceeded, Some("maxLoopIterations"), b"bash: cut: range expansion limit exceeded (6)\n".as_slice()));

    let mut big = Vec::with_capacity(65_542);
    big.extend(core::iter::repeat_n(b'x', 65_535));
    big.extend_from_slice(b"\xe2\x98\x83y\n");
    let fast = run_with_vfs(b"cut -c 65535- /big /b", b"", &[], 1_000_000, |v| { wf(v, b"/big", &big); wf(v, b"/b", b"b1\nb2"); });
    let slow = run_with_vfs(b"cut -c 65535- /big /b", b"", &[], 1, |v| { wf(v, b"/big", &big); wf(v, b"/b", b"b1\nb2"); });
    assert_eq!(fast, slow);
    assert_eq!(fast.3, b"x\xe2\x98\x83y\n\n\n");
}

struct HostData(&'static [u8]);
impl<'a> BatchList<'a, BatchResult<'a>> for HostData {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::Data(self.0))) }
}

#[test]
fn cut_pending_host_vfs() {
    let mut f = setup_fiber(Some(b"/"), G_HOST_FS, &[], |v| { v.mount_host(b"/h", 1).unwrap(); });
    let sh = f.shell.clone();
    f = Fiber::spawn(sh, None, &Opts { script: b"cut -d : -f 2 /h/a /h/b", ..Opts::default() }).unwrap();
    let Step::Host { epoch, req: HostReq::FsBatch { .. } } = f.run(10_000) else { panic!("host 1") };
    let r1 = HostData(b"x:1\n");
    let Step::Host { epoch: e2, req: HostReq::FsBatch { .. } } = f.resume(epoch, Outcome::Fs(&r1)).unwrap() else { panic!("host 2") };
    let r2 = HostData(b"y:2\n");
    let Ok(Step::Done(done)) = f.resume(e2, Outcome::Fs(&r2)) else { panic!("done") };
    assert_eq!((done.exit, drain_bytes(&mut f, false)), (0, b"1\n2\n".to_vec()));
}
