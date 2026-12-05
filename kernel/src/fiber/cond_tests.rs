//! Native unit tests for L5-2 `[[ ]]` string, pattern, UTF-16, arithmetic, and regex operators.
use super::case_tests::{out, run, run_with};
use crate::fiber::predicate::{cmp_utf16_bytes, parse_cond_int_fallback};
use crate::fiber::Status;
use core::cmp::Ordering;

#[test]
fn cond_string_pattern_logic_and_short_circuit() {
    let s = "x=abc; [[ $x == a* ]] && echo 1; [[ $x == \"a*\" ]] || echo 2; \
             [[ $x = a?c && $x != b* ]] && echo 3; [[ ! -z $x && -n $x || nope ]] && echo 4; \
             [[ b < c && ! ( a > b ) ]] && echo 5; \
             set -u; [[ '' && $unset_var ]] || echo sc1; [[ x || $unset_var ]] && echo sc2";
    assert_eq!(out(s), "1\n2\n3\n4\n5\nsc1\nsc2\n");
}

#[test]
fn cond_extglob_always_on_not_group_and_nocasematch() {
    let s = "[[ foo.md == @(*.txt|*.md) ]] && echo ext; [[ !(empty) ]] || echo off; \
             shopt -s extglob; [[ !(empty) ]] && echo notgrp; [[ ! !(empty) ]] || echo dblnot; \
             shopt -u extglob; shopt -s nocasematch; [[ ABC == abc ]] && echo nc; [[ ABC =~ ^a ]] && echo re";
    assert_eq!(out(s), "ext\noff\nnotgrp\ndblnot\nnc\nre\n");
}

#[test]
fn cond_utf16_ordering_unit_and_e2e() {
    assert_eq!(cmp_utf16_bytes("\u{ff01}".as_bytes(), "\u{1f600}".as_bytes()), Ordering::Greater);
    assert_eq!(cmp_utf16_bytes("\u{e000}".as_bytes(), "\u{10000}".as_bytes()), Ordering::Greater);
    assert_eq!(cmp_utf16_bytes("\u{1f600}".as_bytes(), "\u{1f601}".as_bytes()), Ordering::Less);
    assert_eq!(cmp_utf16_bytes(b"abc", b"abd"), Ordering::Less);
    assert_eq!(cmp_utf16_bytes(&[0xff], "\u{00e9}".as_bytes()), Ordering::Greater);

    let s = "u_bmp=$'\\uff01'; u_sup=$'\\U0001f600'; u_lat=$'\\u00e9'; \
             [[ $u_bmp > $u_sup ]]; echo bmp_gt_sup:$?; [[ $u_bmp < $u_sup ]]; echo bmp_lt_sup:$?; \
             [[ $u_lat > z ]]; echo lat_gt_z:$?; [[ $'\\ue000' > $'\\U00010000' ]]; echo pua_gt_linb:$?";
    assert_eq!(out(s), "bmp_gt_sup:0\nbmp_lt_sup:1\nlat_gt_z:0\npua_gt_linb:0\n");
}

#[test]
fn cond_arith_operands_and_fallback() {
    assert_eq!(parse_cond_int_fallback(b"1/0"), 1);
    assert_eq!(parse_cond_int_fallback(b"-0x10x"), -16);
    assert_eq!(parse_cond_int_fallback(b"010z"), 8);
    assert_eq!(parse_cond_int_fallback(b"2#1019"), 5);
    assert_eq!(parse_cond_int_fallback(b"nope"), 0);

    let s = "[[ 1+1 -eq 2 ]]; echo $?; [[ 010 -eq 8 && 0x10 -ne 10 && 2#101 -gt 4 && 3 -ge 3 && 2 -le 2 ]]; echo $?; \
             [[ abc -eq 0 ]]; echo $?; [[ 1/0 -eq 1 ]]; echo $?; set -u; [[ nope -lt 1 ]]; echo $?";
    assert_eq!(out(s), "0\n0\n0\n0\n0\n");
}

#[test]
fn cond_arith_limits_propagate_as_126() {
    let (c1, s1, l1, _, _, _) =
        run_with("[[ $(while :; do :; done) -eq 0 ]]; echo nope", &[("maxLoopIterations", 5)], |_| {});
    assert_eq!((c1, s1, l1.as_deref()), (126, Status::LimitExceeded, Some("maxLoopIterations")));

    let script = std::format!("[[ {}0 -eq 300 ]]; echo nope", "1+".repeat(300));
    let (c2, s2, l2, _, _, _) = run_with(&script, &[("maxWorkUnits", 10)], |_| {});
    assert_eq!((c2, s2, l2.as_deref()), (126, Status::LimitExceeded, Some("maxWorkUnits")));
}

#[test]
fn cond_regex_rematch_quoting_and_backref_error() {
    let s = "s='key=val'; [[ $s =~ ^([a-z]+)=(v.*)$ ]] && echo \"${BASH_REMATCH[0]}|${BASH_REMATCH[1]}|${BASH_REMATCH[2]}\"; \
             [[ abc =~ ^\"a.c\"$ ]]; echo mixed:$?; [[ 'a b' =~ '^(a b)$' ]]; echo quoted:$?; \
             [[ 'a.c' =~ a\\.c ]]; echo esc:$?; [[ x =~ (a)?x ]]; echo \"[${BASH_REMATCH[1]}]\"; \
             [[ a =~ ([) ]]; echo bad:$?:${#BASH_REMATCH[@]}; br='^(a)b\\1$'; [[ aba =~ $br ]]; echo backref:$?; \
             [[ '😀' =~ ^.$ ]]; echo uni:$?; [[ abc =~ ^[[:alpha:]]+$ ]]; echo posix:$?";
    let (code, o, e) = run(s);
    assert_eq!(code, 0);
    assert_eq!(o, "key=val|key|val\nmixed:0\nquoted:1\nesc:0\n[]\nbad:2:2\nbackref:2\nuni:0\nposix:0\n");
    assert_eq!(e, "bash: conditional expression: syntax error in regular expression\nbash: conditional expression: syntax error in regular expression\n");
}

#[test]
fn cond_rematch_array_cap_row10() {
    let (code, status, lim, o, e, _) =
        run_with("p='(a)(b)(c)(d)'; [[ abcd =~ $p ]]; echo unreachable", &[("maxArrayElements", 3)], |_| {});
    assert_eq!((code, status, lim.as_deref(), o.as_str(), e.as_str()), (126, Status::LimitExceeded, Some("maxArrayElements"), "", "bash: array element limit exceeded (3)\n"));
}

#[test]
fn cond_regex_clears_rematch_on_miss_and_respects_nocasematch() {
    let s = "[[ ab =~ (a)(b) ]]; echo ${#BASH_REMATCH[@]}:${BASH_REMATCH[1]}; \
             [[ xy =~ (a)(b) ]]; echo $?:\"${BASH_REMATCH[0]}\":${#BASH_REMATCH[@]}; \
             shopt -s nocasematch; [[ HELLO =~ ^(h)(e) ]]; echo $?:\"${BASH_REMATCH[1]}${BASH_REMATCH[2]}\"";
    assert_eq!(out(s), "3:a\n1::0\n0:HE\n");
}

#[test]
fn cond_resumable_pattern_and_regex_subst() {
    let s = "[[ 'a*b' == \"$(echo 'a*b')\" ]] && echo patlit; [[ 'axb' == $(echo 'a*b') ]] && echo patglob; \
             [[ 'a.b' =~ \"$(echo 'a.b')\" ]] && echo relit; [[ 'axb' =~ \"$(echo 'a.b')\" ]] || echo relit_no; \
             [[ 'axb' =~ ^$(echo 'a.b')$ ]] && echo re_act";
    assert_eq!(out(s), "patlit\npatglob\nrelit\nrelit_no\nre_act\n");
}

#[test]
fn cond_empty_paths_and_deep_logic_never_recurse() {
    let deep = "[[ ".to_owned() + &"( ".repeat(80) + "a" + &" )".repeat(80) + " ]]";
    assert_eq!(run(&deep).0, 0);
    assert_eq!(out("[[ '' -nt '' || '' -ot '' || '' -ef '' ]]; echo $?"), "1\n");
}
