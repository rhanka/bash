//! Native unit tests for L6b-1 slice S1 (`test` / `[`, spec 5.1 and 7.6).
//! Helpers return `Err(String)` instead of panicking so this file adds no R4 panic sites.
use super::case_tests::{run, run_with};
use crate::fs::Op;

fn chk(script: &str, want_out: &str) -> Result<(), String> {
    chk3(script, 0, want_out, "")
}

fn chk3(script: &str, want_code: i32, want_out: &str, want_err: &str) -> Result<(), String> {
    let (code, out, err) = run(script);
    if code == want_code && out == want_out && err == want_err {
        Ok(())
    } else {
        Err(format!("{script} => code={code} out={out:?} err={err:?}"))
    }
}

fn chk_w(script: &str, want_out: &str) -> Result<(), String> {
    let (code, _, _, out, err, _) = run_with(script, &[], |v| {
        let _ = v.op(Op::Mkdir { path: b"/w/d", recursive: true, mode: Some(0o755) });
        let _ = v.op(Op::WriteFile { path: b"/w/f", data: b"x", offset: None, truncate: true, mode: Some(0o644), mtime_ms: None });
        let _ = v.op(Op::WriteFile { path: b"/w/e", data: b"", offset: None, truncate: true, mode: Some(0o444), mtime_ms: None });
        let _ = v.op(Op::WriteFile { path: b"/w/x", data: b"echo xi\n", offset: None, truncate: true, mode: Some(0o755), mtime_ms: None });
        let _ = v.op(Op::WriteFile { path: b"/w/su", data: b"x", offset: None, truncate: true, mode: Some(0o7777), mtime_ms: None });
        let _ = v.op(Op::WriteFile { path: b"/w/d/k", data: b"", offset: None, truncate: true, mode: None, mtime_ms: None });
    });
    if code == 0 && out == want_out && err.is_empty() {
        Ok(())
    } else {
        Err(format!("{script} => code={code} out={out:?} err={err:?}"))
    }
}

#[test]
fn arity_zero_and_one() -> Result<(), String> {
    chk("test; echo rc:$?; test ''; echo rc:$?; test x; echo rc:$?; test -n; echo rc:$?; test !; echo rc:$?; test '('; echo rc:$?; test --help; echo rc:$?; test -f; echo rc:$?", "rc:1\nrc:1\nrc:0\nrc:0\nrc:0\nrc:0\nrc:0\nrc:0\n")
}

#[test]
fn two_arg_negation_and_strings() -> Result<(), String> {
    chk("test ! x; echo rc:$?; test ! ''; echo rc:$?; test -z ''; echo rc:$?; test -z x; echo rc:$?; test -n ''; echo rc:$?; test -n x; echo rc:$?", "rc:1\nrc:0\nrc:0\nrc:1\nrc:1\nrc:0\n")
}

#[test]
fn two_arg_unknown_and_pairs_are_false() -> Result<(), String> {
    chk("test -q x; echo rc:$?; test -- x; echo rc:$?; test a =; echo rc:$?; test 1 -eq; echo rc:$?; test a ')'; echo rc:$?", "rc:1\nrc:1\nrc:1\nrc:1\nrc:1\n")
}

#[test]
fn grammar_too_many_arguments() -> Result<(), String> {
    chk3("test a b c; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")?;
    chk3("test a -z b; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")?;
    chk3("test '(' x ')' extra; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")?;
    chk3("test -eq 1 1; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")?;
    chk3("test 1 -eqx 1; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")?;
    chk3("test -f f extra; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")
}

#[test]
fn grammar_missing_paren() -> Result<(), String> {
    chk3("test '(' a; echo rc:$?", 0, "rc:2\n", "test: '(' without matching ')'\n")?;
    chk3("test '(' x; echo rc:$?", 0, "rc:2\n", "test: '(' without matching ')'\n")?;
    chk3("test ! '(' x; echo rc:$?", 0, "rc:2\n", "test: '(' without matching ')'\n")
}

#[test]
fn grammar_dangling_paren_is_silent_false() -> Result<(), String> {
    chk("test '(' x ')' ')'; echo rc:$?; test a ')'; echo rc:$?", "rc:1\nrc:1\n")
}

#[test]
fn grammar_missing_operand_after_and() -> Result<(), String> {
    chk_w("cd /w; test x -a; echo rc:$?; test -a x -a; echo rc:$?; test '(' x -a ')'; echo rc:$?", "rc:1\nrc:1\nrc:1\n")
}

#[test]
fn precedence_and_binds_tighter_than_or() -> Result<(), String> {
    chk("test x -o '' -a ''; echo rc:$?; test '' -a '' -o x; echo rc:$?; test '' -a x -o ''; echo rc:$?; test x -a '' -o '' -a x; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:0\n")
}

#[test]
fn negation_and_nested_parens() -> Result<(), String> {
    chk("test ! '' -a x; echo rc:$?; test ! ! ! x; echo rc:$?; test '(' '' -o x ')' -a ''; echo rc:$?; test '(' '(' x ')' ')'; echo rc:$?; test ! '(' x ')'; echo rc:$?", "rc:0\nrc:1\nrc:1\nrc:0\nrc:1\n")
}

#[test]
fn lookahead_unary_in_compound() -> Result<(), String> {
    chk("test -o errexit -a x; echo rc:$?; test -o errexit -a ''; echo rc:$?; test -o -o errexit; echo rc:$?", "rc:1\nrc:1\nrc:0\n")
}

#[test]
fn lookahead_r_is_not_a_compound_unary() -> Result<(), String> {
    chk3("test -R x -o y; echo rc:$?", 0, "rc:2\n", "test: too many arguments\n")
}

#[test]
fn bracket_forms_and_missing_bracket() -> Result<(), String> {
    chk("[ ]; echo rc:$?; [ x ]; echo rc:$?; [ '' ]; echo rc:$?; [ -n x ]; echo rc:$?; [ 1 -eq 1 ]; echo rc:$?; [ --help ]; echo rc:$?", "rc:1\nrc:0\nrc:1\nrc:0\nrc:0\nrc:0\n")?;
    chk3("[ x; echo rc:$?", 0, "rc:2\n", "[: missing ']'\n")?;
    chk3("[ x -a ]; echo rc:$?", 0, "rc:1\n", "")
}

#[test]
fn integer_valid_forms() -> Result<(), String> {
    chk("test 1 -eq 1; echo rc:$?; test 1 -ne 1; echo rc:$?; test 1 -lt 2; echo rc:$?; test 2 -le 2; echo rc:$?; test 3 -gt 2; echo rc:$?; test 3 -ge 4; echo rc:$?; test 010 -eq 10; echo rc:$?; test +5 -eq 5; echo rc:$?; test -0 -eq 0; echo rc:$?; test ' 5 ' -eq 5; echo rc:$?; test '' -eq 0; echo rc:$?; test '  ' -eq 0; echo rc:$?", "rc:0\nrc:1\nrc:0\nrc:0\nrc:0\nrc:1\nrc:0\nrc:0\nrc:0\nrc:0\nrc:0\nrc:0\n")
}

#[test]
fn integer_invalid_is_silent_exit_2() -> Result<(), String> {
    chk("test 0x10 -eq 16; echo rc:$?; test 1.5 -eq 1; echo rc:$?; test 2e3 -eq 2000; echo rc:$?; test 5x -eq 5; echo rc:$?; test abc -eq 0; echo rc:$?; test x -eq y; echo rc:$?", "rc:2\nrc:2\nrc:2\nrc:2\nrc:2\nrc:2\n")
}
