//! Native tests of L4-2 parameter expansion, word splitting and `nounset`.
use crate::fiber::{Fiber, Opts, Step};
use crate::fs::Vfs;
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell};
use std::string::String;

const CEIL: u64 = 1 << 30;

fn run_env(script: &str, env: &[(&[u8], &[u8], bool)]) -> (i32, String, String) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 0, env, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(200_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
    f.drain_output(false, 65536, |c| out.extend_from_slice(c));
    f.drain_output(true, 65536, |c| err.extend_from_slice(c));
    (res.exit, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

fn out(script: &str) -> String {
    run_env(script, &[]).1
}

#[test]
fn default_and_alternative_matrix() {
    assert_eq!(out("u=''; echo \"${unset:-d1}|${unset-d2}|${u:-d3}|${u-d4}|${unset:+a1}|${u:+a2}|${u+a3}\""), "d1|d2|d3||||a3\n");
}

#[test]
fn nested_default_operands_use_the_task_stack() {
    let deep = "${a:-".repeat(40) + "end" + &"}".repeat(40);
    assert_eq!(out(&std::format!("echo {deep}")), "end\n");
}

#[test]
fn assign_default_sets_scalars_and_elements() {
    assert_eq!(out("echo \"${a:=one}|$a\"; arr=(); echo \"${arr[2]:=z}|${arr[2]}\""), "one|one\nz|z\n");
}

#[test]
fn assign_default_rejects_positional_parameters() {
    let (code, o, e) = run_env("set --; echo \"${1:=x}\"; echo no", &[]);
    assert_eq!((code, o.as_str(), e.as_str()), (1, "", "bash: $1: cannot assign in this way\n"));
}

#[test]
fn error_if_unset_messages() {
    assert_eq!(run_env("${u?}; echo no", &[]).2, "bash: u: parameter null or not set\n");
    assert_eq!(run_env("u=''; ${u:?boom}; echo no", &[]).2, "bash: boom\n");
}

#[test]
fn length_counts_unicode_scalars_and_elements() {
    assert_eq!(out("s='hé🎉'; a=([1]=x [9]=y); set -- p q r; echo \"${#s}|${#a[@]}|${#@}|${#unset}\""), "3|2|5|0\n");
}

#[test]
fn scalar_substring_clamps_negative_lengths() {
    assert_eq!(out("s=abcdef; echo \"${s:1:3}|${s: -3:2}|${s:1:-1}|${s:4:-4}|\"; echo $?"), "bcd|de|bcde||\n0\n");
}

#[test]
fn positional_substring_includes_dollar_zero() {
    assert_eq!(out("set -- p1 p2 p3 p4; echo \"${@:2:2}|${@:0:2}|${*: -2:1}\""), "p2 p3|bash p1|p3\n");
}

#[test]
fn sparse_array_slices() {
    assert_eq!(out("a=([0]=z [2]=t [5]=f [8]=e); echo \"${a[@]:2:2}|${a[*]: -4:2}\""), "t f|f e\n");
}

#[test]
fn negative_array_slice_length_is_recoverable() {
    let (code, o, e) = run_env("a=(1 2 3); echo \"${a[@]:1:-1}\"; echo after:$?", &[]);
    assert_eq!((code, o.as_str(), e.as_str()), (0, "after:1\n", "bash: a[@]: substring expression < 0\n"));
}

#[test]
fn associative_slice_is_fatal() {
    let (code, _, e) = run_env("declare -A A=([a]=1); echo \"${A[@]:0:1}\"; echo no", &[]);
    assert_eq!((code, e.as_str()), (1, "bash: ${A[@]: 0: 3}: bad substitution\n"));
}

#[test]
fn pattern_removal_and_vectorization() {
    assert_eq!(out("p=/a/b/c.tar.gz; a=(f.txt g.txt); echo \"${p#*/}|${p##*/}|${p%.*}|${p%%.*}|${a[@]%.txt}\""), "a/b/c.tar.gz|c.tar.gz|/a/b/c.tar|/a/b/c|f g\n");
}

#[test]
fn quoted_pattern_parts_match_literally() {
    assert_eq!(out("v='a*b'; echo \"${v#'a*'}|${v#a*}\""), "b|*b\n");
}

#[test]
fn extglob_pattern_removal() {
    assert_eq!(out("shopt -s extglob; x=aaabbb; echo \"${x##+(a)}\""), "bbb\n");
}

#[test]
fn pattern_replacement_forms() {
    assert_eq!(out("s=aba_aba; echo \"${s/a/X}|${s//a/X}|${s/#ab/S}|${s/%ba/E}|${s/#/P}|${s/%/Q}|${s//*/ALL}\""), "Xba_aba|XbX_XbX|Sa_aba|aba_aE|Paba_aba|aba_abaQ|ALL\n");
}

#[test]
fn invalid_range_patterns_never_trap() {
    assert_eq!(out("v=abc; echo \"${v#[z-a]}|${v/[z-a]/x}|${v^^[z-a]}\""), "abc|abc|abc\n");
}

#[test]
fn case_modification_with_and_without_patterns() {
    assert_eq!(out("s='hElLo WoRlD'; echo \"${s^}|${s^^}|${s,}|${s,,}|${s^^[hlw]}|${s,,[EO]}\""), "HElLo WoRlD|HELLO WORLD|hElLo WoRlD|hello world|HELLo WoRLD|helLo WoRlD\n");
}

#[test]
fn case_toggle_follows_gnu_bash_v12() {
    assert_eq!(out("s='hElLo 42'; a=(fOo BaR); echo \"${s~}|${s~~}|${a[@]~~}\""), "HElLo 42|HeLlO 42|FoO bAr\n");
}

#[test]
fn quote_transform_uses_ansi_c_for_quotes_and_controls() {
    assert_eq!(out("x=\"a'b\"; c=$'hi\\x07\\n'; e=''; echo \"${x@Q}|${c@Q}|${e@Q}|${unset@Q}|${x@A}\""), "$'a\\'b'|$'hi\\007\\n'|''||x=$'a\\'b'\n");
}

#[test]
fn escape_and_case_transforms() {
    assert_eq!(out("y='l1\\tl2'; x=\"a'b\"; echo \"${y@E}|${x@u}|${x@U}|${x@L}\""), "l1\tl2|A'b|A'B|a'b\n");
}

#[test]
fn attribute_transform_letters() {
    assert_eq!(out("export ex=1; declare -il iv=7; a=(1 2); echo \"${ex@a}|${iv@a}|${a@a}|${a[@]@a}\""), "x|i|a|a a\n");
}

#[test]
fn prompt_escapes_without_clock() {
    assert_eq!(out("p='u:\\u|h:\\h|s:\\s|\\$|\\101'; echo \"${p@P}\""), "u:user|h:localhost|s:bash|$|A\n");
}

#[test]
fn prompt_clock_reads_the_virtual_clock_v11() {
    let env: &[(&[u8], &[u8], bool)] = &[(b"TZ", b"UTC", true)];
    assert_eq!(run_env("p='\\d|\\t|\\@|\\D{%F}'; echo \"${p@P}\"", env).1, "Thu Jan  1|00:00:00|12:00 AM|1970-01-01\n");
}

#[test]
fn kv_transforms_follow_gnu_bash_v14() {
    assert_eq!(out("a=(one 'two 2'); e=(); echo \"${a[@]@K}|${a[*]@k}|${e[@]@K}|\""), "0 \"one\" 1 \"two 2\"|0 one 1 two 2||\n");
    assert_eq!(out("declare -A m=(['k 2']='v \"2\"' [k1]=v1); echo \"${m[@]@K}\""), "\"k 2\" \"v \\\"2\\\"\" k1 \"v1\"\n");
}

#[test]
fn indirection_nameref_and_arrays() {
    assert_eq!(out("t=hi; r=t; e=''; declare -n nr=t; a=(x y); ra='a[@]'; echo \"${!r}|${!u:+alt}|${!e}|${!nr}|$nr|${!ra}\""), "hi|||t|hi|x y\n");
}

#[test]
fn unset_indirection_is_recoverable() {
    let (code, o, e) = run_env("echo \"${!nope}\"; echo after:$?", &[]);
    assert_eq!((code, o.as_str(), e.as_str()), (0, "after:1\n", "bash: ${!nope}: bad substitution\n"));
}

#[test]
fn array_keys_and_name_prefixes() {
    assert_eq!(out("IFS=:; P_B=1; P_A=2; a=([2]=u [7]=v); echo \"${!a[@]}|${!a[*]}|${!P_*}|${!P_@}\""), "2 7|2:7|P_A:P_B|P_A P_B\n");
}

#[test]
fn nounset_exemptions_and_failures() {
    assert_eq!(out("set -u; set --; a=(); echo \"$#|$@|$*|${a[@]}|${#a[@]}|${u:-ok}\""), "0||||0|ok\n");
    assert_eq!(run_env("set -u; echo $missing; echo no", &[]), (1, String::new(), "bash: missing: unbound variable\n".into()));
    assert_eq!(run_env("set -u; echo \"x${!a[@]}\"", &[]).2, "bash: : unbound variable\n");
}

#[test]
fn nounset_in_a_subshell_ends_only_the_subshell() {
    assert_eq!(out("(set -u; echo $nope; echo no); echo after $?"), "after 1\n");
}

#[test]
fn ifs_whitespace_and_non_whitespace_splitting() {
    assert_eq!(out("x='  a  b  '; y=':a::b:'; z=' '; echo $x -$x- a${z}b; IFS=:; echo $y"), "a b -a b - a b\n a  b\n");
}

#[test]
fn positional_and_array_word_matrix() {
    assert_eq!(
        out("set -- 'a b' '' 'c d'; IFS=:; printf '<%s>' \"$@\" \"$*\" \"p$@s\" $@ $*; echo"),
        "<a b><><c d><a b::c d><pa b><><c ds><a b><><c d><a b><><c d>\n"
    );
}

#[test]
fn literal_declare_array_splits_unquoted_values() {
    assert_eq!(out("v='a b'; declare -a z=(1 $v \"$v\"); echo ${#z[@]} \"${z[3]}\""), "4 a b\n");
}

#[test]
fn pipeline_stages_keep_their_own_state() {
    assert_eq!(out("set -- x; set -- a b | echo; a[0]=1 | echo; echo $# ${#a[@]}"), "\n\n1 0\n");
}

#[test]
fn unquoted_default_operands_split_like_words() {
    assert_eq!(
        out("set -- a b; arr=(x y); f() { printf '<%s>' \"$@\"; echo; }; f ${u:-\"a b\" c}; f ${u:-\"$@\"}; f \"${u:-$@}\"; f ${u:-\"${arr[@]}\"}; f ${v+$@ z}"),
        "<a b><c>\n<a><b>\n<a><b>\n<x><y>\n<>\n"
    );
    assert_eq!(out("f() { printf '<%s>' \"$@\"; echo; }; f \"${u:-}\" ${u:-} \"${u:-a b}\" ${u:-''} x"), "<><a b><><x>\n");
}

#[test]
fn review_follow_ups_bang_nounset_and_array_attributes() {
    assert_eq!(out("echo \"[$!]\""), "[0]\n");
    assert_eq!(run_env("set -u; echo $!; echo no", &[]), (1, String::new(), "bash: !: unbound variable\n".into()));
    assert_eq!(out("declare -A m=([k]=v); a=([3]=x); echo \"${m@a}|${a@a}|${m[k]@a}\""), "A|a|A\n");
}
