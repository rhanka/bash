//! Native tests of L5-1: function frames, `local`, `return`, loop control and namerefs.
use super::super::*;
use crate::fs::Vfs;
use crate::shell::Config;
use std::string::String;

const CEIL: u64 = 1 << 30;

fn shell(overrides: &[(&str, u64)]) -> KRc<Shell> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 1, overrides, ..Config::default() };
    KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap()
}

fn drive(f: &mut Fiber) -> (ExecResult, String, String) {
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let mut out = std::vec::Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    let mut err = std::vec::Vec::new();
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    (res, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

fn run_with(overrides: &[(&str, u64)], script: &str) -> (i32, String, String) {
    let sh = shell(overrides);
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let (res, out, err) = drive(&mut f);
    (res.exit, out, err)
}

fn run(script: &str) -> (i32, String, String) {
    run_with(&[], script)
}

fn ok(script: &str, out: &str) {
    assert_eq!(run(script), (0, out.into(), String::new()), "{script}");
}

#[test]
fn function_call_swaps_and_restores_positionals() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(
        sh,
        None,
        &Opts { script: b"set -- a b c; f(){ echo \"$#:$*\"; set -- z; echo \"$1\"; }; f 1 2; echo \"$#:$*\"", ..Opts::default() },
    ).unwrap();
    let (res, out, err) = drive(&mut f);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "2:1 2\nz\n3:a b c\n", ""));
    assert_eq!(env_val(&res, b"1").as_deref(), Some("a"));
    assert_eq!(env_val(&res, b"2").as_deref(), Some("b"));
    assert_eq!(env_val(&res, b"3").as_deref(), Some("c"));
    assert_eq!(env_val(&res, b"#").as_deref(), Some("3"));
    assert_eq!(env_val(&res, b"@").as_deref(), Some("a b c"));
    assert_eq!(env_val(&res, b"*").as_deref(), Some("z"));

    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"f(){ :; }; f 1 2", ..Opts::default() }).unwrap();
    let (res, _, _) = drive(&mut f);
    assert_eq!((env_val(&res, b"1"), env_val(&res, b"#"), env_val(&res, b"@")), (None, None, None));
}

#[test]
fn call_stack_variables_are_innermost_first_without_main() {
    ok(
        "g(){ echo \"${FUNCNAME[*]}|${BASH_LINENO[0]}|${BASH_SOURCE[0]}|${#FUNCNAME[@]}|$FUNCNAME\"; }\nf(){ g; }; f; echo \"[${FUNCNAME[*]}]\"",
        "g f|2|main|2|g\n[]\n",
    );
}

#[test]
fn callee_sees_and_writes_the_caller_local_and_the_global_returns() {
    ok(
        "x=g; f(){ local x=f; g; echo \"f:$x\"; }; g(){ echo \"g:$x\"; x=changed; }; f; echo \"top:$x\"",
        "g:f\nf:changed\ntop:g\n",
    );
}

#[test]
fn local_without_value_is_unset_unless_a_prefix_assignment_binds_it() {
    ok("f(){ local a; echo \"[${a-unset}]\"; local b=1 b=2; echo $b; }; a=outer f; f; echo \"[${a-unset}|${b-unset}]\"", "[outer]\n2\n[unset]\n2\n[unset|unset]\n");
}

#[test]
fn local_ignores_flags_other_than_n_and_a() {
    ok(
        "f(){ local -r r=1; r=2; echo $r; local -A m; m[k]=v; m[1]=w; echo \"${m[0]-none}|${!m[*]}\"; local -i n=1+1; echo $n; }; f",
        "2\nv|0 1\n1+1\n",
    );
}

#[test]
fn local_errors_outside_functions_bad_names_and_readonly() {
    assert_eq!(run("local x=1; echo s:$?"), (0, "s:1\n".into(), "bash: local: can only be used in a function\n".into()));
    assert_eq!(run("(local x=1); echo s:$?"), (0, "s:1\n".into(), "bash: local: can only be used in a function\n".into()));
    assert_eq!(run("f(){ local 1x=3; echo s:$?; }; f"), (0, "s:1\n".into(), "bash: local: `1x=3': not a valid identifier\n".into()));
    assert_eq!(run("readonly R=1; f(){ local R=2; echo no; }; f; echo after"), (1, String::new(), "bash: R: readonly variable\n".into()));
}

#[test]
fn declare_and_typeset_are_local_in_functions_unless_global() {
    ok("f(){ declare d=in; declare -g g=glob; typeset t=t; }; d=out; f; echo \"$d|$g|${t-unset}\"", "out|glob|unset\n");
}

#[test]
fn local_arrays_shadow_and_restore_the_global_array() {
    ok("a=(1 2); f(){ local -a a=(x); a[3]=y; echo \"${a[*]}\"; g; }; g(){ echo \"g:${a[*]}\"; }; f; echo \"${a[*]}\"", "x y\ng:x y\n1 2\n");
}

#[test]
fn local_without_operands_lists_the_frame_locals_sorted() {
    ok("f(){ local b=2 a=1 c; local; }; f", "a=1\nb=2\n");
}

#[test]
fn exported_locals_leave_the_result_environment() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"f(){ local -x L=1; export E=2; }; f", ..Opts::default() }).unwrap();
    let (res, _, err) = drive(&mut f);
    assert_eq!((res.exit, err.as_str()), (0, ""));
    assert!(res.env.get(b"L").is_none());
    assert_eq!(res.env.get(b"E").unwrap().value.as_slice(), b"2");
}

#[test]
fn return_forms_and_the_non_numeric_quirk() {
    assert_eq!(
        run("f(){ return 257; }; f; echo $?; g(){ false; return; }; g; echo $?; h(){ return abc; echo still; }; h; echo $?; i(){ return -1 x; }; i; echo $?; return 3; echo top:$?"),
        (0, "1\n1\nstill\n0\n255\ntop:1\n".into(), "bash: return: abc: numeric argument required\nbash: return: can only `return' from a function or sourced script\n".into()),
    );
    assert_eq!(run("f(){ return +5; }; f; echo $?").1, "2\n");
}

#[test]
fn return_ends_subshells_and_pipelines_and_keeps_prefix_restores() {
    ok("f() ( return 3 ); f; echo r:$?; g(){ echo a | return 4; echo no; }; g; echo g:$?", "r:3\ng:4\n");
    ok("set -- p; f(){ X=1 return 2; }; f a; echo \"$? [${X-unset}] $1\"; h(){ (return 5); echo in:$?; }; h", "2 [unset] p\nin:5\n");
}

#[test]
fn break_and_continue_act_on_the_caller_loop_through_functions() {
    ok(
        "f(){ break; }; for i in 1 2 3; do echo $i; f; done; echo done; g(){ continue; }; for i in a b; do g; echo no; done; echo end",
        "1\ndone\nend\n",
    );
    ok("f(){ local i=x; break 2; }; for a in 1 2; do for b in 3 4; do f; done; echo no; done; echo \"[${i-unset}]\"", "[unset]\n");
}

#[test]
fn break_crosses_pipeline_stages_but_not_subshells() {
    assert_eq!(
        run(
            "for i in 1 2; do echo $i; echo | break; echo NO_AFTER_PIPE; done; \
             for i in 1 2; do (break; echo NO_SUB_B); echo sB:$i:$?; done; \
             for i in 1 2; do (continue; echo NO_SUB_C); echo sC:$i:$?; done; \
             z=top; q(){ local z=in; break; echo NO_Q; }; \
             for i in 1 2; do (q; echo NO_Q_SUB); echo sq:$i:$?:$z; done; echo end"
        ),
        (
            0,
            "1\nsB:1:0\nsB:2:0\nsC:1:0\nsC:2:0\nNO_Q_SUB\nsq:1:0:top\nNO_Q_SUB\nsq:2:0:top\nend\n".into(),
            "subshell exit\nsubshell exit\n".into(),
        ),
    );
}

#[test]
fn subshell_exit_return_and_break_skip_trailing_commands() {
    ok(
        "(exit 5; echo NO_EXIT); echo e:$?; f() ( return 3; echo NO_RET ); f; echo r:$?; \
         for i in 1 2; do (break 0; echo NO_B0); echo b$i:$?; done; \
         (break 0; echo out_sub_ok); echo end:$?",
        "e:5\nr:3\nb1:0\nb2:0\nout_sub_ok\nend:0\n",
    );
}

#[test]
fn break_and_continue_outside_loops_are_silent() {
    ok("break; continue; break 0; continue abc; break 1 2; echo outside:$?", "outside:0\n");
}

#[test]
fn bad_loop_arguments_are_fatal() {
    let cases = [
        ("for i in 1; do break 0; done; echo after", 128, "bash: break: 0: numeric argument required\n"),
        ("for i in 1; do break -1; done; echo after", 128, "bash: break: -1: numeric argument required\n"),
        ("for i in 1; do continue abc; done; echo after", 1, "bash: continue: abc: numeric argument required\n"),
        ("for i in 1; do break 1 2; done; echo after", 1, "bash: break: too many arguments\n"),
    ];
    for (script, code, err) in cases {
        assert_eq!(run(script), (code, String::new(), err.into()), "{script}");
    }
    assert_eq!(
        run("x=top; f(){ local x=fn; break 0; echo NO_FN; }; (for i in 1; do f; echo NO_LOOP; done; echo NO_SUB); echo sub_b:$?:$x; \
             g(){ local x=fn; continue abc; echo NO_G; }; (for i in 1; do g; echo NO_LOOP2; done; echo NO_SUB2); echo sub_c:$?:$x; \
             h(){ local x=fn; break 1 2; echo NO_H; }; (for i in 1; do h; done; echo NO_SUB3); echo sub_m:$?:$x"),
        (
            0,
            "sub_b:128:top\nsub_c:1:top\nsub_m:1:top\n".into(),
            "bash: break: 0: numeric argument required\nbash: continue: abc: numeric argument required\nbash: break: too many arguments\n".into(),
        ),
    );
    assert_eq!(
        run("x=top; f(){ local x=fn; break 0; echo NO_FN; }; \
             for i in 1 2; do echo a | { f; echo NO_STAGE; }; echo pipe:$i:$?:$x; done; \
             y=$(for j in 1; do f; echo NO_SUBST; done); echo subst:$?:$y:$x"),
        (
            0,
            "pipe:1:128:top\npipe:2:128:top\nsubst:128::top\n".into(),
            "bash: break: 0: numeric argument required\nbash: break: 0: numeric argument required\nbash: break: 0: numeric argument required\n".into(),
        ),
    );
    ok(
        "for i in 1 2; do break +1; echo NO_PLUS; done; echo plus:$?; \
         for i in 1 2; do echo pre:$i; continue +1; echo NO_CPLUS; done; echo cplus:$?; \
         break 0; echo out0:$?; continue abc; echo outc:$?; break 1 2; echo outm:$?",
        "plus:0\npre:1\npre:2\ncplus:0\nout0:0\noutc:0\noutm:0\n",
    );
}

#[test]
fn nameref_chains_elements_cycles_and_invalid_targets() {
    assert_eq!(
        run("a=1; declare -n r=a s=r; s=2; echo \"$a\"; arr=(x y z); declare -n e='arr[1]'; e=Y; echo \"${arr[*]}\"; declare -n c1=c2 c2=c1; echo \"[$c1]\"; c1=v; echo s:$?; declare -n bad=@; echo b:$?"),
        (0, "2\nx Y z\n[]\ns:1\nb:1\n".into(), "bash: c1: circular name reference\nbash: declare: `@': invalid variable name for name reference\n".into()),
    );
}

#[test]
fn nameref_attributes_outlive_the_frame_and_empty_targets_retarget_to_variables() {
    ok("f(){ local -n r=x; }; f; r=5; echo \"[$r][${x-unset}]\"; v=1; r=v; r=7; echo \"$v\"", "[][unset]\n7\n");
    assert_eq!(run("f(){ local -n q=@; echo $?; }; f").2, "bash: local: `@': invalid variable name for name reference\n");
}

#[test]
fn a_101_link_nameref_chain_is_circular_with_status_1() {
    let mut script = String::from("v0=end; ");
    for i in 1..=101 {
        script.push_str(&std::format!("declare -n v{i}=v{}; ", i - 1));
    }
    script.push_str("echo \"[$v100][$v101]\"; v100=a; echo $? $v0; v101=b; echo $? $v0");
    assert_eq!(run(&script), (0, "[end][]\n0 a\n1 a\n".into(), "bash: v101: circular name reference\n".into()));
}

#[test]
fn posix_mode_rejects_functions_named_after_special_builtins() {
    assert_eq!(run("set -o posix\necho a\nreturn() { :; }; echo no"), (2, "a\n".into(), "bash: line 3: `return': is a special builtin\n".into()));
    ok("return() { echo r; }; set -o posix; f() { :; }; echo ok", "ok\n");
}

#[test]
fn call_depth_cap_ends_the_exec_and_keeps_partial_output() {
    let (code, out, err) = run_with(&[("maxCallDepth", 20)], "f(){ echo -n .; f; }; f; echo unreachable");
    assert_eq!((code, out.as_str()), (126, "...................."));
    assert_eq!(err, "bash: f: maximum recursion depth (20) exceeded, increase executionLimits.maxCallDepth\n");
    let (code, _, err) = run_with(&[("maxCallDepth", 7)], "a() { b; }; b() { a; }; a");
    assert_eq!((code, err.as_str()), (126, "bash: b: maximum recursion depth (7) exceeded, increase executionLimits.maxCallDepth\n"));
}

#[test]
fn loop_and_command_limits_hold_inside_function_bodies() {
    let (code, _, err) = run_with(&[("maxLoopIterations", 5)], "f(){ local i; while :; do :; done; }; f");
    assert_eq!(code, 126, "{err}");
    let (code, _, err) = run_with(&[("maxCommandCount", 50)], "f(){ local x=1; f; }; f");
    assert!(code == 126 && err.contains("maxCommandCount"), "{err}");
}

#[test]
fn dropping_a_fiber_suspended_10000_calls_deep_never_recurses() {
    // A call frame holds four `Frame` slots plus the per-`local` restore credit, whose worst-case
    // split-node bound scales with the cap: 10,000 calls need ~69 MB, so the 64 MiB default stops
    // the run at ~9,500 calls and the drop target is never reached.
    let sh = shell(&[
        ("maxCallDepth", 20_000),
        ("maxCommandCount", 1_000_000),
        ("maxWorkUnits", 100_000_000),
        ("maxLiveBytes", 128 * 1024 * 1024),
    ]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"f(){ local a=$1; f x; }; f", ..Opts::default() }).unwrap();
    while f.vm.call_depth < 10_000 {
        assert!(matches!(f.run(1_000), Step::OutOfFuel));
    }
    assert!(f.vm.frames.len() > 10_000);
    drop(f);
}

#[test]
fn locals_reach_substitutions_and_never_leak_out() {
    ok("f(){ local x=1; y=$(echo $x; x=2); echo \"$y $x\"; }; f; echo \"[${x-unset}]\"", "1 1\n[unset]\n");
    ok("f(){ echo $(echo $FUNCNAME) | cat; ( echo ${FUNCNAME[0]} ); }; f", "f\nf\n");
}

#[test]
fn return_leaves_nested_loops_inside_the_function() {
    ok("f(){ for i in 1 2 3; do while :; do return 4; done; done; }; f; echo $? $i; for j in 1 2; do f; echo j$j; done", "4 1\nj1\nj2\n");
}

#[test]
fn exit_and_fatal_errors_inside_functions_restore_locals_in_the_result() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"x=g; f(){ local x=l; exit 3; }; f", ..Opts::default() }).unwrap();
    let (res, _, _) = drive(&mut f);
    assert_eq!((res.exit, res.env.get(b"x").unwrap().value.as_slice()), (3, b"g".as_slice()));
    let sh = shell(&[]);
    let mut f = Fiber::spawn(
        sh,
        None,
        &Opts {
            script: b"for i in 1; do break 0; done; echo after",
            env: &[(b"PRE", b"ok", true)],
            ..Opts::default()
        },
    ).unwrap();
    let (res, out, err) = drive(&mut f);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (128, "", "bash: break: 0: numeric argument required\n"));
    assert_eq!(env_val(&res, b"PRE").as_deref(), Some("ok"));
    assert_eq!((env_val(&res, b"i"), env_val(&res, b"?")), (None, None));
}

#[test]
fn functions_share_the_program_handle_and_redefinition_releases_it() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"f(){ :; }; g(){ :; }; f(){ echo; }; while :; do :; done", ..Opts::default() }).unwrap();
    assert!(matches!(f.run(200), Step::OutOfFuel));
    let cur = f.vm.cur.as_ref().unwrap();
    assert_eq!(KRc::strong_count(cur), 1 + f.vm.functions.len());
    assert!(f.vm.functions.values().all(|b| KRc::ptr_eq(&b.prog, cur)));
}

#[test]
fn locals_declared_in_subshells_stages_and_substitutions_restore_nothing_twice() {
    ok("x=g; f(){ ( x=s; local x=1 ); echo $x; x=t | local x=2; y=$(x=u; local x=3); echo $x; }; f; echo $x", "g\ng\ng\n");
}

fn env_val(res: &ExecResult, name: &[u8]) -> Option<String> {
    res.env.get(name).map(|e| String::from_utf8_lossy(&e.value).into_owned())
}

#[test]
fn fatal_exits_unwind_subshells_stages_substitutions_and_prefix_restores() {
    let cases: &[(&str, i32, Option<&str>, Option<&str>, Option<&str>)] = &[
        ("g=global; f(){ local x=1; ( g=sub; local g=2; for i in 1; do break 0; done ); }; f", 128, Some("global"), None, Some("128")),
        ("( for i in 1; do g=sub; break 0; done )", 128, None, None, Some("128")),
        ("g=global; ( for i in 1; do g=sub; break 0; done )", 128, Some("global"), None, Some("128")),
        ("f(){ for i in 1; do break 0; done; }; g=tmp f", 128, None, None, None),
        ("g=global; f(){ for i in 1; do break 0; done; }; g=tmp f", 128, None, None, None),
        ("g=global; echo hi | { for i in 1; do g=stage; break 0; done; }", 128, Some("global"), None, Some("128")),
        ("g=global; x=$(for i in 1; do g=subst; break 0; done)", 128, Some("global"), Some(""), Some("128")),
        ("set -o posix; g=global; ( g=sub; return() { :; } )", 2, Some("global"), None, Some("2")),
        ("set -o posix; g=global; f(){ return() { :; }; }; g=tmp f", 2, Some("global"), None, Some("2")),
    ];
    for &(script, code, expected_g, expected_x, expected_q) in cases {
        let sh = shell(&[]);
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        let (res, _, _) = drive(&mut f);
        assert_eq!(res.exit, code, "{script}");
        assert_eq!(env_val(&res, b"g").as_deref(), expected_g, "{script}");
        assert_eq!(env_val(&res, b"x").as_deref(), expected_x, "{script}");
        assert_eq!(env_val(&res, b"?").as_deref(), expected_q, "{script}");
    }
}

#[test]
fn local_sees_prefix_assignment_across_redirections() {
    ok("f(){ local a; echo \"[${a-unset}]\"; }; a=outer f >/out; cat /out; a=outer f 2>&1; a=outer f <<< hi; echo \"[${a-unset}]\"", "[outer]\n[outer]\n[outer]\n[unset]\n");
}

#[test]
fn unwind_restores_all_unset_locals_even_when_live_budget_is_exhausted() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"a=1; b=2; c=3; f(){ local a; local b; local c; while :; do :; done; }; f", ..Opts::default() }).unwrap();
    while f.frame_cells() < 3 {
        assert!(matches!(f.run(1), Step::OutOfFuel));
    }
    assert!(f.env.get(b"a").is_none() && f.env.get(b"b").is_none() && f.env.get(b"c").is_none());
    f.live.set_cap(f.live.used());
    f.unwind_scopes(0);
    assert_eq!(
        (f.env.get(b"a").map(|e| e.value.as_slice()), f.env.get(b"b").map(|e| e.value.as_slice()), f.env.get(b"c").map(|e| e.value.as_slice())),
        (Some(b"1".as_slice()), Some(b"2".as_slice()), Some(b"3".as_slice())),
    );
}

#[test]
fn nameref_append_prepends_target_value_and_ref_chain_charges_work() {
    ok("declare -n r=t; t=a; r+=b; echo $t; r+=$(echo c); echo $t; declare -n s=r; s+=d; echo $t; arr=(x y); declare -n e='arr[1]'; e+=z; echo \"${arr[*]}\"", "ab\nabc\nabcd\nx yz\n");
    let mut script = String::from("v0=end; ");
    for i in 1..=50 {
        script.push_str(&std::format!("declare -n v{i}=v{}; ", i - 1));
    }
    script.push_str("while :; do :; done");
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    while f.env.get(b"v50").is_none() {
        assert!(matches!(f.run(10), Step::OutOfFuel));
    }
    let before = f.work.get();
    assert_eq!(f.ref_chain(b"v50").unwrap().unwrap().as_slice(), b"v0");
    assert!(f.work.get() >= before + 50, "work before={before} after={}", f.work.get());
}

#[test]
fn loop_jump_counts_above_i64_max_act_as_large_counts() {
    ok("for i in 1 2; do for j in 1 2; do echo $i$j; break 9223372036854775808; done; echo outer$i; done", "11\n");
    ok("for i in 1 2; do for j in 1 2; do echo $i$j; break 18446744073709551616; done; echo outer$i; done", "11\n");
    ok("for i in 1 2; do for j in 1 2; do echo $i$j; continue 9223372036854775808; done; echo outer$i; done", "11\n21\n");
}

#[test]
fn growing_local_cell_stack_stops_at_max_live_bytes() {
    let limits = &[("maxLiveBytes", 256 * 1024), ("maxWorkUnits", 1_000_000_000), ("maxLoopIterations", 1_000_000), ("maxCommandCount", 1_000_000)];
    let (code, _, err) = run_with(limits, "x=$(printf '%0256d' 0); f() { for ((i=0;;i++)); do local v$i=$x$i; done; }; f");
    assert_eq!(code, 126, "{err}");
    assert!(err.contains("live byte limit exceeded"), "{err}");
}

#[test]
fn call_stack_and_opts_args_enforce_max_array_elements() {
    assert_eq!(
        run_with(
            &[("maxCallDepth", 20), ("maxArrayElements", 5)],
            "f(){ local n=$1; if [ $n -gt 0 ]; then f $((n-1)); else echo \"${FUNCNAME[*]}\"; fi; }; f 6",
        ),
        (126, String::new(), "bash: array element limit exceeded (5)\n".into()),
    );
    let sh = shell(&[("maxArrayElements", 5)]);
    let args: [&[u8]; 6] = [b"1", b"2", b"3", b"4", b"5", b"6"];
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"echo ok", args: &args, ..Opts::default() }).unwrap();
    let (res, out, err) = drive(&mut f);
    assert_eq!((res.exit, res.limit_name.as_deref(), out.as_str(), err.as_str()), (126, Some("maxArrayElements"), "", "bash: expanded argument element limit exceeded (5)\n"));
}

#[test]
fn declare_local_restore_credit_exhaustion_preserves_caller_variable() {
    let sh = shell(&[]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"keep=outer; f(){ while :; do :; done; }; f", ..Opts::default() }).unwrap();
    while f.vm.call_depth == 0 {
        assert!(matches!(f.run(1), Step::OutOfFuel));
    }
    f.live.set_cap(f.live.used() + 64);
    assert!(matches!(f.declare_local(b"keep"), Err(Fail::Mem(_))));
    assert_eq!(f.env.get(b"keep").unwrap().value.as_slice(), b"outer");
}

#[test]
fn credit_is_released_on_failures_and_echo_alive_succeeds_under_tight_max_live_bytes() {
    let sh = shell(&[("maxLiveBytes", 8_192), ("maxWorkUnits", 1_000_000), ("maxCommandCount", 1_000_000)]);
    // Measure baseline live usage for a clean `echo alive`.
    {
        let mut probe = Fiber::spawn(sh.clone(), None, &Opts { script: b"echo alive", ..Opts::default() }).unwrap();
        let (res, out, _) = drive(&mut probe);
        assert_eq!((res.exit, out.as_str()), (0, "alive\n"));
    }
    assert_eq!(sh.live.used(), 0);

    // Repeat failing scripts that pre-charge Simple.undo_credit, Frame::Restore, and SavedCell.restore_credit
    // across tight live-byte limits so allocation and frame-push failures occur at every boundary.
    let scripts: [&[u8]; 3] = [
        b"a=1; f(){ :; }; a=2 f >out",
        b"a=1; f(){ local a=2; local b=3; for i in 1; do break 0; done; }; a=2 f",
        b"a=1; b=2; f(){ local a; local b; local c=11111111111111111111; }; f",
    ];
    for script in scripts {
        for cap in (2_048..=8_192).step_by(256) {
            sh.live.set_cap(cap);
            if let Ok(mut f) = Fiber::spawn(sh.clone(), None, &Opts { script, ..Opts::default() }) {
                let _ = drive(&mut f);
                drop(f);
            }
            assert_eq!(sh.live.used(), 0, "credit leaked at cap={cap}");
        }
    }

    // Even with a tight cap just enough for `echo alive`, no prior credit leak blocks it.
    sh.live.set_cap(8_192);
    {
        let mut alive = Fiber::spawn(sh.clone(), None, &Opts { script: b"echo alive", ..Opts::default() }).unwrap();
        let (res, out, err) = drive(&mut alive);
        assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alive\n", ""));
    }
    assert_eq!(sh.live.used(), 0);
}

#[test]
fn kmap_restore_nodes_matches_split_bounds() {
    assert_eq!(super::scope::kmap_restore_nodes_for_n(0), 2);
    assert_eq!(super::scope::kmap_restore_nodes_for_n(1_022), 4);
    assert_eq!(super::scope::kmap_restore_nodes_for_n(1_023), 5);
    assert_eq!(super::scope::kmap_restore_nodes_for_n(1_000_000), 8);
    assert_eq!(super::scope::kmap_restore_nodes_for_n(4_194_303), 9);
    assert!(super::scope::kmap_restore_nodes_for_n(u64::MAX) <= 22);
    assert!(super::scope::kmap_restore_nodes::<crate::util::Name, usize>(64 * 1024 * 1024) >= 8);
}

#[test]
fn deep_kmap_5000_vars_local_restore_succeeds_at_live_cap() {
    let sh = shell(&[("maxLiveBytes", 64 * 1024 * 1024), ("maxWorkUnits", 100_000_000)]);
    let mut f = Fiber::spawn(sh, None, &Opts { script: b"f(){ while :; do :; done; }; f", ..Opts::default() }).unwrap();
    for i in 0..5_000usize {
        let name = std::format!("v{i:04}");
        f.env.set(name.as_bytes(), b"orig", false).unwrap();
    }
    while f.vm.call_depth == 0 {
        assert!(matches!(f.run(1), Step::OutOfFuel));
    }
    for i in [0usize, 1_234, 2_500, 4_999] {
        let name = std::format!("v{i:04}");
        f.declare_local(name.as_bytes()).unwrap();
        assert!(f.env.get(name.as_bytes()).is_none());
    }
    // Mutate the map after local so reinsertion can split internal nodes, then freeze live at its cap.
    for i in 5_000..5_100usize {
        let name = std::format!("v{i:04}");
        f.env.set(name.as_bytes(), b"extra", false).unwrap();
    }
    f.live.set_cap(f.live.used());
    let func_frame = loop {
        match f.vm.frames.pop().expect("func frame") {
            super::Frame::Func(ff) => break ff,
            _ => {}
        }
    };
    f.return_function(func_frame).expect("deep KMap restore must fit pre-charged restore_credit");
    for i in [0usize, 1_234, 2_500, 4_999] {
        let name = std::format!("v{i:04}");
        assert_eq!(f.env.get(name.as_bytes()).map(|e| e.value.as_slice()), Some(b"orig".as_slice()));
    }
}
