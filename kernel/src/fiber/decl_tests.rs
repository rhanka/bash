//! Native tests of L6a-1: `declare`/`typeset` (§5.1). The hidden-global
//! `declare -g` tests and the caps/rollback tests move with those seams to
//! the follow-up patch `tmp/declare-g-caps-followup.patch`; the `local`,
//! subscript, array-target, conversion and nameref-resolution tests move
//! to `tmp/local-array-followup.patch`.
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
fn declare_p_rejected_until_l6a_1b() -> Result<(), String> {
    // V37: declare -p formatters deferred to L6a-1b; parse rejects with no side effects.
    check("export x=1; y=2; declare -px x y; echo \"s:$?|$x|$y\"", 0, "s:2|1|2\n", "bash: typeset: -p: invalid option\n")?;
    check("declare u1; declare -p u1; echo \"s:$?|[${u1-u}]\"", 0, "s:2|[u]\n", "bash: typeset: -p: invalid option\n")
}

#[test]
fn declare_bare_listings_deferred_until_l6a_1b() -> Result<(), String> {
    // V38: bare declare/typeset listings deferred to L6a-1b (no output, exit 0).
    // Bare readonly/export listings are L6a-1b follow-up scope (legacy path prints nothing).
    check("s1=x; declare; echo \"d:$?|$s1\"", 0, "d:0|x\n", "")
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
    // Observable exported state: res.env flags, not just the value. The `set -a`
    // twin without `+x` proves the allexport export is visible to the same assert.
    let (res, _, _) = run("set -a; declare +x loc_only=1; set +a")?;
    match res.env.get(b"loc_only") {
        Some(v) if v.value.as_slice() == b"1" && !v.exported => {}
        _ => return Err(String::from("+x under set -a left loc_only unexported mismatch")),
    }
    let (res, _, _) = run("set -a; declare loc_only=1; set +a")?;
    match res.env.get(b"loc_only") {
        Some(v) if v.value.as_slice() == b"1" && v.exported => {}
        _ => return Err(String::from("set -a without +x did not export loc_only")),
    }
    check("declare +x -x reex=3; echo \"v:$reex\"", 0, "v:3\n", "")
}

#[test]
fn declare_readonly_assignment_is_fatal() -> Result<(), String> {
    check("readonly R=1; declare R=2; echo no", 1, "", "bash: R: readonly variable\n")
}

#[test]
fn declare_inside_function_and_global_flag() -> Result<(), String> {
    check("loc=0; f(){ declare loc=1; declare -g glob=2; typeset tloc=3; }; f; echo \"$loc|$glob|${tloc-u}\"", 0, "0|2|u\n", "")
}

#[test]
fn readonly_p_with_operands_marks_readonly() -> Result<(), String> {
    // Observable readonly state: a later declare assignment is fatal iff `-p R` marked R.
    check("(R=val; readonly -p R; echo \"v:$R\"; declare R=new; echo no); echo d:$?", 0, "v:val\nd:1\n", "bash: R: readonly variable\n")
}

#[test]
fn func_mode_flags_rejected_until_l6a_1b() -> Result<(), String> {
    // V35: `-f`/`-F` formatters deferred to L6a-1b; parse rejects as unknown with no side effects.
    check("zz=1; declare -f zz; echo \"s:$?|$zz\"", 0, "s:2|1\n", "bash: typeset: -f: invalid option\n")?;
    check("alpha(){ :; }; declare -f alpha missing; echo \"m:$?|[${alpha-u}|${missing-u}]\"", 0, "m:2|[u|u]\n", "bash: typeset: -f: invalid option\n")?;
    check("beta(){ :; }; declare -F beta; echo \"f:$?|[${beta-u}]\"", 0, "f:2|[u]\n", "bash: typeset: -F: invalid option\n")?;
    check("zz=1; declare +f +F; echo done", 0, "done\n", "")
}
