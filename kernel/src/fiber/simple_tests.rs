//! Native unit tests for L6b-2 simple builtins: `shift`, `dirs`/`pushd`/`popd`, `type`, `wait`, `cd`/`pwd`.
use super::case_tests::{run, run_with};
use crate::fs::Op;

fn check(script: &str, want_out: &str, want_err: &str) {
    let (code, o, e) = run(script);
    assert_eq!((code, o.as_str(), e.as_str()), (0, want_out, want_err), "script: {script}");
}

/// Like `check`, on a volume seeded with the directories the assertions name.
fn check_seeded(script: &str, want_out: &str, want_err: &str) {
    let (code, _, _, o, e, _) = run_with(script, &[], |v| {
        for d in ["/home", "/home/user", "/home/user/sub", "/tmp"] {
            let _ = v.op(Op::Mkdir { path: d.as_bytes(), recursive: true, mode: Some(0o755) });
        }
    });
    assert_eq!((code, o.as_str(), e.as_str()), (0, want_out, want_err), "script: {script}");
}

/// Like `check`, on a volume seeded with an executable and a plain file under `/home/user`.
fn check_typed(script: &str, want_out: &str, want_err: &str) {
    let (code, _, _, o, e, _) = run_with(script, &[], |v| {
        let _ = v.op(Op::Mkdir { path: b"/home/user", recursive: true, mode: Some(0o755) });
        let _ = v.op(Op::WriteFile { path: b"/home/user/xtool", data: b"x\n", offset: None, truncate: true, mode: Some(0o755), mtime_ms: None });
        let _ = v.op(Op::WriteFile { path: b"/home/user/mytool", data: b"x\n", offset: None, truncate: true, mode: Some(0o644), mtime_ms: None });
    });
    assert_eq!((code, o.as_str(), e.as_str()), (0, want_out, want_err), "script: {script}");
}

#[test]
fn shift_drops_positionals_and_syncs() {
    check("set -- a b c; shift; echo \"$#|$1|$2|$*\"", "2|b|c|b c\n", "");
    check("set -- a b; shift 2; echo \"$#|${1-none}\"", "0|none\n", "");
    check("set -- a b; shift 0; echo \"$#|$1\"", "2|a\n", "");
    check("set -- a b; shift +1; echo \"$1\"", "b\n", "");
    check("set -- a b c; shift ' 1x'; echo \"$1\"", "b\n", "");
    check("f(){ shift; echo \"in:$#:$1\"; }; f a b c; echo \"out:$#\"", "in:2:b\nout:0\n", "");
    check("set -- a b; shift 1 2; echo \"$#|$1\"", "1|b\n", "");
}

#[test]
fn shift_errors_leave_params_unchanged() {
    check("set -- a; shift 5; echo \"s:$?:$#:$1\"", "s:1:1:a\n", "bash: shift: shift count out of range\n");
    check("shift; echo \"s:$?\"", "s:1\n", "bash: shift: shift count out of range\n");
    check("set -- a b; shift x; echo \"s:$?:$1\"", "s:1:a\n", "bash: shift: x: numeric argument required\n");
    check("set -- a b; shift -1; echo \"s:$?:$#\"", "s:1:2\n", "bash: shift: -1: numeric argument required\n");
    check("set -- a b; shift -0; echo \"s:$?:$1\"", "s:0:a\n", "");
    check("set -- a; shift 9999999999999999999; echo \"s:$?:$#\"", "s:1:1\n", "bash: shift: shift count out of range\n");
}

#[test]
fn dir_stack_push_pop_and_tilde() {
    // The test shell starts at `/` with no `HOME`; seed the layout the assertions assume.
    let home = "HOME=/home/user; cd /home/user; ";
    check_seeded("dirs; echo \"d:$?\"", "/\nd:0\n", "");
    check_seeded(&format!("{home}pushd /; pwd; dirs; popd; pwd; dirs"), "/ ~\n/\n/ ~\n~\n/home/user\n~\n", "");
    check_seeded(&format!("{home}pushd /; pushd /home; dirs -v; dirs -p; dirs -l"), "/ ~\n/home / ~\n 0  /home\n 1  /\n 2  ~\n/home\n/\n~\n/home / /home/user\n", "");
    check_seeded(&format!("{home}cd /home; dirs; cd /tmp; dirs"), "/home\n/tmp\n", "");
    check_seeded(&format!("{home}pushd /tmp; (cd /; dirs; popd); dirs; pwd"), "/tmp ~\n/ ~\n~\n/tmp ~\n/tmp\n", "");
    check_seeded(&format!("{home}pushd /; pushd /home; pushd; dirs; pwd"), "/ ~\n/home / ~\n~ /home ~ /\n~ /home ~ /\n/home/user\n", "");
    check_seeded("HOME=/home/user; cd /home/user; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; pushd / >/dev/null; dirs -v", " 0  /\n 1  /\n 2  /\n 3  /\n 4  /\n 5  /\n 6  /\n 7  /\n 8  /\n 9  /\n 10  /\n 11  ~\n", "");
    check_seeded("HOME=/; dirs; cd /; dirs; pushd /home; dirs", "~\n~\n/home ~\n/home ~\n", "");
    check_seeded("HOME=/home/user/; cd /home/user; dirs; pushd /home; dirs", "/home/user\n/home /home/user\n/home /home/user\n", "");
    check_seeded("HOME=; cd /home/user; dirs; cd /; dirs", "/home/user\n/\n", "");
}

#[test]
fn dir_stack_errors_and_clear() {
    check("popd; echo \"p:$?\"", "p:1\n", "bash: popd: directory stack empty\n");
    check("pushd; echo \"p:$?\"", "p:1\n", "bash: pushd: no other directory\n");
    check_seeded("HOME=/home/user; cd /home/user; pushd /; pushd; echo \"p:$?\"", "/ ~\np:1\n", "bash: pushd: no other directory\n");
    check("dirs -x; echo \"d:$?\"", "d:2\n", "bash: dirs: -x: invalid option\n");
    check("dirs -lz; echo \"d:$?\"", "d:2\n", "bash: dirs: -z: invalid option\n");
    check("dirs foo; echo \"d:$?\"", "d:1\n", "bash: dirs: too many arguments\n");
    check("pushd / /home; echo \"p:$?\"", "p:2\n", "bash: pushd: too many arguments\n");
    check("popd foo; echo \"p:$?\"", "p:2\n", "bash: popd: too many arguments\n");
    check("pushd -0; echo \"p:$?\"", "p:2\n", "bash: pushd: -0: invalid option\n");
    check("pushd /nonexistent-xyz; echo \"p:$?\"", "p:1\n", "bash: pushd: /nonexistent-xyz: No such file or directory\n");
    check_seeded("HOME=/home/user; cd /home/user; pushd /; dirs -c; dirs; popd; echo \"p:$?\"", "/ ~\n/\np:1\n", "bash: popd: directory stack empty\n");
}

#[test]
fn cd_target_errors_options_and_cdpath() {
    check("cd /nonexistent-xyz; echo \"c:$?\"", "c:1\n", "bash: cd: /nonexistent-xyz: No such file or directory\n");
    check_seeded("cd -L /; pwd; cd -P /home; pwd; cd -e /tmp; pwd", "/\n/home\n/tmp\n", "");
    check_seeded("cd -x /; pwd; cd -- /home; pwd", "/\n/home\n", "");
    check_seeded("cd / /; pwd", "/\n", "");
    check_seeded("HOME=/home/user; cd /; HOME=; cd; pwd", "/\n", "");
    check_seeded("cd /home/user; cd ''; echo \"c:$?\"; pwd", "c:0\n/home/user\n", "");
    check_seeded("CDPATH=/home; cd user; pwd", "/home/user\n/home/user\n", "");
    check("CDPATH=; cd user; echo \"c:$?\"", "c:1\n", "bash: cd: user: No such file or directory\n");
    check_seeded("cd /home/user; CDPATH=/nonexistent; cd sub; pwd", "/home/user/sub\n", "");
    check_seeded("cd /home/user; pwd -P; pwd -L; pwd -x extra", "/home/user\n/home/user\n/home/user\n", "");
}

#[test]
fn type_classification_and_modes() {
    check("type ls; type echo; type cd; type if; type sextet-xyz 2>/dev/null; echo \"t:$?\"", "ls is /usr/bin/ls\necho is a shell builtin\ncd is a shell builtin\nif is a shell keyword\nt:1\n", "");
    check("type nonexistent-xyz; echo \"t:$?\"", "t:1\n", "bash: type: nonexistent-xyz: not found\n");
    check("type -a ls; type -a echo", "ls is /usr/bin/ls\nls is /bin/ls\necho is a shell builtin\necho is /usr/bin/echo\necho is /bin/echo\n", "");
    check("type -t ls; type -t echo; type -t cd; type -t if; type", "file\nbuiltin\nbuiltin\nkeyword\n", "");
    check("f(){ echo hi; echo bye; }; type f; type -t f", "f is a function\nf () \n{ \n    echo hi; echo bye\n}\nfunction\n", "");
    check("type -p ls; type -p echo; echo \"p:$?\"", "/usr/bin/ls\np:0\n", "");
    check("type -p nonexistent-xyz; echo \"t:$?\"", "t:1\n", "");
    check("type -P nonexistent-xyz ls; echo \"t:$?\"", "/usr/bin/ls\nt:1\n", "");
    check("type -t nonexistent-xyz; echo \"t:$?\"", "t:1\n", "");
    check("type /usr/bin/ls; echo \"t:$?\"", "t:1\n", "");
    check("type ./ls; echo \"t:$?\"", "t:1\n", "bash: type: ./ls: not found\n");
    check("type -- ls; type -x ls", "ls is /usr/bin/ls\nls is /usr/bin/ls\n", "");
    check_typed("cd /home/user; PATH=/home/user; type mytool; s=$?; PATH=/usr/bin:/bin; echo \"t:$s\"", "t:1\n", "bash: type: mytool: not found\n");
    check_typed("cd /home/user; PATH=/home/user; type xtool; type -a xtool; type -p xtool; type -t xtool", "xtool is /home/user/xtool\nxtool is /home/user/xtool\n/home/user/xtool\nfile\n", "");
    check_typed("cd /home/user; PATH=:; type xtool; s=$?; PATH=/usr/bin:/bin; echo \"t:$s\"", "t:1\n", "bash: type: xtool: not found\n");
    check_typed("cd /home/user; PATH=/nope; type ls; s=$?; PATH=/usr/bin:/bin; echo \"t:$s\"", "ls is /usr/bin/ls\nt:0\n", "");
    check_typed("cd /home/user; type /home/user/xtool; echo \"t:$?\"", "/home/user/xtool is /home/user/xtool\nt:0\n", "");
    check_typed("cd /home/user; type /home/user/mytool; echo \"t:$?\"", "t:1\n", "");
    check_typed("cd /home/user; type ./xtool; type -t ./mytool; echo \"t:$?\"", "./xtool is ./xtool\nt:1\n", "");
    check_typed("type -P echo; type -P if; echo \"t:$?\"", "/usr/bin/echo\nt:1\n", "");
}

#[test]
fn wait_accepts_all_operands() {
    check("wait; echo \"w:$?\"; wait 12345; echo \"w:$?\"; wait -n x %1; echo \"w:$?\"", "w:0\nw:0\nw:0\n", "");
}
