//! Native unit tests for L9a-2 S1 (§3.1, §3.2): same-fiber nested argv entry, return and unwind.
//! The requester is the test-only `__nested`/`__nestede` command, so nothing here ships and the
//! module needs `--features test-commands`.
use super::super::*;
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, HostKind, HostStat, Ok_, Op, Vfs};
use crate::shell::{Config, Shell, G_HOST_FS};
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
fn nested_empty_stdin_policy_keeps_the_wrapper_stream() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(sh, "printf 'one\\ntwo\\n' | { __nestede cat; cat; }", 1);
    assert_eq!(r.out, "one\ntwo\n");
    assert_eq!(r.err, "");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}

/// A child `exit` ends only the nested scope, including under a pipeline stage wrapper.
#[test]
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
fn nested_loop_jump_leaves_the_wrapper_loop_alone() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run(sh, "for i in 1 2; do __nested break; __nested continue; echo \"[$i]\"; done");
    assert_eq!((r.out.as_str(), r.err.as_str()), ("[1]\n[2]\n", ""));
}

/// 06: a builtin that suspends inside the child scope resumes on the phase it was parked on, so the
/// continuation reads the status it leaves instead of rerunning an empty command word.
#[test]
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
fn nested_depth_charges_the_inner_scope() {
    let (sh, _) = shell(&[], &[("maxExecDepth", 1)], 0);
    let r = run_fuel(sh, "__nested eval '__nested echo inner'; echo after", 1);
    assert_eq!(r.limit.as_deref(), Some("maxExecDepth"));
    assert_eq!((r.exit, r.status, r.out.as_str()), (126, Status::LimitExceeded, ""));
}

/// 11: the child scope's command word never reaches the caller's shell functions (§3.1).
#[test]
fn nested_lookup_skips_functions() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run_fuel(sh, "f() { echo fn; }; __nested f; echo \" st=$?\"", 1);
    assert_eq!((r.out.as_str(), r.err.as_str()), (" st=127\n", "bash: f: command not found\n"));
}

/// 12: the child's own `EXIT` trap resolves inside the scope that set it (§3.1): it runs with the
/// child's status before the parent state returns, and the parent's trap is only back afterwards.
#[test]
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

/// V64 (pending-L6a-3): a `PATH` hit or an explicit executable file answers `command not found`
/// here instead of running the script, at the top level and in the child scope alike. A special
/// builtin and a regular one both win in the two engines, and a non-executable file is no command
/// in either, so the row stays narrow.
#[test]
fn div_v64_executable_files_wait_for_l6a_3() {
    let files: [(&[u8], &[u8]); 2] = [
        (b"/work/echo", b"#!/bin/sh\nprintf 'ext-echo\\n'\n"),
        (b"/work/plain", b"plain\n"),
    ];
    let cases = [
        ("chmod +x /work/echo; PATH=/work:$PATH; echo hi", "", "bash: echo: command not found\n", 127),
        ("chmod +x /work/echo; PATH=/work:$PATH; __nested echo hi", "", "bash: echo: command not found\n", 127),
        ("chmod +x /work/echo; PATH=/work:$PATH; /work/echo x", "", "bash: /work/echo: command not found\n", 127),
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

#[test]
fn nested_review_r3_returns_the_child_status() -> Result<(), String> {
    let cases = [
        (
            r#"__nested eval "trap 'echo bye:\$?; exit 9; echo nope' EXIT; exit 3"; echo "wrapper:$?""#,
            "bye:3\nwrapper:9\n",
            "",
        ),
        ("__nested command echo hi; echo st=$?", "st=127\n", "bash: command: command not found\n"),
        ("__nested read R; echo st=$?", "st=127\n", "bash: read: command not found\n"),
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
