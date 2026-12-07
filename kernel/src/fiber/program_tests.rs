//! Native unit tests for L5-6 runtime parsing (`eval`, `source`/`.`, `ProgEnd`, containment, host reads).
use super::super::array::I_SOURCE_DEPTH;
use super::super::*;
use crate::fs::{BatchList, BatchOk, BatchResult, HostKind, HostStat, Op, Vfs};
use crate::shell::{Config, G_HOST_FS};

const CEIL: u64 = 1 << 30;

fn run_with(script: &str, files: &[(&[u8], &[u8])], overrides: &[(&str, u64)]) -> (ExecResult, std::string::String, std::string::String) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    for &(p, data) in files {
        vfs.op(Op::WriteFile { path: p, data, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    }
    let cfg = Config {
        profile: 1, overrides,
        env: &[(b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true), (b"BASHOPTS", b"globskipdots", true), (b"PATH", b"/usr/bin:/bin", true)],
        ..Config::default()
    };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(100_000) { Step::Done(r) => break r, Step::OutOfFuel => {}, Step::Host { .. } => panic!("host") }
    };
    let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
    f.drain_output(false, 65536, |c| out.extend_from_slice(c));
    f.drain_output(true, 65536, |c| err.extend_from_slice(c));
    (res, std::string::String::from_utf8_lossy(&out).into_owned(), std::string::String::from_utf8_lossy(&err).into_owned())
}

struct StatList(u64);
impl<'a> BatchList<'a, BatchResult<'a>> for StatList {
    fn len(&self) -> usize { 1 }
    fn at(&self, i: usize) -> Option<BatchResult<'a>> {
        (i == 0).then_some(Ok(BatchOk::Info(HostStat { kind: HostKind::File, size: self.0, mode: 0o644, mtime_ms: 0, dev: 1, ino: 1 })))
    }
}

#[test]
fn source_depth_limit_index_and_fail_is_limit() {
    assert_eq!(limits::LIMITS[I_SOURCE_DEPTH].name, "maxSourceDepth");
    assert!(Fail::SourceDepth(5).is_limit() && Fail::EvalDepth { trap: false, cap: 5 }.is_limit() && Fail::SourceBytes(64).is_limit());
    let b = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    assert!(!Fail::LexerFatal { line: 1, msg: KBytes::new_in(&b) }.is_limit());
}

#[test]
fn eval_basic_flow_options_and_function_lifetime() {
    let s = "x=1; eval 'y=$((x+1)); echo $y'; eval; echo e:$?; eval '   '; echo ws:$?; \
             for i in 1 2 3; do eval 'if [[ $i == 2 ]]; then break; fi'; echo $i; done; \
             f(){ eval 'return 7'; echo no; }; f; echo r:$?; eval -; echo dash:$?; \
             eval -- echo dd; eval -x; echo s:$?; v='g(){ echo from-eval:$1; }'; eval \"$v\"; v=; g ok";
    let (res, out, err) = run_with(s, &[], &[]);
    assert_eq!((res.exit, out.as_str()), (0, "2\ne:0\nws:0\n1\nr:7\ndash:127\ndd\ns:2\nfrom-eval:ok\n"));
    assert_eq!(err, "bash: -: command not found\nbash: eval: -x: invalid option\neval: usage: eval [arg ...]\n");
}

#[test]
fn eval_parser_recoverable_vs_lexer_scope_fatal() {
    let (r1, o1, e1) = run_with("eval 'if then'; echo s:$?", &[], &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "s:1\n", "bash: eval: Parse error at 1:8: syntax error near unexpected token `fi'\n"));
    let (r2, o2, e2) = run_with("eval \"echo 'open\"; echo after", &[], &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (2, "", "bash: line 1: unexpected EOF while looking for matching `''\n"));
    let (r3, o3, e3) = run_with("(eval \"echo 'open\"; echo no); echo sub:$?", &[], &[]);
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "sub:2\n", "bash: line 1: unexpected EOF while looking for matching `''\n"));
}

#[test]
fn eval_depth_cap_v28_and_string_length_cap() {
    let (r, _, e) = run_with("s='eval \"$s\"'; eval \"$s\"", &[], &[("maxSourceDepth", 8)]);
    assert_eq!((r.exit, r.status, r.limit_name.as_deref()), (126, Status::LimitExceeded, Some("maxSourceDepth")));
    assert_eq!(e, "bash: eval: maximum nesting depth (8) exceeded, increase executionLimits.maxSourceDepth\n");
    let (r2, _, _) = run_with("eval 12345 67890", &[], &[("maxStringLength", 8)]);
    assert_eq!((r2.exit, r2.status, r2.limit_name.as_deref()), (126, Status::LimitExceeded, Some("maxStringLength")));
}

#[test]
fn source_path_args_return_break_and_errors() {
    let files: &[(&[u8], &[u8])] = &[
        (b"/lib/a.sh", b"echo \"a:$#:$1:$2\"\nreturn 4\necho no\n"), (b"/b.sh", b"echo b\n"), (b"/brk.sh", b"break\n"),
    ];
    let s = "PATH=/lib:$PATH; source -- a.sh x y; echo r:$?:$#; . /b.sh; \
             for i in 1 2; do . /brk.sh; echo no; done; echo brk:$?; source nosuch.sh; echo m:$?; . ; echo n:$?";
    let (res, out, err) = run_with(s, files, &[]);
    assert_eq!((res.exit, out.as_str()), (0, "a:2:x:y\nr:4:0\nb\nbrk:0\nm:1\nn:2\n"));
    assert_eq!(err, "bash: nosuch.sh: No such file or directory\nbash: source: filename argument required\n");
}

#[test]
fn source_positional_quirk_and_bash_source() {
    let files: &[(&[u8], &[u8])] = &[(b"/p.sh", b"echo \"$#|$9|${10}\"\nf(){ echo \"${BASH_SOURCE[0]}:${FUNCNAME[0]}\"; }\n")];
    let (res, out, err) = run_with("set -- a b c d e f g h i TEN ELEVEN; . /p.sh 1 2; echo \"after:$#|$1|${10}\"; f", files, &[]);
    assert_eq!((res.exit, err.as_str(), out.as_str()), (0, "", "2||TEN\nafter:11|a|TEN\n/p.sh:f\n"));
}

#[test]
fn source_depth_and_vfs_size_caps() {
    let (r, o, e) = run_with(". /r.sh", &[(b"/r.sh", b"echo -n .\n. /r.sh\n")], &[("maxSourceDepth", 5)]);
    assert_eq!((r.exit, r.limit_name.as_deref(), o.as_str()), (126, Some("maxSourceDepth"), "....."));
    assert_eq!(e, "bash: source: maximum nesting depth (5) exceeded, increase executionLimits.maxSourceDepth\n");
    let big = [b'a'; 80];
    let (r2, _, _) = run_with(". /big.sh", &[(b"/big.sh", &big)], &[("maxSourceBytes", 32)]);
    assert_eq!((r2.exit, r2.limit_name.as_deref()), (126, Some("maxSourceBytes")));
    let (r3, _, _) = run_with(". /big.sh", &[(b"/big.sh", &big)], &[("maxStringLength", 32)]);
    assert_eq!((r3.exit, r3.limit_name.as_deref()), (126, Some("maxStringLength")));
}

#[test]
fn eval_and_source_error_containment() {
    let files: &[(&[u8], &[u8])] = &[(b"/s.sh", b"false\necho in-source\n"), (b"/u.sh", b"echo $u\n")];
    let (r1, o1, _) = run_with("set -e; eval 'false; echo in-eval' || echo caught:$?", files, &[]);
    assert_eq!((r1.exit, o1.as_str()), (0, "caught:1\n"));
    let (r2, o2, _) = run_with("set -e; . /s.sh; echo after", files, &[]);
    assert_eq!((r2.exit, o2.as_str()), (1, ""));
    let (r3, o3, e3) = run_with("set -u; eval 'echo $u'; echo eu:$?; . /u.sh; echo su:$?", files, &[]);
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "eu:1\nsu:1\n", "bash: u: unbound variable\nbash: u: unbound variable\n"));
}

#[test]
fn source_host_mount_stat_first_and_oversized_zero_reads() {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    vfs.mount_host(b"/m", 1).unwrap();
    let cfg = Config { profile: 1, grants: G_HOST_FS, overrides: &[("maxInputBytes", 32)], ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: b". /m/big.sh", ..Opts::default() }).unwrap();
    let (ep, ops_len) = match f.run(10_000) { Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => (epoch, ops.len()), _ => panic!("stat") };
    assert_eq!(ops_len, 1);
    let Step::Done(res) = f.resume(ep, Outcome::Fs(&StatList(64))).unwrap() else { panic!("cap") };
    assert_eq!((res.exit, res.status, res.limit_name.as_deref()), (126, Status::LimitExceeded, Some("maxInputBytes")));
}

#[test]
fn drop_deep_eval_frames_never_recurses() {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 1, overrides: &[("maxSourceDepth", 2_000), ("maxCommandCount", 200_000), ("maxWorkUnits", 50_000_000)], ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"s='eval \"$s\"'; eval \"$s\"", ..Opts::default() }).unwrap();
    while f.vm.source_depth < 1_000 { assert!(matches!(f.run(2_000), Step::OutOfFuel)); }
    assert!(f.vm.frames.len() >= 1_000);
    drop(f);
}
