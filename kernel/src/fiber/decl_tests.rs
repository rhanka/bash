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
