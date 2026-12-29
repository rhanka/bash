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

#[cfg(all(test, feature = "split-loader"))]
mod module_launch {
    use super::*;
    use crate::cmd::{cmd_module_mask, CommandKind, CommandSpec, NestedStdin};
    use crate::fiber::fdio::ActiveCmd;
    use crate::fiber::fdtab::OpenFile;

    fn spawn(script: &[u8]) -> Fiber {
        Fiber::spawn(make_shell(&[], &[], false), None, &Opts { script, ..Opts::default() }).unwrap()
    }

    fn wait(f: &mut Fiber, fuel: u64) -> (u64, u32) {
        for _ in 0..1000 {
            match f.run(fuel) {
                Step::Host { epoch, req: HostReq::Module(mask) } => return (epoch, mask),
                Step::OutOfFuel => {}
                _ => panic!("expected a module request"),
            }
        }
        panic!("module request did not arrive")
    }

    fn done(f: &mut Fiber, mut step: Step) -> ExecResult {
        for _ in 0..1000 {
            match step {
                Step::Done(result) => return result,
                Step::OutOfFuel => step = f.run(100),
                Step::Host { .. } => panic!("unexpected host call"),
            }
        }
        panic!("command did not finish")
    }

    fn drain(f: &mut Fiber, err: bool) -> std::vec::Vec<u8> {
        let mut bytes = std::vec::Vec::new();
        f.drain_output(err, 65536, |chunk| bytes.extend_from_slice(chunk));
        bytes
    }

    #[test]
    fn module_miss_leaves_stdin_and_command_io_untouched() {
        let mut f = spawn(b"");
        let spec = f.shell.command(b"jq").unwrap();
        let mut data = KChunks::new_in(&f.live);
        data.try_append(b"descriptor").unwrap();
        let file = OpenFile::input_in(data, false, &f.live).unwrap();
        f.fds.std[0] = FdEntry::Input(file.clone());
        file.pos.set(1);
        file.group_pos.set(2);
        f.write_stdin(b"stream", true).unwrap();
        f.start_cmd_io(ActiveCmd::Static(b"outer"));
        f.vm.io.stdout_write_err = true;
        f.vm.io.stderr_write_err = true;
        for has_lease in [false, true] {
            if has_lease {
                f.mount_stdin().unwrap();
                f.stdin.drain_front(1, |_| {});
            }
            let before = (f.work.get(), f.stdin.len(), file.pos.get(), file.group_pos.get());
            let args = KVec::new_in(&f.live);
            assert!(matches!(f.invoke_kernel_cmd(spec, args), Ok(Flow::Host(Pending::Module, HostReq::Module(1)))));
            assert_eq!((f.work.get(), f.stdin.len(), file.pos.get(), file.group_pos.get()), before);
            assert_eq!(f.vm.io.stdin_lease.is_some(), has_lease);
            assert!(f.vm.io.stdout_write_err && f.vm.io.stderr_write_err);
            assert!(matches!(&f.vm.io.active_cmd, ActiveCmd::Static(name) if *name == b"outer"));
            let args = KVec::new_in(&f.live);
            assert!(matches!(f.invoke_kernel_cmd(spec, args), Err(Fail::Protocol)));
            assert_eq!(f.vm.launch.take().unwrap().required, 1);
        }
        f.unmount_stdin();
        assert_eq!((f.stdin.len(), file.pos.get(), file.group_pos.get()), (6, 2, 2));
    }

    #[test]
    fn pilot_masks_and_eager_path() {
        assert_eq!(cmd_module_mask("echo"), 0);
        let (res, out, err) = run(make_shell(&[], &[], false), None, "echo eager");
        assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "eager\n", ""));

        let mut yq = spawn(b"yq --help");
        let (_, mask) = wait(&mut yq, 100);
        assert_eq!(mask, 3);
        yq.mark_modules_installed(1 | (1 << 31));
        yq.mark_modules_installed(0);
        assert_eq!(yq.modules_ready(), 1);
        assert!(matches!(yq.resume(yq.epoch, Outcome::Completed), Err(CallError::BadState)));
        assert_eq!(yq.vm.launch.as_ref().unwrap().required, 3);

        let mut partial = Fiber::spawn(yq.shell.clone(), None, &Opts { script: b"yq --help", ..Opts::default() }).unwrap();
        assert_eq!(partial.modules_ready(), 0);
        partial.mark_modules_installed(1);
        assert_eq!(wait(&mut partial, 100).1, 2);

        yq.mark_modules_installed(2);
        let step = yq.resume(yq.epoch, Outcome::Completed).unwrap();
        assert_eq!(done(&mut yq, step).exit, 0);
        assert!(drain(&mut yq, false).starts_with(b"yq - "));
    }

    #[test]
    fn bad_replies_and_mutators_preserve_the_parked_epoch() {
        let mut f = spawn(b"jq -n 42");
        let (epoch, mask) = wait(&mut f, 100);
        assert_eq!(mask, 1);
        let fuel = (f.fuel.get(), f.fuel_credit.get());
        assert!(matches!(f.run(fuel.0 + 100), Step::OutOfFuel));
        assert_eq!((f.fuel.get(), f.fuel_credit.get()), fuel);
        assert!(!f.host_wait.get());

        assert!(matches!(f.resume(epoch + 1, Outcome::Failed(&[])), Err(CallError::StaleEpoch)));
        assert!(matches!(f.resume(epoch, Outcome::Completed), Err(CallError::BadState)));
        assert!(matches!(f.resume(epoch, Outcome::CommandExit(0)), Err(CallError::BadState)));
        assert!(matches!(f.resume(epoch, Outcome::Failed(b"untrusted")), Err(CallError::BadState)));
        assert!(matches!(f.resume_charged(epoch, Outcome::Failed(&[]), 1), Err(CallError::BadState)));
        assert_eq!(f.read_call_input(epoch, 0, 1), Err(CallError::BadState));
        assert_eq!(f.push_call_data(epoch, Chan::Stdout, b"injected"), Err(CallError::BadState));
        assert_eq!(f.assign_variable(epoch, b"INJECTED", b"1", None), Err(CallError::BadState));
        assert_eq!(f.set_call_env(epoch, &[]), Err(CallError::BadState));
        assert_eq!(f.epoch, epoch);
        assert!(f.vm.launch.as_ref().unwrap().simple);
        assert!(f.vm.simple.is_some());
        assert!(!f.vm.frames.iter().any(|frame| matches!(frame, super::super::Frame::SimpleCmd(_))));

        f.mark_modules_installed(mask);
        let cmds = f.work.cmds.get();
        let step = f.resume(epoch, Outcome::Completed).unwrap();
        assert!(f.vm.launch.is_none() && f.vm.simple.is_none());
        assert!(f.resume(epoch, Outcome::Completed).is_err());
        assert_eq!(done(&mut f, step).exit, 0);
        assert_eq!(f.work.cmds.get(), cmds);
        assert_eq!(drain(&mut f, false).as_slice(), b"42\n");
        assert!(drain(&mut f, true).is_empty());
    }

    #[test]
    fn unavailable_is_terminal_and_keeps_committed_effects() {
        let mut f = spawn(b"echo drained; echo saved >/saved; jq -n 42 >/created || echo no; echo no");
        let (epoch, _) = wait(&mut f, 100);
        assert_eq!(drain(&mut f, false).as_slice(), b"drained\n");
        let Step::Done(res) = f.resume(epoch, Outcome::Failed(&[])).unwrap() else {
            panic!("expected terminal module failure");
        };
        assert_eq!((res.status, res.exit), (Status::Completed, 126));
        assert!(f.vm.launch.is_none() && f.vm.simple.is_none());
        assert!(drain(&mut f, false).is_empty());
        assert_eq!(drain(&mut f, true).as_slice(), b"bash: command module unavailable\n");
        let (res, out, err) = run(f.shell.clone(), None, "cat /saved /created; echo status:$?");
        assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "saved\nstatus:0\n", ""));
    }

    #[test]
    fn module_wait_rejects_conflicting_host_state() {
        for conflict in 0..5 {
            let mut f = spawn(b"");
            match conflict {
                0 => f.fetch = Some(KChunks::new_in(&f.live)),
                1 => f.body.try_append(b"unconsumed body").unwrap(),
                2 => f.call_env = Some(Env::new_in(&f.live)),
                3 => f.vm.redirect_reply = Some(Ok(())),
                _ => f.vm.io.host_write_inflight = Some((KBytes::new_in(&f.live), false)),
            }
            let args = KVec::new_in(&f.live);
            let spec = f.shell.command(b"jq").unwrap();
            let Flow::Host(pending, req) = f.invoke_kernel_cmd(spec, args).unwrap() else {
                panic!("expected a parked launch");
            };
            let Step::Done(result) = f.host(pending, req) else {
                panic!("conflicting host state must fail closed");
            };
            assert_eq!(result.exit, 1);
            assert_eq!(f.epoch, 0);
            assert_eq!(drain(&mut f, true).as_slice(), b"bash: internal module protocol error\n");
        }
    }

    #[test]
    fn accepted_reply_survives_observability_backpressure() {
        let mut f = spawn(b"jq -n 19");
        let (epoch, mask) = wait(&mut f, 100);
        f.mark_modules_installed(mask);
        for _ in 0..COVERAGE_BUF_CAP * 2 {
            f.coverage.try_push(0).unwrap();
        }
        assert!(matches!(f.resume(epoch, Outcome::Completed), Ok(Step::OutOfFuel)));
        assert!(f.vm.launch.is_some());
        assert!(matches!(f.resume(epoch, Outcome::Completed), Err(CallError::StaleEpoch)));
        assert!(drain(&mut f, false).is_empty());
        f.coverage.clear();
        let step = f.run(100);
        assert_eq!(done(&mut f, step).exit, 0);
        assert_eq!(drain(&mut f, false).as_slice(), b"19\n");
    }

    struct PollFrame;

    impl CmdFrame for PollFrame {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            ctx.fiber.write_out(Chan::Stdout, b"resumed\n")?;
            Ok(CmdPoll::Done(match outcome {
                Some(Outcome::CommandExit(code)) => code,
                _ => 0,
            }))
        }
    }

    fn probe_start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
        ctx.fiber.write_out(Chan::Stdout, b"start\n")?;
        let poll = match args[0].as_slice() {
            b"done" => return Ok(CmdPoll::Done(0)),
            b"yield" => CmdPoll::Yield,
            b"host" => CmdPoll::Host(HostReq::Clock),
            b"request" => {
                let mut argv = KVec::new_in(ctx.live_budget());
                argv.try_push(bytes_in(b"echo", ctx.live_budget())?)?;
                argv.try_push(bytes_in(b"child", ctx.live_budget())?)?;
                CmdPoll::Request { argv, stdin: NestedStdin::Empty }
            }
            b"error" => return Err(Fail::Unsupported("jq: synthetic start failure")),
            _ => panic!("unknown poll probe"),
        };
        let frame = KBox::try_new_in(PollFrame, ctx.live_budget()).map_err(|(_, err)| err)?;
        ctx.suspend(crate::cmd::dyn_frame(frame));
        Ok(poll)
    }

    static PROBE: CommandSpec = CommandSpec {
        name: "jq", kind: CommandKind::Standard, flags: &[], start: probe_start,
    };

    #[test]
    fn resumed_launch_hands_off_all_poll_kinds_and_simple_errors() {
        for (script, expected, expected_err) in [
            ("jq done; echo status:$?", "start\nstatus:0\n", ""),
            ("jq yield; echo status:$?", "start\nresumed\nstatus:0\n", ""),
            ("jq host; echo status:$?", "start\nresumed\nstatus:0\n", ""),
            ("jq request; echo status:$?", "start\nchild\nresumed\nstatus:0\n", ""),
            ("T=outer; T=inner jq error; echo status:$?:$T", "start\nstatus:1:outer\n", "bash: jq: synthetic start failure\n"),
        ] {
            let mut f = spawn(script.as_bytes());
            let (epoch, mask) = wait(&mut f, 100);
            f.vm.launch.as_mut().unwrap().spec = &PROBE;
            f.mark_modules_installed(mask);
            let step = f.resume(epoch, Outcome::Completed).unwrap();
            assert!(f.vm.launch.is_none());
            if script.starts_with("jq yield") {
                assert!(matches!(step, Step::OutOfFuel));
            }
            let step = if let Step::Host { epoch: next, req: HostReq::Clock } = step {
                assert!(next > epoch);
                assert!(matches!(f.resume(epoch, Outcome::Completed), Err(CallError::StaleEpoch)));
                f.resume(next, Outcome::Clock { wall_ms: 0, monotonic_ns: 0 }).unwrap()
            } else {
                step
            };
            assert_eq!(done(&mut f, step).exit, 0, "{script}");
            assert_eq!(drain(&mut f, false).as_slice(), expected.as_bytes(), "{script}");
            assert_eq!(drain(&mut f, true).as_slice(), expected_err.as_bytes(), "{script}");
        }
    }
}
