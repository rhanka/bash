//! Native unit tests for L5-3b VFS semantics: `{var}`, `<>` `ReadWrite`, funcdef redirs, subshells.
use super::case_tests::{out, run, run_with};
use super::fdtab::{FdEntry, FdTable, FdUndo};
use super::Fail;
use crate::fs::Op;
use crate::mem::{Budget, LimitId};

#[test]
fn case33_readwrite_overwrite_create_and_shared_offset() {
    let s = "printf abcdef >f; { echo X; echo Y >&2; } 1<>f 2>&1; cat f; : <>new; [[ -e new ]] && echo created; exec 3<>f; cat <&3; exec 3>&-";
    assert_eq!(run(s), (0, "X\nY\nefcreated\nX\nY\nef".into(), "".into()));
    let s2 = "printf abcdef >/rw; exec 3<>/rw; printf Z >&3; cat <&3; printf W >&3; exec 3>&-; echo; cat /rw";
    assert_eq!(out(s2), "bcdef\nZbcdefW");
}

#[test]
fn readwrite_devices_and_directory_error() {
    let (c, _, _, o, err, _) = run_with("echo x <>/dev/null; cat <>/dev/zero; : <>/dev/full; echo f:$?; : <>/d; echo d:$?", &[], |vfs| {
        vfs.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).unwrap();
    });
    assert_eq!((c, o.as_str()), (0, "x\nf:1\nd:1\n"));
    assert_eq!(err, "bash: /dev/full: No space left on device\nbash: /d: No such file or directory\n");
}

#[test]
fn case34_fd_variables_scoped_bare_persistent_and_readonly() {
    let s = "{v}>/fv; echo \"v=$v\"; echo hi >&$v; {w}>/fw; echo \"w=$w\"; {v}>&-; echo z >&$v; echo s:$?; \
             {b}>/bare; printf '[%s]' \"$b\"; echo; exec {p}>/pfv; echo \"p=$p\"; echo persist >&$p; \
             exec {p}>&-; echo gone >&$p; echo ps:$?; cat /fv /pfv; readonly ro=1; {ro}>/ro_out; echo unreachable";
    let (c, o, err) = run(s);
    assert_eq!((c, o.as_str()), (1, "v=\nw=\ns:1\n[]\np=10\nps:1\npersist\n"));
    assert_eq!(err, "bash: : Is a directory\nbash: : Is a directory\nbash: 10: Bad file descriptor\nbash: ro: readonly variable\n");
    assert_eq!(out(": {s}>/sf; echo $s; echo hi >&$s; : {s}>&-; echo z 2>/dev/null >&$s; echo $?; cat /sf"), "10\n1\nhi\n");
}

#[test]
fn fd_var_readonly_inside_subshell_exits_only_subshell() {
    let (c, o, err) = run("( readonly ro=1; >/before {ro}>/ro_out; echo no ); echo after:$?; [[ -e /before && ! -e /ro_out ]] && echo ok");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "after:1\nok\n", "bash: ro: readonly variable\n"));
}

#[test]
fn fd_var_monotonic_skip_open_close_and_move_net_zero() {
    assert_eq!(out("exec 10>/ten; exec {v}>/v; echo $v; exec {w}>/w; echo $w; exec {v}>&-; exec {x}>/x; echo $x"), "11\n12\n13\n");
    let (c, _, _, o, err, _) = run_with("exec 3>/m; exec {v}>&3-; echo ok >&$v; cat /m", &[("maxFileDescriptors", 1)], |_| {});
    assert_eq!((c, o.as_str(), err.as_str()), (0, "ok\n", ""));
    let (c2, o2, err2) = run("bad=abc; exec {bad}>&-; echo s:$?; exec {s}>&/single; echo ok >&$s; cat /single");
    assert_eq!((c2, o2.as_str(), err2.as_str()), (0, "s:1\nok\n", "bash: abc: Bad file descriptor\n"));
}

#[test]
fn fd_var_rollback_on_later_redir_failure() {
    let (c, o, err) = run(": {v}>/a </nosuch; echo \"s:$?:[${v-u}]\"; exec {w}>/b; echo \"w:$w\"; [[ -e /a ]] && echo kept");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "s:1:[u]\nw:10\nkept\n", "bash: /nosuch: No such file or directory\n"));
}

#[test]
fn fd_var_saturation_at_u32_max_minus_1() {
    crate::mem::testing::reset(super::case_tests::CEIL);
    let live = Budget::root(LimitId(1), 64 * 1024).unwrap();
    let mut fds = FdTable::new_in(&live);
    fds.next_var_fd = u32::MAX - 1;
    let fd = fds.alloc_var_fd(false, 100).unwrap();
    assert_eq!(fd, u32::MAX - 1);
    let mut undo = FdUndo::new_in(&live, None);
    fds.set(fd, FdEntry::Null, true, &mut undo).unwrap();
    fds.advance_var_fd(fd);
    assert_eq!(fds.next_var_fd, u32::MAX - 1);
    assert!(matches!(fds.alloc_var_fd(false, 100), Err(Fail::FdLimit(100))));
}

#[test]
fn case38_function_definition_redirs_reopen_and_unwind() {
    let s = "printf 'f1\\nf2\\n' >/fin; fn() { cat; } </fin; fn; fn; g() { echo out; return 3; } >/gout; g; echo s:$?; cat /gout";
    assert_eq!(run(s), (0, "f1\nf2\nf1\nf2\ns:3\nout\n".into(), "".into()));
    let (c, o, err) = run("bad() { echo nope; } </nosuch; bad; echo s:$?");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "s:1\n", "bash: /nosuch: No such file or directory\n"));
}

#[test]
fn case79_subshell_slot_isolation_and_shared_offsets() {
    let s = "exec 3>/subf; (printf sub >&3; exec 3>&-); printf par >&3; exec 3>&-; cat /subf; echo; \
             printf 'keep\\n' >/unl; exec 4</unl; cat <&4 | :; exec 4</unl; (cat <&4 >/dev/null); cat <&4";
    assert_eq!(run(s), (0, "subpar\n".into(), "".into()));
    assert_eq!(out("printf abcd >/rws; exec 3<>/rws; (printf X >&3); printf Y >&3; exec 3>&-; cat /rws"), "XYcd");
}
