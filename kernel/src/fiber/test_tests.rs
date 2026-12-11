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
fn entry_arity_forms_and_group_operands() -> Result<(), String> {
    chk3("test '(' ')'; echo rc:$?; test '(' '('; echo rc:$?; test '(' '(' ')' ')'; echo rc:$?", 0, "rc:2\nrc:2\nrc:2\n", "test: '(' without matching ')'\ntest: '(' without matching ')'\ntest: '(' without matching ')'\n")?;
    chk("test '(' ')' ')'; echo rc:$?; test '(' ')' '(' ')'; echo rc:$?; test a b; echo rc:$?; test '!' = '!'; echo rc:$?; test '(' '=' ')'; echo rc:$?", "rc:0\nrc:1\nrc:1\nrc:0\nrc:1\n")?;
    chk("test '(' ')' -a x; echo rc:$?; test x -o '(' a; echo rc:$?; test '' -a '(' a; echo rc:$?; test x -a '(' ')'; echo rc:$?; test '(' ')' -o ''; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:0\nrc:0\n")?;
    chk("test x -a '(' a; echo rc:$?; test '(' a -a b; echo rc:$?; test '(' a -a x; echo rc:$?; test '(' x ')' -a '('; echo rc:$?", "rc:0\nrc:0\nrc:0\nrc:1\n")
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
    chk("test x -o '' -a ''; echo rc:$?; test '' -a '' -o x; echo rc:$?; test '' -a x -o ''; echo rc:$?; test x -a '' -o '' -a x; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:1\n")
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
    chk3("[ x; echo rc:$?", 0, "rc:2\n", "[: missing `]'\n")?;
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

#[test]
fn integer_f64_equality() -> Result<(), String> {
    chk("test 9007199254740993 -eq 9007199254740992; echo rc:$?; test 9007199254740993 -gt 9007199254740992; echo rc:$?; test 9007199254740993 -ne 9007199254740992; echo rc:$?", "rc:0\nrc:1\nrc:1\n")
}

#[test]
fn integer_shortcircuit_and_entry_error() -> Result<(), String> {
    chk("test x -o 1.5 -eq 1; echo rc:$?; test '' -a 1.5 -eq 1; echo rc:$?; test '' -o 1.5 -eq 1; echo rc:$?; test ! 1.5 -eq 1; echo rc:$?; test '(' 1.5 -eq 1 ')'; echo rc:$?; test x -a 1.5 -eq 1; echo rc:$?", "rc:0\nrc:1\nrc:1\nrc:2\nrc:1\nrc:1\n")
}

#[test]
fn option_o_off_and_on() -> Result<(), String> {
    chk("test -o errexit; echo rc:$?; test -o e; echo rc:$?; test -o nounset; echo rc:$?; test -o u; echo rc:$?; test -o pipefail; echo rc:$?; test -o xtrace; echo rc:$?; test -o x; echo rc:$?; test -o posix; echo rc:$?; test -o nullglob; echo rc:$?; test -o nosuch; echo rc:$?; test -o ''; echo rc:$?", "rc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\n")?;
    chk("set -e; if test -o errexit; then echo e:0; else echo e:1; fi; set +e; set -u; if test -o nounset; then echo u:0; else echo u:1; fi; set +u; set -o pipefail; if test -o pipefail; then echo p:0; else echo p:1; fi; set +o pipefail; set -o posix; if test -o posix; then echo posix:0; else echo posix:1; fi; set +o posix", "e:0\nu:0\np:0\nposix:1\n")
}

#[test]
fn var_v_scalars_arrays_assoc() -> Result<(), String> {
    chk("a=(1 2); declare -A m=([k]=v); e=; test -v e; echo rc:$?; test -v nosuchvar; echo rc:$?; test -v a; echo rc:$?; test -v a[0]; echo rc:$?; test -v a[5]; echo rc:$?; test -v a[-1]; echo rc:$?; test -v m[k]; echo rc:$?; test -v m[zz]; echo rc:$?", "rc:0\nrc:1\nrc:0\nrc:0\nrc:1\nrc:0\nrc:0\nrc:1\n")
}

#[test]
fn var_v_positionals_and_specials() -> Result<(), String> {
    chk("set -- p1 p2; test -v 1; echo rc:$?; test -v 2; echo rc:$?; test -v 3; echo rc:$?; test -v 0; echo rc:$?; test -v @; echo rc:$?; test -v '#'; echo rc:$?; test -v '?'; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:1\nrc:0\nrc:0\nrc:0\n")
}

#[test]
fn var_v_nameref_and_dangling() -> Result<(), String> {
    chk("a=(1 2); declare -n ref=a; declare -n dang=nosuchvar; test -v ref; echo rc:$?; test -v dang; echo rc:$?; test -v ref[1]; echo rc:$?", "rc:0\nrc:0\nrc:1\n")
}

#[test]
fn var_v_bad_subscript_diag() -> Result<(), String> {
    chk3("a=(1 2); test -v a[-9]; echo rc:$?", 0, "rc:1\n", "bash: line 1: a: bad array subscript\n")
}

#[test]
fn var_v_arith_error_diag() -> Result<(), String> {
    chk3("a=(1 2); test -v 'a[1/0]'; echo rc:$?", 0, "rc:1\n", "bash: conditional expression: division by 0\n")
}

#[test]
fn two_arg_special_ops() -> Result<(), String> {
    chk("declare -n ref=x; x=1; test -R ref; echo rc:$?; test -R x; echo rc:$?; test -R nosuch; echo rc:$?; test -t 0; echo rc:$?; test -t abc; echo rc:$?; test -t ''; echo rc:$?", "rc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\n")
}

#[test]
fn compound_t_is_false_primary() -> Result<(), String> {
    chk("test -t 1 -o x; echo rc:$?; [ -t 1 -o x ]; echo rc:$?; test -t 1 -a x; echo rc:$?; test x -a -t 1; echo rc:$?; test ! -t 1 -o x; echo rc:$?; test '(' -t 1 ')'; echo rc:$?; test -t abc -o x; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:1\nrc:0\nrc:1\nrc:0\n")
}

#[test]
fn file_unary_empty_path_stats_cwd() -> Result<(), String> {
    chk_w("cd /w; test -e ''; echo rc:$?; test -d ''; echo rc:$?; test -r ''; echo rc:$?; test -f ''; echo rc:$?; test -s ''; echo rc:$?; test -a ''; echo rc:$?", "rc:0\nrc:0\nrc:0\nrc:1\nrc:1\nrc:0\n")
}

#[test]
fn file_char_ownership_and_devnull() -> Result<(), String> {
    chk_w("cd /w; test -c /dev/null; echo rc:$?; test -c /dev/zero; echo rc:$?; test -c f; echo rc:$?; test -f /dev/null; echo rc:$?; test -O f; echo rc:$?; test -G f; echo rc:$?; test -N f; echo rc:$?; test -O missing; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:0\nrc:0\nrc:0\nrc:0\nrc:1\n")
}

#[test]
fn file_unary_modes_and_kinds() -> Result<(), String> {
    chk_w("cd /w; test -u su; echo rc:$?; test -g su; echo rc:$?; test -k su; echo rc:$?; test -w e; echo rc:$?; test -x e; echo rc:$?; test -x x; echo rc:$?; test -s f; echo rc:$?; test -s e; echo rc:$?; test -s d; echo rc:$?; test -h f; echo rc:$?; test -b f; echo rc:$?; test -p f; echo rc:$?; test -S f; echo rc:$?", "rc:0\nrc:0\nrc:0\nrc:1\nrc:1\nrc:0\nrc:0\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\nrc:1\n")
}

#[test]
fn file_binary_empty_and_missing() -> Result<(), String> {
    chk_w("cd /w; test '' -ef ''; echo rc:$?; test . -ef ''; echo rc:$?; test '' -ef f; echo rc:$?; test f -nt missing; echo rc:$?; test missing -ot f; echo rc:$?; test f -ef f; echo rc:$?; test f -nt f; echo rc:$?; test missing -ef missing; echo rc:$?; test missing -nt missing; echo rc:$?", "rc:0\nrc:0\nrc:1\nrc:0\nrc:0\nrc:0\nrc:1\nrc:1\nrc:1\n")
}

#[test]
fn string_binary_ops() -> Result<(), String> {
    chk("test abc = 'a*'; echo rc:$?; test abc = abc; echo rc:$?; test abc == abc; echo rc:$?; test abc != abd; echo rc:$?; nl=$'x\\ny'; test \"$nl\" = $'x\\ny'; echo rc:$?; test 10 '<' 9; echo rc:$?; test 10 '>' 9; echo rc:$?; test 'é' '<' z; echo rc:$?; test '😀' '<' '�'; echo rc:$?; test '😀' '>' '�'; echo rc:$?", "rc:1\nrc:0\nrc:0\nrc:0\nrc:0\nrc:0\nrc:1\nrc:1\nrc:0\nrc:1\n")
}

#[test]
fn function_shadowing() -> Result<(), String> {
    chk("test() { echo F; }; test; echo rc:$?; set -o posix; test; echo rc:$?; lower=x; [ -n \"$lower\" ]; echo rc:$?", "F\nrc:0\nF\nrc:0\nrc:0\n")
}

#[test]
fn deep_negation_and_parens() -> Result<(), String> {
    let neg = format!("test {}; echo rc:$?", "! ".repeat(4000) + "x");
    chk(&neg, "rc:0\n")?;
    let par = std::format!("test {}x{}; echo rc:$?", "'(' ".repeat(800), " ')'".repeat(800));
    chk(&par, "rc:0\n")
}

#[test]
fn binary_priority_over_unary_lookahead() -> Result<(), String> {
    chk3("test -a = -a; echo rc:$?; test -n = -a; echo rc:$?; test -a = -a -a b = b; echo rc:$?; test x -a -a b = b; echo rc:$?", 0, "rc:0\nrc:1\nrc:0\nrc:2\n", "test: too many arguments\n")
}

#[test]
fn parse_test_int_direct() -> Result<(), String> {
    use super::super::predicate::parse_test_int;
    let ok: &[(&[u8], f64)] = &[(b"", 0.0), (b"  ", 0.0), (b"010", 10.0), (b"+5", 5.0), (b"-0", 0.0), (b" 42 ", 42.0), (b"9007199254740993", 9007199254740992.0)];
    for (raw, want) in ok {
        match parse_test_int(raw) {
            Some(v) if v == *want => {}
            other => return Err(format!("parse_test_int({raw:?}) = {other:?}, want {want}")),
        }
    }
    for raw in [&b"0x10"[..], b"1.5", b"2e3", b"5x", b"abc", b"-", b"+", b"1 2"] {
        match parse_test_int(raw) {
            None => {}
            other => return Err(format!("parse_test_int({raw:?}) = {other:?}, want None")),
        }
    }
    Ok(())
}
