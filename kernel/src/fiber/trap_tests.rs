//! Native unit tests for L5-7 `trap` builtin, `EXIT`, `ERR`, and scope rules (§5.8.5).
use super::super::*;
use crate::fs::Vfs;
use crate::shell::Config;

const CEIL: u64 = 1 << 30;

fn run(script: &str) -> (ExecResult, std::string::String, std::string::String) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config {
        profile: 1,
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
fn trap_exit_normal_explicit_override_and_no_reentry() {
    let (r1, o1, e1) = run("trap 'echo bye:$?' EXIT; false");
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (1, "bye:1\n", ""));
    let (r2, o2, e2) = run("trap 'echo bye:$?; exit 9; echo nope' EXIT; exit 3");
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (9, "bye:3\n", ""));
    let (r3, o3, e3) = run("trap 'trap \"echo twice\" EXIT; echo once' EXIT; exit 0");
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "once\n", ""));
}

#[test]
fn trap_err_exemptions_status_and_no_reentry() {
    let s = "trap 'echo err:$?; false' ERR; false; echo after:$?; \
             if false; then :; fi; while false; do :; done; ! true; false || echo or; false && echo no; echo done";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, "err:1\nafter:1\nor\ndone\n", ""));
}

#[test]
fn trap_err_compound_and_eval_no_double_fire() {
    let s = "trap 'echo e:$?' ERR; { false; }; if true; then false; fi; for i in 1; do false; done; \
             eval 'false'; eval 'if then' 2>/dev/null; echo ok";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, "e:1\ne:1\ne:1\ne:1\ne:1\nok\n", ""));
}

#[test]
fn trap_case_72_exact_output() {
    let s = "trap 'echo bye:$?' EXIT; trap 'echo err:$?' ERR; false; ( trap 'echo sub' EXIT; exit 2 ); trap -p EXIT; exit 3";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (3, "err:1\nsub\nerr:2\ntrap -- 'echo bye:$?' EXIT\nbye:3\n", ""));
}

#[test]
fn trap_options_p_l_quoting_and_inert_signals() {
    let s = "trap \"echo 'q'\" EXIT; trap 'echo h' hup; trap 'echo t' SIGTERM; trap 'echo e' ERR; \
             trap; echo ---; trap -p ERR 1 15 EXIT; trap -- '-p' 2; trap -p INT";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, e.as_str()), (0, ""));
    let want = "trap -- 'echo '\\''q'\\''' EXIT\ntrap -- 'echo h' SIGHUP\ntrap -- 'echo t' SIGTERM\ntrap -- 'echo e' ERR\n\
                ---\ntrap -- 'echo e' ERR\ntrap -- 'echo h' SIGHUP\ntrap -- 'echo t' SIGTERM\ntrap -- 'echo '\\''q'\\''' EXIT\n\
                trap -- '-p' SIGINT\nq\n";
    assert_eq!(o, want);
    let (rl, ol, el) = run("trap -l");
    assert_eq!((rl.exit, el.as_str()), (0, ""));
    assert!(ol.contains(" 1) SIGHUP") && ol.contains("15) SIGTERM") && ol.contains("31) SIGSYS"));
}

#[test]
fn trap_reset_forms_and_empty_ignore() {
    let s = "trap 'echo e' ERR; trap '' ERR; trap -p ERR; false; trap - ERR; trap -p ERR; false; \
             trap 'echo x1' EXIT; trap 0; trap 'echo x2' EXIT; trap 0 EXIT; \
             trap 'echo x3' EXIT; trap EXIT; trap -; echo ok";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, "trap -- '' ERR\nok\n", ""));
}

#[test]
fn trap_invalid_option_and_signal_diagnostics() {
    let (r, o, e) = run("trap -Z; echo z:$?; trap -pQ; echo pq:$?; trap 'x' NOSIG; echo ns:$?; trap -p BAD; echo bp:$?; trap 99; echo n99:$?");
    assert_eq!((r.exit, o.as_str()), (0, "z:2\npq:2\nns:1\nbp:1\nn99:1\n"));
    let want = "bash: trap: -Z: invalid option\ntrap: usage: trap [-lp] [[arg] signal_spec ...]\n\
                bash: trap: -Q: invalid option\ntrap: usage: trap [-lp] [[arg] signal_spec ...]\n\
                bash: trap: NOSIG: invalid signal specification\n\
                bash: trap: BAD: invalid signal specification\n\
                bash: trap: 99: invalid signal specification\n";
    assert_eq!(e, want);
}

#[test]
fn trap_subshell_stage_and_subst_display_and_reset() {
    let s = "trap 'echo par' EXIT; trap 'echo perr:$?' ERR; \
             ( trap -p EXIT ERR; trap 'echo sub' EXIT; trap -p EXIT; false ); \
             old=$(trap -p EXIT); echo \"old:$old\"; \
             cap=$(trap 'echo cap' EXIT; echo body); echo \"cap:$cap\"; \
             { trap 'echo stg' EXIT; echo p1; } | cat; trap EXIT";
    let (r, o, e) = run(s);
    let want = "trap -- 'echo par' EXIT\ntrap -- 'echo perr:$?' ERR\ntrap -- 'echo sub' EXIT\nsub\n\
                perr:1\nold:trap -- 'echo par' EXIT\ncap:body\ncap\np1\nstg\n";
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, want, ""));
}

#[test]
fn trap_function_exit_mutation_and_err_non_inheritance() {
    let s = "trap 'echo top_err:$?' ERR; \
             f(){ false; echo f_ok; }; f; \
             g(){ false; }; g; \
             h(){ trap 'echo fn_err:$?' ERR; false; echo h_done; }; h; \
             k(){ false; echo k_ok; }; k; \
             m(){ trap 'echo from_m:$?' EXIT; }; m; exit 4";
    let (r, o, e) = run(s);
    assert_eq!((r.exit, o.as_str(), e.as_str()), (4, "f_ok\ntop_err:1\nfn_err:1\nh_done\nk_ok\nfrom_m:4\n", ""));
}

#[test]
fn trap_pipeline_pipefail_and_errexit_ordering() {
    let (r1, o1, e1) = run("trap 'echo err:$?' ERR; false | true; set -o pipefail; false | true; set +o pipefail; echo end");
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "err:1\nend\n", ""));
    let (r2, o2, e2) = run("set -e; trap 'echo err:$?' ERR; trap 'echo bye:$?' EXIT; false; echo no");
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (1, "err:1\nbye:1\n", ""));
}

#[test]
fn trap_exit_redirected_subshell_runs_under_redirs() {
    let (r, o, e) = run("(trap 'echo T' EXIT; echo B) >/f; cat /f");
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, "B\nT\n", ""));
    let (r2, o2, e2) = run("(trap 'echo T' EXIT; echo B; exit 2) >/g; echo s:$?; cat /g");
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "s:2\nB\nT\n", ""));
}

#[test]
fn trap_exit_redirected_stage_runs_under_redirs() {
    let (r, o, e) = run("{ trap 'echo T' EXIT; echo B; } >/f | cat; cat /f");
    assert_eq!((r.exit, o.as_str(), e.as_str()), (0, "B\nT\n", ""));
    let (r2, o2, e2) = run("(trap 'echo T' EXIT; echo B) 2>&1 >/g | cat; echo ---; cat /g");
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "---\nB\nT\n", ""));
}
