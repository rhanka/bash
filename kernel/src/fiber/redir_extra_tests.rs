//! Additional native unit tests for L5-3a redirections: bare status, unwinds, zero-alloc undo.
use super::case_tests::{out, run, run_with};
use super::fdtab::{FdEntry, FdTable, FdUndo};
use super::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code, Vfs};
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};

#[test]
fn bare_redirection_exit_status() {
    assert_eq!(out(">/f; echo $?; [[ -e /f ]] && echo ok"), "0\nok\n");
    assert_eq!(out("x=$(false) >/f; echo $?"), "1\n");
    assert_eq!(out("echo a >/in; x=$(false) </in; echo $?"), "0\n");
    let (c, o, err) = run("</nosuch; echo $?");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "1\n", "bash: /nosuch: No such file or directory\n"));
}

#[test]
fn direction_incompatible_dup_and_high_target_bounds() {
    let (c, o, err) = run("echo hi >/in; exec 3</in; echo x >&3; echo a:$?; \
                           exec 4>/out; cat <&4; echo b:$?; echo z >&4294967295; echo c:$?");
    assert_eq!((c, o.as_str()), (0, "a:1\nb:1\nc:1\n"));
    assert_eq!(err, "bash: 3: Bad file descriptor\nbash: 4: Bad file descriptor\nbash: 4294967295: Bad file descriptor\n");
}

#[test]
fn prefix_assignments_undone_on_exec_and_failed_redir() {
    assert_eq!(out("x=top; x=tmp exec 3>/dev/null; echo $x"), "top\n");
    assert_eq!(out("x=top; x=tmp echo hi 2>/dev/null </nosuch; echo $x"), "top\n");
}

#[test]
fn literal_assign_builtin_respects_redirs() {
    assert_eq!(out("f(){ local a=1; local >/loc; }; f; cat /loc"), "a=1\n");
    let (c, o, err) = run("export v=bad </nosuch; echo \"s:$?:${v-unset}\"");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "s:1:unset\n", "bash: /nosuch: No such file or directory\n"));
}

#[test]
fn subshell_redir_isolation_and_empty_subshell() {
    assert_eq!(out("( exec 3>/s; echo in >&3 ) >/out; echo x 2>/dev/null >&3; echo s:$?; cat /s"), "s:1\nin\n");
    assert_eq!(out("( ) >/empty; [[ -e /empty ]] && echo created"), "created\n");
}

#[test]
fn function_def_redirs_not_evaluated_at_definition_time() {
    assert_eq!(out("f() { echo hi; } >/notyet; [[ -e /notyet ]] || echo clean"), "clean\n");
}

#[test]
fn compound_unwind_restores_fds_on_break_and_return() {
    assert_eq!(out("for i in 1 2; do echo $i; break; done >/f; echo after; cat /f"), "after\n1\n");
    assert_eq!(out("f() { { echo a; return 3; } >/f; }; f; echo r:$?; cat /f"), "r:3\na\n");
}

#[test]
fn redirected_subshell_break_and_exit_in_loop() {
    assert_eq!(out("for i in 1 2; do (break; echo no) >/f; echo $i; done; cat /f"), "1\n2\n");
    assert_eq!(out("for i in 1 2; do (echo b$i; break; echo no) >>/g; echo $i; done; cat /g"), "1\n2\nb1\nb2\n");
    assert_eq!(out("(exit 7; echo no) >/h; echo $?; cat /h"), "7\n");
    assert_eq!(out("for i in 1 2; do (echo e$i; exit 7; echo no) >>/e; echo $i:$?; done; cat /e"), "1:7\n2:7\ne1\ne2\n");
}

#[test]
fn pipeline_and_subst_share_fdtable_cleanly() {
    assert_eq!(out("echo hi | { cat; cat; }"), "hi\n");
    assert_eq!(out("echo hi | (cat; cat)"), "hi\n");
    assert_eq!(out("{ x=$(echo out; echo err >&2); } 2>/e; echo \"[$x]\"; cat /e"), "[out]\nerr\n");
    assert_eq!(out("echo both >&/bf; cat /bf"), "both\n");
}

#[test]
fn dev_zero_random_stdin_and_closed_stderr() {
    assert_eq!(out("cat </dev/zero; echo z:$?; cat </dev/urandom; echo r:$?"), "z:0\nr:0\n");
    assert_eq!(run("exec 2>&-; echo ok"), (0, "ok\n".into(), "".into()));
    assert_eq!(run("echo err >&2; echo a:$?"), (0, "a:0\n".into(), "err\n".into()));
    let (c, o, err) = run("exec 2>&-; printf '' >&2; echo a:$?; nosuch; echo b:$?");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "a:1\nb:127\n", ""));
}

#[test]
fn fd_undo_zero_alloc_under_frozen_live_budget() {
    crate::mem::testing::reset(super::case_tests::CEIL);
    let live = Budget::root(LimitId(1), 64 * 1024).unwrap();
    let mut fds = FdTable::new_in(&live);
    let mut u0 = FdUndo::new_in(&live, None);
    fds.set(3, FdEntry::Null, false, &mut u0).unwrap();
    fds.set(4, FdEntry::Null, false, &mut u0).unwrap();
    fds.commit_persistent(u0);
    let mut u1 = FdUndo::new_in(&live, None);
    fds.close(3, false, &mut u1).unwrap();
    // Freeze the budget at its exact current usage: restoring fd 3 must allocate 0 bytes.
    live.set_cap(live.used());
    fds.restore(u1);
    assert!(fds.has_user(3));
    assert!(fds.has_user(4));
}

#[test]
fn long_redirect_target_enforces_pilot_and_string_caps() {
    let at_cap = std::format!("echo ok >/{}; cat /{}", "a".repeat(1023), "a".repeat(1023));
    assert_eq!(out(&at_cap), "ok\n");
    let over = std::format!("echo ok >/{}", "a".repeat(1024));
    let (c, st, lim, _, _, _) = run_with(&over, &[], |_| {});
    assert_eq!((c, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxStringLength")));
    let (c, st, lim, _, _, _) = run_with(&at_cap, &[("maxStringLength", 64)], |_| {});
    assert_eq!((c, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxStringLength")));
}

#[test]
fn dup_out_non_numeric_and_elided_cmd_redirs() {
    assert_eq!(out("{ echo o; echo e >&2; } >&/both; cat /both"), "o\ne\n");
    assert_eq!(out("empty=''; $empty >/elided; [[ -e /elided ]] && echo ok"), "ok\n");
    let (c, o, err) = run("exec 3>/f; exec 3>&3-; echo still >&3; cat /f");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "still\n", ""));
}

#[test]
fn fd_undo_reassign_then_close_at_capacity_restores_zero_alloc() {
    crate::mem::testing::reset(super::case_tests::CEIL);
    let live = Budget::root(LimitId(1), 64 * 1024).unwrap();
    let mut fds = FdTable::new_in(&live);
    let mut u0 = FdUndo::new_in(&live, None);
    fds.set(3, FdEntry::Stdout, true, &mut u0).unwrap();
    for fd in 4..=6 { fds.set(fd, FdEntry::Null, true, &mut u0).unwrap(); }
    fds.commit_persistent(u0);
    assert_eq!(fds.user.len(), fds.user.capacity());

    // Scenario 1 (report): `{ exec 9>/b; } 3>/x 3>&-` reassigns then closes fd 3 in one undo.
    let mut u1 = FdUndo::new_in(&live, None);
    fds.set(3, FdEntry::Null, false, &mut u1).unwrap();
    fds.close(3, false, &mut u1).unwrap();
    let mut u_inner = FdUndo::new_in(&live, None);
    fds.set(9, FdEntry::Null, true, &mut u_inner).unwrap();
    fds.commit_persistent(u_inner);
    live.set_cap(live.used());
    fds.restore(u1);
    assert!(matches!(fds.get(3), Some(FdEntry::Stdout)));
    for fd in [4, 5, 6, 9] { assert!(fds.has_user(fd)); }

    // Scenario 2: `{ exec 3>&-; exec 10>/c; } 3>/x` closes fd 3 persistently inside the body.
    live.set_cap(64 * 1024);
    let mut u2 = FdUndo::new_in(&live, None);
    fds.set(3, FdEntry::Null, false, &mut u2).unwrap();
    let mut u_c = FdUndo::new_in(&live, None);
    fds.close(3, true, &mut u_c).unwrap();
    fds.commit_persistent(u_c);
    let mut u_o = FdUndo::new_in(&live, None);
    fds.set(10, FdEntry::Null, true, &mut u_o).unwrap();
    fds.commit_persistent(u_o);
    live.set_cap(live.used());
    fds.restore(u2);
    assert!(matches!(fds.get(3), Some(FdEntry::Stdout)));
    assert!(fds.has_user(10));

    assert_eq!(out("exec 3>/a; { exec 9>/b; } 3>/x 3>&-; echo ok >&3; echo nine >&9; cat /a /b"), "ok\nnine\n");
}

#[test]
fn literal_assign_builtin_closed_stdout_reports_cmd_and_status() {
    let (c, o, err) = run("f() { local a=1; local 1>&-; echo $?; }; f; echo after");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "1\nafter\n", "bash: local: write error: Bad file descriptor\n"));
    let (c2, o2, err2) = run("f() { local a=1; local 1>&- 2>&-; echo $?; }; f; echo ok >&2");
    assert_eq!((c2, o2.as_str(), err2.as_str()), (0, "1\n", "ok\n"));
}

#[test]
fn host_mount_write_failure_to_failing_stderr_does_not_loop() {
    struct List<'a>(std::vec::Vec<BatchResult<'a>>);
    impl<'a> BatchList<'a, BatchResult<'a>> for List<'a> {
        fn len(&self) -> usize { self.0.len() }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            self.0.get(i).map(|r| match r {
                Ok(BatchOk::None) => Ok(BatchOk::None),
                Err((c, m)) => Err((*c, *m)),
                _ => unreachable!(),
            })
        }
    }
    let run_failing = |script: &str| -> (i32, Status, std::string::String, std::string::String, usize) {
        crate::mem::testing::reset(super::case_tests::CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        vfs.mount_host(b"/m", 1).unwrap();
        let sh = KRc::try_new_in(Shell::create(vfs, &Config { profile: 1, grants: G_HOST_FS, ..Config::default() }, super::case_tests::CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        let (mut failed_writes, mut step) = (0usize, f.run(200_000));
        let res = loop {
            match step {
                Step::Done(r) => break r,
                Step::OutOfFuel => step = f.run(200_000),
                Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                    let mut replies: std::vec::Vec<BatchResult<'_>> = std::vec::Vec::new();
                    for op in ops.iter() {
                        match op {
                            BatchOp::WriteFile { data, .. } if data.is_empty() => replies.push(Ok(BatchOk::None)),
                            BatchOp::WriteFile { .. } => { failed_writes += 1; replies.push(Err((Code::Io, b""))); }
                            _ => panic!("unexpected op"),
                        }
                    }
                    step = f.resume(epoch, Outcome::Fs(&List(replies))).unwrap();
                }
                Step::Host { .. } => panic!("unexpected host"),
            }
        };
        let (mut o, mut e) = (std::vec::Vec::new(), std::vec::Vec::new());
        f.drain_output(false, 65536, |c| o.extend_from_slice(c));
        f.drain_output(true, 65536, |c| e.extend_from_slice(c));
        (res.exit, res.status, std::string::String::from_utf8_lossy(&o).into(), std::string::String::from_utf8_lossy(&e).into(), failed_writes)
    };
    assert_eq!(run_failing("echo x >/m/f 2>&1; echo s:$?; echo after >&2"), (0, Status::Completed, "s:1\n".into(), "after\n".into(), 2));
    assert_eq!(run_failing("echo x >/m/a 2>/m/b; echo s:$?; echo after >&2"), (0, Status::Completed, "s:1\n".into(), "after\n".into(), 2));
}
