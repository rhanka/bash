//! Native tests of L6a-1: declaration builtins (§5.1–§5.4), caps and rollback.
use super::super::*;
use crate::fs::Vfs;
use crate::shell::Config;
use std::string::String;

const CEIL: u64 = 1 << 30;

fn drive(f: &mut Fiber) -> Result<(ExecResult, String, String), String> {
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err(String::from("unexpected host call")),
        }
    };
    let mut out = std::vec::Vec::new();
    let mut err = std::vec::Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    Ok((res, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned()))
}

fn run_env_lim(overrides: &[(&str, u64)], env: &[(&[u8], &[u8], bool)], script: &str) -> Result<(ExecResult, String, String), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| String::from("budget"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|_| String::from("vfs"))?, &meta).map_err(|_| String::from("rc"))?;
    let cfg = Config { profile: 1, overrides, env, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|_| String::from("shell"))?, &meta).map_err(|_| String::from("rc"))?;
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).map_err(|_| String::from("spawn"))?;
    drive(&mut f)
}

fn run(script: &str) -> Result<(ExecResult, String, String), String> {
    run_env_lim(&[], &[], script)
}

fn check(script: &str, exit: i32, out: &str, err: &str) -> Result<(), String> {
    let (res, o, e) = run(script)?;
    if (res.exit, o.as_str(), e.as_str()) != (exit, out, err) {
        return Err(format!("{script} => exit {} out {o:?} err {e:?}", res.exit));
    }
    Ok(())
}

fn check_contains(script: &str, needle: &str) -> Result<(), String> {
    let (_, o, _) = run(script)?;
    if !o.contains(needle) {
        return Err(format!("{script} => stdout missing {needle:?} in {o:?}"));
    }
    Ok(())
}

fn check_lacks(script: &str, needle: &str) -> Result<(), String> {
    let (_, o, _) = run(script)?;
    if o.contains(needle) {
        return Err(format!("{script} => stdout has {needle:?} in {o:?}"));
    }
    Ok(())
}

#[test]
fn declare_invalid_option_stops_operands() -> Result<(), String> {
    check("declare -Z probed=1; echo \"probe:$?|${probed-u}\"", 0, "probe:2|u\n", "bash: typeset: -Z: invalid option\n")
}

#[test]
fn declare_bundled_invalid_option_char() -> Result<(), String> {
    check("declare -az probed=1; echo \"z:$?|${probed-u}\"", 0, "z:2|u\n", "bash: typeset: -z: invalid option\n")
}

#[test]
fn declare_invalid_ident_continues_operands() -> Result<(), String> {
    check(
        "declare 1bad=1 ok=2 -- -bad; echo \"s:$?|$ok\"",
        0,
        "s:1|2\n",
        "bash: typeset: `1bad': not a valid identifier\nbash: typeset: `-bad': not a valid identifier\n",
    )
}

#[test]
fn declare_named_p_ignores_filters() -> Result<(), String> {
    check("export x=1; y=2; declare -px x y; echo s:$?", 0, "declare -x x=\"1\"\ndeclare -- y=\"2\"\ns:0\n", "")
}

#[test]
fn declare_declared_unset_named_and_missing() -> Result<(), String> {
    check("declare u1; declare -p u1; declare -p nope; echo s:$?", 0, "declare -- u1\ns:1\n", "bash: declare: nope: not found\n")
}

#[test]
fn declare_p_all_omits_declared_unset() -> Result<(), String> {
    check_contains("declare du; declare -p du", "declare -- du\n")?;
    check_lacks("declare du; declare -p; echo END", "du")
}

#[test]
fn declare_plus_a_keeps_literal_scalar() -> Result<(), String> {
    check("declare +a s=(1 2 3); arr=(x y); declare +a arr; echo \"$s|${arr[*]}\"", 0, "(1 2 3)|x y\n", "")
}

#[test]
fn declare_integer_case_transforms() -> Result<(), String> {
    check("declare -i n=2+3; declare -l w=AbC; declare -u w; w=hi; declare -lu u=LoW; echo \"$n|$w|$u\"", 0, "5|HI|LOW\n", "")
}

#[test]
fn declare_integer_append_sums() -> Result<(), String> {
    check("declare -i n=5; declare -i n+=4; echo $n", 0, "9\n", "")
}

#[test]
fn declare_plus_i_is_ignored() -> Result<(), String> {
    check("declare -i n=5; declare +i n; n=1+1; echo $n", 0, "2\n", "")
}

#[test]
fn declare_plus_x_suppresses_allexport() -> Result<(), String> {
    check("set -a; declare +x loc_only=1; set +a; declare -p loc_only", 0, "declare -- loc_only=\"1\"\n", "")?;
    check("declare +x -x reex=3; declare -p reex", 0, "declare -x reex=\"3\"\n", "")
}

#[test]
fn declare_nameref_inert_and_plus_n() -> Result<(), String> {
    check("bad='1+1'; declare -n bad; echo \"$bad|${bad@a}\"", 0, "1+1|n\n", "")?;
    check("t=9; declare -n nr=t; declare +n nr; echo $nr", 0, "t\n", "")
}

#[test]
fn declare_conversion_errors_continue() -> Result<(), String> {
    check(
        "a=(1); declare -A a; echo a:$?; declare -A m=([k]=v); declare m=(1); echo b:$?; declare -a m; echo c:$?",
        0,
        "a:1\nb:1\nc:0\n",
        "bash: declare: a: cannot convert indexed to associative array\nbash: declare: m: cannot convert associative to indexed array\n",
    )
}

#[test]
fn declare_readonly_assignment_is_fatal() -> Result<(), String> {
    check("readonly R=1; declare R=2; echo no", 1, "", "bash: R: readonly variable\n")
}

#[test]
fn declare_negative_subscript_operand_is_noop() -> Result<(), String> {
    check("a[5]=five; declare a[-1]=upd; echo \"$?|${a[5]}|${#a[@]}\"", 0, "0|five|1\n", "")
}

#[test]
fn declare_subscript_above_max_safe_int_rejected() -> Result<(), String> {
    check(
        "a=(x); declare a[9007199254740992]=over; echo \"s:$?|${#a[@]}\"",
        0,
        "s:1|1\n",
        "bash: line 1: a[9007199254740992]: bad array subscript\n",
    )
}

#[test]
fn declare_inside_function_and_global_flag() -> Result<(), String> {
    check("loc=0; f(){ declare loc=1; declare -g glob=2; typeset tloc=3; }; f; echo \"$loc|$glob|${tloc-u}\"", 0, "0|2|u\n", "")
}

#[test]
fn declare_g_updates_hidden_global_scalar() -> Result<(), String> {
    check(
        "g=orig; outer(){ local g=outer_loc; inner; echo \"outer:$g\"; }; inner(){ local g=inner_loc; declare -g g=newglob; declare -g g+=_tail; echo \"inner:$g\"; }; outer; echo \"top:$g\"",
        0,
        "inner:inner_loc\nouter:outer_loc\ntop:newglob_tail\n",
        "",
    )
}

#[test]
fn declare_g_from_deeper_frame_without_local_cell() -> Result<(), String> {
    check(
        "g=orig; outer(){ local g=ol; inner; echo \"outer:$g\"; }; inner(){ declare -g g=new; echo \"inner:$g\"; }; outer; echo \"top:$g\"",
        0,
        "inner:ol\nouter:ol\ntop:new\n",
        "",
    )
}

#[test]
fn declare_g_updates_hidden_global_array() -> Result<(), String> {
    check("arr=(a); f(){ local -a arr=(loc); declare -g -a arr=(glob1 glob2); echo \"in:${arr[*]}\"; }; f; echo \"out:${arr[*]}\"", 0, "in:loc\nout:glob1 glob2\n", "")
}

#[test]
fn local_listing_is_sorted_and_raw() -> Result<(), String> {
    check("f(){ local b=2 a=1 unset_l; local; }; f", 0, "a=1\nb=2\n", "")
}

#[test]
fn local_outside_function_rejected() -> Result<(), String> {
    check("local x=1; echo s:$?", 0, "s:1\n", "bash: local: can only be used in a function\n")?;
    check("(local sub=1); echo s:$?", 0, "s:1\n", "bash: local: can only be used in a function\n")
}

#[test]
fn local_bare_readonly_shadow_is_empty() -> Result<(), String> {
    check("readonly R=1; f(){ local R; echo \"bare:$?:[$R]\"; }; f", 0, "bare:0:[]\n", "")
}

#[test]
fn local_readonly_assignment_is_fatal() -> Result<(), String> {
    check("readonly R=1; f(){ local R=2; echo no; }; f; echo after", 1, "", "bash: R: readonly variable\n")
}

#[test]
fn local_ignored_flag_chars_and_double_dash() -> Result<(), String> {
    check("f(){ local -z -- -r g=ok; echo $g; }; f", 0, "ok\n", "")
}

#[test]
fn local_invalid_ident_and_nameref_target() -> Result<(), String> {
    check(
        "f(){ local 1bad=3 good=4 +x; echo \"s:$?|$good\"; }; f",
        0,
        "s:1|4\n",
        "bash: local: `1bad=3': not a valid identifier\nbash: local: `+x': not a valid identifier\n",
    )?;
    check("f(){ local -n r=@; echo s:$?; }; f", 0, "s:1\n", "bash: local: `@': invalid variable name for name reference\n")
}

#[test]
fn readonly_listing_escapes_backslash_and_quote() -> Result<(), String> {
    check("readonly r1='a\"b\\c' r2=plain; readonly", 0, "declare -r r1=\"a\\\"b\\\\c\"\ndeclare -r r2=\"plain\"\n", "")
}

#[test]
fn readonly_nonidentifier_parity() -> Result<(), String> {
    check("readonly 1bad=x; readonly +r; echo s:$?", 0, "s:0\n", "")
}

#[test]
fn readonly_literal_is_raw_indexed() -> Result<(), String> {
    check("readonly -A m=([a]=1); declare -p m", 0, "declare -a m=([0]=\"[a]=1\")\n", "")
}

#[test]
fn readonly_p_with_operands_marks_readonly() -> Result<(), String> {
    check("R=val; readonly -p R; declare -p R", 0, "declare -r R=\"val\"\n", "")
}

#[test]
fn export_bare_array_quirk() -> Result<(), String> {
    check_contains("arr=(1 2); export arr; export -p", "declare -x arr=\"\"\n")?;
    check_contains("arr=(1 2); export arr; declare -p arr", "declare -a arr=([0]=\"1\" [1]=\"2\")\n")
}

#[test]
fn export_invalid_ident_continues_without_n() -> Result<(), String> {
    check("export 1bad=1 GOOD=2; echo \"s:$?|$GOOD\"", 0, "s:1|2\n", "bash: export: `1bad=1': not a valid identifier\n")
}

#[test]
fn export_n_invalid_ident_stops_operands() -> Result<(), String> {
    let (res, o, e) = run("export A=1 B=2; export -n 1bad B; rc=$?; export -p; echo \"s:$rc\"")?;
