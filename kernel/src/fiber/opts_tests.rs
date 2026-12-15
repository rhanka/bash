//! Native unit tests for L5-4 `errexit`, `pipefail`/`PIPESTATUS`, `allexport`, `set`, and `shopt`.
use super::super::case_tests::{out, run, run_with};
use crate::fiber::Status;

#[test]
fn errexit_basic_and_exemptions() {
    assert_eq!(run("set -e; false; echo no"), (1, "".into(), "".into()));
    assert_eq!(
        out("set -e; if false; then :; fi; while false; do :; done; until true; do :; done; ! true; false || echo or; echo ok"),
        "or\nok\n"
    );
    assert_eq!(run("set -e; (exit 3); echo no"), (3, "".into(), "".into()));
    assert_eq!(run("set -e; x=$(false; echo hi); echo \"no[$x]\""), (1, "".into(), "".into()));
}

#[test]
fn errexit_quirks_and_dynamic_in_cond() {
    assert_eq!(run("set -e; f(){ false; echo in; }; f && echo ok; echo end"), (1, "".into(), "".into()));
    assert_eq!(out("set -e; f(){ false && true; }; f; echo x"), "x\n");
    assert_eq!(run("set -e; { false; echo in; } || :; echo end"), (1, "".into(), "".into()));
    assert_eq!(out("set -e; f(){ false; echo in; }; if f; then echo yes; fi; echo done"), "in\nyes\ndone\n");
    assert_eq!(out("set -e; f(){ false; echo in; }; ! f; echo after"), "in\nafter\n");
}

#[test]
fn errexit_subshell_and_stage_boundaries() {
    assert_eq!(out("set -e; (false; echo NO) || echo caught:$?"), "caught:1\n");
    assert_eq!(out("set -e; { false; echo NO; } | cat; echo after:$?"), "after:0\n");
    assert_eq!(run("set -e -o pipefail; { false; echo NO; } | true; echo unreachable"), (1, "".into(), "".into()));
}

#[test]
fn pipefail_and_pipestatus_semantics() {
    let s = "false | true; echo \"$?|${PIPESTATUS[*]}\"; \
             set -o pipefail; false | true; echo \"$?|${PIPESTATUS[*]}\"; \
             ! false | false; echo \"$?|${PIPESTATUS[*]}\"; \
             { false; }; echo \"$?|${PIPESTATUS[*]}\"; \
             true | (exit 4) | true; echo \"$?|${PIPESTATUS[*]}\"";
    assert_eq!(out(s), "0|1 0\n1|1 0\n0|1 1\n1|1\n4|0 4 0\n");
}

#[test]
fn pipestatus_compound_untouched_and_array_cap() {
    assert_eq!(out("false | true; case a in x) :;; esac; echo \"${PIPESTATUS[*]}|${#PIPESTATUS[@]}\""), "1 0|2\n");
    let (code, st, lim, _, err, _) = run_with("true | true | true", &[("maxArrayElements", 2)], |_| {});
    assert_eq!((code, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxArrayElements")));
    assert!(err.contains("array element limit exceeded (2)"));
}

#[test]
fn allexport_covers_all_assignment_sites() {
    let s = "set -a; a=1; for b in 2; do :; done; : ${c:=3}; (( d = 4 )); declare e=5; echo \"${a@a}|${b@a}|${c@a}|${d@a}|${e@a}\"";
    assert_eq!(out(s), "x|x|x|x|x\n");
    assert_eq!(out("set -a; x=1; set +a; y=2; echo \"${x@a}|${y@a}\""), "x|\n");
}

#[test]
fn set_short_flags_dash_and_positionals() {
    assert_eq!(out("set -e -u -f -C -a; echo \"on:$-\"; set +a +C +f +u +e; set -h -b -m -B -H -P -T -E -p; echo \"noop:$-\""), "on:hefuBCs\nnoop:hBs\n");
    assert_eq!(out("set -- a 'b c'; echo \"$#|$2\"; set - x y; echo \"$-|$*\"; set +; set --; echo \"$#\""), "2|b c\nhBs|x y\n0\n");
    let (code, st, lim, _, _, _) = run_with("set -- 1 2 3 4", &[("maxArrayElements", 3)], |_| {});
    assert_eq!((code, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxArrayElements")));
}

#[test]
fn set_long_options_vi_emacs_and_history_nolog() {
    let s = "set -o vi; shopt -o -p vi emacs; set -o emacs; shopt -o -p vi emacs; set +o emacs; \
             for o in notify monitor braceexpand histexpand physical functrace errtrace privileged hashall ignoreeof interactive-comments keyword onecmd; do set -o $o; set +o $o; done; echo ok:$?";
    assert_eq!(out(s), "set -o vi\nset +o emacs\nset +o vi\nset -o emacs\nok:0\n");
    let (c, o, e) = run("set -o history; echo h:$?; set -o nolog; echo n:$?");
    assert_eq!((c, o.as_str()), (0, "h:1\nn:1\n"));
    assert!(e.contains("bash: set: history: invalid option name\n") && e.contains("bash: set: nolog: invalid option name\n"));
}

#[test]
fn set_help_invalid_diagnostics_and_listings() {
    let h = out("set --help");
    assert!(h.starts_with("set: usage: set [-eux] [+eux] [-o option] [+o option]\n") && h.lines().count() == 16);
    let (_, o1, e1) = run("set -o bogus; echo s:$?");
    assert_eq!(o1, "s:1\n");
    assert!(e1.starts_with("bash: set: bogus: invalid option name\nset: usage:"));
    let (_, o2, e2) = run("set -Z; echo s:$?");
    assert_eq!(o2, "s:1\n");
    assert!(e2.starts_with("bash: set: -Z: invalid option\nset: usage:"));
    let list_o = out("set -o");
    assert!(list_o.contains("allexport       off\n") && list_o.contains("interactive-commentsoff\n") && list_o.lines().count() == 27);
    let list_p = out("set +o");
    assert!(list_p.contains("set +o allexport\n") && list_p.contains("set +o xtrace\n") && list_p.lines().count() == 27);
}

#[test]
fn set_bundled_o_and_bare_variable_listing() {
    assert_eq!(out("set -euo pipefail; echo \"$-|$SHELLOPTS\""), "heuBs|braceexpand:errexit:hashall:interactive-comments:nounset:pipefail\n");
    assert_eq!(out("set -oe pipefail; echo \"$-|$SHELLOPTS\""), "heBs|braceexpand:errexit:hashall:interactive-comments:pipefail\n");
    let s = "b='x y'; arr=(p 'q r'); declare -A m=([k]=v); set";
    let listed = out(s);
    assert!(listed.contains("PIPESTATUS=([0]=\"0\")\n"));
    assert!(listed.contains("arr=([0]=\"p\" [1]=\"q r\")\n"));
    assert!(listed.contains("b='x y'\n"));
    assert!(listed.contains("m=([k]=\"v\" )\n"));
}

#[test]
fn shopt_errors_and_listings() {
    assert_eq!(run("shopt -s bogus; echo s:$?"), (0, "s:1\n".into(), "shopt: bogus: invalid shell option name\n".into()));
    assert_eq!(run("shopt -Z; echo s:$?"), (0, "s:2\n".into(), "shopt: -Z: invalid option\n".into()));
    assert_eq!(run("shopt -o bogus; echo s:$?"), (0, "s:1\n".into(), "shopt: bogus: invalid option name\n".into()));
    assert_eq!(run("shopt -s -u extglob; echo s:$?"), (0, "s:1\n".into(), "shopt: cannot set and unset shell options simultaneously\n".into()));
    assert_eq!(out("shopt").lines().next(), Some("extglob\t\toff"));
    assert_eq!((out("shopt").lines().count(), out("shopt -p").lines().last()), (12, Some("shopt -u execfail")));
    assert_eq!(out("shopt -p").lines().nth(5), Some("shopt -s globskipdots"));
    assert_eq!(run("shopt -o -p errexit"), (1, "set +o errexit\n".into(), "".into()));
    assert_eq!(run("shopt -o history nolog"), (1, "history\t\toff\nnolog\t\toff\n".into(), "".into()));
}

#[test]
fn shopt_all_effective_and_42_stubs() {
    let eff = "for s in extglob dotglob nullglob failglob globstar globskipdots nocaseglob nocasematch expand_aliases lastpipe xpg_echo execfail; do \
               shopt -s $s; shopt -q $s || echo fail-on:$s; shopt -u $s; shopt -q $s && echo fail-off:$s; done; echo ok";
    assert_eq!(out(eff), "ok\n");
    let stubs = "for s in autocd cdable_vars cdspell checkhash checkjobs checkwinsize cmdhist compat31 compat32 compat40 compat41 compat42 compat43 compat44 \
                 complete_fullquote direxpand dirspell extdebug extquote force_fignore globasciiranges gnu_errfmt histappend histreedit histverify \
                 hostcomplete huponexit inherit_errexit interactive_comments lithist localvar_inherit localvar_unset login_shell mailwarn no_empty_cmd_completion \
                 progcomp progcomp_alias promptvars restricted_shell shift_verbose sourcepath; do \
                 shopt -s $s; shopt -q $s && echo bad:$s; done; shopt -p autocd sourcepath";
    assert_eq!(run(stubs), (1, "shopt -u autocd\nshopt -u sourcepath\n".into(), "".into()));
}

#[test]
fn shopt_xpg_echo_enables_escapes() {
    assert_eq!(out("echo 'a\\nb'; shopt -s xpg_echo; echo 'a\\nb'"), "a\\nb\na\nb\n");
}

#[test]
fn unimplemented_builtins_hit_coverage_and_return_127() {
    let s = "caller; echo c:$?; ulimit -n; echo u:$?; umask; echo m:$?; times; echo t:$?; kill 1; echo k:$?; jobs; echo j:$?; \
             fg; echo fg:$?; bg; echo bg:$?; disown; echo d:$?; suspend; echo s:$?; fc; echo fc:$?; enable; echo en:$?";
    let (code, o, e, cov) = { let (c, _, _, o, e, cov) = run_with(s, &[], |_| {}); (c, o, e, cov) };
    assert_eq!(code, 0);
    assert_eq!(o, "c:127\nu:127\nm:127\nt:127\nk:127\nj:127\nfg:127\nbg:127\nd:127\ns:127\nfc:127\nen:127\n");
    for name in ["caller", "ulimit", "umask", "times", "kill", "jobs", "fg", "bg", "disown", "suspend", "fc", "enable"] {
        assert!(e.contains(&std::format!("bash: {name}: command not found\n")));
        assert!(cov.contains(&std::format!("bash:builtin:{name}").as_str()));
    }
}
