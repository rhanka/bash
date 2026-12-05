//! Native tests of L5-1: function frames, `local`, `return`, loop control and namerefs.
use super::super::*;
use crate::fs::Vfs;
use crate::shell::Config;
use std::string::String;

const CEIL: u64 = 1 << 30;

fn shell(overrides: &[(&str, u64)]) -> KRc<Shell> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 1, overrides, ..Config::default() };
    KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap()
}

fn drive(f: &mut Fiber) -> (ExecResult, String, String) {
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let mut out = std::vec::Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    let mut err = std::vec::Vec::new();
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    (res, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

fn run_with(overrides: &[(&str, u64)], script: &str) -> (i32, String, String) {
    let sh = shell(overrides);
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let (res, out, err) = drive(&mut f);
    (res.exit, out, err)
}

fn run(script: &str) -> (i32, String, String) {
    run_with(&[], script)
}

fn ok(script: &str, out: &str) {
    assert_eq!(run(script), (0, out.into(), String::new()), "{script}");
}

#[test]
fn function_call_swaps_and_restores_positionals() {
    ok("set -- a b c; f(){ echo \"$#:$*\"; set -- z; echo \"$1\"; }; f 1 2; echo \"$#:$*\"", "2:1 2\nz\n3:a b c\n");
}

#[test]
fn call_stack_variables_are_innermost_first_without_main() {
    ok(
        "g(){ echo \"${FUNCNAME[*]}|${BASH_LINENO[0]}|${BASH_SOURCE[0]}|${#FUNCNAME[@]}|$FUNCNAME\"; }\nf(){ g; }; f; echo \"[${FUNCNAME[*]}]\"",
        "g f|2|main|2|g\n[]\n",
    );
}
