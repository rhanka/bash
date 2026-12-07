use super::tests::{drain_bytes, setup_fiber, CEIL};
use super::utf8::Utf8Scan;
use crate::fiber::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchResult, Op, Vfs};
use crate::mem::{Budget, KRc};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::{string::String, vec::Vec};

pub(super) fn run_with_vfs(
    script: &[u8], stdin: &[u8], overrides: &[(&str, u64)], fuel: u64, vfs_fn: impl FnOnce(&Vfs),
) -> (i32, Status, Option<String>, Vec<u8>, Vec<u8>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(crate::mem::LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(2 << 20, crate::mem::LimitId(30)).unwrap(), &meta).ok().unwrap();
    vfs_fn(&vfs);
    let cfg = Config { profile: 1, overrides, coverage: true, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script, ..Opts::default() }).unwrap();
    if !stdin.is_empty() { f.write_stdin(stdin, true).unwrap(); }
    let res = loop {
        match f.run(fuel) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host"),
        }
    };
    let (o, e) = (drain_bytes(&mut f, false), drain_bytes(&mut f, true));
    (res.exit, res.status, res.limit_name.as_ref().map(|s| String::from(s.as_str())), o, e)
}

#[test]
fn utf8_scan_chunk_boundaries_and_bom() {
    let mut u = Utf8Scan::new();
    u.step(b"a\xe2"); u.step(b"\x98"); u.step(b"\x83b");
    assert_eq!(u.finish(5), (true, false, 3));
    let mut bom = Utf8Scan::new();
    bom.step(b"\xef\xbb"); bom.step(b"\xbfab\n");
    assert_eq!(bom.finish(6), (true, true, 3));
    let mut bad_bom = Utf8Scan::new();
    bad_bom.step(b"\xef\xbb\xbf\xff");
    assert_eq!(bad_bom.finish(4), (false, false, 4));
    let mut overlong = Utf8Scan::new();
    overlong.step(b"\xe0"); overlong.step(b"\x80\x80");
    assert_eq!(overlong.finish(3), (false, false, 3));
}

#[test]
fn wc_options_widths_and_chunk_boundaries() {
    let wf = |v: &Vfs, p: &[u8], d: &[u8]| v.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    // Split UTF-8 '☃' (3 bytes) and word 'ab' across 64 KiB boundary (65536).
    let mut big = Vec::with_capacity(65_542);
    big.extend(core::iter::repeat_n(b' ', 65_534));
    big.extend_from_slice(b"a\xe2\x98\x83b\n");
    let (_, _, _, o, e) = run_with_vfs(b"wc -lwmc /big; wc -m /big", b"", &[], 100_000, |v| { wf(v, b"/big", &big); });
    assert_eq!((e.as_slice(), o.as_slice()), (b"".as_slice(), b"    1     1 65538 65540 /big\n65538 /big\n".as_slice()));

    for (script, want_out, want_err, code) in [
        ("wc", "2 3 6\n", "", 0),
        ("wc -l -w -c -m /w", " 2  6 12 12 /w\n", "", 0),
        ("wc --lines=9 --words --bytes --chars /w", " 2  6 12 12 /w\n", "", 0),
        ("wc -lw /w; wc -cm /w", "2 6 /w\n12 12 /w\n", "", 0),
        ("wc -- -", "2 3 6 -\n", "", 0),
        ("wc - /w /nope", "  2   3   6 -\n  2   6  12 /w\n  4   9  18 total\n", "wc: /nope: No such file or directory\n", 1),
        ("wc -lé /w", "", "wc: invalid option -- 'é'\n", 1),
        ("wc --bogus", "", "wc: unrecognized option '--bogus'\n", 1),
    ] {
        let (c, _, _, o, e) = run_with_vfs(script.as_bytes(), b"a b\nc\n", &[], 100_000, |v| {
            wf(v, b"/w", b"a\x0bb\x0cc d\ne f\n");
            wf(v, b"/-", b"");
        });
        assert_eq!((c, String::from_utf8_lossy(&o).as_ref(), String::from_utf8_lossy(&e).as_ref()), (code, want_out, want_err), "{script}");
    }
    let mut bad_opt = b"wc -".to_vec(); bad_opt.push(0xff);
    let (c, _, _, _, e) = run_with_vfs(&bad_opt, b"", &[], 100_000, |_| {});
    assert_eq!((c, e), (1, [b"wc: invalid option -- '".as_slice(), &[0xff], b"'\n"].concat()));
}

struct HostData(&'static [u8]);
impl<'a> BatchList<'a, BatchResult<'a>> for HostData {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::Data(self.0))) }
}

#[test]
fn wc_resumption_fuel_and_pending_host() {
    let wf = |v: &Vfs, p: &[u8], d: &[u8]| v.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    let mut big = Vec::with_capacity(66_000);
    big.extend(core::iter::repeat_n(b"abc ", 16_500).flatten());
    let fast = run_with_vfs(b"wc /big /a /nope", b"", &[], 1_000_000, |v| { wf(v, b"/big", &big); wf(v, b"/a", b"x\n"); });
    let slow = run_with_vfs(b"wc /big /a /nope", b"", &[], 1, |v| { wf(v, b"/big", &big); wf(v, b"/a", b"x\n"); });
    assert_eq!(fast, slow);

    let mut f = setup_fiber(Some(b"/"), G_HOST_FS, &[], |v| { v.mount_host(b"/h", 1).unwrap(); });
    let sh = f.shell.clone();
    f = Fiber::spawn(sh, None, &Opts { script: b"wc -l /h/a /h/b", ..Opts::default() }).unwrap();
    let Step::Host { epoch, req: HostReq::FsBatch { .. } } = f.run(10_000) else { panic!("host 1") };
    let r1 = HostData(b"1\n2\n");
    let Step::Host { epoch: e2, req: HostReq::FsBatch { .. } } = f.resume(epoch, Outcome::Fs(&r1)).unwrap() else { panic!("host 2") };
    let r2 = HostData(b"3\n");
    let Ok(Step::Done(done)) = f.resume(e2, Outcome::Fs(&r2)) else { panic!("done") };
    assert_eq!((done.exit, drain_bytes(&mut f, false)), (0, b"  2 /h/a\n  1 /h/b\n  3 total\n".to_vec()));
}
