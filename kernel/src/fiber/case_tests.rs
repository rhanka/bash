//! Native unit tests for L5-2 `case` dispatch, GNU quoting/brackets, and `V10` extglob cap.
use super::pattern::normalize_glob_bang;
use crate::cmd::COVERAGE_FEATURES;
use crate::fiber::{Fiber, Opts, Status, Step};
use crate::fs::Vfs;
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell};
use std::string::String;
use std::vec::Vec;

pub(super) const CEIL: u64 = 1 << 30;

pub(super) fn run_with(
    script: &str,
    overrides: &[(&str, u64)],
    setup: impl FnOnce(&Vfs),
) -> (i32, Status, Option<String>, String, String, Vec<&'static str>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    setup(&vfs);
    let cfg = Config { profile: 1, overrides, coverage: true, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(200_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let (mut out, mut err) = (Vec::new(), Vec::new());
    f.drain_output(false, 65536, |c| out.extend_from_slice(c));
    f.drain_output(true, 65536, |c| err.extend_from_slice(c));
    let cov = f.coverage.as_slice().iter().map(|&id| COVERAGE_FEATURES[id as usize]).collect();
    let lim = res.limit_name.as_ref().map(|s| String::from(s.as_str()));
    (res.exit, res.status, lim, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned(), cov)
}

pub(super) fn run(script: &str) -> (i32, String, String) {
    let (code, _, _, out, err, _) = run_with(script, &[], |_| {});
    (code, out, err)
}

pub(super) fn out(script: &str) -> String {
    let (code, o, e) = run(script);
    assert_eq!((code, e.as_str()), (0, ""), "script failed: {script}");
    o
}

#[test]
fn case_basic_and_all_three_terminators() {
    let s = "for w in a b zz ''; do case $w in a) echo A;& b) echo B;;& *) echo star;; esac; done; \
             case q in x) ;; esac; echo none:$?; case a in a) ;; esac; echo empty:$?; \
             case a in a) false;& b) ;; esac; echo fall:$?";
    assert_eq!(out(s), "A\nB\nstar\nB\nstar\nstar\nstar\nnone:0\nempty:0\nfall:1\n");
}

#[test]
fn case_multiple_patterns_and_status_preservation() {
    let s = "false; case $? in 0|2) echo bad;; 1) echo one;; esac; \
             case x in a|x|b) (exit 7);; esac; echo $?; case x in x) true;;& y) false;; esac; echo $?";
    assert_eq!(out(s), "one\n7\n0\n");
}

#[test]
fn case_gnu_per_part_quoting_row2() {
    let s = "p='a*'; for w in abc 'a*' zzz; do case $w in \"$p\") echo lit;; $p) echo glob;; *) echo none;; esac; done; \
             case axxb in a'*'b) echo mixed;; *) echo no-mixed;; esac; \
             case 'a*b' in a'*'b) echo lit2;; esac; case 'a*b' in a\\*b) echo esc;; esac";
    assert_eq!(out(s), "glob\nlit\nnone\nno-mixed\nlit2\nesc\n");
}

#[test]
fn case_gnu_brackets_negation_and_leading_rbracket_row3() {
    let s = "case b in [!a]) echo neg;; esac; case a in [!a]) echo bad;; *) echo ok;; esac; \
             case ']' in []a]) echo br;; esac; case x in [!]]) echo notbr;; esac; \
             case ']' in [!]]) echo bad2;; *) echo ok2;; esac; case '!' in ['!'a]) echo litbang;; esac; \
             case '[!]' in [!]) echo unclosed;; esac; case 'x' in [![:digit:]]) echo nondig;; esac";
    assert_eq!(out(s), "neg\nok\nbr\nnotbr\nok2\nlitbang\nunclosed\nnondig\n");
}

#[test]
fn case_unicode_extglob_and_nocasematch() {
    let s = "case b in [^a]) echo caret;; esac; case a in [^a]) echo no;; [ab]) echo set;; esac; \
             case '😀' in ?) echo emoji1;; ??) echo emoji2;; esac; \
             shopt -s extglob nocasematch; case FOO.TXT in @(*.txt|*.md)) echo ext;; esac";
    assert_eq!(out(s), "caret\nset\nemoji1\next\n");
}

#[test]
fn case_nounset_script_level_and_lazy_patterns() {
    let (code, o, e) = run("set -u; case $u in *) echo no;; esac; echo after");
    assert_eq!((code, o.as_str(), e.as_str()), (1, "", "bash: u: unbound variable\n"));
    assert_eq!(out("set -u; case a in a) echo hit;; $u) echo no;; esac"), "hit\n");
}

#[test]
fn case_resumable_subst_and_one_fuel_stepping() {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let sh = KRc::try_new_in(Shell::create(vfs, &Config { profile: 1, ..Config::default() }, CEIL).unwrap(), &meta).ok().unwrap();
    let script = b"case $(echo ab) in $(echo 'a*')*) echo matched;; esac; case 'a*' in \"$(echo 'a*')\") echo lit;; esac";
    let mut f = Fiber::spawn(sh, None, &Opts { script, ..Opts::default() }).unwrap();
    let mut yields = 0usize;
    let res = loop { match f.run(1) { Step::Done(r) => break r, Step::OutOfFuel => yields += 1, Step::Host { .. } => panic!() } };
    let mut buf = Vec::new();
    f.drain_output(false, 4096, |c| buf.extend_from_slice(c));
    assert_eq!((res.exit, yields > 0, buf.as_slice()), (0, true, b"matched\nlit\n".as_slice()));
}

#[test]
fn case_loop_control_under_fallthrough() {
    let s = "for i in 1 2 3; do case $i in 2) break;& *) echo $i;; esac; done; \
             f() { case a in a) return 5;& *) echo no;; esac; }; f; echo $?";
    assert_eq!(out(s), "1\n5\n");
}

#[test]
fn extglob_depth_cap_is_nonmatch_v10() {
    let s = "shopt -s extglob; case a in @(@(@(@(@(a)))))) echo m;; *) echo none;; esac; echo s:$?; \
             [[ a == @(@(@(@(@(a))))) ]]; echo c:$?";
    let (code, status, lim, o, e, _) = run_with(s, &[("maxCallDepth", 3)], |_| {});
    assert_eq!((code, status, lim, o.as_str(), e.as_str()), (0, Status::Completed, None, "none\ns:0\nc:1\n", ""));
}

#[test]
fn normalize_glob_bang_edge_cases() {
    crate::mem::testing::reset(CEIL);
    let b = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    assert!(normalize_glob_bang(b"abc*", &b).unwrap().is_none());
    assert_eq!(normalize_glob_bang(b"[!a]", &b).unwrap().unwrap().as_slice(), b"[^a]");
    assert_eq!(normalize_glob_bang(b"[!]]", &b).unwrap().unwrap().as_slice(), b"[^]]");
    assert_eq!(normalize_glob_bang(b"[!]", &b).unwrap().unwrap().as_slice(), b"\\[!]" );
    assert_eq!(normalize_glob_bang(b"\\[!a]", &b).unwrap().unwrap().as_slice(), b"\\[!a]");
    assert_eq!(normalize_glob_bang(b"[![:digit:]]", &b).unwrap().unwrap().as_slice(), b"[^[:digit:]]");
}
