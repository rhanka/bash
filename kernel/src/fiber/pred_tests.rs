//! Native unit tests for L5-2 file predicates, `-v`/`-o`/`-R`, error boundaries, and coverage.
use super::case_tests::{run, run_with, CEIL};
use crate::fiber::{Fail, Fiber, HostReq, Opts, Outcome, Step};
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code, HostKind, HostStat, Op, Vfs};
use crate::mem::{Budget, KBytes, KRc, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::vec::Vec;

#[test]
fn cond_file_unary_predicates_and_dev_char() {
    let script = "[[ -a /w/f && -e /w/f && -f /w/f && -s /w/f && ! -d /w/f ]] && echo f1; \
                  [[ -r /w/f && -w /w/f && -x /w/f && -u /w/f && -g /w/f && -O /w/f && -G /w/f && -N /w/f ]] && echo f2; \
                  [[ -r /w/e && ! -w /w/e && ! -x /w/e && ! -s /w/e ]] && echo e1; \
                  [[ -k /w/k && ! -r /w/noowner ]] && echo perm; \
                  [[ -d /w/d && ! -s /w/d && -L /w/l && -h /w/l && -f /w/l ]] && echo dl; \
                  [[ -c /dev/null && -c /dev/zero && -c /dev/urandom && -c /dev/tty && -c /dev/stdin && -c /dev/stdout && -c /dev/stderr && ! -c /w/f ]] && echo ch; \
                  [[ ! -b /w/f && ! -p /w/f && ! -S /w/f && ! -t 0 && ! -R /w/f ]] && echo fal";
    let (code, _, _, o, e, _) = run_with(script, &[], |v| {
        v.op(Op::Mkdir { path: b"/w/d", recursive: true, mode: Some(0o755) }).unwrap();
        v.op(Op::WriteFile { path: b"/w/f", data: b"x", offset: None, truncate: true, mode: Some(0o6755), mtime_ms: Some(2000) }).unwrap();
        v.op(Op::WriteFile { path: b"/w/e", data: b"", offset: None, truncate: true, mode: Some(0o444), mtime_ms: Some(1000) }).unwrap();
        v.op(Op::WriteFile { path: b"/w/k", data: b"k", offset: None, truncate: true, mode: Some(0o1644), mtime_ms: Some(1000) }).unwrap();
        v.op(Op::WriteFile { path: b"/w/noowner", data: b"n", offset: None, truncate: true, mode: Some(0o044), mtime_ms: Some(1000) }).unwrap();
        v.op(Op::Symlink { source: b"/w/f", target: b"/w/l" }).unwrap();
    });
    assert_eq!((code, e.as_str(), o.as_str()), (0, "", "f1\nf2\ne1\nperm\ndl\nch\nfal\n"));
}

#[test]
fn cond_file_binary_nt_ot_ef_vfs() {
    let script = "[[ /new -nt /old && ! ( /old -nt /new ) && /new -nt /miss && ! ( /miss -nt /new ) ]] && echo nt; \
                  [[ /old -ot /new && ! ( /new -ot /old ) && /miss -ot /new && ! ( /new -ot /miss ) ]] && echo ot; \
                  [[ /new -ef /new && /new -ef /hard && /new -ef /sym && ! ( /new -ef /old ) && ! ( /miss -ef /miss ) ]] && echo ef";
    let (code, _, _, o, e, _) = run_with(script, &[], |v| {
        v.op(Op::WriteFile { path: b"/old", data: b"1", offset: None, truncate: true, mode: Some(0o644), mtime_ms: Some(1000) }).unwrap();
        v.op(Op::WriteFile { path: b"/new", data: b"2", offset: None, truncate: true, mode: Some(0o644), mtime_ms: Some(5000) }).unwrap();
        v.op(Op::HardLink { source: b"/new", target: b"/hard" }).unwrap();
        v.op(Op::Symlink { source: b"/new", target: b"/sym" }).unwrap();
    });
    assert_eq!((code, e.as_str(), o.as_str()), (0, "", "nt\not\nef\n"));
}

#[test]
fn cond_file_binary_nt_ot_ef_host_mount_suspend() {
    struct List<'a>(Vec<BatchResult<'a>>);
    impl<'a> BatchList<'a, BatchResult<'a>> for List<'a> {
        fn len(&self) -> usize { self.0.len() }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            self.0.get(i).map(|r| match r {
                Ok(BatchOk::Info(s)) => Ok(BatchOk::Info(HostStat { kind: match s.kind { HostKind::File => HostKind::File, HostKind::Directory => HostKind::Directory, HostKind::Symlink => HostKind::Symlink }, ..*s })),
                Ok(BatchOk::Path(p)) => Ok(BatchOk::Path(p)),
                Err((c, m)) => Err((*c, *m)),
                _ => unreachable!(),
            })
        }
    }
    let run_host = |script: &str, zero_ino: bool| -> (i32, usize) {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        vfs.mount_host(b"/h", 1).unwrap();
        let sh = KRc::try_new_in(Shell::create(vfs, &Config { profile: 1, grants: G_HOST_FS, ..Config::default() }, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        let (mut calls, mut step) = (0usize, f.run(200_000));
        loop {
            match step {
                Step::Done(r) => return (r.exit, calls),
                Step::OutOfFuel => step = f.run(200_000),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    calls += 1;
                    let mut replies: Vec<BatchResult<'_>> = Vec::new();
                    for op in ops.iter() {
                        match op {
                            BatchOp::Stat(p) => {
                                let ino = |n| if zero_ino { 0 } else { n };
                                let st = match p.as_slice() {
                                    b"/a" => Some(HostStat { kind: HostKind::File, size: 1, mode: 0o644, mtime_ms: 2000, dev: 1, ino: ino(10) }),
                                    b"/b" => Some(HostStat { kind: HostKind::File, size: 1, mode: 0o644, mtime_ms: 1000, dev: 1, ino: ino(20) }),
                                    b"/link" => Some(HostStat { kind: HostKind::File, size: 1, mode: 0o644, mtime_ms: 2000, dev: 1, ino: ino(10) }),
                                    _ => None,
                                };
                                replies.push(st.map_or(Err((Code::NotFound, b"")), |s| Ok(BatchOk::Info(s))));
                            }
                            BatchOp::RealPath(p) => replies.push(Ok(BatchOk::Path(match p.as_slice() { b"/a" | b"/link" => b"/a", b"/b" => b"/b", _ => b"" }))),
                            _ => panic!("unexpected op"),
                        }
                    }
                    step = f.resume(epoch, Outcome::Fs(&List(replies))).unwrap();
                }
                Step::Host { .. } => panic!("unexpected host"),
            }
        }
    };
    assert_eq!(run_host("[[ /h/a -nt /h/b ]]", false).0, 0);
    assert_eq!(run_host("[[ /h/b -ot /h/a ]]", false).0, 0);
    assert_eq!(run_host("[[ /h/a -ef /h/link ]]", false), (0, 2));
    assert_eq!(run_host("[[ /h/a -ef /h/link ]]", true), (0, 4));
    assert_eq!(run_host("[[ /h/a -ef /h/b ]]", true).0, 1);
}

#[test]
fn cond_var_and_option_tests() {
    let s = "a=(1 2); declare -A m=([k]=v); x=; [[ -v x && -v a[1] && ! -v a[5] && -v m[k] && -v a && -v a[-1] ]] && echo v; \
             [[ -v a[-9] ]]; echo neg:$?; set -euo pipefail -x -C -f; \
             [[ -o errexit && -o e && -o nounset && -o u && -o pipefail && -o xtrace && -o x ]] && echo on7; \
             set +x +e +u; [[ -o noclobber || -o noglob || -o posix || -o unknown ]]; echo off:$?; [[ -R x ]]; echo R:$?";
    let (code, o, e) = run(s);
    assert_eq!((code, o.as_str(), e.as_str()), (0, "v\nneg:1\non7\noff:1\nR:1\n", "bash: line 1: a: bad array subscript\n+ echo on7\n+ set +x +e +u\n"));
}

#[test]
fn cond_var_v_keeps_l5_answers() -> Result<(), String> {
    // PR #130 review r2 B2: `[[ -v ]]` keeps its L5 answers; only `test -v` follows the
    // reference for a bare `0` and a dangling nameref (`test_tests.rs`). `@` is the one
    // shared-helper fix slice S1 is authorized to make.
    let s = "set -- p1 p2; [[ -v 0 ]]; echo zero:$?; [[ -v 00 ]]; echo dzero:$?; \
             declare -n d=nosuchvar; [[ -v d ]]; echo dang:$?; [[ -v @ ]]; echo at:$?";
    let (code, o, e) = run(s);
    if (code, o.as_str(), e.as_str()) != (0, "zero:0\ndzero:0\ndang:1\nat:0\n", "") {
        return Err(format!("[[ -v ]] L5 answers changed: code={code} out={o:?} err={e:?}"));
    }
    Ok(())
}

#[test]
fn cond_error_boundary_catches_non_limit() {
    assert_eq!(run("set -u; [[ $nope ]]; echo after:$?"), (0, "after:2\n".into(), "bash: conditional expression: nope: unbound variable\n".into()));
    assert_eq!(run("[[ -n ${x:?boom} ]]; echo after:$?"), (0, "after:2\n".into(), "bash: conditional expression: exit\n".into()));
    assert_eq!(run("[[ -n ${#x:1} ]]; echo after:$?"), (0, "after:2\n".into(), "bash: conditional expression: x\n".into()));
    assert_eq!(run("[[ $((1/0)) ]]; echo after:$?"), (0, "after:1\n".into(), "bash: conditional expression: division by 0\n".into()));
}

#[test]
fn cond_parse_errors_exit_2() {
    let cases = [
        ("[[ -f ]]", "bash: syntax error: Parse error at 1:7: Expected operand after -f\n"),
        ("[[ -f < ]]", "bash: syntax error: Parse error at 1:7: unexpected argument `<' to conditional unary operator\n"),
        ("[[ =~ x ]]", "bash: syntax error: Parse error at 1:7: Expected DBRACK_END, got NAME\n"),
        ("[[ a =~ ]]", "bash: syntax error: Parse error at 1:9: Expected regex pattern after =~\n"),
    ];
    for (script, expected_err) in cases {
        let (code, o, e) = run(script);
        assert_eq!((code, o.as_str(), e.as_str()), (2, "", expected_err), "{script}");
    }
    assert_eq!(run("[[ -f < b ]]").0, 0);
}

#[test]
fn cond_and_case_coverage_kinds() {
    let (code, _, _, _, e, cov) = run_with("[[ a ]]; case x in x) [[ b ]];; esac", &[], |_| {});
    assert_eq!((code, e.as_str()), (0, ""));
    assert_eq!(cov, ["bash:cmd:ConditionalCommand", "bash:cmd:Case", "bash:cmd:ConditionalCommand"]);
}

#[test]
fn fail_is_limit_classification() {
    crate::mem::testing::reset(CEIL);
    let b = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    assert!(Fail::Elements.is_limit() && Fail::Work.is_limit() && Fail::StringLength.is_limit() && Fail::CommandCount.is_limit());
    assert!(!Fail::Nounset(KBytes::new_in(&b)).is_limit() && !Fail::Arith(KBytes::new_in(&b)).is_limit());
    assert!(!Fail::BadSubstitution(KBytes::new_in(&b)).is_limit() && !Fail::ParamExit(KBytes::new_in(&b)).is_limit());
}
