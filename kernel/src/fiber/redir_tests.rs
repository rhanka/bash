//! Native unit tests for L5-3a redirections, compound redirs, Step-6 exec, and V17-V20.
use super::array::I_FILE_DESC;
use super::case_tests::{out, run, run_with};
use crate::fiber::Status;
use crate::fs::Op;

#[test]
fn limit_index_max_file_descriptors() {
    assert_eq!(crate::limits::LIMITS[I_FILE_DESC].name, "maxFileDescriptors");
}

#[test]
fn case28_order_dup_and_single_expansion() {
    let s = "{ echo a; echo b; } >/a 2>&1; { echo o; echo e >&2; } 2>&1 >/b; \
             echo x >/c >/d; cat /a; echo --; cat /b; echo --; cat /c /d; : >f$((n+=1)); echo n:$n";
    let (code, o, err) = run(s);
    assert_eq!((code, o.as_str(), err.as_str()), (0, "e\na\nb\n--\no\n--\nx\nn:1\n", ""));
}

#[test]
fn case29_append_clobber_noclobber_and_dev_null() {
    let s = "echo 1 >f; echo 2 >>f; set -C; echo 3 >f; echo s:$?; echo 4 >|f; \
             echo 5 >>f; echo 6 >/dev/null; echo 7 &>>f; cat f";
    let (code, o, err) = run(s);
    assert_eq!((code, o.as_str(), err.as_str()), (0, "s:1\n4\n5\n7\n", "bash: f: cannot overwrite existing file\n"));
}

#[test]
fn case30_numeric_fds_persistent_and_v20_offset() {
    let s = "exec 3>/o; echo a >&3; echo b >&3; exec 3>&-; echo c >&3; echo s:$?; cat /o; \
             printf init >/ap; exec 3>/ap; printf mid >>/ap; printf w3 >&3; exec 3>&-; cat /ap; \
             exec 20>/p; echo p >&20; cat /p";
    let (code, o, err) = run(s);
    assert_eq!((code, o.as_str(), err.as_str()), (0, "s:1\na\nb\nw3dp\n", "bash: 3: Bad file descriptor\n"));
}

#[test]
fn case31_input_fd_shared_offset() {
    let s = "printf 'l1\\nl2\\nl3\\n' >/in; exec 3</in; exec 4<&3; cat <&4; echo --; cat <&3; echo s:$?";
    assert_eq!(run(s), (0, "l1\nl2\nl3\n--\ns:0\n".into(), "".into()));
}

#[test]
fn case32_move_and_close_fds() {
    let s = "exec 5>/m; exec 6>&5-; echo x >&5; echo s:$?; echo y >&6; cat /m; \
             echo o 1>&2-; : 7>&-; echo closed-unopened:$?; echo bad 1>&-; echo c1:$?; \
             echo drop >&2 2>&-; echo c2:$?";
    let (code, o, err) = run(s);
    assert_eq!(code, 0);
    assert_eq!(o, "s:1\ny\nclosed-unopened:0\nc1:1\nc2:0\n");
    assert_eq!(err, "bash: 5: Bad file descriptor\no\nbash: echo: write error: Bad file descriptor\ndrop\n");
}

#[test]
fn case35_heredoc_herestring_and_ro_fd1() {
    let s = "x=$'\\tfrom_var'\ncat <<-EOF\n\tindented\n$x\n\tEOF\n\
             cat 3<<<\"three\" <&3\necho hi 1<<EOF\nin\nEOF\necho w:$?\ncat <<< *";
    let (code, o, err) = run(s);
    assert_eq!((code, o.as_str(), err.as_str()), (0, "indented\nfrom_var\nthree\nw:1\n*\n", "bash: echo: write error: Bad file descriptor\n"));
}

#[test]
fn case36_compound_redirs_all_10_kinds() {
    let s = "{ echo grp; } >/k0; if true; then echo if; fi >/k1; for i in 1 2; do echo $i; done >/k2; \
             for ((i=0;i<2;i++)); do echo cf$i; done >/k2b; i=0; while (( i < 2 )); do echo w$i; i=$((i+1)); done >/k3; \
             until (( i == 0 )); do echo u$i; i=$((i-1)); done >/k3b; case a in a) echo c;; esac >/k4; \
             ( echo sub ) >/k5; [[ a ]] >/k6; (( 1 )) >/k7; cat /k0 /k1 /k2 /k2b /k3 /k3b /k4 /k5 /k6 /k7";
    assert_eq!(run(s), (0, "grp\nif\n1\n2\ncf0\ncf1\nw0\nw1\nu2\nu1\nc\nsub\n".into(), "".into()));
}

#[test]
fn case39_failure_transactions_and_for_coverage() {
    let s = "for i in 1; do echo x; done >/o1 </nosuch; echo s:$?; \
             for i in 1; do echo y; done </nosuch >/o2; [[ -e /o2 ]] || echo no-o2; \
             for i in 1; do :; done 2>/e.txt </nosuch; cat /e.txt; \
             : >/a1 </nosuch >/b1; [[ -e /a1 && ! -e /b1 ]] && echo partial";
    let (code, _, _, o, err, cov) = run_with(s, &[], |_| {});
    assert_eq!(code, 0);
    assert_eq!(o, "s:1\nno-o2\nbash: /nosuch: No such file or directory\npartial\n");
    assert_eq!(err, "bash: /nosuch: No such file or directory\n".repeat(3));
    assert_eq!(cov.iter().filter(|&&c| c == "bash:cmd:For").count(), 3);
}

#[test]
fn case40_exec_persistent_std_and_step6_precedence() {
    assert_eq!(run("exec >/all; echo one; echo two; exec >&2; cat /all"), (0, "".into(), "one\ntwo\n".into()));
    assert_eq!(run("printf 'p\\nq\\n' >/pi; exec </pi; echo mid; cat"), (0, "mid\np\nq\n".into(), "".into()));
    assert_eq!(
        run("exec 1>&-; echo gone; : 3>&1; echo $? >&2"),
        (0, "".into(), "bash: echo: write error: Bad file descriptor\nbash: 1: Bad file descriptor\n1\n".into()),
    );
    let s = "exec() { echo FN_EXEC; }; runner=exec; $runner >/r; cat /r; unset -f exec; exec -- echo replaced; echo unreachable";
    let (code, _, _, o, err, cov) = run_with(s, &[], |_| {});
    assert_eq!((code, o.as_str(), err.as_str()), (0, "FN_EXEC\nreplaced\n", ""));
    assert!(cov.contains(&"bash:builtin:exec"));
}

#[test]
fn case41_dev_paths_and_vfs_error_strings() {
    let s = "echo a >/dev/stdout; echo b >/dev/stderr; echo c >/dev/null; echo d >/dev/full; echo s1:$?; \
             echo e >/; echo s2:$?; echo e2 3>/; echo s2b:$?; cat </nosuch; echo s3:$?; cat </d; echo s3b:$?; \
             x='a b'; echo f >$x; echo s4:$?; echo f2 <&word; echo s4b:$?; echo g >>$empty; echo s5:$?; \
             echo h >$'ab\\0cd'; echo s6:$?; shopt -s failglob; echo i >/nomatch_*; echo s7:$?; \
             shopt -u failglob; echo j 2>&/only2; cat /only2";
    let (code, _, _, o, err, _) = run_with(s, &[], |vfs| {
        vfs.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).unwrap();
    });
    assert_eq!(code, 0);
    assert_eq!(o, "a\ns1:1\ns2:1\ns2b:1\ns3:1\ns3b:1\ns4:1\ns4b:1\ns5:1\ns6:1\ns7:1\nj\n");
    assert_eq!(
        err,
        "b\nbash: /dev/full: No space left on device\nbash: /: Is a directory\nbash: /: Is a directory\n\
         bash: /nosuch: No such file or directory\nbash: /d: No such file or directory\n\
         bash: $x: ambiguous redirect\nbash: word: ambiguous redirect\nbash: : Is a directory\n\
         bash: abcd: No such file or directory\nbash: no match: /nomatch_*\n",
    );
}

#[test]
fn case42_fd_cap_and_move_net_zero() {
    let (code, status, lim, o, err, _) = run_with("exec 3>/held; : 4>/excess; printf after", &[("maxFileDescriptors", 1)], |_| {});
    assert_eq!((code, status, lim.as_deref(), o.as_str()), (126, Status::LimitExceeded, Some("maxFileDescriptors"), ""));
    assert_eq!(err, "bash: too many open file descriptors (max 1)\n");
    let (c2, _, _, o2, err2, _) = run_with("exec 5>/m; exec 6>&5-; echo ok >&6; cat /m", &[("maxFileDescriptors", 1)], |_| {});
    assert_eq!((c2, o2.as_str(), err2.as_str()), (0, "ok\n", ""));
}

#[test]
fn div_v17_v18_v19_v20_registered_divergences() {
    assert_eq!(out("{ echo 1; nosuch; echo 2; } >/f 2>&1; cat /f"), "1\nbash: nosuch: command not found\n2\n");
    assert_eq!(out("{ echo a; echo b >>/g; } >/g; cat /g"), "a\nb\n");
    let (c, o, err) = run("exec 99999999999>/big; echo s:$?; exec 4294967295>/max; echo t:$?; \
                           exec 4294967294>/ok; echo u:$?; echo v >&4294967294; cat /ok; \
                           [[ ! -e /big && ! -e /max ]] && echo clean");
    assert_eq!((c, o.as_str(), err.as_str()), (0, "s:1\nt:1\nu:0\nv\nclean\n", "bash: 99999999999: Bad file descriptor\nbash: 4294967295: Bad file descriptor\n"));
    let s78 = "{ printf E >&2; printf O; } >/h1 2>/h1; cat /h1; echo --; \
               { printf OOOOO; printf E >&2; } >/h2 2>/h2; cat /h2; echo --; \
               { printf OOOOO; } >/h3 2>/h3; cat /h3";
    assert_eq!(out(s78), "O--\nEOOOO--\nOOOOO");
}
