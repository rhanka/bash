//! Native unit tests for L9a-2 S1 (§3.1, §3.2): same-fiber nested argv entry, return and unwind.
//! Some cases use the test-only `__nested`/`__nestede` requester. The module-loader cases use
//! the registered `env` command to dispatch without `test-commands`.
use super::super::*;
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, HostKind, HostStat, Ok_, Op, Vfs};
use crate::shell::{Config, Shell, G_HOST_FS, G_REAL_SLEEP};
use super::super::vm::{Frame, N_UNENTERED};
use std::{string::String, vec::Vec};

const CEIL: u64 = 1 << 30;

/// What one script left behind: both channels, its status and the limit label.
struct Out {
    exit: i32,
    status: Status,
    limit: Option<String>,
    out: String,
    err: String,
}

fn shell(files: &[(&[u8], &[u8])], overrides: &[(&str, u64)], grants: u8) -> (KRc<Shell>, KRc<Vfs>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    for &(path, data) in files {
        vfs.op(Op::WriteFile { path, data, offset: None, truncate: true, mode: None, mtime_ms: None })
            .ok()
            .unwrap();
    }
    let cfg = Config {
        profile: 1,
        overrides,
        grants,
        env: &[
            (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true),
            (b"BASHOPTS", b"globskipdots", true),
            (b"PATH", b"/usr/bin:/bin", true),
            (b"PWD", b"/", true),
        ],
        ..Config::default()
    };
    let shell = KRc::try_new_in(Shell::create(vfs.clone(), &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    (shell, vfs)
}

fn collect(f: &mut Fiber, res: ExecResult) -> Out {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    Out {
        exit: res.exit,
        status: res.status,
        limit: res.limit_name.map(|s| String::from(s.as_str())),
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
    }
}

/// Runs a script on slices of `fuel` commands, so a fuel-1 run exercises every suspension.
fn run_fuel(shell: KRc<Shell>, script: &str, fuel: u64) -> Out {
    let mut f = Fiber::spawn(shell, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(fuel) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    collect(&mut f, res)
}

fn run(shell: KRc<Shell>, script: &str) -> Out {
    run_fuel(shell, script, 100_000)
}

fn read(vfs: &Vfs, path: &[u8]) -> String {
    match vfs.op(Op::ReadFile { path, offset: 0, len: 1 << 20 }).ok().unwrap() {
        Ok_::Data(data) => String::from_utf8_lossy(&data).into_owned(),
        _ => panic!("not a regular file"),
    }
}

fn host_file(size: u64) -> HostStat {
    HostStat { kind: HostKind::File, size, mode: 0o644, mtime_ms: 0, dev: 1, ino: 1 }
}

/// What a host filesystem answers for one batch: stats succeed for `payload` and reads return it.
struct HostList(Vec<BatchResult<'static>>);

impl<'a> BatchList<'a, BatchResult<'a>> for HostList {
    fn len(&self) -> usize {
        self.0.len()
    }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
        self.0.get(i).map(|r| match r {
            Ok(BatchOk::Info(st)) => Ok(BatchOk::Info(host_file(st.size))),
            Ok(BatchOk::Data(d)) => Ok(BatchOk::Data(d)),
            Ok(BatchOk::None) => Ok(BatchOk::None),
            Err((c, m)) => Err((*c, *m)),
            _ => unreachable!(),
        })
    }
}

/// 01: the argv crosses as literal words, and explicit-path diagnostics keep the typed word.
#[test]
#[cfg(feature = "test-commands")]
fn nested_argv_words_stay_literal() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run(
        sh,
        "__nested printf '[%s]' 'a b' '' '$HOME' '\"q\"' -n; echo \" st=$?\"; \
         __nested -x; echo \"st=$?\"; __nested ./nope; echo \"st=$?\"",
    );
    assert_eq!(r.out, "[a b][][$HOME][\"q\"][-n] st=0\nst=127\nst=127\n");
    assert_eq!(r.err, "bash: -x: command not found\nbash: ./nope: No such file or directory\n");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}

/// 02: the child owns its variables, cwd and exit, and the next call still resolves normally.
#[test]
#[cfg(feature = "test-commands")]
fn nested_scope_isolates_state_and_exit() {
    let (sh, _) = shell(&[(b"/rel", b"root\n"), (b"/usr/bin/rel", b"bin\n")], &[], 0);
    let r = run(
        sh,
        "X=outer; __nested export Y=inner; echo \"[$Y][$X]\"; __nested eval 'Z=inner'; __nested eval 'echo \"in=$X\"'; \
         echo \"[$Z]\"; __nested cd /usr/bin; cat rel; __nested exit 7; echo \"st=$?\"; __nested echo ok; echo \"st=$?\"",
    );
    assert_eq!(
        (r.exit, r.status, r.limit.clone(), r.out.clone(), r.err.clone()),
        (
            0,
            Status::Completed,
            None,
            String::from("[][outer]\nin=outer\n[]\nroot\nst=7\nok\nst=0\n"),
            String::new()
        )
    );
}

/// 03: pipelines, redirections and the stdin lease move with the parked wrapper, once.
#[test]
#[cfg(feature = "test-commands")]
fn nested_shares_streams_and_filesystem() {
    let (sh, vfs) = shell(&[(b"/f", b"x\ny\nz\n")], &[], 0);
    let r = run(
        sh,
        "echo data | __nested cat; __nested cat < f; __nested echo written > g; cat g; \
         printf 'ab\\ncd\\n' | { __nested cat; cat; }",
    );
    assert_eq!(r.out, "data\nx\ny\nz\nwritten\nab\ncd\n");
    assert_eq!(r.err, "");
    assert_eq!(read(&vfs, b"/g"), "written\n");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}

/// 04: a host read started from inside the child scope answers the same single pending slot, and
/// fuel 1 changes nothing about the result.
#[test]
#[cfg(feature = "test-commands")]
fn nested_host_read_keeps_one_pending_slot() {
    static PAYLOAD: [u8; 64] = [b'h'; 64];
    let hstat = || host_file(PAYLOAD.len() as u64);
    for fuel in [100_000u64, 1] {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        vfs.mount_host(b"/m", 1).unwrap();
        let cfg = Config {
            profile: 1,
            grants: G_HOST_FS,
            env: &[(b"PATH", b"/usr/bin:/bin", true)],
            ..Config::default()
        };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: b"__nested cat </m/f; echo \" st=$?\"", ..Opts::default() })
            .unwrap();
        let (mut epochs, mut step) = (Vec::new(), f.run(fuel));
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(fuel),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    epochs.push(epoch);
                    let replies: Vec<BatchResult<'static>> = match ops.as_slice() {
                        [BatchOp::Stat(_)] => std::vec![Ok(BatchOk::Info(hstat()))],
                        [BatchOp::Stat(_), BatchOp::ReadFile { offset, len, .. }] => {
                            let s = (*offset as usize).min(PAYLOAD.len());
                            let e = (s + *len as usize).min(PAYLOAD.len());
                            std::vec![Ok(BatchOk::Info(hstat())), Ok(BatchOk::Data(&PAYLOAD[s..e]))]
                        }
                        [BatchOp::ReadFile { offset, len, .. }] => {
                            let s = (*offset as usize).min(PAYLOAD.len());
                            let e = (s + *len as usize).min(PAYLOAD.len());
                            std::vec![Ok(BatchOk::Data(&PAYLOAD[s..e]))]
                        }
                        _ => panic!("unexpected batch"),
                    };
                    step = f.resume(epoch, Outcome::Fs(&HostList(replies))).unwrap();
                }
                Step::Host { .. } => panic!("unexpected host call"),
            }
        };
        let o = collect(&mut f, res);
        assert_eq!(o.out, format!("{} st=0\n", "h".repeat(64)));
        assert_eq!(o.err, "");
        let mut sorted = epochs.clone();
        sorted.sort_unstable();
        assert_eq!(epochs, sorted, "epochs must not go backwards");
        assert!(!epochs.is_empty());
    }
}

/// 05: each nested entry is charged exactly once, and a limit stops the script before its next
/// command or any filesystem effect.
#[test]
#[cfg(feature = "test-commands")]
fn nested_limits_stop_before_the_next_command() {
    for (overrides, limit) in [
        (&[("maxCommandCount", 1u64)][..], "maxCommandCount"),
        (&[("maxExecDepth", 0)], "maxExecDepth"),
        (&[("maxWorkUnits", 1)], "maxWorkUnits"),
    ] {
        let (sh, _) = shell(&[], overrides, 0);
        let r = run(sh, "__nested echo hi; echo after");
        assert_eq!(r.limit.as_deref(), Some(limit), "{limit}");
        assert_eq!((r.exit, r.status), (126, Status::LimitExceeded), "{limit}");
        assert_eq!((r.out.as_str(), r.err.is_empty()), ("", false), "{limit}");
    }
    let (sh, _) = shell(&[], &[("maxOutputSize", 8)], 0);
    let r = run(sh, "__nested echo 0123456789; echo after");
    assert_eq!(r.limit.as_deref(), Some("maxOutputSize"));
    assert_eq!(r.status, Status::LimitExceeded);
}

/// An empty stdin policy gives the child its own empty stream, not the wrapper's.
#[test]
#[cfg(feature = "test-commands")]
fn nested_empty_stdin_policy_keeps_the_wrapper_stream() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(sh, "printf 'one\\ntwo\\n' | { __nestede cat; cat; }", 1);
    assert_eq!(r.out, "one\ntwo\n");
    assert_eq!(r.err, "");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}

/// A child `exit` ends only the nested scope, including under a pipeline stage wrapper.
#[test]
#[cfg(feature = "test-commands")]
fn nested_exit_unwinds_the_child_scope_only() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(sh, "__nested exit 3 | cat; echo \"st=$?\"; __nested exit 4; echo \"st=$?\"", 1);
    assert_eq!(
        (r.exit, r.status, r.limit.clone(), r.out.clone(), r.err.clone()),
        (0, Status::Completed, None, String::from("st=0\nst=4\n"), String::new())
    );
    assert_eq!(r.err, "");
    assert_eq!(r.exit, 0);
}

/// A child `break`/`continue` resolves inside the child scope: the wrapper's loop keeps running.
#[test]
#[cfg(feature = "test-commands")]
fn nested_loop_jump_leaves_the_wrapper_loop_alone() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run(sh, "for i in 1 2; do __nested break; __nested continue; echo \"[$i]\"; done");
    assert_eq!((r.out.as_str(), r.err.as_str()), ("[1]\n[2]\n", ""));
}

/// 06: a builtin that suspends inside the child scope resumes on the phase it was parked on, so the
/// continuation reads the status it leaves instead of rerunning an empty command word.
#[test]
#[cfg(feature = "test-commands")]
fn nested_builtin_suspension_keeps_the_command_word() {
    static DATA: [u8; 2] = *b"h\n";
    for fuel in [100_000u64, 1] {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        vfs.mount_host(b"/m", 1).unwrap();
        let cfg = Config {
            profile: 1,
            grants: G_HOST_FS,
            env: &[(b"PATH", b"/usr/bin:/bin", true)],
            ..Config::default()
        };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(
            sh,
            None,
            &Opts { script: b"__nested [ -f /m/f ]; echo \" st=$?\"; __nested [ -f /m/f ]; echo \" st=$?\"", ..Opts::default() },
        )
        .unwrap();
        let (mut hosts, mut step) = (0, f.run(fuel));
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(fuel),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    hosts += 1;
                    let replies: Vec<BatchResult<'static>> = ops
                        .as_slice()
                        .iter()
                        .map(|op| match op {
                            BatchOp::ReadFile { .. } => Ok(BatchOk::Data(&DATA[..])),
                            _ => Ok(BatchOk::Info(host_file(DATA.len() as u64))),
                        })
                        .collect();
                    step = f.resume(epoch, Outcome::Fs(&HostList(replies))).unwrap();
                }
                Step::Host { .. } => panic!("unexpected host call"),
            }
        };
        let o = collect(&mut f, res);
        assert_eq!((o.out.as_str(), o.err.as_str(), o.exit), (" st=0\n st=0\n", "", 0), "fuel {fuel}");
        assert!(hosts > 0, "the child must suspend on the host");
    }
}

/// 07: both input policies leave the wrapper's redirected stdin where the wrapper left it: an empty
/// child stream consumes nothing, a forwarding child continues at the position it reached, and a
/// child-local redirection never leaks back.
#[test]
#[cfg(feature = "test-commands")]
fn nested_stdin_policies_keep_the_wrapper_redirection() {
    for (script, want) in [
        ("{ __nestede cat; cat; } < f", "a\nb\n"),
        ("{ __nested cat; cat; } < f", "a\nb\n"),
        ("{ __nested cat < g; cat; } < f", "z\na\nb\n"),
        ("{ __nested cat; } < f; cat < f", "a\nb\na\nb\n"),
    ] {
        let (sh, _) = shell(&[(b"/f", b"a\nb\n"), (b"/g", b"z\n")], &[], 0);
        let r = run_fuel(sh, script, 1);
        assert_eq!((r.out.as_str(), r.err.as_str(), r.exit), (want, "", 0), "{script}");
    }
}

/// 08: a nested command runs the same way inside a pipeline stage, and a child scope opens its own
/// nested scope with the wrapper's bindings restored afterwards.
#[test]
#[cfg(feature = "test-commands")]
fn nested_pipeline_stage_and_double_nesting() {
    let (sh, _) = shell(&[(b"/f", b"a\nb\n")], &[], 0);
    let r = run_fuel(
        sh,
        "printf 'a\\nb\\n' | __nested cat | cat; cat < /f | __nested cat; \
         __nested eval '__nested echo inner'; echo \" st=$?\"",
        1,
    );
    assert_eq!((r.out.as_str(), r.err.as_str(), r.exit), ("a\nb\na\nb\ninner\n st=0\n", "", 0));
}

/// 09: `return` and `exit` inside the child scope end only that scope, restore the wrapper's state
/// and its depth charge, and hand back one status.
#[test]
#[cfg(feature = "test-commands")]
fn nested_return_and_exit_restore_the_child_scope() {
    let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
    let r = run_fuel(
        sh,
        "X=outer; f() { __nested eval 'X=inner; return 5'; echo \"in=$?[$X]\"; }; f; \
         echo \"[$X]\"; __nested echo one; __nested exit 3; echo \"st=$?\"; __nested echo two",
        1,
    );
    assert_eq!(
        (r.out.as_str(), r.err.as_str(), r.exit),
        ("in=5[outer]\n[outer]\none\nst=3\ntwo\n", "", 0)
    );
}

/// 10: an argv target that is itself a nested request charges the next `maxExecDepth` level.
#[test]
#[cfg(feature = "test-commands")]
fn nested_depth_charges_the_inner_scope() {
    let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
    let r = run_fuel(sh, "__nested eval '__nested echo inner'; echo after", 1);
    assert_eq!(r.limit.as_deref(), Some("maxExecDepth"));
    assert_eq!((r.exit, r.status, r.out.as_str()), (126, Status::LimitExceeded, ""));
}

/// 11: the child scope's command word never reaches the caller's shell functions (§3.1).
#[test]
#[cfg(feature = "test-commands")]
fn nested_lookup_skips_functions() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(sh, "f() { echo fn; }; __nested f; echo \" st=$?\"", 1);
    assert_eq!((r.out.as_str(), r.err.as_str()), (" st=127\n", "bash: f: command not found\n"));
}

fn eq_or<T: PartialEq + core::fmt::Debug>(got: T, want: T, label: &str) -> Result<(), String> {
    if got != want {
        return Err(std::format!("{label}: got {got:?}, want {want:?}"));
    }
    Ok(())
}

/// S2-12: `bash /m/sub.sh` loads a host-mount script at both 100k and 1 fuel without skipping steps.
#[test]
fn bash_host_mount_script_runs_at_low_and_high_fuel() -> Result<(), String> {
    static SCRIPT: &[u8] = b"echo \"s:$0:$1:$2\"\n";
    let hstat = || host_file(SCRIPT.len() as u64);
    for fuel in [100_000u64, 1] {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?;
        let vfs = KRc::try_new_in(vfs, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
        vfs.mount_host(b"/m", 1).map_err(|e| std::format!("{e:?}"))?;
        let cfg = Config {
            profile: 1,
            grants: G_HOST_FS,
            env: &[(b"PATH", b"/usr/bin:/bin", true)],
            ..Config::default()
        };
        let sh = Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?;
        let sh = KRc::try_new_in(sh, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
        let mut f = Fiber::spawn(sh, None, &Opts { script: b"bash /m/sub.sh a b; echo $?", ..Opts::default() })
            .map_err(|e| std::format!("{e:?}"))?;
        let (mut epochs, mut step) = (Vec::new(), f.run(fuel));
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(fuel),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    epochs.push(epoch);
                    let replies: Vec<BatchResult<'static>> = match ops.as_slice() {
                        [BatchOp::Stat(_)] => std::vec![Ok(BatchOk::Info(hstat()))],
                        [BatchOp::Stat(_), BatchOp::ReadFile { offset, len, .. }]
                        | [BatchOp::ReadFile { offset, len, .. }] => {
                            let s = (*offset as usize).min(SCRIPT.len());
                            let e = (s + *len as usize).min(SCRIPT.len());
                            if ops.len() == 2 {
                                std::vec![Ok(BatchOk::Info(hstat())), Ok(BatchOk::Data(&SCRIPT[s..e]))]
                            } else {
                                std::vec![Ok(BatchOk::Data(&SCRIPT[s..e]))]
                            }
                        }
                        _ => return Err(std::format!("unexpected host ops len {}", ops.len())),
                    };
                    step = f.resume(epoch, Outcome::Fs(&HostList(replies))).map_err(|e| std::format!("{e:?}"))?;
                }
                Step::Host { .. } => return Err(String::from("unexpected non-fs host call")),
            }
        };
        let o = collect(&mut f, res);
        eq_or(o.out.as_str(), "s:/m/sub.sh:a:b\n0\n", "host stdout")?;
        eq_or(o.err.as_str(), "", "host stderr")?;
        let mut sorted = epochs.clone();
        sorted.sort_unstable();
        eq_or(epochs == sorted, true, "monotonic epochs")?;
        eq_or(!sorted.is_empty(), true, "host epochs non-empty")?;
    }
    Ok(())
}

/// S2-13: child `bash`/`sh` resets traps without disturbing the parent's traps or call stack.
#[test]
fn bash_trap_and_call_stack_isolation() -> Result<(), String> {
    let (sh, _) = shell(&[(b"/work/sub.sh", b"echo sub:${FUNCNAME[*]}:${BASH_SOURCE[*]}")], &[], 0);
    let r = run_fuel(
        sh,
        "trap 'echo parent-exit' EXIT; \
         outer() { bash -c 'trap \"echo child-exit\" EXIT; echo in-child'; \
                   bash /work/sub.sh; \
                   echo after:${FUNCNAME[0]}; }; \
         outer",
        1,
    );
    eq_or(r.exit, 0, "trap exit")?;
    eq_or(r.err.as_str(), "", "trap err")?;
    eq_or(
        r.out.as_str(),
        "in-child\nchild-exit\nsub::\nafter:outer\nparent-exit\n",
        "trap & stack out",
    )
}

/// S2-14: `bash`/`sh` enforces `maxSourceBytes` (including UTF-16), `maxInputBytes` and `maxExecDepth`.
#[test]
fn bash_limits_source_input_and_exec_depth() -> Result<(), String> {
    let (sh, _) = shell(&[(b"/work/big.sh", b"echo 12345")], &[("maxSourceBytes", 8)], 0);
    let r = run(sh, "bash -c 'echo 12345'; echo after");
    eq_or((r.status, r.exit, r.limit.as_deref()), (Status::LimitExceeded, 126, Some("maxSourceBytes")), "-c cap")?;
    eq_or(r.out.as_str(), "", "-c cap out")?;

    let (sh, _) = shell(&[(b"/work/big.sh", b"echo 123456")], &[("maxSourceBytes", 8)], 0);
    let r = run(sh, "bash /work/big.sh");
    eq_or((r.status, r.exit, r.limit.as_deref()), (Status::LimitExceeded, 126, Some("maxSourceBytes")), "file cap")?;

    let (sh, _) = shell(&[], &[("maxSourceBytes", 3)], 0);
    let r = run(sh, "bash -c '😀😀'");
    eq_or((r.status, r.limit.as_deref()), (Status::LimitExceeded, Some("maxSourceBytes")), "utf16 cap")?;

    let (sh, _) = shell(&[], &[("maxInputBytes", 8)], 0);
    let r = run(sh, "printf 'echo 123456' | bash");
    eq_or((r.status, r.limit.as_deref()), (Status::LimitExceeded, Some("maxInputBytes")), "stdin cap")?;

    let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
    let r = run(sh, "bash -c 'bash -c \"echo no\"'; echo no2");
    eq_or((r.status, r.exit, r.limit.as_deref()), (Status::LimitExceeded, 126, Some("maxExecDepth")), "depth cap")?;
    eq_or(r.out.as_str(), "", "depth cap out")
}

/// S2-15: child failures (`set -e`, `set -u`, `readonly`, lexer & deferred syntax) remain contained.
#[test]
fn bash_contains_child_errors_and_keeps_parent_state() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(
        sh,
        "readonly RO=keep; export E=1; f() { echo p; }; \
         bash -c 'set -eu; echo $MISS; echo bad'; echo a=$?; \
         bash -c 'RO=2; echo bad'; echo b=$?; \
         bash -c \"'unclosed\"; echo c=$?; \
         bash -c 'echo $( ( )'; echo d=$?; \
         bash -c 'f'; echo e=$?; \
         echo \"E=$E RO=$RO\"; f",
        1,
    );
    eq_or(r.exit, 0, "contained exit")?;
    eq_or(
        r.out.as_str(),
        "a=1\nb=1\nc=2\nd=2\ne=127\nE=1 RO=keep\np\n",
        "contained out",
    )
}

/// S2-16: `bash`/`sh` in pipelines, stdin script forwarding, and shared `< /f` cursor (§3.2, §4).
#[test]
fn bash_stream_forwarding_and_shared_cursor() -> Result<(), String> {
    let (sh, _) = shell(&[(b"/f", b"line1\nline2\n")], &[], 0);
    let r = run_fuel(
        sh,
        "printf 'hello\\n' | bash -c 'cat' | tr a-z A-Z; \
         sh -c 'echo sh:$1' _ ok; \
         printf 'cat\\necho sub\\n' | bash; \
         { bash -c 'cat'; cat; } < /f",
        1,
    );
    eq_or(r.out.as_str(), "HELLO\nsh:ok\ncat\necho sub\nsub\nline1\nline2\n", "stream out")?;
    eq_or(r.err.as_str(), "", "stream err")
}

/// 12: the child's own `EXIT` trap resolves inside the scope that set it (§3.1): it runs with the
/// child's status before the parent state returns, and the parent's trap is only back afterwards.
#[test]
#[cfg(feature = "test-commands")]
fn nested_child_exit_trap_runs_before_the_state_returns() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(
        sh,
        "trap 'echo parent-exit' EXIT; __nested eval \"trap 'echo child-exit:\\$?' EXIT; exit 3\"; \
         echo \"wrapper:$?\"; __nested echo mid",
        1,
    );
    assert_eq!(
        (r.out.as_str(), r.err.as_str(), r.exit),
        ("child-exit:3\nwrapper:3\nmid\nparent-exit\n", "", 0)
    );
}

/// V71 is closed by L6a-3: a `PATH` hit or an explicit executable file runs the script at the top
/// level. The child scope of a nested command keeps resolving it as `command not found`, and a
/// non-executable file is no command in either scope.
#[test]
#[cfg(feature = "test-commands")]
fn nested_executable_files_stay_unresolved() {
    let files: [(&[u8], &[u8]); 2] = [
        (b"/work/echo", b"#!/bin/sh\nprintf 'ext-echo\\n'\n"),
        (b"/work/plain", b"plain\n"),
    ];
    let cases = [
        ("chmod +x /work/echo; PATH=/work:$PATH; echo hi", "ext-echo\n", "", 0),
        ("chmod +x /work/echo; PATH=/work:$PATH; __nested echo hi", "", "bash: echo: command not found\n", 127),
        ("chmod +x /work/echo; PATH=/work:$PATH; /work/echo x", "ext-echo\n", "", 0),
        ("chmod +x /work/echo; PATH=/work:$PATH; __nested /work/echo x", "", "bash: /work/echo: command not found\n", 127),
        ("chmod +x /work/echo; PATH=/work:$PATH; type echo", "echo is a shell builtin\n", "", 0),
        ("PATH=/work:$PATH; export V=1; printf 'v=%s\\n' \"$V\"", "v=1\n", "", 0),
        ("PATH=/work:$PATH; /work/plain; printf 'p=%s\\n' \"$?\"", "p=126\n", "bash: /work/plain: Permission denied\n", 0),
    ];
    for (script, out, err, exit) in cases {
        let (sh, _) = shell(&files, &[], 0);
        let r = run_fuel(sh, script, 1);
        assert_eq!((r.out.as_str(), r.err.as_str(), r.exit), (out, err, exit), "{script}");
    }
}

/// S2-17: a script file that cannot be opened reports 127 through the marker and never runs the
/// caller's `EXIT` trap at the boundary (§3.1, §4.1): the trap only runs at the parent's own exit.
#[test]
fn bash_open_failure_keeps_the_parent_exit_trap() -> Result<(), String> {
    let (sh, _) = shell(&[(b"/work/dir/c.txt", b"abc")], &[], 0);
    let r = run_fuel(
        sh,
        "trap 'echo parent-exit' EXIT; \
         bash /work/none.sh; bash /work/dir; sh /work/none.sh; echo after",
        1,
    );
    eq_or(r.out.as_str(), "after\nparent-exit\n", "open-failure out")?;
    eq_or(
        r.err.as_str(),
        "bash: /work/none.sh: No such file or directory\n\
         bash: /work/dir: No such file or directory\n\
         sh: /work/none.sh: No such file or directory\n",
        "open-failure err",
    )
}

/// S2-18: `unset` inside the child script stops at the marker (§3.1, §5.5): the caller's prefix
/// binding and enclosing function local survive the child's own copy.
#[test]
fn bash_unset_stops_at_the_script_boundary() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], 0);
    let r = run(sh, "X=orig; X=temp bash -c 'unset X; echo \"child:[$X]\"'; echo \"parent:[$X]\"");
    eq_or(r.out.as_str(), "child:[]\nparent:[orig]\n", "prefix peel")?;

    let (sh, _) = shell(&[], &[], 0);
    let r = run(
        sh,
        "export X=global; f() { local X=loc; g() { bash -c 'unset X; echo \"child:[$X]\"'; }; g; }; \
         f; echo \"after:[$X]\"",
    );
    eq_or(r.out.as_str(), "child:[]\nafter:[global]\n", "local retire")
}

/// S2-19: `break`/`continue` in a subshell of the child script ignore the caller's loop (§3.1,
/// §5.4): the scan for an enclosing loop stops at the marker, so the subshell keeps running.
#[test]
fn bash_subshell_loop_jump_ignores_the_parent_loop() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(
        sh,
        "for i in 1; do \
           bash -c '(break; echo ok)'; \
           bash -c 'f() { (continue; echo ok); }; f'; \
         done",
        1,
    );
    eq_or(r.out.as_str(), "ok\nok\n", "loop-jump out")?;
    eq_or(r.err.as_str(), "", "loop-jump err")
}

#[test]
#[cfg(feature = "test-commands")]
fn nested_review_r3_returns_the_child_status() -> Result<(), String> {
    let cases = [
        (
            r#"__nested eval "trap 'echo bye:\$?; exit 9; echo nope' EXIT; exit 3"; echo "wrapper:$?""#,
            "bye:3\nwrapper:9\n",
            "",
        ),
        ("__nested command echo hi; echo st=$?", "st=127\n", "bash: command: command not found\n"),
        ("__nested read R; echo st=$?", "st=1\n", ""),
        ("__nested eval 'readonly R=1; R=2'; echo wrapper:$?", "wrapper:1\n", "bash: R: readonly variable\n"),
        (r#"__nested eval 'echo "${UNDEF?missing}"'; echo wrapper:$?"#, "wrapper:1\n", "bash: missing\n"),
        (
            "__nested eval 'for i in 1; do break bad; done'; echo wrapper:$?",
            "wrapper:128\n",
            "bash: break: bad: numeric argument required\n",
        ),
        (
            r#"__nested eval 'echo "unterminated'; echo wrapper:$?"#,
            "wrapper:2\n",
            "bash: line 1: unexpected EOF while looking for matching `\"'\n",
        ),
        ("__nested eval 'readonly R=1; : {R}>/out'; echo wrapper:$?", "wrapper:1\n", "bash: R: readonly variable\n"),
        (
            "set -o posix; __nested set -o badopt; echo st=$?",
            "st=1\n",
            "bash: set: badopt: invalid option name\n",
        ),
        (
            "set -o posix; for i in 1 2; do __nested set -o badopt; echo wrapper:$i:$?; done",
            "wrapper:1:1\nwrapper:2:1\n",
            "bash: set: badopt: invalid option name\n",
        ),
    ];
    for (script, out, err) in cases {
        for fuel in [1, 100_000] {
            let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
            let r = run_fuel(sh, script, fuel);
            let diagnostic_matches = if script.contains("badopt") {
                r.err.matches(err).count() == out.lines().count()
                    && !r.err.contains("command not found")
            } else {
                r.err == err
            };
            if r.out != out || !diagnostic_matches || (r.exit, r.status) != (0, Status::Completed) {
                return Err(format!("{script} (fuel {fuel}): {:?}, {:?}, {}", r.out, r.err, r.exit));
            }
        }
    }
    Ok(())
}

#[test]
#[cfg(feature = "test-commands")]
fn nested_review_r3_preserves_the_wrapper_frames() -> Result<(), String> {
    let cases = [
        ("X=outer; f() { local X=local_f; g; }; g() { __nested eval 'unset X'; }; f; echo after:$X", "after:outer\n"),
        ("X=outer; f() { __nested eval 'unset X'; }; X=temp f; echo after:$X", "after:outer\n"),
        ("for i in 1; do __nested eval '( break; echo child_after )'; done", "child_after\n"),
        ("for i in 1; do __nested eval '( break; echo stage_after ) | cat'; done", "stage_after\n"),
        ("for i in 1; do __nested eval '( break; echo redir_after ) >/f'; cat /f; done", "redir_after\n"),
    ];
    for (script, out) in cases {
        let (sh, _) = shell(&[], &[], 0);
        let r = run_fuel(sh, script, 1);
        if (r.out.as_str(), r.err.as_str(), r.exit) != (out, "", 0) {
            return Err(format!("{script}: {:?}, {:?}, {}", r.out, r.err, r.exit));
        }
    }
    Ok(())
}

#[test]
#[cfg(feature = "test-commands")]
fn fatal_unwind_restores_parked_nested_scopes() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], 0);
    let mut fiber = Fiber::spawn(sh, None, &Opts {
        script: b"X=outer; __nested eval 'X=middle; __nested eval \"X=inner; echo inner\"'",
        ..Opts::default()
    }).map_err(|_| String::from("failed to spawn test fiber"))?;
    for _ in 0..100 {
        if !matches!(fiber.run(1), Step::OutOfFuel) {
            break;
        }
        if fiber.exec_depth == 2 && fiber.env.get(b"X").is_some_and(|e| e.value.as_slice() == b"inner") {
            fiber.unwind_scopes(7);
            let x = fiber.env.get(b"X").map(|e| e.value.as_slice());
            if x == Some(b"outer") && fiber.exec_depth == 0 && fiber.last_exit == 7 {
                return Ok(());
            }
            return Err(format!("unwound X={x:?}, depth={}, exit={}", fiber.exec_depth, fiber.last_exit));
        }
    }
    Err(String::from("test did not suspend inside the two nested scopes"))
}

/// S2-22: a fatal unwind takes nothing from `nested_state` for a file child that never entered a
/// scope (review 169 R4 finding 1). A failed script open retargets the marker to `N_UNENTERED`,
/// which owns no save there: the enclosing shell's scope must reach its own marker, so the
/// failed command's prefix-assignment undo lands in the child and `X=outer` survives.
#[test]
fn fatal_unwind_skips_unentered_file_child_markers() -> Result<(), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
    let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?;
    let vfs = KRc::try_new_in(vfs, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
    vfs.mount_host(b"/m", 1).map_err(|e| std::format!("{e:?}"))?;
    let cfg = Config {
        profile: 1,
        grants: G_HOST_FS,
        env: &[(b"PATH", b"/usr/bin:/bin", true)],
        ..Config::default()
    };
    let sh = Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?;
    let sh = KRc::try_new_in(sh, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
    let mut fiber = Fiber::spawn(
        sh,
        None,
        &Opts {
            script: b"export X=outer; bash -c 'X=inner; X=temp bash /missing 2>/m/err'",
            ..Opts::default()
        },
    )
    .map_err(|e| std::format!("{e:?}"))?;
    let mut step = fiber.run(1);
    loop {
        match step {
            Step::Done(_) => return Err(String::from("the run finished before the diagnostic write")),
            Step::OutOfFuel => step = fiber.run(1),
            Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                // The missing-file diagnostic leaves on a host write: the `X=temp` prefix is
                // still pending and the file child's marker sits at `N_UNENTERED`.
                let diagnostic = ops
                    .iter()
                    .any(|op| matches!(op, BatchOp::WriteFile { data, .. } if data.as_slice().ends_with(b"No such file or directory\n")));
                if diagnostic {
                    break;
                }
                let replies: Vec<BatchResult<'static>> = ops
                    .iter()
                    .map(|op| if matches!(op, BatchOp::Stat(_)) { Err((Code::NotFound, b"".as_slice())) } else { Ok(BatchOk::None) })
                    .collect();
                step = fiber.resume(epoch, Outcome::Fs(&HostList(replies))).map_err(|e| std::format!("{e:?}"))?;
            }
            Step::Host { .. } => return Err(String::from("unexpected non-fs host call")),
        }
    }
    let parked = fiber.vm.frames.iter().rev().any(|f| matches!(f, Frame::Nested { phase: N_UNENTERED, script: 1, .. }));
    let x = fiber.env.get(b"X").map(|e| e.value.as_slice());
    if !parked || fiber.exec_depth != 2 || x != Some(b"temp".as_slice()) {
        return Err(std::format!("not at the unentered marker: parked={parked}, depth={}, X={x:?}", fiber.exec_depth));
    }
    fiber.unwind_scopes(7);
    let x = fiber.env.get(b"X").map(|e| e.value.as_slice());
    if x == Some(b"outer".as_slice()) && fiber.exec_depth == 0 && fiber.last_exit == 7 {
        return Ok(());
    }
    Err(std::format!("unwound X={x:?}, depth={}, exit={}", fiber.exec_depth, fiber.last_exit))
}

/// S2-20: a file-backed child inside an enclosing script scope leaves that scope intact
/// (review 169 R3 finding 1): the file loader parks before any child scope exists, so it must
/// not write the enclosing shell's saved state, whether the open fails or the script runs.
#[test]
fn bash_file_child_preserves_the_enclosing_scope() -> Result<(), String> {
    let cases = [
        (
            "export X=outer; bash -c 'X=inner; bash /missing; echo \"child:$?:$X\"'; echo \"parent:$X\"",
            "child:127:inner\nparent:outer\n",
            "bash: /missing: No such file or directory\n",
        ),
        (
            "export X=outer; bash -c 'X=inner; bash /child.sh; echo \"child:$?:$X\"'; echo \"parent:$X\"",
            "grandchild\nchild:0:inner\nparent:outer\n",
            "",
        ),
        (
            "export X=outer; sh -c 'X=inner; sh /missing; echo \"child:$?:$X\"'; echo \"parent:$X\"",
            "child:127:inner\nparent:outer\n",
            "sh: /missing: No such file or directory\n",
        ),
    ];
    for (script, out, err) in cases {
        for fuel in [1, 100_000] {
            let (sh, _) = shell(&[(b"/child.sh", b"echo grandchild\n")], &[], 0);
            let r = run_fuel(sh, script, fuel);
            if (r.out.as_str(), r.err.as_str(), r.exit) != (out, err, 0) {
                return Err(format!("{script} (fuel {fuel}): {:?}, {:?}, {}", r.out, r.err, r.exit));
            }
        }
    }
    Ok(())
}

/// S2-21: a deferred syntax error in a child script is contained at the scope boundary
/// (review 169 R3 finding 2): status 2 for the child, caller output and continuation intact.
#[test]
fn bash_deferred_syntax_error_stays_in_the_child() -> Result<(), String> {
    let cases = [
        (
            "echo before; bash -c '}'; echo \"status:$?\"; echo after",
            "before\nstatus:2\nafter\n",
            "bash: syntax error: Parse error at 1:1: syntax error near unexpected token `}'\n",
        ),
        (
            "echo before; sh -c ')'; echo \"status:$?\"; echo after",
            "before\nstatus:2\nafter\n",
            "bash: syntax error: Parse error at 1:1: syntax error near unexpected token `)'\n",
        ),
    ];
    for (script, out, err) in cases {
        for fuel in [1, 100_000] {
            let (sh, _) = shell(&[], &[], 0);
            let r = run_fuel(sh, script, fuel);
            if (r.out.as_str(), r.err.as_str(), r.exit) != (out, err, 0) {
                return Err(format!("{script} (fuel {fuel}): {:?}, {:?}, {}", r.out, r.err, r.exit));
            }
        }
    }
    Ok(())
}

/// S3-17: `env COMMAND` applies exact replacement `Env`, isolates child state, and enforces limits.
#[test]
fn env_command_replacement_and_limits() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(
        sh,
        "U=unexp; export X=outer; \
         env A=1 sh -c 'echo \"[$A][$U][$X]\"'; \
         env -i A=1 env; \
         env -u X sh -c 'echo \"u=[$X]\"'; \
         env - sh -c 'echo \"dash=[$X]\"'; \
         env -i pwd; \
         env cd /; env exit 5; echo \"after=$?:$X\"",
        1,
    );
    eq_or(r.exit, 0, "env exit")?;
    eq_or(r.err.as_str(), "", "env err")?;
    eq_or(r.out.as_str(), "[1][][outer]\nA=1\nu=[]\ndash=[]\n/\nafter=5:outer\n", "env out")?;

    let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
    let r = run(sh, "env env echo no; echo after");
    eq_or((r.status, r.exit, r.limit.as_deref()), (Status::LimitExceeded, 126, Some("maxExecDepth")), "env depth")?;
    eq_or(r.out.as_str(), "", "env depth out")?;

    let (sh, _) = shell(&[], &[("maxCommandCount", 2)], 0);
    let r = run(sh, "env echo ok; env echo no");
    eq_or((r.status, r.exit, r.limit.as_deref()), (Status::LimitExceeded, 126, Some("maxCommandCount")), "env cmd cap")?;
    eq_or(r.out.as_str(), "ok\n", "env cmd cap out")
}

/// S3-18: `env COMMAND` forwards host-mount I/O at fuel 1 and 100k with monotonic epochs.
#[test]
fn env_command_host_mount_and_fuel_one() -> Result<(), String> {
    static PAYLOAD: &[u8] = b"host-env-data\n";
    let hstat = || host_file(PAYLOAD.len() as u64);
    for fuel in [100_000u64, 1] {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?;
        let vfs = KRc::try_new_in(vfs, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
        vfs.mount_host(b"/m", 1).map_err(|e| std::format!("{e:?}"))?;
        let cfg = Config { profile: 1, grants: G_HOST_FS, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta)
            .map_err(|(_, e)| std::format!("{e:?}"))?;
        let mut f = Fiber::spawn(sh, None, &Opts { script: b"env -i cat < /m/f; echo st=$?", ..Opts::default() })
            .map_err(|e| std::format!("{e:?}"))?;
        let (mut epochs, mut step) = (Vec::new(), f.run(fuel));
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(fuel),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    epochs.push(epoch);
                    let replies: Vec<BatchResult<'static>> = ops.as_slice().iter().map(|op| match op {
                        BatchOp::Stat(_) => Ok(BatchOk::Info(hstat())),
                        BatchOp::ReadFile { offset, len, .. } => {
                            let s = (*offset as usize).min(PAYLOAD.len());
                            let e = (s + *len as usize).min(PAYLOAD.len());
                            Ok(BatchOk::Data(&PAYLOAD[s..e]))
                        }
                        _ => Err((crate::fs::Code::Unsupported, b"".as_slice())),
                    }).collect();
                    step = f.resume(epoch, Outcome::Fs(&HostList(replies))).map_err(|e| std::format!("{e:?}"))?;
                }
                Step::Host { .. } => return Err(String::from("unexpected non-fs host call")),
            }
        };
        let o = collect(&mut f, res);
        eq_or((o.out.as_str(), o.err.as_str(), o.exit), ("host-env-data\nst=0\n", "", 0), "host out")?;
        eq_or(!epochs.is_empty() && epochs.windows(2).all(|w| w[0] < w[1]), true, "host epochs strictly increase")?;
    }
    Ok(())
}

/// S3-19: `env COMMAND` emits `bash:builtin:command` and `EXT`/registered hits in exact order.
#[test]
fn env_command_nested_coverage_hits() -> Result<(), String> {
    eq_or(
        crate::cmd::COVERAGE_FEATURES.get(usize::from(super::builtins::cov_id(super::builtins::ID_COMMAND))).copied(),
        Some("bash:builtin:command"),
        "ID_COMMAND cov slot",
    )?;
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| std::format!("{e:?}"))?;
    let cfg = Config { profile: 1, coverage: true, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| std::format!("{e:?}"))?;
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"env -i echo -n hi", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let res = loop {
        match f.run(1) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err(String::from("unexpected host call")),
        }
    };
    let o = collect(&mut f, res);
    eq_or((o.out.as_str(), o.exit), ("hi", 0), "cov out")?;
    let names: Vec<&str> = f.coverage.iter()
        .filter_map(|&id| crate::cmd::COVERAGE_FEATURES.get(usize::from(id)).copied())
        .collect();
    eq_or(
        names.as_slice(),
        &[
            "bash:cmd:SimpleCommand", "bash:expansion:word_glob", "bash:expansion:word_glob",
            "bash:expansion:word_glob", "bash:expansion:word_glob", "cmd:flag:env:-i",
            "bash:cmd:SimpleCommand", "bash:builtin:command", "bash:builtin:echo", "cmd:flag:echo:-n",
        ],
        "env nested coverage",
    )
}

/// S5-20: tied outermost timeout unwind, wake-time equality, earlier-inner control and virtual clock at fuel 1.
#[test]
fn timeout_tied_outermost_equality_and_control_fuel_one() -> Result<(), String> {
    let exists = |vfs: &Vfs, path: &[u8]| matches!(vfs.op(Op::Exists(path)), Ok(Ok_::Flag(true)));
    for inner_sleep in ["1", "0.05"] {
        let (sh, vfs) = shell(&[], &[], 0);
        let script = std::format!(
            "timeout 0.05 sh -c '\
               echo outer-out; echo outer-err >&2; echo outer > outer.before; \
               timeout 0.05 sh -c \"echo inner-out; echo inner-err >&2; echo inner > inner.before; sleep {inner_sleep}; echo late > inner.after\"; \
               echo late > outer.after'; \
             printf 'parent:%s\\n' \"$?\"; echo parent > parent.after"
        );
        let r = run_fuel(sh.clone(), &script, 1);
        eq_or((r.exit, r.out.as_str(), r.err.as_str()), (0, "parent:124\n", ""), "tied out")?;
        eq_or(sh.virt_ms.get(), 50, "tied virt_ms")?;
        eq_or(
            (read(&vfs, b"/outer.before").as_str(), read(&vfs, b"/inner.before").as_str(), read(&vfs, b"/parent.after").as_str()),
            ("outer\n", "inner\n", "parent\n"),
            "tied writes",
        )?;
        eq_or((exists(&vfs, b"/outer.after"), exists(&vfs, b"/inner.after")), (false, false), "tied late")?;
    }

    let (sh, vfs) = shell(&[], &[], 0);
    let ctrl = "timeout 0.2 sh -c 'echo outer-ok; timeout 0.05 sh -c \"echo drop; sleep 0.05; echo no > c.after\"; echo in=$? > c.tail; echo outer-tail'; echo top=$?";
    let r = run_fuel(sh.clone(), ctrl, 1);
    eq_or((r.exit, r.out.as_str(), r.err.as_str()), (0, "outer-ok\nouter-tail\ntop=0\n", ""), "ctrl out")?;
    eq_or((sh.virt_ms.get(), read(&vfs, b"/c.tail").as_str(), exists(&vfs, b"/c.after")), (50, "in=124\n", false), "ctrl vfs")
}

/// S5-21: `real-sleep` clipping, host-mount redirect flush, concurrent exec isolation and cancellation.
#[test]
fn timeout_real_sleep_host_flush_concurrent_and_cancel() -> Result<(), String> {
    let (sh, _) = shell(&[], &[], G_REAL_SLEEP);
    let mut f = Fiber::spawn(sh.clone(), None, &Opts { script: b"timeout 0.05 sleep 2; echo after=$?", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let mut step = f.run(1);
    let mut sleeps = Vec::new();
    let res = loop {
        match step {
            Step::Done(r) => break r,
            Step::OutOfFuel => step = f.run(1),
            Step::Host { epoch, req: HostReq::Sleep(ms) } => {
                sleeps.push(ms);
                step = f.resume(epoch, Outcome::Completed).map_err(|e| std::format!("{e:?}"))?;
            }
            Step::Host { .. } => return Err(String::from("unexpected host call")),
        }
    };
    let o = collect(&mut f, res);
    eq_or((sleeps, o.out.as_str(), o.exit, sh.virt_ms.get()), (std::vec![50], "after=124\n", 0, 50), "real-sleep clip")?;

    let (sh2, _) = shell(&[], &[], G_REAL_SLEEP);
    let mut fa = Fiber::spawn(sh2.clone(), None, &Opts { script: b"timeout 0.1 sh -c 'sleep 0.04; sleep 0.04; echo A'", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let mut fb = Fiber::spawn(sh2.clone(), None, &Opts { script: b"sleep 5; echo B", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let Step::Host { epoch: ea, req: HostReq::Sleep(40) } = (loop {
        match fa.run(1) { Step::OutOfFuel => {} s => break s }
    }) else { return Err(String::from("expected sleep 40")); };
    let Step::Host { epoch: eb, req: HostReq::Sleep(5000) } = (loop {
        match fb.run(1) { Step::OutOfFuel => {} s => break s }
    }) else { return Err(String::from("expected sleep 5000")); };
    let mut sb = fb.resume(eb, Outcome::Completed).map_err(|e| std::format!("{e:?}"))?;
    let rb = loop {
        match sb {
            Step::Done(r) => break r, Step::OutOfFuel => sb = fb.run(1), Step::Host { .. } => return Err(String::from("b host")),
        }
    };
    let mut sa = fa.resume(ea, Outcome::Completed).map_err(|e| std::format!("{e:?}"))?;
    let ra = loop {
        match sa {
            Step::Done(r) => break r, Step::OutOfFuel => sa = fa.run(1),
            Step::Host { epoch, req: HostReq::Sleep(40) } => sa = fa.resume(epoch, Outcome::Completed).map_err(|e| std::format!("{e:?}"))?,
            Step::Host { .. } => return Err(String::from("a host")),
        }
    };
    eq_or((collect(&mut fb, rb).out.as_str(), collect(&mut fa, ra).out.as_str()), ("B\n", "A\n"), "concurrent fiber isolation")?;

    let mut fc = Fiber::spawn(sh2, None, &Opts { script: b"timeout 10 sleep 10", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let Step::Host { epoch: ec, req: HostReq::Sleep(10_000) } = (loop {
        match fc.run(1) { Step::OutOfFuel => {} s => break s }
    }) else { return Err(String::from("expected sleep 10000")); };
    let cr = fc.cancel(CancelReason::Deadline);
    eq_or((cr.status, cr.exit), (Status::Deadline, 124), "cancel deadline")?;
    eq_or(fc.resume(ec, Outcome::Completed).err(), Some(CallError::BadState), "stale resume after cancel")?;

    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|(_, e)| std::format!("{e:?}"))?;
    vfs.mount_host(b"/m", 1).map_err(|e| std::format!("{e:?}"))?;
    let cfg = Config { profile: 1, grants: G_HOST_FS, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
    let sh3 = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|_| String::from("sh3"))?;
    let mut fh = Fiber::spawn(sh3, None, &Opts { script: b"timeout 1 sh -c 'echo hok' > /m/out; echo $?", ..Opts::default() })
        .map_err(|e| std::format!("{e:?}"))?;
    let (mut wrote, mut step) = (Vec::new(), fh.run(1));
    let rh = loop {
        match step {
            Step::Done(r) => break r, Step::OutOfFuel => step = fh.run(1),
            Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                let mut rep = Vec::new();
                for op in ops.as_slice() {
                    if let BatchOp::WriteFile { data, .. } = op { wrote.extend_from_slice(data); }
                    rep.push(Ok(BatchOk::None));
                }
                step = fh.resume(epoch, Outcome::Fs(&HostList(rep))).map_err(|e| std::format!("{e:?}"))?;
            }
            Step::Host { .. } => return Err(String::from("unexpected host op")),
        }
    };
    eq_or((collect(&mut fh, rh).out.as_str(), wrote.as_slice()), ("0\n", b"hok\n".as_slice()), "host flush")
}

#[cfg(all(test, feature = "split-loader"))]
mod module_launch {
    use super::*;
    use crate::cmd::{CommandKind, CommandSpec};

    fn start_error(_: &mut CmdCtx<'_>, _: KVec<KBytes>) -> Result<CmdPoll, Fail> {
        Err(Fail::Unsupported("jq: synthetic start failure"))
    }

    static ERROR: CommandSpec = CommandSpec {
        name: "jq", kind: CommandKind::Standard, flags: &[], start: start_error,
    };

    #[test]
    fn nested_module_launch_preserves_the_wrapper_continuation() {
        for (fail_start, refuse_module, exit, stdout, stderr) in [
            (false, false, 0, "17\nstatus:0:outer\n", ""),
            (true, false, 1, "", "bash: jq: synthetic start failure\n"),
            (false, true, 126, "", "bash: command module unavailable\n"),
        ] {
            let (sh, _) = shell(&[], &[], 0);
            let mut f = Fiber::spawn(sh, None, &Opts {
                script: b"export X=outer; env X=inner jq -n 17; echo status:$?:$X",
                ..Opts::default()
            }).unwrap();
            let epoch = (0..1000).find_map(|_| match f.run(1) {
                Step::OutOfFuel => None,
                Step::Host { epoch, req: HostReq::Module(1) } => Some(epoch),
                _ => panic!("expected a nested module request"),
            }).expect("nested module request did not arrive");
            assert!(matches!(f.vm.frames.last(), Some(Frame::Nested { .. })));
            assert!(f.vm.simple.is_none());
            assert!(!f.vm.launch.as_ref().unwrap().simple);
            assert_eq!(f.env.get(b"X").unwrap().value.as_slice(), b"inner");

            if fail_start {
                f.vm.launch.as_mut().unwrap().spec = &ERROR;
            }
            let outcome = if refuse_module {
                Outcome::Failed(&[])
            } else {
                f.mark_modules_installed(1);
                Outcome::Completed
            };
            let mut step = Some(f.resume(epoch, outcome).unwrap());
            assert!(f.vm.launch.is_none());
            let res = (0..1000).find_map(|_| match step.take().unwrap_or_else(|| f.run(1)) {
                Step::Done(res) => Some(res),
                Step::OutOfFuel => None,
                Step::Host { .. } => panic!("unexpected host call after installation"),
            }).expect("nested command did not finish");
            let result = collect(&mut f, res);
            assert_eq!((result.exit, result.status, result.out.as_str(), result.err.as_str()),
                (exit, Status::Completed, stdout, stderr));
        }
    }
}
