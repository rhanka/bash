use super::super::cmd_basename::compute_basename;
use super::tests::{drain_bytes, make_args, setup_fiber, InputsProbe, CEIL};
use super::{Dash, Inputs};
use crate::cmd::{dyn_frame, CmdCtx};
use crate::fiber::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchResult, Op, Vfs};
use crate::mem::{Budget, KBox, KRc, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::string::String;
use std::vec::Vec;

fn run_script(script: &str, overrides: &[(&str, u64)], env: &[(&[u8], &[u8], bool)], replace_env: bool, fuel: u64) -> (i32, Status, Option<String>, Vec<u8>, Vec<u8>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 1, overrides, coverage: true, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), env, replace_env, ..Opts::default() }).unwrap();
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
fn env_listing_options_errors_and_interim() {
    let env = [(b"A".as_slice(), b"1".as_slice(), true)];
    let (c, _, _, o, e) = run_script(
        "UNEXP=no; B=2; export C=3; env; echo --; X=5 env; echo --; env -u A D=4; echo --; env A=1 -u A; echo --; env - B=2; echo --; env -",
        &[], &env, true, 100_000,
    );
    assert_eq!((c, e.as_slice()), (0, b"".as_slice()));
    assert_eq!(String::from_utf8_lossy(&o), "A=1\nC=3\n--\nA=1\nC=3\nX=5\n--\nC=3\nD=4\n--\nC=3\nA=1\n--\nB=2\n--\n");

    let (c, _, _, o, _) = run_script("export C=3; C=(x y); B=2; env", &[], &env, true, 100_000);
    assert_eq!((c, o.as_slice()), (0, b"A=1\n".as_slice()));

    let (c, _, _, o, _) = run_script(
        "env -i Z=1 A=2 M=3 Z=4; echo --; env -i A==b=c; echo --; env -i =x 'A B=1' A= 'é=ü'; echo --; env -i -u A A=1; echo --; env -i -uA A=1; echo --; env -i --unset=A A=1; echo --; env -i A=1 -u; echo --; env -i --unset= A=1; echo --; env -i -iu A=1",
        &[], &env, true, 100_000,
    );
    assert_eq!((c, String::from_utf8_lossy(&o).as_ref()), (0, "Z=4\nA=2\nM=3\n--\nA==b=c\n--\n=x\nA B=1\nA=\né=ü\n--\nA=1\n--\nA=1\n--\nA=1\n--\nA=1\n--\nA=1\n--\nA=1\n"));

    for (script, want) in [
        ("env --bogus", "env: unrecognized option '--bogus'\n"),
        ("env -x", "env: invalid option -- 'x'\n"),
        ("env -ix", "env: invalid option -- 'x'\n"),
        ("env --", "env: unrecognized option '--'\n"),
        ("env -i --unset", "env: unrecognized option '--unset'\n"),
        ("env -i -é", "env: invalid option -- 'é'\n"),
        ("env -i -i-", "env: invalid option -- '-'\n"),
        ("env -i A=1 --bogus B=2", "env: unrecognized option '--bogus'\n"),
    ] {
        let (c, _, _, o, e) = run_script(script, &[], &env, true, 100_000);
        assert_eq!((c, o.as_slice(), String::from_utf8_lossy(&e).as_ref()), (1, b"".as_slice(), want), "{script}");
    }
    // `env COMMAND` runs the command on a nested continuation (L9a-2 S3); just-bash 3.6.0 prints
    // `hi` and exits 0 for `env echo hi`.
    let (c, _, _, o, e) = run_script("env echo hi", &[], &env, true, 100_000);
    assert_eq!((c, o.as_slice(), e.as_slice()), (0, b"hi\n".as_slice(), b"".as_slice()));
    // The pre-scan sees the `--help` past the command word and prints the help text (oracle case 16).
    for script in ["env --help", "env -i --help", "env --bogus --help", "env -u --help", "env --help echo", "env echo --help"] {
        let (c, _, _, o, e) = run_script(script, &[], &env, true, 100_000);
        assert_eq!((c, e.as_slice(), o.starts_with(b"env - ")), (0, b"".as_slice(), true), "{script}");
    }
}

#[test]
fn basename_computation_options_errors_and_limits() {
    assert_eq!(compute_basename(b"/a/b/c.txt", b""), b"c.txt");
    assert_eq!(compute_basename(b"a/b/", b""), b"b");
    assert_eq!(compute_basename(b"a//", b""), b"a");
    assert_eq!(compute_basename(b"", b""), b"");
    assert_eq!(compute_basename(b"/", b""), b"/");
    assert_eq!(compute_basename(b"//", b""), b"/");
    assert_eq!(compute_basename(b".txt", b".txt"), b".txt");
    assert_eq!(compute_basename(b"/a/b/c.txt", b".txt"), b"c");
    assert_eq!(compute_basename(b"a/b.txt/", b".txt"), b"b");

    let (c, _, _, o, e) = run_script(
        "basename /; basename //; basename .txt .txt; basename -s .c .c; basename -s.txt a.txt; basename --suffix .txt a.txt b.txt; basename -as .txt c.txt d.txt; basename -z a/b; basename -az c d; basename -zs .c e.c f.c; basename -- -a; basename -; basename -a -- -s x; basename a/b -a",
        &[], &[], true, 100_000,
    );
    assert_eq!((c, e.as_slice(), o.as_slice()), (0, b"".as_slice(), b"/\n/\n.txt\n.c\na\na\nb\nc\nd\nb\0c\0d\0e\0f\0-a\n-\n-s\nx\nb\n".as_slice()));

    for (script, want) in [
        ("basename", "basename: missing operand\n"),
        ("basename -x a", "basename: invalid option -- 'x'\n"),
        ("basename -é a", "basename: invalid option -- 'é'\n"),
        ("basename -a- a", "basename: invalid option -- '-'\n"),
        ("basename --bogus a", "basename: unrecognized option '--bogus'\n"),
        ("basename a b c", "basename: extra operand 'c'\n"),
        ("basename -s", "basename: option requires an argument -- 's'\n"),
        ("basename --suffix", "basename: option '--suffix' requires an argument\n"),
    ] {
        let (c, _, _, o, e) = run_script(script, &[], &[], true, 100_000);
        assert_eq!((c, o.as_slice(), String::from_utf8_lossy(&e).as_ref()), (1, b"".as_slice(), want), "{script}");
    }

    for script in ["echo pre; env -i A=0123456789012345678901234567890", "echo pre; basename -a aaaaaaaaaaaaaaa bbbbbbbbbbbb"] {
        let (c, st, lim, o, _) = run_script(script, &[("maxOutputSize", 30)], &[], true, 100_000);
        assert_eq!((c, st, lim.as_deref(), o.as_slice()), (126, Status::LimitExceeded, Some("maxOutputSize"), b"pre\n".as_slice()));
    }
    let big = "x".repeat(1000);
    let s = std::format!("env -i BIG={big}; basename -a {big} {big}");
    assert_eq!(run_script(&s, &[], &[], true, 1), run_script(&s, &[], &[], true, 100_000));
}

struct DataReply(&'static [u8]);
impl<'a> BatchList<'a, BatchResult<'a>> for DataReply {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> { (i == 0).then_some(Ok(BatchOk::Data(self.0))) }
}

#[test]
fn inputs_host_resume_and_aggregate_limit() {
    let mut f = setup_fiber(Some(b"/"), G_HOST_FS, &[("maxInputBytes", 10)], |v| {
        v.mount_host(b"/host", 1).unwrap();
        v.op(Op::WriteFile { path: b"/local", data: b"123456", offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    });
    let ops = make_args(&f, &[b"/host/a", b"/local"]);
    let inp = Inputs::new(&CmdCtx { fiber: &mut f, xpg_echo: false }, "wc", ops, Dash::Stdin).unwrap();
    f.active = Some(dyn_frame(KBox::try_new_in(InputsProbe(Some(inp), |_, _| {}), f.live_budget()).map_err(|(_, e)| e).unwrap()));
    let Step::Host { epoch, req: HostReq::FsBatch { .. } } = f.run(10_000) else { panic!("expected Host") };
    let reply = DataReply(b"abcde");
    let Ok(Step::Done(res)) = f.resume(epoch, Outcome::Fs(&reply)) else { panic!("expected Done") };
    assert_eq!((res.exit, res.status, res.limit_name.as_ref().unwrap().as_str()), (126, Status::LimitExceeded, "maxInputBytes"));
    assert_eq!(drain_bytes(&mut f, true), b"bash: wc: aggregate input size limit exceeded (10 bytes)\n");
}
