//! Native unit tests for L5-4 `xtrace`/`PS4`, `verbose`, `noexec`, containment & unwind matrix.
use super::super::super::case_tests::{out, run, run_with};
use super::xtrace_quote;
use crate::fiber::Status;
use crate::mem::{Budget, KBytes, LimitId};

#[test]
fn xtrace_quoting_rules_all_classes() {
    let b = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let q = |s: &[u8]| { let mut o = KBytes::new_in(&b); xtrace_quote(s, &mut o).unwrap(); std::string::String::from_utf8(o.as_slice().to_vec()).unwrap() };
    assert_eq!(q(b"plain"), "plain");
    assert_eq!(q(b""), "''");
    assert_eq!(q(b"b c"), "'b c'");
    assert_eq!(q(b"it's"), "\"it's\"");
    assert_eq!(q(b"t\tx"), "$'t\\tx'");
    assert_eq!(q(b"q\\x"), "$'q\\\\x'");
    assert_eq!(q(b"a\nb"), "$'a\\nb'");
    assert_eq!(q(b"a=b"), "'a=b'");
    assert_eq!(q(b"a*b"), "'a*b'");
}

#[test]
fn xtrace_commands_assigns_ps4_and_redirs() {
    let s = "set -x; echo a 'b c' '' \"it's\" $'t\\tx' 'q\\x'; x=$'v w'; f(){ :; }; f arg; [[ a ]]; \
             echo hi 2>/dev/null; echo to-out 2>&1; PS4='>> '; echo ps4; PS4=''; echo bare_ps4; set +x";
    let (code, o, e) = run(s);
    assert_eq!(code, 0);
    assert_eq!(o, "a b c  it's t\tx q\\x\nhi\n+ echo to-out\nto-out\nps4\nbare_ps4\n");
    assert_eq!(e, "+ echo a 'b c' '' \"it's\" $'t\\tx' $'q\\\\x'\n+ x=v w\n+ f arg\n+ :\n+ PS4=>> \n>> echo ps4\n>> PS4=\necho bare_ps4\nset +x\n");
}

#[test]
fn xtrace_skips_step6_redir_only_exec() {
    let (code, o, e) = run("set -x; exec 3>/f; echo hi >&3; exec 3>&-; set +x; cat /f");
    assert_eq!((code, o.as_str()), (0, "hi\n"));
    assert!(!e.contains("+ exec"), "unexpected exec trace: {e}");
    assert!(e.contains("+ echo hi\n"));
}

#[test]
fn xtrace_resumable_ps4_expansion_and_status_preserved() {
    let (code, o, e) = run("pfx=P; PS4='[$pfx:$(echo sub):$?] '; false; set -x; echo $? ; set +x");
    assert_eq!((code, o.as_str()), (0, "0\n"));
    assert_eq!(e, "[P:sub:0] echo 0\n[P:sub:0] set +x\n");
    let (code2, o2, e2) = run("PS4='[s:$?:$(false; echo x)] '; set -x; (exit 7); echo $?; set +x");
    assert_eq!((code2, o2.as_str()), (0, "7\n"));
    assert_eq!(e2, "[s:0:x] exit 7\n[s:7:x] echo 7\n[s:0:x] set +x\n");
}

#[test]
fn xtrace_ps4_caps_propagate_as_limit_exceeded() {
    let (code, st, lim, _, _, _) = run_with("PS4='$(echo $(echo deep)) '; set -x; echo hi", &[("maxSubstitutionDepth", 1)], |_| {});
    assert_eq!((code, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxSubstitutionDepth")));
    let sum = "1+".repeat(400);
    let script = std::format!("PS4='$(( {sum} 0 )) '; set -x; echo hi");
    let (code2, st2, lim2, _, _, _) = run_with(&script, &[("maxWorkUnits", 150)], |_| {});
    assert_eq!((code2, st2, lim2.as_deref()), (126, Status::LimitExceeded, Some("maxWorkUnits")));
}

#[test]
fn xtrace_bare_assign_routed_through_redirected_stderr() {
    assert_eq!(run("set -x; a=1 2>/dev/null; b=2 2>&1; set +x"), (0, "+ b=2\n".into(), "+ set +x\n".into()));
    assert_eq!(run("PS4='$(echo pfx) '; set -x; a=1 2>&1; set +x"), (0, "pfx a=1\n".into(), "pfx set +x\n".into()));
}

#[test]
fn verbose_statement_echo_and_subst_suppression() {
    assert_eq!(
        run("set -v; for i in 1 2; do echo $i; done; x=$(echo sub)"),
        (0, "1\n2\n".into(), "for i in 1 2; do echo $i; done\necho $i\necho $i\nx=$(echo sub)\n".into())
    );
    assert_eq!(run("(set -x -v; echo traced)"), (0, "traced\n".into(), "echo traced\n+ echo traced\n".into()));
}

#[test]
fn noexec_skips_statements_and_suppresses_verbose() {
    let (c, _, _, o, e, cov) = run_with("set -v; set -n; echo no; set +n; echo still-no", &[], |_| {});
    assert_eq!((c, o.as_str(), e.as_str()), (0, "", "set -n\n"));
    assert!(!cov.contains(&"bash:builtin:echo"));
    assert_eq!(out("(set -n; echo skipped); echo after:$?"), "after:0\n");
}

#[test]
fn nounset_contained_in_all_compound_bodies() {
    assert_eq!(run("set -u; { echo $u1; echo g; }; echo after:$?"), (0, "after:1\n".into(), "u1: unbound variable\n".into()));
    assert_eq!(run("set -u; for i in 1 2; do echo $u2; echo no; done; echo after:$?"), (0, "after:1\n".into(), "u2: unbound variable\n".into()));
    assert_eq!(run("set -u; for ((i=0;i<2;i++)); do echo $u3; done; echo after:$?"), (0, "after:1\n".into(), "u3: unbound variable\n".into()));
    assert_eq!(run("set -u; while true; do echo $u4; done; echo after:$?"), (0, "after:1\n".into(), "u4: unbound variable\n".into()));
    assert_eq!(run("set -u; until false; do echo $u5; done; echo after:$?"), (0, "after:1\n".into(), "u5: unbound variable\n".into()));
    assert_eq!(run("set -u; case a in a) echo $u6; echo no;; esac; echo after:$?"), (0, "after:1\n".into(), "u6: unbound variable\n".into()));
    assert_eq!(run("set -u; (echo $u7; echo no); echo after:$?"), (0, "after:1\n".into(), "u7: unbound variable\n".into()));
}

#[test]
fn nounset_function_body_vs_call_arg_and_case_in_if() {
    assert_eq!(
        run("set -u; f(){ echo $u4; }; f; echo f:$?; f $u5; echo unreachable"),
        (1, "f:1\n".into(), "u4: unbound variable\nbash: u5: unbound variable\n".into())
    );
    assert_eq!(
        run("set -u; if true; then case $u in *) :;; esac; echo inner; fi; echo after:$?; [[ -n $w ]] || echo cond; echo end"),
        (0, "after:1\ncond\nend\n".into(), "u: unbound variable\nbash: conditional expression: w: unbound variable\n".into())
    );
}

#[test]
fn posix_fatal_contained_in_body_vs_uncontained_top() {
    assert_eq!(
        run("set -o posix; { set -o bogus; echo nope; }; echo posix_body:$?"),
        (0, "posix_body:1\n".into(), "posix fatal error\n".into())
    );
    let (c, o, e) = run("set -o posix; set -o bogus; echo unreachable");
    assert_eq!((c, o.as_str()), (1, ""));
    assert!(e.starts_with("bash: set: bogus: invalid option name\n"));
}

#[test]
fn unwind_matrix_readonly_stops_at_subshell_stage_subst() {
    assert_eq!(run("readonly R=1; (R=2; echo no); echo sub:$?"), (0, "sub:1\n".into(), "bash: R: readonly variable\n".into()));
    assert_eq!(run("readonly R=1; { R=2; echo no; } | cat; echo pipe:$?"), (0, "pipe:0\n".into(), "bash: R: readonly variable\n".into()));
    assert_eq!(run("readonly R=1; x=$(R=2; echo no); echo subst:$?:$x"), (0, "subst:1:\n".into(), "bash: R: readonly variable\n".into()));
}

#[test]
fn unwind_matrix_param_exit_stops_at_subshell_and_stage() {
    assert_eq!(run("(echo ${x:?boom}; echo no); echo sub:$?"), (0, "sub:1\n".into(), "bash: boom\n".into()));
    assert_eq!(run("echo ${x:?boom} | cat; echo pipe:$?"), (0, "pipe:0\n".into(), "bash: boom\n".into()));
}

#[test]
fn unwind_matrix_posix_special_fndef_stops_at_subshell() {
    let (c, o, e) = run("(set -o posix; eval() { :; }; echo no); echo sub:$?");
    assert_eq!((c, o.as_str()), (0, "sub:2\n"));
    assert!(e.contains("`eval': is a special builtin\n"));
}

#[test]
fn xtrace_literal_assign_builtins_and_prefix_assigns() {
    let s = "set -x; export E='a b'; readonly R=\"it's\"; typeset T=1; P=1 declare -i N=2+3; f(){ local L=ok; }; f; set +x; echo \"$E|$R|$T|$N|${P-u}\"";
    assert_eq!(run(s), (0, "a b|it's|1|5|u\n".into(), "+ export 'E=a b'\n+ readonly \"R=it's\"\n+ typeset 'T=1'\n+ P=1\n+ declare -i 'N=2+3'\n+ f\n+ local 'L=ok'\n+ set +x\n".into()));
    assert_eq!(run("set -x; export A=1 2>/dev/null; export B=2 2>&1; export C=3 </nosuch; set +x; echo \"${C-u}\""), (0, "+ export 'B=2'\nu\n".into(), "bash: /nosuch: No such file or directory\n+ set +x\n".into()));
    assert_eq!(run("PS4='$(echo pfx) '; set -x; n=0; P=1 declare X=$(echo hi) Y=$((n+=1)); declare -a arr=(1 'a b'); set +x; echo \"$X|$Y|$n|${arr[1]}\""), (0, "hi|1|1|a b\n".into(), "pfx n=0\npfx echo hi\npfx P=1\npfx declare 'X=hi' 'Y=1'\npfx declare -a 'arr=(1 a b)'\npfx set +x\n".into()));
}

#[test]
fn xtrace_elided_command_word_traces_prefix_assigns() {
    assert_eq!(run("empty=''; set -x; x=1 $empty; y=2 $empty 2>/dev/null; z=3 $empty 2>&1; $empty; set +x"), (0, "+ z=3\n".into(), "+ x=1\n+ set +x\n".into()));
    assert_eq!(run("empty=''; PS4='$(echo pfx) '; set -x; x=1 $empty; set +x"), (0, "".into(), "pfx x=1\npfx set +x\n".into()));
}
