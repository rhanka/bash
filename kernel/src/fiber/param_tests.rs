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

