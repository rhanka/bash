//! Extra native unit tests for L5-7 traps: depth caps, cancellation, fatal errors, unwinds (§5.8.5, §5.8.7).
use super::super::*;
use crate::fs::{Op, Vfs};
use crate::shell::Config;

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

#[test]
fn trap_depth_cap_v30_case_72b_and_subshell_depth() {
    let s = "trap 'eval \"trap -p >/dev/null; false\"' ERR; s='eval \"$s\"'; trap 'eval \"$s\"' EXIT; exit 0";
    let (r, _, e) = run_with(s, &[], &[("maxSourceDepth", 6)]);
    assert_eq!((r.exit, r.status, r.limit_name.as_deref()), (126, Status::LimitExceeded, Some("maxSourceDepth")));
    assert_eq!(e, "bash: eval: maximum nesting depth (6) exceeded, increase executionLimits.maxSourceDepth\n");
    let (r2, _, e2) = run_with("eval 'eval \"( trap \\\"echo sub\\\" EXIT; exit 0 )\"'", &[], &[("maxSourceDepth", 2)]);
    assert_eq!((r2.exit, r2.status, r2.limit_name.as_deref()), (126, Status::LimitExceeded, Some("maxSourceDepth")));
    assert_eq!(e2, "bash: eval: maximum nesting depth (2) exceeded, increase executionLimits.maxSourceDepth\n");
}

#[test]
fn trap_exit_never_runs_on_limit_abort_or_deadline() {
    let (r, o, _) = run_with("trap 'echo LEAK' EXIT; while :; do :; done", &[], &[("maxLoopIterations", 10)]);
    assert_eq!((r.exit, r.status, o.as_str()), (126, Status::LimitExceeded, ""));
    for reason in [CancelReason::Aborted, CancelReason::Deadline] {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        let sh = KRc::try_new_in(Shell::create(vfs, &Config { profile: 1, ..Config::default() }, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: b"trap 'echo LEAK' EXIT; while :; do :; done", ..Opts::default() }).unwrap();
        assert!(matches!(f.run(20), Step::OutOfFuel));
        let res = f.cancel(reason);
        let mut out = std::vec::Vec::new();
        f.drain_output(false, 4096, |c| out.extend_from_slice(c));
        assert_eq!((res.exit, out.as_slice()), (124, b"".as_slice()));
    }
}

#[test]
fn trap_exit_fires_on_script_fatal_shell_errors() {
    let (r1, o1, _) = run_with("set -u; trap 'echo bye:$?' EXIT; echo $nope", &[], &[]);
    assert_eq!((r1.exit, o1.as_str()), (1, "bye:1\n"));
    let (r2, o2, _) = run_with("readonly R=1; trap 'echo ro:$?' EXIT; R=2; echo no", &[], &[]);
    assert_eq!((r2.exit, o2.as_str()), (1, "ro:1\n"));
    let (r3, o3, _) = run_with("trap 'echo pe:$?' EXIT; echo ${UNSET:?boom}; echo no", &[], &[]);
    assert_eq!((r3.exit, o3.as_str()), (1, "pe:1\n"));
    let (r4, o4, _) = run_with("trap 'echo lx:$?' EXIT; eval \"echo 'open\"; echo no", &[], &[]);
    assert_eq!((r4.exit, o4.as_str()), (2, "lx:2\n"));
    let (r5, o5, _) = run_with("trap 'echo br:$?' EXIT; for i in 1; do break 0; done; echo no", &[], &[]);
    assert_eq!((r5.exit, o5.as_str()), (128, "br:128\n"));
}

#[test]
fn trap_return_and_break_boundaries_inside_trap() {
    let (r1, o1, e1) = run_with("f(){ trap 'echo ret; return 5' ERR; false; echo no; }; f; echo s:$?", &[], &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "ret\ns:5\n", ""));
    let s2 = "trap 'echo hit; break; echo after_brk' ERR; for i in 1 2; do echo i:$i; false; done; echo done";
    let (r2, o2, e2) = run_with(s2, &[], &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "i:1\nhit\nafter_brk\ni:2\nhit\nafter_brk\ndone\n", ""));
    let s3 = "trap 'for j in a b; do echo j:$j; break; done' ERR; false; echo ok";
    let (r3, o3, e3) = run_with(s3, &[], &[]);
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "j:a\nok\n", ""));
}

#[test]
fn trap_eval_source_share_traps_and_route_through_fdtable() {
    let files = [(b"/s.sh".as_slice(), b"trap 'echo from_src:$?' EXIT\n".as_slice())];
    let (r1, o1, e1) = run_with("eval 'trap \"echo from_eval\" ERR'; false; . /s.sh; exit 2", &files, &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (2, "from_eval\nfrom_src:2\n", ""));
    let (r2, o2, e2) = run_with("exec >/out; trap 'echo routed' EXIT; exit 0", &[], &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "", ""));
    let (r3, o3, e3) = run_with("exec 3>/f; trap 'echo via3 >&3; cat /f' EXIT; exit 0", &[], &[]);
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "via3\n", ""));
}

#[test]
fn trap_posix_dispatch_and_prefix_assign_persistence() {
    let (r1, o1, e1) = run_with("trap(){ echo fn:$*; }; trap 'echo no' EXIT", &[], &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "fn:echo no EXIT\n", ""));
    let (r2, o2, e2) = run_with("set -o posix; x=1 trap -p; echo \"[$x]\"; trap(){ :; }", &[], &[]);
    assert_eq!((r2.exit, o2.as_str()), (2, "[1]\n"));
    assert!(e2.contains("`trap': is a special builtin"));
}

#[test]
fn trap_blank_comment_and_parse_error_preserve_exit() {
    let (r1, o1, e1) = run_with("trap '   ' EXIT; exit 7", &[], &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (7, "", ""));
    let (r2, o2, e2) = run_with("trap '# comment' EXIT; exit 7", &[], &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (7, "", ""));
    let (r3, o3, e3) = run_with("trap 'if then' EXIT; exit 7", &[], &[]);
    assert_eq!((r3.exit, o3.as_str()), (7, ""));
    assert!(e3.contains("bash: trap: Parse error"));
}

#[test]
fn trap_nested_subshell_inside_exit_trap_runs_own_exit() {
    let (r, o, e) = run_with("trap '( trap \"echo inner:\\$?\" EXIT; exit 5 ); echo outer:$?' EXIT; exit 2", &[], &[]);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (2, "inner:5\nouter:5\n", ""));
}

#[test]
fn trap_clone_state_cost_charges_action_bytes() {
    crate::mem::testing::reset(CEIL);
    let live = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let mut traps = super::super::trap::Traps::new_in(&live);
    assert_eq!(traps.state_cost(), 0);
    traps.set_trap(super::super::trap::SIG_EXIT, Some(b"hi"), 0, &live).unwrap();
    assert_eq!(traps.state_cost(), 1);
    let big = [b'x'; 600];
    traps.set_trap(super::super::trap::SIG_ERR, Some(&big), 0, &live).unwrap();
    let big_c = 1 + 600 / super::super::BYTE_CHUNK as u64;
    assert_eq!(traps.state_cost(), 1 + big_c);
    traps.set_trap(super::super::trap::SIG_EXIT, Some(&big), 0, &live).unwrap();
    assert_eq!(traps.state_cost(), big_c + big_c);
    traps.set_trap(super::super::trap::SIG_ERR, None, 0, &live).unwrap();
    assert_eq!(traps.state_cost(), big_c);
    let parent = traps.enter_subshell(&live).unwrap();
    assert_eq!((traps.state_cost(), parent.state_cost()), (big_c, big_c));
    let (r, _, _) = run_with("trap 'echo hi' EXIT; ( : )", &[], &[]);
    assert_eq!(r.exit, 0);
}
