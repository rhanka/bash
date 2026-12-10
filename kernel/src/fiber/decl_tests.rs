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
fn declare_p_rejected_until_l6a_1b() -> Result<(), String> {
    // V37: declare -p formatters deferred to L6a-1b; parse rejects with no side effects.
    check("export x=1; y=2; declare -px x y; echo \"s:$?|$x|$y\"", 0, "s:2|1|2\n", "bash: typeset: -p: invalid option\n")?;
    check("declare u1; declare -p u1; echo \"s:$?|[${u1-u}]\"", 0, "s:2|[u]\n", "bash: typeset: -p: invalid option\n")
}

#[test]
fn declare_bare_listings_deferred_until_l6a_1b() -> Result<(), String> {
    // V38: bare declare/readonly/export listings deferred to L6a-1b (no output, exit 0).
    check("s1=x; declare; echo \"d:$?|$s1\"", 0, "d:0|x\n", "")?;
    check("ro=v; readonly; echo \"r:$?|$ro\"", 0, "r:0|v\n", "")?;
    check("export EX=1; export; echo \"e:$?|$EX\"", 0, "e:0|1\n", "")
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
fn assoc_decl_subscript_keeps_raw_key() -> Result<(), String> {
    // V36: 3.6.0 arith-evaluates declaration subscripts (key "0") and rejects name[sub]+=;
    // associative targets keep the raw key and appends work, indexed subscripts stay arithmetic.
    check(
        "declare -A m=(); declare m[kk]=vv; echo \"kk:${m[kk]}|${m[0]-none}\"; declare m[kk]+=tail; echo \"app:${m[kk]}\"; declare -A n[kk]=nv; echo \"n:${n[kk]}\"; declare -a a=(); declare a[1+2]=iv; echo \"idx:${a[3]}\"",
        0,
        "kk:vv|none\napp:vvtail\nn:nv\nidx:iv\n",
        "",
    )
}

#[test]
fn declare_g_direct_hidden_paths() -> Result<(), String> {
    check("arr=(a b); f(){ local -a arr=(loc); declare -g arr[1]=G1; echo \"in:${arr[*]}\"; }; f; echo \"out:${arr[*]}\"", 0, "in:loc\nout:a G1\n", "")?;
    check("arr=(a b); f(){ local -a arr=(loc); declare -g arr[-1]=G; echo \"in:${arr[*]}\"; }; f; echo \"out:${arr[*]}\"", 0, "in:loc\nout:a b\n", "")?;
    check("f(){ local q=loc; declare -g q; echo \"in:$q\"; }; f; echo \"q:[${q-u}]\"", 0, "in:loc\nq:[u]\n", "")?;
    check("declare -A m=([k]=glob); f(){ local m=locscalar; declare -g m[k2]=new; echo \"in:$m\"; }; f; echo \"out:${m[k2]}:${m[k]}\"", 0, "in:locscalar\nout:new:glob\n", "")?;
    check("arr=(a); f(){ local arr=x; declare -g -A arr; echo \"in:$arr\"; }; f; echo \"out:${arr[*]}\"", 0, "in:x\nout:a\n", "bash: declare: arr: cannot convert indexed to associative array\n")?;
    check("(readonly R=keep; f(){ local R=loc; declare -g R=hack; echo no; }; f; echo unreachable); echo d:$?", 0, "d:1\n", "bash: R: readonly variable\n")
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
fn readonly_value_kept_verbatim() -> Result<(), String> {
    check("readonly r1='a\"b\\c' r2=plain; echo \"$r1|$r2\"", 0, "a\"b\\c|plain\n", "")
}

#[test]
fn readonly_nonidentifier_parity() -> Result<(), String> {
    check("readonly 1bad=x; readonly +r; echo s:$?", 0, "s:0\n", "")
}

#[test]
fn readonly_literal_is_raw_indexed() -> Result<(), String> {
    check("readonly -A m=([a]=1); echo \"${m[0]}\"", 0, "[a]=1\n", "")
}

#[test]
fn readonly_p_with_operands_marks_readonly() -> Result<(), String> {
    // Observable readonly state: a later declare assignment is fatal iff `-p R` marked R.
    check("(R=val; readonly -p R; echo \"v:$R\"; declare R=new; echo no); echo d:$?", 0, "v:val\nd:1\n", "bash: R: readonly variable\n")
}

#[test]
fn export_bare_array_quirk() -> Result<(), String> {
    check("arr=(1 2); export arr; echo \"s:$?\"", 0, "s:0\n", "")?;
    check_contains("arr=(1 2); export arr; echo \"${arr[*]}\"", "1 2\n")
}

#[test]
fn export_invalid_ident_continues_without_n() -> Result<(), String> {
    check("export 1bad=1 GOOD=2; echo \"s:$?|$GOOD\"", 0, "s:1|2\n", "bash: export: `1bad=1': not a valid identifier\n")
}

#[test]
fn export_n_invalid_ident_stops_operands() -> Result<(), String> {
    let (res, o, e) = run("export A=1 B=2; export -n 1bad B; rc=$?; echo \"s:$rc|$B\"")?;
    if res.exit != 0 || o != "s:1|2\n" {
        return Err(format!("stdout mismatch {o:?}"));
    }
    if e != "bash: export: `1bad': not a valid identifier\n" {
        return Err(format!("stderr mismatch {e:?}"));
    }
    Ok(())
}

#[test]
fn export_posix_invalid_ident_is_recoverable_snapshot() -> Result<(), String> {
    check(
        "(set -o posix; export 1bad=1; echo unreachable); echo \"posix_fatal:$?\"",
        0,
        "unreachable\nposix_fatal:0\n",
        "bash: export: `1bad=1': not a valid identifier\n",
    )
}

#[test]
fn export_unexport_keeps_value() -> Result<(), String> {
    check("export FOO=bar; export -n FOO; echo \"$FOO\"; export -p", 0, "bar\n", "")?;
    check_contains("export FOO=bar; export -n FOO=updated; echo $FOO", "updated")
}

#[test]
fn func_mode_flags_rejected_until_l6a_1b() -> Result<(), String> {
    // V35: `-f`/`-F` formatters deferred to L6a-1b; parse rejects as unknown with no side effects.
    check("zz=1; declare -f zz; echo \"s:$?|$zz\"", 0, "s:2|1\n", "bash: typeset: -f: invalid option\n")?;
    check("alpha(){ :; }; declare -f alpha missing; echo \"m:$?|[${alpha-u}|${missing-u}]\"", 0, "m:2|[u|u]\n", "bash: typeset: -f: invalid option\n")?;
    check("beta(){ :; }; declare -F beta; echo \"f:$?|[${beta-u}]\"", 0, "f:2|[u]\n", "bash: typeset: -F: invalid option\n")?;
    check("zz=1; declare +f +F; echo done", 0, "done\n", "")
}

#[test]
fn nameref_readonly_referent_is_fatal() -> Result<(), String> {
    check("(readonly R=keep; declare -n nr=R; declare nr=hack; echo no); echo d:$?", 0, "d:1\n", "bash: R: readonly variable\n")?;
    check("(readonly R=keep; declare -n nr=R; export nr=hack; echo no); echo x:$?", 0, "x:1\n", "bash: R: readonly variable\n")
}

#[test]
fn nameref_cycle_and_dangling() -> Result<(), String> {
    check("declare -n c1=c2 c2=c1; declare c1=x; echo cyc:$?", 0, "cyc:1\n", "bash: c1: circular name reference\n")?;
    check("declare -n r=missing; declare r=hi; echo \"$missing|$r\"", 0, "hi|hi\n", "")
}

#[test]
fn caps_export_append_rolls_back_operands() -> Result<(), String> {
    let (res, o, e) = run_env_lim(
        &[("maxStringLength", 16), ("maxArrayElements", 3)],
        &[(b"x", b"0123456789", true)],
        "keep=ok; export y=changed x+=abcdefg",
    )?;
    if (res.exit, res.status, res.limit_name.as_deref()) != (126, Status::LimitExceeded, Some("maxStringLength")) {
        return Err(format!("limit mismatch exit {} err {e:?}", res.exit));
    }
    if o != "" || e != "bash: export: string length limit exceeded (16 bytes)\n" {
        return Err(format!("output mismatch out {o:?} err {e:?}"));
    }
    if res.env.get(b"keep").map(|v| v.value.as_slice()) != Some(b"ok".as_slice()) {
        let keys: Vec<String> = res.env.iter().map(|(n, _)| String::from_utf8_lossy(n.bytes()).into_owned()).collect();
        return Err(format!("keep lost keys={keys:?}"));
    }
    if res.env.get(b"y").is_some() {
        return Err(String::from("y not rolled back"));
    }
    if res.env.get(b"x").map(|v| v.value.as_slice()) != Some(b"0123456789".as_slice()) {
        return Err(String::from("x mutated"));
    }
    Ok(())
}

#[test]
fn caps_declare_elements_limit() -> Result<(), String> {
    let (res, _, e) = run_env_lim(&[("maxStringLength", 16), ("maxArrayElements", 3)], &[], "keep=ok; declare -a a=(1 2 3 4)")?;
    if (res.exit, res.status, res.limit_name.as_deref()) != (126, Status::LimitExceeded, Some("maxArrayElements")) {
        return Err(format!("limit mismatch exit {} err {e:?}", res.exit));
    }
    if e != "bash: array element limit exceeded (3)\n" {
        return Err(format!("stderr mismatch {e:?}"));
    }
    // V33 §4.2 item 5: completed statements stay in res.env on the element path too.
    if res.env.get(b"keep").map(|v| v.value.as_slice()) != Some(b"ok".as_slice()) {
        return Err(String::from("keep lost on element-cap finish"));
    }
    Ok(())
}

#[test]
fn caps_local_append_limit_prefix() -> Result<(), String> {
    let (res, o, e) = run_env_lim(&[("maxStringLength", 16)], &[], "f(){ local l=0123456789; local l+=abcdefg; }; f")?;
    if res.exit != 126 || o != "" || e != "bash: local: string length limit exceeded (16 bytes)\n" {
        return Err(format!("mismatch exit {} out {o:?} err {e:?}", res.exit));
    }
    Ok(())
}

#[test]
fn caps_declare_append_limit_prefix() -> Result<(), String> {
    let (res, _, e) = run_env_lim(&[("maxStringLength", 16)], &[(b"d", b"0123456789", true)], "declare d+=abcdefg")?;
    if (res.exit, res.limit_name.as_deref()) != (126, Some("maxStringLength")) {
        return Err(format!("limit mismatch exit {} err {e:?}", res.exit));
    }
    if e != "bash: declare: string length limit exceeded (16 bytes)\n" {
        return Err(format!("stderr mismatch {e:?}"));
    }
    Ok(())
}
