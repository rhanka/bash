//! Native unit tests for L5-6 59-builtin dispatch precedence, POSIX rules, and `ctx.exec` inheritance.
use super::super::*;
use super::builtins::{self, BUILTIN_COUNT};
use crate::cmd::COVERAGE_FEATURES;
use crate::fs::{Op, Vfs};
use crate::shell::Config;

const CEIL: u64 = 1 << 30;

fn make_shell(files: &[(&[u8], &[u8])], overrides: &[(&str, u64)], cov: bool) -> KRc<Shell> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    for &(p, data) in files {
        vfs.op(Op::WriteFile { path: p, data, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    }
    let cfg = Config {
        profile: 1, overrides, coverage: cov,
        env: &[(b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true), (b"BASHOPTS", b"globskipdots", true), (b"PATH", b"/usr/bin:/bin", true)],
        ..Config::default()
    };
    KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap()
}

fn run(sh: KRc<Shell>, parent: Option<&Fiber>, script: &str) -> (ExecResult, std::string::String, std::string::String) {
    let mut f = Fiber::spawn(sh, parent, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
    f.drain_output(false, 65536, |c| out.extend_from_slice(c));
    f.drain_output(true, 65536, |c| err.extend_from_slice(c));
    (res, std::string::String::from_utf8_lossy(&out).into_owned(), std::string::String::from_utf8_lossy(&err).into_owned())
}

#[test]
fn builtin_table_matches_all_59_coverage_features() {
    assert_eq!(BUILTIN_COUNT, 59);
    let (mut special, mut persist) = (0usize, 0usize);
    for i in 0..BUILTIN_COUNT {
        let feat = COVERAGE_FEATURES[12 + i];
        let name = feat.strip_prefix("bash:builtin:").unwrap().as_bytes();
        let id = builtins::lookup(name).unwrap();
        assert_eq!(usize::from(id), i);
        assert_eq!(usize::from(builtins::cov_id(id)), 12 + i);
        if builtins::is_posix_special(name) { special += 1; }
        if builtins::posix_persist_assign(id) { persist += 1; }
    }
    assert_eq!((special, persist), (14, 11));
}

#[test]
fn dispatch_group1_beats_functions_and_group2_yields() {
    let sh = make_shell(&[], &[], false);
    let s = "declare(){ echo F-d; }; declare x=1; echo \"[$x]\"; \
             local(){ echo F-l; }; g(){ local y=2; echo \"[$y]\"; }; g; \
             cd(){ echo F-cd; }; cd /; true(){ echo F-t; }; true; \
             trap(){ echo F-tr:$*; }; trap hi EXIT";
    let (res, out, err) = run(sh, None, s);
    assert_eq!((res.exit, err.as_str()), (0, ""));
    assert_eq!(out, "[1]\n[2]\nF-cd\nF-t\nF-tr:hi EXIT\n");
}

#[test]
fn posix_eval_precedence_and_prefix_assign_persistence() {
    let sh = make_shell(&[(b"/s.sh", b"echo in_s:$a\n")], &[], false);
    let s = "x=1 :; echo \"[${x-u}]\"; y=2 eval 'echo in:$y'; echo \"[${y-u}]\"; \
             eval(){ echo F-ev; }; eval 'echo np'; set -o posix; eval 'echo px'; \
             x=1 :; echo \"[${x-u}]\"; y=2 eval 'echo in2:$y'; echo \"[${y-u}]\"; \
             a=9 . /s.sh; echo \"a:$a\"; p=5 export q=6; echo \"p:$p:q:$q\"; \
             z=3 exec >/dev/null; echo \"[${z-u}]\" >&2";
    let (res, out, err) = run(sh, None, s);
    assert_eq!(res.exit, 0);
    assert_eq!(out, "[u]\nin:2\n[u]\nF-ev\npx\n[1]\nin2:2\n[u]\nin_s:9\na:9\np:5:q:6\n");
    assert_eq!(err, "[u]\n");
}

#[test]
fn posix_special_builtin_fndef_all_14_and_predefined_shadowing() {
    let sh = make_shell(&[], &[], false);
    let s = "for n in : . break continue eval exec exit export readonly return set shift trap unset; do \
             (set -o posix; eval \"$n() { :; }\"); echo \"$n:$?\"; done; \
             (trap(){ echo FT:$*; }; exec(){ echo FE:$*; }; set -o posix; trap a; exec echo b)";
    let (res, out, _) = run(sh, None, s);
    assert_eq!(res.exit, 0);
    assert!(out.ends_with("unset:2\nFT:a\nb\n"), "{out}");
}

#[test]
fn child_fiber_inherits_shopt_readonly_and_shares_counters() {
    let sh = make_shell(&[], &[("maxCommandCount", 40)], false);
    let mut parent = Fiber::spawn(sh.clone(), None, &Opts { script: b"echo ok", ..Opts::default() }).unwrap();
    parent.shopt.extglob = true;
    parent.opts.errexit = true;
    parent.arrays.set_attr(b"RO", VarAttrs::READONLY, &parent.live).unwrap();
    parent.env.set(b"v", b"caller", false).unwrap();
    parent.work.cmds.set(15);
    let (res, out, err) = run(sh, Some(&parent), "echo \"$v|$-|$RO\"; shopt -q extglob; echo ext:$?; (RO=2); echo ro:$?; echo fd3 >&3; echo s:$?");
    assert_eq!(res.exit, 0);
    assert_eq!(out, "|hBs|\next:0\nro:1\ns:1\n");
    assert_eq!(err, "bash: RO: readonly variable\nbash: 3: Bad file descriptor\n");
    assert!(parent.work.cmds.get() > 15, "command counter must be shared with parent");
}

#[test]
fn eval_parser_depth_200_ok_and_201_recoverable() {
    let sh = make_shell(&[], &[], false);
    let s = "p=''; c=''; for ((i=0;i<200;i++)); do p+='('; c+=')'; done; \
             eval \"${p}echo ok200${c}\"; echo a:$?; eval \"(${p}echo no201${c})\"; echo b:$?";
    let (res, out, err) = run(sh, None, s);
    assert_eq!(res.exit, 0);
    assert_eq!(out, "ok200\na:0\nb:1\n");
    assert_eq!(err, "bash: eval: Parse error at 1:202: Maximum parser nesting depth exceeded (200)\n");
}

#[test]
fn source_skips_directory_in_path_and_falls_back_to_cwd() {
    let sh = make_shell(&[(b"/lib/a.sh/nested", b"x"), (b"/a.sh", b"echo from_cwd\n")], &[], false);
    let (res, out, err) = run(sh, None, "PATH=/lib:$PATH; source a.sh");
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "from_cwd\n", ""));
}

#[test]
fn eval_shares_stdin_unless_redirected() {
    let sh = make_shell(&[], &[], false);
    let (res, out, err) = run(sh, None, "{ eval 'cat'; } <<<shared; eval 'cat' <<<redir");
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "shared\nredir\n", ""));
}

macro_rules! dispatch_case {
    ($name:ident, $script:literal, $code:literal, $out:literal, $err:literal) => {
        #[test]
        fn $name() -> Result<(), std::string::String> {
            let shell = make_shell(&[(b"/source", b"echo sourced:$1\n")], &[], false);
            let (result, stdout, stderr) = run(shell, None, $script);
            if (result.exit, stdout.as_str(), stderr.as_str()) == ($code, $out, $err) {
                Ok(())
            } else {
                Err(std::format!("exit {:?}, stdout {:?}, stderr {:?}", result.exit, stdout, stderr))
            }
        }
    };
}

dispatch_case!(wrapper_command_empty, "command --", 0, "", "");
dispatch_case!(wrapper_command_flags, "command - -x -- echo ok", 0, "ok\n", "");
dispatch_case!(wrapper_command_skips_functions, "echo(){ :; }; command echo ok", 0, "ok\n", "");
dispatch_case!(wrapper_command_shadowed, "command(){ echo shadow; }; command true", 0, "shadow\n", "");
dispatch_case!(wrapper_nested, "command builtin command echo hi", 0, "hi\n", "");
dispatch_case!(wrapper_query_keywords, "command -V if", 0, "if is a shell keyword\n", "");
dispatch_case!(wrapper_query_builtin, "true(){ :; }; command -V true", 0, "true is a shell builtin\n", "");
dispatch_case!(wrapper_query_function, "f(){ :; }; command -v f", 0, "f\n", "");
dispatch_case!(wrapper_query_sticky_error, "command -V missing true", 1, "true is a shell builtin\n", "missing: not found\n");
dispatch_case!(wrapper_query_empty_name, "command -v ''", 1, "", "");
dispatch_case!(wrapper_builtin_missing, "builtin ls", 1, "", "bash: builtin: ls: not a shell builtin\n");
dispatch_case!(wrapper_builtin_unimplemented, "builtin caller", 127, "", "bash: caller: command not found\n");
dispatch_case!(wrapper_builtin_dash, "builtin -- echo ok", 0, "ok\n", "");
dispatch_case!(wrapper_exec_redirections, "exec 3>/f; echo hi >&3; cat /f", 0, "hi\n", "");
dispatch_case!(wrapper_exec_replace, "exec -- echo hi; echo no", 0, "hi\n", "");
dispatch_case!(wrapper_exec_no_exit_trap, "trap 'echo no' EXIT; exec true", 0, "", "");
dispatch_case!(wrapper_exec_no_err_trap, "trap 'echo no' ERR; exec false", 1, "", "");
dispatch_case!(wrapper_exec_failure, "exec missing; echo no", 127, "", "bash: missing: command not found\n");
dispatch_case!(wrapper_execfail, "shopt -s execfail; exec missing; echo ok", 0, "ok\n", "bash: missing: command not found\n");
dispatch_case!(wrapper_exec_subshell, "(exec false; echo no); echo $?", 0, "1\n", "");
dispatch_case!(wrapper_exec_pipeline, "exec echo ok | cat; echo alive", 0, "ok\nalive\n", "");
dispatch_case!(wrapper_exec_prefix, "T=before; shopt -s execfail; T=temp exec missing 2>/dev/null; echo $T", 0, "before\n", "");
dispatch_case!(wrapper_eval_blank, "eval ' '", 0, "", "");
dispatch_case!(wrapper_eval_double_dash, "eval -- echo ok", 0, "ok\n", "");
dispatch_case!(wrapper_source_params, "set -- caller; source /source child; echo $1", 0, "sourced:child\ncaller\n", "");
dispatch_case!(wrapper_source_missing, ". /no; echo $?", 0, "1\n", "bash: /no: No such file or directory\n");
dispatch_case!(wrapper_exec_query_replaces, "exec command -v true; echo no", 0, "true\n", "");
dispatch_case!(wrapper_exec_query_failure, "exec command -v missing; echo no", 1, "", "");
dispatch_case!(wrapper_exec_query_no_exit_trap, "trap 'echo no' EXIT; exec command -v missing", 1, "", "");
dispatch_case!(wrapper_exec_command_no_operand, "exec command; echo no", 0, "", "");
dispatch_case!(wrapper_exec_builtin_missing, "trap 'echo no' EXIT; exec builtin nosuch; echo no", 1, "", "bash: builtin: nosuch: not a shell builtin\n");
dispatch_case!(wrapper_exec_builtin_execfail, "shopt -s execfail; exec builtin nosuch; echo no", 1, "", "bash: builtin: nosuch: not a shell builtin\n");
dispatch_case!(wrapper_exec_builtin_unimplemented, "trap 'echo no' EXIT; exec builtin caller; echo no", 127, "", "bash: caller: command not found\n");
dispatch_case!(wrapper_builtin_dash_operand, "builtin -n; echo $?", 0, "1\n", "bash: builtin: -n: not a shell builtin\n");
dispatch_case!(wrapper_command_dash_operand, "command -; echo $?; command - echo ok", 0, "0\nok\n", "");

#[test]
fn child_script_keeps_its_invoked_name_out_of_the_variable_listings() -> Result<(), std::string::String> {
    let shell = make_shell(&[(b"/k", b"set\nenv\necho zero:$0\n")], &[], false);
    let (res, stdout, stderr) = run(shell, None, "chmod +x /k; /k");
    let named_zero = stdout.lines().any(|l| l.split_once('=').is_some_and(|(name, _)| name == "0"));
    if res.exit == 0 && !named_zero && stdout.ends_with("zero:/k\n") && stderr.is_empty() { Ok(()) }
    else { Err(std::format!("exit {:?}, stdout {stdout:?}, stderr {stderr:?}", res.exit)) }
}

#[test]
fn wrapper_depth_is_iterative() -> Result<(), std::string::String> {
    let script = "command ".repeat(10_000) + "true";
    let shell = make_shell(&[], &[], false);
    let (res, stdout, stderr) = run(shell, None, &script);
    if res.exit == 0 && stdout.is_empty() && stderr.is_empty() { Ok(()) }
    else { Err(std::format!("{:?}: {stderr}", res.exit)) }
}
