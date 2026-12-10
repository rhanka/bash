//! Native unit tests for L6b-1 S3 (`alias`/`unalias` forms, quoting, active-set cycle).
use super::super::xform::quote_shell_word;
use super::super::*;
use crate::shell::Config;
use crate::util::bytes_in;

const CEIL: u64 = 1 << 30;

fn run_with(script: &str, overrides: &[(&str, u64)]) -> (ExecResult, String, String) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(crate::fs::Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config {
        profile: 1,
        overrides,
        env: &[(b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true), (b"BASHOPTS", b"globskipdots", true), (b"PATH", b"/usr/bin:/bin", true)],
        ..Config::default()
    };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("host"),
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    f.drain_output(false, 65536, |c| out.push_str(&String::from_utf8_lossy(c)));
    f.drain_output(true, 65536, |c| err.push_str(&String::from_utf8_lossy(c)));
    (res, out, err)
}

#[test]
fn alias_define_list_order_and_redefine_position() {
    let (res, out, err) = run_with("alias z='echo Z' a='echo A'; alias; alias z='echo Z2'; alias; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias z='echo Z'\nalias a='echo A'\nalias z='echo Z2'\nalias a='echo A'\nrc:0\n", ""));
}

#[test]
fn alias_empty_value_lists_but_lookup_misses() {
    let (res, out, err) = run_with("alias ev=; alias; alias ev; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias ev=''\nrc:1\n", "alias: ev: not found\n"));
}

#[test]
fn alias_dashdash_and_dash_names() {
    let (res, out, err) = run_with("alias --; echo dd:$?; alias -- -x='echo X'; alias -- -x; echo rc:$?; alias -p; echo rp:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "dd:0\nalias -x='echo X'\nrc:0\nrp:1\n", "alias: -p: not found\n"));
}

#[test]
fn alias_mixed_define_lookup_first_equals_empty_name() {
    let (res, out, err) = run_with("alias x='y' x; echo rc:$?; alias =x; alias ''; alias a=b=c; alias a", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias x='y'\nrc:0\nalias ='x'\nalias a='b=c'\n", ""));
}

#[test]
fn alias_multi_lookup_prints_all_sticky_failure() {
    let (res, out, err) = run_with("alias e1='echo 1' e2='echo 2'; alias e1 nosuch e2; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias e1='echo 1'\nalias e2='echo 2'\nrc:1\n", "alias: nosuch: not found\n"));
}

#[test]
fn alias_listing_escapes_embedded_single_quote() {
    let (res, out, err) = run_with("alias q=\"echo 'a b'\"; alias q", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias q='echo '\\''a b'\\'''\n", ""));
}

#[test]
fn unalias_remove_missing_is_sticky() {
    let (res, out, err) = run_with("alias a='echo A' b='echo B'; unalias a nosuch b; echo rc:$?; alias; echo done", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\ndone\n", "unalias: nosuch: not found\n"));
}

#[test]
fn unalias_a_first_clears_all_and_ignores_rest() {
    let (res, out, err) = run_with("alias a='echo A'; unalias -a nosuch; echo rc:$?; alias; echo done", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:0\ndone\n", ""));
}

#[test]
fn unalias_a_after_operand_is_a_name() {
    let (res, out, err) = run_with("unalias nosuch1 -a nosuch2; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\n", "unalias: nosuch1: not found\nunalias: -a: not found\nunalias: nosuch2: not found\n"));
}

#[test]
fn unalias_usage_dashdash_name_and_dash_name() {
    let (res, out, err) = run_with("unalias; echo rc:$?; unalias -- -m; echo rc2:$?; unalias -z; echo rc3:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\nrc2:1\nrc3:1\n", "unalias: usage: unalias [-a] name [name ...]\nunalias: -m: not found\nunalias: -z: not found\n"));
}

#[test]
fn alias_env_assignment_defines_and_readonly_is_overwritten() {
    let (res, out, err) = run_with("BASH_ALIAS_x='echo ENVX'; alias x; BASH_ALIAS_r='echo OLD'; readonly BASH_ALIAS_r; alias r='echo NEW'; echo st:$?; alias r", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias x='echo ENVX'\nst:0\nalias r='echo NEW'\n", ""));
}

