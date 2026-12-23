//! Native tests of L6a-1: declaration builtins (§5.1–§5.2). The hidden-global
//! `declare -g` tests and the caps/rollback tests move with those seams to
//! the follow-up patch `tmp/declare-g-caps-followup.patch`.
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

pub(super) fn check(script: &str, exit: i32, out: &str, err: &str) -> Result<(), String> {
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
fn declare_p_scalars_flags_and_missing() -> Result<(), String> {
    check("x=1; declare -p x; echo s:$?", 0, "declare -- x=\"1\"\ns:0\n", "")?;
    check("declare -p missing; echo s:$?", 0, "s:1\n", "bash: declare: missing: not found\n")?;
    check(
        "export ex=1; readonly ro=2; declare -i iv=4; declare -l lv=Hi; declare -rx rx=3; y=plain; declare -p ex ro iv lv rx y; echo s:$?",
        0,
        "declare -x ex=\"1\"\ndeclare -r ro=\"2\"\ndeclare -i iv=\"4\"\ndeclare -l lv=\"hi\"\ndeclare -rx rx=\"3\"\ndeclare -- y=\"plain\"\ns:0\n",
        "",
    )?;
    check("declare -p missing1 x missing2; echo s:$?", 0, "s:1\n", "bash: declare: missing1: not found\nbash: declare: x: not found\nbash: declare: missing2: not found\n")?;
    check("x=1; declare -p x x; echo s:$?", 0, "declare -- x=\"1\"\ndeclare -- x=\"1\"\ns:0\n", "")
}

#[test]
fn declare_p_quoting() -> Result<(), String> {
    check(
        "a='b c'; b='x\"y'; d=$'t\\tn\\n'; e='a\\\\b'; f='$HOME'; g='*'; declare -p a b d e f g",
        0,
        "declare -- a=\"b c\"\ndeclare -- b=\"x\\\"y\"\ndeclare -- d=$'t\\tn\\n'\ndeclare -- e=\"a\\\\\\\\b\"\ndeclare -- f=\"\\$HOME\"\ndeclare -- g=\"*\"\n",
        "",
    )?;
    check("a=$'\\a\\b\\v\\f\\e\\r\\x01\\x7fend'; b='`tick`'; declare -p a b", 0, "declare -- a=$'\\a\\b\\v\\f\\e\\r\\001\\177end'\ndeclare -- b=\"\\`tick\\`\"\n", "")
}

#[test]
fn declare_p_declared_unset_and_x_mark() -> Result<(), String> {
    // Declared-unset scalars print without `=value`; `declare -x` on an unset name
    // creates no env entry, and on a set name keeps its value.
    check("declare du; declare -p du; echo s:$?; declare -xr du2; declare -p du2; echo \"t:[${du2-u}]\"", 0, "declare -- du\ns:0\ndeclare -rx du2\nt:[u]\n", "")?;
    check("w=2; declare -x w; echo \"$w\"; declare -p w", 0, "2\ndeclare -x w=\"2\"\n", "")?;
    check("declare +x q; declare -p q; echo s:$?", 0, "s:1\n", "bash: declare: q: not found\n")
}

#[test]
fn declare_p_arrays() -> Result<(), String> {
    check("declare -a a=(1 'b c' ''); declare -p a; declare -a e=(); declare -p e; declare -ia ia=(1 2); declare -p ia", 0, "declare -a a=([0]=\"1\" [1]=\"b c\" [2]=\"\")\ndeclare -a e=()\ndeclare -a ia=([0]=\"1\" [1]=\"2\")\n", "")?;
    check(
        "declare -A m=(['k 1']='v 1' [plain]=ok [\"it's\"]=x ['a\"b']='q\"z' [empty]=''); declare -p m",
        0,
        "declare -A m=(['a\"b']='q\"z' ['empty']='' ['it'\\''s']=x ['k 1']='v 1' ['plain']=ok)\n",
        "",
    )?;
    check("a[0]=$'x\\ty'; a[1]=$'p\\nq'; declare -p a", 0, "declare -a a=([0]=$'x\\ty' [1]=$'p\\nq')\n", "")
}

#[test]
fn declare_p_no_operand_filters() -> Result<(), String> {
    // Sort order is bytewise; PIPESTATUS materialises as an indexed array.
    check(
        "declare -a ai=(1); s=scalar; export ex=1; declare -pa; echo ---; declare -px; echo s:$?",
        0,
        "declare -a PIPESTATUS=([0]=\"0\")\ndeclare -a ai=([0]=\"1\")\n---\ndeclare -x ex=\"1\"\ns:0\n",
        "",
    )?;
    check("declare -a ai=(1); declare -pA; echo ---; declare -paA; echo s:$?", 0, "---\ns:0\n", "")?;
    check("x=1; declare -p; echo s:$?", 0, "declare -- ?=\"0\"\ndeclare -a PIPESTATUS=([0]=\"0\")\ndeclare -- x=\"1\"\ns:0\n", "")
}

#[test]
fn declare_p_local_declared_unset() -> Result<(), String> {
    check("x=global; f(){ local x=loc; unset x; declare -p x; echo dp:$?; }; f; echo \"out:$x\"", 0, "declare -- x\ndp:0\nout:global\n", "")?;
    check("x=g; f(){ local x; declare -p x; echo dp:$?; }; f", 0, "declare -- x\ndp:0\n", "")?;
    check("g(){ declare -p x; echo dp:$?; }; f(){ local x; g; }; f", 0, "declare -- x\ndp:0\n", "")?;
    check("declare x; f(){ local x=loc; g(){ unset x; }; g; declare -p x; echo dp:$?; }; f; declare -p x; echo dq:$?", 0, "declare -- x\ndp:0\ndeclare -- x\ndq:0\n", "")
}

#[test]
fn declare_bare_listings() -> Result<(), String> {
    check("s1=x; declare; echo \"d:$?|$s1\"", 0, "?=0\ns1=x\nd:0|x\n", "")?;
    check("sp='a b'; typeset; echo s:$?", 0, "?=0\nsp='a b'\ns:0\n", "")?;
    check("declare -a a=(1 2); s=scal; declare; echo ---; declare -a; echo ---; declare -A; echo s:$?", 0, "?=0\ns=scal\n---\ndeclare -a PIPESTATUS=([0]=\"0\")\ndeclare -a a=([0]=\"1\" [1]=\"2\")\n---\ns:0\n", "")
}

#[test]
fn declare_valueless_subscript_rejected() -> Result<(), String> {
    check("declare a[0]; echo \"s:$?\"; declare -p a; echo \"p:$?\"", 0, "s:1\np:1\n", "bash: typeset: `a[0]': not a valid identifier\nbash: declare: a: not found\n")?;
    check("declare a[0] ok=1; echo \"s:$?|$ok\"", 0, "s:1|1\n", "bash: typeset: `a[0]': not a valid identifier\n")?;
    check("typeset b[1]; echo \"s:$?\"", 0, "s:1\n", "bash: typeset: `b[1]': not a valid identifier\n")?;
    check("declare e[0]=; echo \"s:$?\"; declare -p e", 0, "s:0\ndeclare -a e=([0]=\"\")\n", "")?;
    check("f(){ local a[0]; echo \"s:$?\"; }; f", 0, "s:1\n", "bash: local: `a[0]': not a valid identifier\n")
}

#[test]
fn export_readonly_bare_and_invalid() -> Result<(), String> {
    check("export ex=1; readonly ro=2; y=3; export; echo ---; readonly; echo ---; export -p", 0, "declare -x ex=\"1\"\n---\ndeclare -r ro=\"2\"\n---\ndeclare -x ex=\"1\"\n", "")?;
    check("export c[2]; echo \"s:$?\"; export 1bad; echo \"t:$?\"", 0, "s:1\nt:1\n", "bash: export: `c[2]': not a valid identifier\nbash: export: `1bad': not a valid identifier\n")?;
    check("readonly d[3]; echo \"s:$?\"; declare -p d; echo \"p:$?\"", 0, "s:0\np:1\n", "bash: declare: d: not found\n")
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
fn declare_integer_subscript_append_sums() -> Result<(), String> {
    check("declare -ia a=(1); declare a[0]+=2; echo ${a[0]}", 0, "3\n", "")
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
fn readonly_p_with_operands_marks_readonly() -> Result<(), String> {
    // Observable readonly state: a later declare assignment is fatal iff `-p R` marked R.
    check("(R=val; readonly -p R; echo \"v:$R\"; declare R=new; echo no); echo d:$?", 0, "v:val\nd:1\n", "bash: R: readonly variable\n")
}

#[test]
fn func_mode_listings() -> Result<(), String> {
    check("zeta(){ :; }; alpha(){ :; }; declare -F; echo ---; declare -f", 0, "declare -f alpha\ndeclare -f zeta\n---\nalpha ()\n{\n    # function body\n}\nzeta ()\n{\n    # function body\n}\n", "")?;
    check("f(){ echo hi; }; declare -f f; echo a:$?; declare -f f missing; echo b:$?; declare -f missing; echo c:$?", 0, "a:0\nb:1\nc:1\n", "")?;
    check("f(){ echo hi; }; g(){ :; }; declare -F f missing g; echo s:$?; v=1; declare -F v; echo t:$?", 0, "f\ng\ns:1\nt:1\n", "")?;
    check("f(){ :; }; declare -pf; echo a:$?; declare -pF f; echo b:$?; declare +f +F >/dev/null; echo done", 0, "f ()\n{\n    # function body\n}\na:0\nf\nb:0\ndone\n", "")
}

#[test]
fn declare_p_visible_locals_and_long_run() -> Result<(), String> {
    check("x=glob; f(){ local x=loc; declare -g -p x; echo a:$?; }; f; declare -p x", 0, "declare -- x=\"loc\"\na:0\ndeclare -- x=\"glob\"\n", "")?;
    check("x=1; i=0; while [ $i -lt 300 ]; do i=$((i+1)); done; declare -p x; echo done:$i", 0, "declare -- x=\"1\"\ndone:300\n", "")
}

#[test]
fn nameref_readonly_referent_is_fatal() -> Result<(), String> {
    // The export/readonly referent checks move with readonly/export to L6a-1b.
    check("(readonly R=keep; declare -n nr=R; declare nr=hack; echo no); echo d:$?", 0, "d:1\n", "bash: R: readonly variable\n")
}

#[test]
fn nameref_cycle_and_dangling() -> Result<(), String> {
    check("declare -n c1=c2 c2=c1; declare c1=x; echo cyc:$?", 0, "cyc:1\n", "bash: c1: circular name reference\n")?;
    check("declare -n r=missing; declare r=hi; echo \"$missing|$r\"", 0, "hi|hi\n", "")
}

#[test]
fn declare_p_operands_split_and_brace_expand() -> Result<(), String> {
    check("v=\"a b\"; a=1; b=2; declare -p $v; echo s:$?", 0, "declare -- a=\"1\"\ndeclare -- b=\"2\"\ns:0\n", "")?;
    check("a=1; b=2; l=(a b); declare -p \"${l[@]}\"; echo s:$?", 0, "declare -- a=\"1\"\ndeclare -- b=\"2\"\ns:0\n", "")?;
    check("a=1; b=2; declare -p {a,b}; echo s:$?", 0, "declare -- a=\"1\"\ndeclare -- b=\"2\"\ns:0\n", "")?;
    check("f(){ :; }; g(){ :; }; v=\"f g\"; declare -F $v; echo s:$?", 0, "f\ng\ns:0\n", "")?;
    check("e=; declare -p $e; echo s:$?", 0, "declare -- ?=\"0\"\ndeclare -a PIPESTATUS=([0]=\"0\")\ndeclare -- e=\"\"\ns:0\n", "")?;
    check("v=\"a b\"; a=1; b=2; declare -p \"$v\"; echo s:$?", 0, "s:1\n", "bash: declare: a b: not found\n")?;
    check("x=1; declare -p x $((x=2)); echo \"after:$x\"", 0, "declare -- x=\"2\"\nafter:2\n", "bash: declare: 2: not found\n")
}

#[test]
fn declare_p_declared_unset_case_flags_and_nameref() -> Result<(), String> {
    check("declare -l q; declare -p q; echo s:$?", 0, "declare -l q\ns:0\n", "")?;
    check("declare -u q; declare -p q; echo s:$?", 0, "declare -u q\ns:0\n", "")?;
    check("declare -n r; declare -p r; echo s:$?", 0, "s:1\n", "bash: declare: r: not found\n")?;
    check("declare -n r=; declare -p r; echo s:$?", 0, "declare -n r=\"\"\ns:0\n", "")?;
    check("f(){ local -n r; declare -p r; echo s:$?; }; f", 0, "declare -n r\ns:0\n", "")
}

#[test]
fn declare_p_local_declared_unset_in_subshell() -> Result<(), String> {
    check("x=g; f(){ local x; (declare -p x); echo s:$?; }; f", 0, "declare -- x\ns:0\n", "")?;
    check("x=g; f(){ local x; y=$(declare -p x); echo \"y:$y\"; }; f", 0, "y:declare -- x\n", "")
}

#[test]
fn declare_p_letter_order_readonly_before_upper() -> Result<(), String> {
    check("declare -ur q=a; declare -p q", 0, "declare -ru q=\"A\"\n", "")?;
    check("declare -urx w=a; declare -p w", 0, "declare -rux w=\"A\"\n", "")?;
    check("declare -iurx y=1; declare -p y", 0, "declare -irux y=\"1\"\n", "")
}

#[test]
fn declare_p_shellopts_readonly_in_listing() -> Result<(), String> {
    let env: &[(&[u8], &[u8], bool)] = &[(b"BASHOPTS", b"globskipdots", false), (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", false)];
    let (res, o, e) = run_env_lim(&[], env, "declare -p BASHOPTS SHELLOPTS; echo s:$?; readonly; declare -pr")?;
    let want = "declare -r BASHOPTS=\"globskipdots\"\ndeclare -r SHELLOPTS=\"braceexpand:hashall:interactive-comments\"\ns:0\ndeclare -r BASHOPTS=\"globskipdots\"\ndeclare -r SHELLOPTS=\"braceexpand:hashall:interactive-comments\"\ndeclare -r BASHOPTS=\"globskipdots\"\ndeclare -r SHELLOPTS=\"braceexpand:hashall:interactive-comments\"\n";
    if (res.exit, o.as_str(), e.as_str()) != (0, want, "") {
        return Err(format!("shellopts listing => exit {} out {o:?} err {e:?}", res.exit));
    }
    Ok(())
}

#[test]
fn export_minus_n_unexports_in_place() -> Result<(), String> {
    check("export x=1; export -n x; export -p; echo ---; declare -p x; echo \"v:$x\"", 0, "---\ndeclare -- x=\"1\"\nv:1\n", "")?;
    check("export x=1; export -n; echo s:$?", 0, "s:0\n", "")?;
    check("a=1; export -n ref=a; echo \"r:$?|$ref|$a\"", 0, "r:0|a|1\n", "")?;
    check("export A=1 B=2; export -n 1bad B; rc=$?; export -p; echo \"s:$rc\"", 0, "declare -x A=\"1\"\ndeclare -x B=\"2\"\ns:1\n", "bash: export: `1bad': not a valid identifier\n")
}

#[test]
fn declare_p_trailing_option_words() -> Result<(), String> {
    check("x=1; declare -p x -i; echo s:$?", 0, "declare -- x=\"1\"\ns:0\n", "")?;
    check("x=1; declare -p x -r; echo s:$?", 0, "declare -- x=\"1\"\ns:0\n", "")?;
    check("x=1; declare -p x --; echo s:$?", 0, "declare -- x=\"1\"\ns:0\n", "")?;
    check("x=1; declare -p x -z; echo s:$?", 0, "s:2\n", "bash: typeset: -z: invalid option\n")?;
    check("declare -p -- -i; echo s:$?", 0, "s:1\n", "bash: declare: -i: not found\n")?;
    // Words after `--` are operand names; `-f`/`-F` switch the listing mode; `-1` is
    // an invalid option. The dynamic-command forms pin the expanded dispatch path.
    check("x=1; declare -p -- x -i; echo s:$?", 0, "declare -- x=\"1\"\ns:1\n", "bash: declare: -i: not found\n")?;
    check("x=1; declare -p x -- -i; echo s:$?", 0, "declare -- x=\"1\"\ns:1\n", "bash: declare: -i: not found\n")?;
    check("x=1; declare -p x -f; echo s:$?", 0, "s:1\n", "")?;
    check("x=1; declare -p x -F; echo s:$?", 0, "s:1\n", "")?;
    check("f(){ :; }; declare -f f -F; echo s:$?", 0, "f\ns:0\n", "")?;
    check("x=1; declare -p x -1; echo s:$?", 0, "s:2\n", "bash: typeset: -1: invalid option\n")?;
    check("d=declare; x=1; $d -p -- x -i; echo s:$?", 0, "declare -- x=\"1\"\ns:1\n", "bash: declare: -i: not found\n")?;
    check("d=declare; x=1; $d -p x -1; echo s:$?", 0, "s:2\n", "bash: typeset: -1: invalid option\n")
}

#[test]
fn export_operands_expand_as_fields() -> Result<(), String> {
    check("export $e; echo s:$?", 0, "s:0\n", "")?;
    check("export -n $e; echo s:$?", 0, "s:0\n", "")?;
    check("readonly $e; echo s:$?", 0, "s:0\n", "")?;
    check("declare $e; echo s:$?", 0, "s:0\n", "")?;
    check("export {x,y}=1; echo \"s:$?/$x/$y\"; declare -p x y", 0, "s:0/1/1\ndeclare -x x=\"1\"\ndeclare -x y=\"1\"\n", "")?;
    check("v='x y'; export $v; declare -p x y; echo s:$?", 0, "declare -x x=\"\"\ndeclare -x y=\"\"\ns:0\n", "")?;
    check("v='x y'; export x=1 y=2; export -n $v; declare -p x y; echo s:$?", 0, "declare -- x=\"1\"\ndeclare -- y=\"2\"\ns:0\n", "")?;
    check("export $(echo a; echo b); declare -p a b; echo s:$?", 0, "declare -x a=\"\"\ndeclare -x b=\"\"\ns:0\n", "")?;
    check("declare {p,q}=3; echo \"$p/$q\"", 0, "3/3\n", "")?;
    check("v='a=1 b=2'; declare $v; echo \"$a/$b\"", 0, "1/2\n", "")?;
    // Assignment-shaped words stay scalar: the right-hand side never splits, and a
    // quoted empty operand is still diagnosed.
    check("v='a b'; export E1=$v; declare -p E1", 0, "declare -x E1=\"a b\"\n", "")?;
    check("e=; declare a=$e; declare -p a", 0, "declare -- a=\"\"\n", "")?;
    check("export \"\"; echo s:$?", 0, "s:1\n", "bash: export: `': not a valid identifier\n")
}

#[test]
fn assign_shaped_prefix_words_stay_scalar() -> Result<(), String> {
    // A literal part carrying `name=`/`name+=` anywhere keeps the word scalar,
    // even behind an expanded prefix; the right-hand side never splits or globs.
    check("p=CC; v='gcc -O2'; export ${p}_CMD=$v; echo $?; echo \"$CC_CMD\"", 0, "0\ngcc -O2\n", "")?;
    check("set -e; p=MY; export ${p}_DATE=$(echo Mon 1 Jan); echo \"$MY_DATE\"", 0, "Mon 1 Jan\n", "")?;
    check("n=foo; v='a b'; export ${n}_x=$v; declare -p foo_x; declare -p b; echo s:$?", 0, "declare -x foo_x=\"a b\"\ns:1\n", "bash: declare: b: not found\n")?;
    check("n=foo; touch foo_x=1; export ${n}_x=*; echo \"$foo_x\"", 0, "*\n", "")?;
    check("n=foo; v='a b'; export \"$n\"_x=$v; declare -p foo_x", 0, "declare -x foo_x=\"a b\"\n", "")?;
    check("v='a b'; export $(echo foo)_x=$v; declare -p foo_x", 0, "declare -x foo_x=\"a b\"\n", "")?;
    check("n=foo; v='a b'; export ${n}_x=pre; export ${n}_x+=$v; declare -p foo_x", 0, "declare -x foo_x=\"prea b\"\n", "")?;
    check("n=foo; v='a b'; export ${n}_x=p$v; declare -p foo_x", 0, "declare -x foo_x=\"pa b\"\n", "")?;
    check("n=foo; v='a b'; readonly ${n}_x=$v; declare -p foo_x; declare ${n}_y=$v; declare -p foo_y", 0, "declare -r foo_x=\"a b\"\ndeclare -- foo_y=\"a b\"\n", "")?;
    check("f(){ n=foo; v='a b'; local ${n}_x=$v; declare -p foo_x; }; f", 0, "declare -- foo_x=\"a b\"\n", "")?;
    // No literal `name=` head: the word still field-splits.
    check("n=foo; v='a b'; export $n=$v; declare -p foo b", 0, "declare -x foo=\"a\"\ndeclare -x b=\"\"\n", "")?;
    check("n=foo; v='a b'; export ${n}2=$v; declare -p foo2 b", 0, "declare -x foo2=\"a\"\ndeclare -x b=\"\"\n", "")?;
    check("v='x y'; export \"a\"=$v; declare -p a y", 0, "declare -x a=\"x\"\ndeclare -x y=\"\"\n", "")?;
    check("n=foo; v='a b'; export \"${n}_x\"=$v; declare -p foo_x b", 0, "declare -x foo_x=\"a\"\ndeclare -x b=\"\"\n", "")?;
    check("i=0; v='x y'; export a[$i]=$v; declare -p a; declare -p y; echo s:$?", 0, "declare -x y=\"\"\ns:0\n", "bash: export: `a[$i]=x': not a valid identifier\nbash: declare: a: not found\n")
}

#[test]
fn export_xtrace_operands_expand_as_fields() -> Result<(), String> {
    // Under `set -x` the operands expand once as fields (then trace, then
    // apply), exactly as without tracing: empty words vanish, `$v` splits,
    // braces fan out.
    check("set -ex; export $e; echo ok", 0, "ok\n", "+ export\n+ echo ok\n")?;
    check("set -x; export -n $e; echo $?", 0, "0\n", "+ export -n\n+ echo 0\n")?;
    check(
        "set -x; v='x y'; export $v; echo $?; declare -p x y",
        0,
        "0\ndeclare -x x=\"\"\ndeclare -x y=\"\"\n",
        "+ v=x y\n+ export x y\n+ echo 0\n+ declare -p x y\n",
    )?;
    check(
        "set -x; export {x,y}=1; echo $?; declare -p x y",
        0,
        "0\ndeclare -x x=\"1\"\ndeclare -x y=\"1\"\n",
        "+ export 'x=1' 'y=1'\n+ echo 0\n+ declare -p x y\n",
    )?;
    check(
        "set -x; v='x=1 y=2'; declare $v; echo \"$x$y\"",
        0,
        "12\n",
        "+ v=x=1 y=2\n+ declare 'x=1' 'y=2'\n+ echo 12\n",
    )?;
    check(
        "set -x; set -- a=1 b=2; export \"$@\"; echo $a$b",
        0,
        "12\n",
        "+ set -- 'a=1' 'b=2'\n+ export 'a=1' 'b=2'\n+ echo 12\n",
    )?;
    // Assignment-shaped operands stay scalar under tracing too.
    check("set -x; v='a b'; export E=$v; declare -p E", 0, "declare -x E=\"a b\"\n", "+ v=a b\n+ export 'E=a b'\n+ declare -p E\n")?;
    // A substitution in a plain operand runs exactly once, traced or not.
    let (res, o, e) = run("set -x; export $(echo q; echo n >>/f); cat /f; declare -p q")?;
    if (res.exit, o.as_str()) != (0, "n\ndeclare -x q=\"\"\n") || !e.contains("+ export q\n") {
        return Err(format!("xtrace subst operand => exit {} out {o:?} err {e:?}", res.exit));
    }
    check(
        "set -x; i=0; v='x y'; export $v$((i++)); echo i:$i; declare -p x y0",
        0,
        "i:1\ndeclare -x x=\"\"\ndeclare -x y0=\"\"\n",
        "+ i=0\n+ v=x y\n+ export x y0\n+ echo i:1\n+ declare -p x y0\n",
    )
}

#[test]
fn declare_p_xtrace_expands_operands_once() -> Result<(), String> {
    check(
        "set -x; i=0; a0=1; a1=2; declare -p a$((i++)); echo $i",
        0,
        "declare -- a0=\"1\"\n1\n",
        "+ i=0\n+ a0=1\n+ a1=2\n+ declare -p a0\n+ echo 1\n",
    )?;
    check(
        "set -x; a=1; b=2; declare -p {a,b}; set +x",
        0,
        "declare -- a=\"1\"\ndeclare -- b=\"2\"\n",
        "+ a=1\n+ b=2\n+ declare -p a b\n+ set +x\n",
    )?;
    check(
        "set -x; v='a b'; a=1; b=2; declare -p $v; set +x",
        0,
        "declare -- a=\"1\"\ndeclare -- b=\"2\"\n",
        "+ v=a b\n+ a=1\n+ b=2\n+ declare -p a b\n+ set +x\n",
    )?;
    check(
        "PS4='$(echo pfx) '; set -x; i=0; a0=1; declare -p a$((i++)); set +x; echo $i",
        0,
        "declare -- a0=\"1\"\n1\n",
        "pfx i=0\npfx a0=1\npfx declare -p a0\npfx set +x\n",
    )?;
    let (res, o, e) = run("set -x; a=1; declare -p $(echo a; echo n >> /f); set +x; cat /f")?;
    if (res.exit, o.as_str()) != (0, "declare -- a=\"1\"\nn\n") || !e.contains("+ declare -p a\n") {
        return Err(format!("xtrace subst listing => exit {} out {o:?} err {e:?}", res.exit));
    }
    let (res, o, e) = run("set -x; f(){ :; }; declare -F $(echo f; echo n >> /f); set +x; cat /f")?;
    if (res.exit, o.as_str()) != (0, "f\nn\n") || !e.contains("+ declare -F f\n") {
        return Err(format!("xtrace subst -F listing => exit {} out {o:?} err {e:?}", res.exit));
    }
    Ok(())
}

#[test]
fn unset_clears_declared_unset_state() -> Result<(), String> {
    // V138 top-level half: a top-level `unset` clears the declared-unset state here
    // (GNU form); just-bash 3.6.0 still lists the name afterwards.
    check("declare -i x; unset x; declare -p x; echo s:$?", 0, "s:1\n", "bash: declare: x: not found\n")?;
    check("declare x; unset x; declare -p x; echo s:$?", 0, "s:1\n", "bash: declare: x: not found\n")?;
    check("declare -x q; unset q; declare -p q; echo s:$?", 0, "s:1\n", "bash: declare: q: not found\n")?;
    check("declare q=1; unset q; declare -p q; echo s:$?", 0, "s:1\n", "bash: declare: q: not found\n")?;
    // V138 function-return half: function-local declared-unset state is restored on
    // return here (GNU form); just-bash 3.6.0 still lists it after the return.
    check("f(){ local x; }; f; declare -p x; echo s:$?", 0, "s:1\n", "bash: declare: x: not found\n")?;
    check("f(){ declare x; }; f; declare -p x; echo s:$?", 0, "s:1\n", "bash: declare: x: not found\n")?;
    // After that clearing, a plain `unset` reaches a later function of the same name.
    check("declare f; unset f; f(){ echo hi; }; unset f; f; echo s:$?", 0, "s:127\n", "bash: f: command not found\n")?;
    check("declare f; f(){ echo hi; }; unset f; unset f; f; echo s:$?", 0, "s:127\n", "bash: f: command not found\n")?;
    check("declare f; f=1; f(){ echo hi; }; unset f; unset f; f; echo s:$?", 0, "s:127\n", "bash: f: command not found\n")?;
    check("declare -i f; unset f; f(){ echo hi; }; unset f; type -t f; echo $?", 0, "1\n", "")
}

#[test]
fn declare_listing_divergent_edges_pinned() -> Result<(), String> {
    // V139: a caller without positional parameters lists only `?` here, while the
    // oracle also lists the function's own `#`, `1`, `@`.
    check("f(){ declare; }; f x", 0, "?=0\n", "")?;
    // V139: a caller with positional parameters lists those stale values here.
    check("set -- a b; f(){ declare; }; f x y", 0, "#=2\n*='a b'\n1=a\n2=b\n?=0\n@='a b'\n", "")?;
    check("set -- a b; f(){ declare -p 1; echo s:$?; }; f x y", 0, "declare -- 1=\"a\"\ns:0\n", "")?;
    check("f(){ declare -p 1; echo s:$?; }; f x", 0, "s:1\n", "bash: declare: 1: not found\n")?;
    // V140: a prefix temp binding carries the export mark here.
    check("x=1 declare -p x; echo s:$?", 0, "declare -x x=\"1\"\ns:0\n", "")?;
    // V141: a declared-unset local shadows the saved array here (GNU form).
    check("x=(1 2); f(){ local x; declare -p x; echo s:$?; }; f", 0, "declare -- x\ns:0\n", "")?;
    // V141: a valued local (or function-scope `declare`) does the same.
    check("x=(1 2); f(){ local x=1; declare -p x; }; f", 0, "declare -- x=\"1\"\n", "")?;
    check("x=(1 2); f(){ declare x=1; declare -p x; }; f", 0, "declare -- x=\"1\"\n", "")?;
    check("declare -A x=([k]=v); f(){ local x=1; declare -p x; }; f", 0, "declare -- x=\"1\"\n", "")?;
    // V38 upstream-defect note: bare `export`/`readonly` listings print every
    // attribute letter here; the oracle prints only the builtin's own letter.
    // Bare `readonly` also leaves `$`, backtick and control bytes literal
    // there, while `export -p` quoting matches (only the letters differ).
    check("export x=1; readonly x; export -p; readonly; echo s:$?", 0, "declare -rx x=\"1\"\ndeclare -rx x=\"1\"\ns:0\n", "")?;
    check("declare -ix n=4; export -p", 0, "declare -ix n=\"4\"\n", "")?;
    check("readonly y=$'a\\tb'; readonly", 0, "declare -r y=$'a\\tb'\n", "")
}
