//! Native tests of L6a-2: `unset` (§5.5) and the scope-unwind invariants (§4.1 item 5).
use super::super::*;
use super::decl_tests::check;
use crate::fs::Vfs;
use crate::shell::Config;
use std::string::String;

const CEIL: u64 = 1 << 30;

/// A fiber running `script` under `overrides`, or `None` when `spawn` itself runs out of budget.
fn spawn(overrides: &[(&str, u64)], script: &[u8]) -> Option<Fiber> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).ok()?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).ok()?, &meta).ok()?;
    let cfg = Config { profile: 1, overrides, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).ok()?, &meta).ok()?;
    Fiber::spawn(sh, None, &Opts { script, ..Opts::default() }).ok()
}

#[test]
fn unset_no_operands_and_missing_names() -> Result<(), String> {
    check("unset; echo z:$?; A=1 B=2; unset A NONEXIST; echo \"$A|$B|$?\"", 0, "z:0\n|2|0\n", "")
}

#[test]
fn unset_variable_first_keeps_function() -> Result<(), String> {
    check("both(){ echo fn; }; both=v; unset both; echo \"[${both-u}]\"; both; unset both; both 2>/dev/null; echo $?", 0, "[u]\nfn\n127\n", "")
}

#[test]
fn unset_v_never_touches_function() -> Result<(), String> {
    check("f(){ echo hi; }; unset -v f; f", 0, "hi\n", "")
}

#[test]
fn unset_f_mode_switches_positionally() -> Result<(), String> {
    check("f(){ :; }; v=2; unset -f f -v v; echo \"[${v-u}]\"; f 2>/dev/null; echo $?", 0, "[u]\n127\n", "")
}

#[test]
fn unset_dashdash_is_an_invalid_identifier() -> Result<(), String> {
    check("x=1; unset -- x; echo \"$?:[${x-u}]\"", 0, "1:[u]\n", "bash: unset: `--': not a valid identifier\n")
}

#[test]
fn unset_invalid_identifier_continues() -> Result<(), String> {
    check("unset 1bad -z; echo s:$?", 0, "s:1\n", "bash: unset: `1bad': not a valid identifier\nbash: unset: `-z': not a valid identifier\n")
}

#[test]
fn unset_readonly_is_recoverable() -> Result<(), String> {
    check("readonly R=1; unset R; echo \"s:$?:$R\"", 0, "s:1:1\n", "bash: unset: R: cannot unset: readonly variable\n")
}

#[test]
fn unset_readonly_array_element() -> Result<(), String> {
    check("readonly -a RA=(x); unset 'RA[0]'; echo \"$?:${RA[0]}\"", 0, "1:x\n", "bash: unset: RA: cannot unset: readonly variable\n")
}

#[test]
fn unset_same_frame_value_unset_keeps_shadow() -> Result<(), String> {
    check("x=g; f(){ local x=l; unset x; echo \"[${x-u}]\"; }; f; echo $x", 0, "[u]\ng\n", "")
}

#[test]
fn unset_cross_frame_reveals_outer() -> Result<(), String> {
    check("x=g; h(){ unset x; }; f(){ local x=l; h; echo \"in:$x\"; }; f; echo \"out:$x\"", 0, "in:g\nout:g\n", "")
}

#[test]
fn unset_cross_frame_write_survives_return() -> Result<(), String> {
    check("x=G; w(){ unset x; x=W; }; f(){ local x=L; w; }; f; echo \"out:$x\"", 0, "out:W\n", "")
}

#[test]
fn unset_cross_frame_second_unset_survives() -> Result<(), String> {
    check("y=G; u(){ unset y; unset y; }; h(){ local y=L; u; }; h; echo \"[${y-u}]\"", 0, "[u]\n", "")
}

#[test]
fn unset_cross_frame_array_write_survives() -> Result<(), String> {
    check("a=(g1 g2); wa(){ unset a; a=(w1); }; fa(){ local -a a=(l1); wa; }; fa; echo \"${a[*]}\"", 0, "w1\n", "")
}

#[test]
fn unset_temp_env_reveals_underlying() -> Result<(), String> {
    check("x=global; f(){ unset x; echo \"in:$x\"; }; x=temp f; echo \"out:$x\"", 0, "in:global\nout:global\n", "")
}

#[test]
fn unset_temp_env_write_survives_return() -> Result<(), String> {
    check("x=global; f(){ unset x; x=w; }; x=temp f; echo \"$x\"; unset z; h(){ unset z; z=w; }; z=temp h; echo \"$z\"", 0, "w\nw\n", "")
}

#[test]
fn unset_outer_cell_untouched_by_temp_env() -> Result<(), String> {
    check("x=G; g(){ unset x; }; f(){ local x=l; x=t g; echo \"in:$x\"; }; f; echo \"out:$x\"", 0, "in:l\nout:G\n", "")
}

#[test]
fn unset_local_redeclared_after_retire() -> Result<(), String> {
    check("x=G; w(){ unset x; }; f(){ local x=L; w; local x=M; echo \"$x\"; }; f; echo \"[$x]\"", 0, "M\n[G]\n", "")
}

#[test]
fn unset_indexed_elements_and_whole_array() -> Result<(), String> {
    check("a=(z o t h); unset 'a[1]' 'a[-1]'; echo \"${!a[*]}\"; unset 'a[@]'; echo \"${#a[@]}\"", 0, "0 2\n0\n", "")
}

#[test]
fn unset_sparse_negative_uses_max_index() -> Result<(), String> {
    check("a=([0]=f [10]=l); unset 'a[-2]'; echo \"${!a[*]}\"; unset 'a[-1]'; echo \"${!a[*]}\"; unset 'a[-12]'; echo $?", 0, "0 10\n0\n1\n", "bash: line 1: unset: [-12]: bad array subscript\n")
}

#[test]
fn unset_subscript_above_max_safe_int() -> Result<(), String> {
    check("a=(x); unset 'a[9007199254740992]'; echo \"$?:${#a[@]}\"", 0, "1:1\n", "bash: line 1: unset: [9007199254740992]: bad array subscript\n")
}

#[test]
fn unset_assoc_keys_and_whole_array() -> Result<(), String> {
    check("declare -A d=([p]=1 [q]=2 ['@']=at); unset 'd[p]' \"d['q']\" \"d['@']\"; echo \"${#d[@]}\"; declare -A e=([k]=v); unset 'e[@]'; echo \"${#e[@]}\"", 0, "0\n0\n", "")
}

#[test]
fn unset_scalar_and_quoted_index_errors() -> Result<(), String> {
    check("s=1; unset 's[0]'; a=(1); unset \"a['k']\"; echo $?; unset \"nope['k']\"; echo $?", 0, "1\n0\n", "bash: unset: s: not an array variable\nbash: unset: 'k': not a valid identifier\n")
}

#[test]
fn unset_nameref_dereferences_by_default() -> Result<(), String> {
    check("t=v; declare -n r=t; unset r; echo \"[${t-u}]|${r@a}\"", 0, "[u]|n\n", "")
}

#[test]
fn unset_n_removes_the_reference_itself() -> Result<(), String> {
    check("t=keep; declare -n r=t; unset -n r; echo \"$t|[${r-u}]\"; declare -n r2=t; unset -nv r2; echo \"$t|[${r2-u}]\"", 0, "keep|[u]\nkeep|[u]\n", "")
}

#[test]
fn unset_n_readonly_nameref_fails() -> Result<(), String> {
    check("t=k; declare -n r=t; readonly -n r; unset -n r; echo \"$?:$t\"", 0, "1:k\n", "bash: unset: r: cannot unset: readonly variable\n")
}

#[test]
fn unset_v_and_f_in_one_word_stop() -> Result<(), String> {
    check("unset -vf x; echo vf:$?; unset -nf x; echo nf:$?", 0, "vf:1\nnf:1\n", "bash: unset: cannot simultaneously unset a function and a variable\nbash: unset: cannot simultaneously unset a function and a variable\n")
}

#[test]
fn unset_cyclic_nameref_targets_the_operand_itself() -> Result<(), String> {
    check("declare -n a=b b=a; unset a; echo \"s:$?:a=[${a-u}] b=[${b-u}]\"", 0, "s:0:a=[u] b=[u]\n", "")
}

#[test]
fn unset_nameref_to_an_element_is_a_noop() -> Result<(), String> {
    check("arr=(x y z); declare -n r='arr[2]'; unset r; echo \"s:$? r=[${r-u}] arr=${arr[*]}\"", 0, "s:0 r=[z] arr=x y z\n", "")
}

#[test]
fn unset_twice_removes_the_function_after_the_value() -> Result<(), String> {
    check(
        "x(){ echo fn; }; f(){ local x=L; unset x; unset x; x; }; f; echo \"after:$?\"",
        0,
        "after:127\n",
        "bash: x: command not found\n",
    )
}

#[test]
fn unset_same_frame_prefixed_call_reveals_the_temp_env_value() -> Result<(), String> {
    check("x=G; f(){ echo \"$x\"; local x=L; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"", 0, "T\nin:[T]\nout:G\n", "")
}

#[test]
fn unset_same_frame_prefix_reveal_needs_a_materialised_binding() -> Result<(), String> {
    // §5.5.1 item 3 with §4.1 `temp_env_revealed`: just-bash 3.6.0 materialises a prefix temp-env
    // binding on the first expansion read, so an unread prefix leaves the value unset (Case 63).
    check(
        "x=G; f(){ local x=L; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "in:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_same_frame_prefix_reveal_follows_the_materialisation() -> Result<(), String> {
    // The marker is per name: reading `y` does not materialise `x` (Case 63 step 2).
    check(
        "x=G; y=G2; f(){ echo \"y:$y\"; local x=L; unset x; echo \"in:[${x-u}]\"; }; x=T y=T2 f; echo \"out:$x\"",
        0,
        "y:T2\nin:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_same_frame_prefix_reveal_after_a_read() -> Result<(), String> {
    // A local that owns its value and was read afterwards reveals the pre-call binding at once,
    // and the call prefix still restores it on return (Case 64 step 1).
    check(
        "x=G; f(){ local x=L; echo \"$x\"; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "L\nin:[G]\nout:G\n",
        "",
    )
}

#[test]
fn unset_valueless_local_keeps_the_prefix_pending() -> Result<(), String> {
    // `local x` binds no value of its own: the read sees the temp-env value and the unset only
    // drops the local (Case 64 step 4).
    check(
        "x=G; f(){ local x; echo \"[$x]\"; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "[T]\nin:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_valueless_local_written_later_reveals_nothing() -> Result<(), String> {
    // Only a declaration gives a local its own value: `local x` followed by a plain write updates
    // the binding but leaves the local value-less, so the `unset` wipes it and exposes no pre-call
    // binding, unlike `local x=L` (Case 64 step 2) and exactly as the oracle does (Case 65).
    check(
        "x=G; f(){ local x; x=L; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "in:[u]\nout:G\n",
        "",
    )?;
    check(
        "x=G; f(){ local -a x=(L); unset x; echo \"in:[${x[0]-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "in:[u]\nout:G\n",
        "",
    )?;
    check(
        "x=G; f(){ local x; x[0]=L; unset x; echo \"in:[${x[0]-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "in:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_repeat_after_a_reveal_stops_at_the_retired_cell() -> Result<(), String> {
    // Case 66: the first `unset` retires inner's own cell and keeps the `x=T inner` entry for the
    // return; the second stops at that retired cell, so `outer` keeps its local value.
    check(
        "x=G; outer(){ local x=O; inner(){ local x=I; echo \"$x\"; unset x; unset x; }; x=T inner; echo \"outer:[${x-u}]\"; }; outer; echo \"out:$x\"",
        0,
        "I\nouter:[O]\nout:G\n",
        "",
    )
}

#[test]
fn unset_prefix_reveal_ignores_a_set_test() -> Result<(), String> {
    // `[[ -v x ]]` does not materialise the local's value, so the unset still wipes it.
    check(
        "x=G; f(){ local x=L; if [[ -v x ]]; then echo set; fi; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "set\nin:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_repeated_after_the_prefix_reveal_removes_the_value() -> Result<(), String> {
    // The retired cell still shadows the call prefix: the second unset drops the revealed value
    // instead of peeling the pre-call binding into view (Case 64 step 3).
    check(
        "x=G; f(){ echo \"$x\"; local x=L; unset x; unset x; echo \"in:[${x-u}]\"; }; x=T f; echo \"out:$x\"",
        0,
        "T\nin:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_without_a_prefix_call_never_reveals() -> Result<(), String> {
    check(
        "x=G; f(){ local x=L; echo \"$x\"; unset x; echo \"in:[${x-u}]\"; }; f; echo \"out:$x\"",
        0,
        "L\nin:[u]\nout:G\n",
        "",
    )
}

#[test]
fn unset_prefix_peel_when_an_outer_cell_survives() -> Result<(), String> {
    // 3.6.0 and GNU bash 5.3 both reveal `F`: retiring `m`'s cell also peels the `x=T m` prefix.
    check("x=G; h(){ unset x; echo \"h:$x\"; }; m(){ local x=M; h; echo \"m:$x\"; }; f(){ local x=F; x=T m; echo \"f:$x\"; }; f; echo \"top:$x\"", 0, "h:F\nm:F\nf:F\ntop:G\n", "")
}

/// Runs `script` until it is parked inside the function frame that `local` populated.
fn parked_in_frame(script: &[u8]) -> Fiber {
    let mut f = spawn(&[], script).unwrap();
    while f.frame_cells() == 0 {
        assert!(matches!(f.run(1), Step::OutOfFuel), "script must park inside a frame");
    }
    f
}

/// Runs `script` until the innermost function frame holds no cell of `name` while the next one
/// out does: the holder is then a caller's cell, i.e. a cross-frame `unset`.
fn parked_below_cell(script: &[u8], name: &[u8]) -> Option<Fiber> {
    let mut f = spawn(&[], script)?;
    for _ in 0..100_000 {
        let mut frames = f.vm.frames.iter().rev().filter_map(|fr| match fr {
            super::Frame::Func(ff) => Some(ff.cells.get(name).is_some_and(|c| !c.fully_unset)),
            _ => None,
        });
        if frames.next() == Some(false) && frames.next() == Some(true) {
            return Some(f);
        }
        match f.run(1) {
            Step::OutOfFuel => {}
            _ => return None,
        }
    }
    None
}

fn tombstone(f: &Fiber) -> bool {
    f.vm.frames.iter().any(|fr| matches!(fr, super::Frame::Func(ff) if ff.cells.get(b"x").is_some_and(|c| c.fully_unset)))
}

#[test]
fn unset_work_charge_precedes_the_retire_and_the_peel() {
    // §4.2, S3/S4: the retire+peel charge is taken whole before the cell is replaced, so an
    // exhausted budget leaves `x` at `local`'s value and the caller cell active.
    let mut f = parked_in_frame(b"x=G; f(){ : \"$x\"; local x=L; while :; do :; done; }; x=T f");
    assert_eq!(f.env.get(b"x").map(|c| c.value.as_slice()), Some(b"L".as_slice()));
    let arg = bytes_in(b"x", &f.live).ok().unwrap();
    f.work.set(u64::MAX);
    assert!(matches!(f.exec_unset(std::slice::from_ref(&arg)), Err(Fail::Work)));
    assert_eq!(f.env.get(b"x").map(|c| c.value.as_slice()), Some(b"L".as_slice()), "retire committed before the charge");
    assert!(!tombstone(&f), "caller cell retired before the charge");
    // With the charge affordable the same call retires the cell, revealing the temp-env value.
    f.work.set(0);
    f.exec_unset(std::slice::from_ref(&arg)).ok().unwrap();
    assert_eq!(f.env.get(b"x").map(|c| c.value.as_slice()), Some(b"T".as_slice()));
}

#[test]
fn unset_cross_frame_retire_then_peel_charges_the_pair_before_mutating() -> Result<(), String> {
    // §4.2 (S3/S4) with §5.5.1 item 3: retiring a caller's cell and peeling the prefix temp-env
    // entry it then exposes is one pre-charge, so a budget that affords the retire alone leaves
    // both holders intact. The charge is two units, hence `cap - 1` fails and `0` succeeds.
    let script = b"x=G; g(){ while :; do :; done; unset x; }; f(){ local x=F; g; }; x=T f";
    let arg = |f: &Fiber| bytes_in(b"x", &f.live).map_err(|e| format!("{e:?}"));
    let mut f = parked_below_cell(script, b"x").ok_or("the script must park inside g, below the cell of x")?;
    let a = arg(&f)?;
    let cap = f.shell.lim.vals[crate::limits::I_WORK_UNITS];
    f.work.set(cap - 1);
    if !matches!(f.exec_unset(std::slice::from_ref(&a)), Err(Fail::Work)) {
        return Err(String::from("one unit is affordable, so the retire+peel pair must fail"));
    }
    let still = f.env.get(b"x").map(|c| c.value.as_slice());
    if still != Some(b"F".as_slice()) || tombstone(&f) {
        return Err(String::from("the retire mutated the binding before the charge"));
    }
    f.work.set(0);
    f.exec_unset(std::slice::from_ref(&a)).map_err(|e| format!("{e:?}"))?;
    let peeled = f.env.get(b"x").map(|c| c.value.as_slice());
    if peeled != Some(b"G".as_slice()) || !tombstone(&f) {
        return Err(String::from("the retire and the peel must reveal the pre-call binding"));
    }
    Ok(())
}

#[test]
fn unset_prefix_reveal_charges_the_pair_before_mutating() -> Result<(), String> {
    // §4.2 (S3/S4) with §5.5.1 item 3 and Case 64: retiring a valued local and writing the pre-call
    // binding back is one pre-charge, so a budget that affords the retire alone leaves the local at
    // its own value. The charge is two units, hence `cap - 1` fails and `0` succeeds.
    let script = b"x=G; f(){ local x=L; : \"$x\"; while :; do :; done; }; x=T f";
    let arg = |f: &Fiber| bytes_in(b"x", &f.live).map_err(|e| format!("{e:?}"));
    let mut f = spawn(&[], script).ok_or("the script must spawn")?;
    let mut parked = false;
    for _ in 0..100_000 {
        if f.frame_cells() != 0 && f.env.get(b"x").is_some_and(|c| c.materialized.get()) {
            parked = true;
            break;
        }
        if !matches!(f.run(1), Step::OutOfFuel) {
            return Err(String::from("the script must park inside the frame"));
        }
    }
    if !parked {
        return Err(String::from("the script must park after the read of the local"));
    }
    let a = arg(&f)?;
    let local = f.env.get(b"x").map(|c| c.value.as_slice());
    if local != Some(b"L".as_slice()) {
        return Err(String::from("the local must hold its own value before the unset"));
    }
    let cap = f.shell.lim.vals[crate::limits::I_WORK_UNITS];
    f.work.set(cap - 1);
    if !matches!(f.exec_unset(std::slice::from_ref(&a)), Err(Fail::Work)) {
        return Err(String::from("one unit is affordable, so the retire+reveal pair must fail"));
    }
    let still = f.env.get(b"x").map(|c| c.value.as_slice());
    if still != Some(b"L".as_slice()) || tombstone(&f) {
        return Err(String::from("the reveal mutated the binding before the charge"));
    }
    f.work.set(0);
    f.exec_unset(std::slice::from_ref(&a)).map_err(|e| format!("{e:?}"))?;
    let revealed = f.env.get(b"x").map(|c| c.value.as_slice());
    if revealed != Some(b"G".as_slice()) || !tombstone(&f) {
        return Err(String::from("the retire and the reveal must expose the pre-call binding"));
    }
    Ok(())
}

#[test]
fn unset_n_clears_nameref_only_after_the_charge() {
    let mut f = parked_in_frame(b"t=G; f(){ : \"$x\"; local -n x=t; while :; do :; done; }; x=T f");
    let args = |f: &Fiber| [bytes_in(b"-n", &f.live).ok().unwrap(), bytes_in(b"x", &f.live).ok().unwrap()];
    f.work.set(u64::MAX);
    assert!(matches!(f.exec_unset(&args(&f)), Err(Fail::Work)));
    assert!(f.arrays.has_attr(b"x", VarAttrs::NAMEREF), "NAMEREF cleared before the charge");
    f.work.set(0);
    f.exec_unset(&args(&f)).ok().unwrap();
    assert!(!f.arrays.has_attr(b"x", VarAttrs::NAMEREF));
}
