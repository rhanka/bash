//! Native tests of L6a-2: `unset` (§5.5) and the scope-unwind invariants (§4.1 item 5).
use super::decl_tests::check;
use std::string::String;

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
