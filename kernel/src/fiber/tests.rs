//! Native tests of the shell VM. The test-only commands need `--features test-commands`.
use super::*;
use crate::fs::{BatchList, BatchOk, BatchResult, Code, HostKind, HostStat, Vfs};
use crate::shell::{Config, G_CUSTOM, G_HOST_FS};

const CEIL: u64 = 1 << 30;

fn shell(profile: usize, overrides: &[(&str, u64)], grants: u8, custom: &[&str]) -> KRc<Shell> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile, overrides, grants, custom_commands: custom, env: &[(b"A", b"1", true)], cwd: Some(b"/x"), ..Config::default() };
    let s = Shell::create(vfs, &cfg, CEIL).unwrap();
    KRc::try_new_in(s, &meta).ok().unwrap()
}

fn fib(sh: &KRc<Shell>, script: &str) -> Fiber {
    Fiber::spawn(sh.clone(), None, &Opts { script: script.as_bytes(), overflow: None, env: &[], replace_env: false, cwd: None, bypass_custom: None, ..Opts::default() }).unwrap()
}

fn run_done(f: &mut Fiber) -> ExecResult {
    loop {
        match f.run(100_000) {
            Step::Done(r) => return r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("host call"),
        }
    }
}

#[test]
fn finishing_replaces_a_shared_result_environment() {
    let sh = shell(1, &[], 0, &[]);
    let mut f = fib(&sh, "A=after");
    let original = f.result.env.clone();
    let result = run_done(&mut f);
    assert!(original.get(b"A").is_none());
    assert_eq!(result.env.get(b"A").unwrap().value.as_slice(), b"after");
}

#[test]
fn relative_fiber_cwd_is_anchored_even_without_env() {
    let sh = shell(1, &[], 0, &[]);
    let mut f = Fiber::spawn(
        sh,
        None,
        &Opts { cwd: Some(b"./sub"), script: b"echo $PWD", ..Opts::default() },
    ).unwrap();
    let result = run_done(&mut f);
    assert_eq!(result.env.get(b"PWD").unwrap().value.as_slice(), b"/x/./sub");
    assert_eq!(drain(&mut f, false), "/x/./sub\n");
}

#[test]
fn one_fuel_unit_resumes_echo_with_partial_output() {
    let sh = shell(1, &[], 0, &[]);
    let text = "a".repeat(24 * 1024);
    let script = std::format!("echo -e '{text}\\nend'");
    let mut f = fib(&sh, &script);
    let mut out = std::string::String::new();
    let mut yielded_output = false;
    for _ in 0..100 {
        let step = f.run(1);
        let chunk = drain(&mut f, false);
        if let Step::Done(r) = step {
            assert_eq!(r.exit, 0);
            assert!(yielded_output);
            out.push_str(&chunk);
            assert_eq!(out, std::format!("{text}\nend\n"));
            return;
        }
        assert!(matches!(step, Step::OutOfFuel));
        yielded_output |= !chunk.is_empty();
        out.push_str(&chunk);
    }
    panic!("echo did not finish");
}

#[test]
fn echo_e_escape_bytes_are_raw_except_the_sentinel_pattern() -> Result<(), &'static str> {
    // Escape bytes reach the output unchanged (a valid UTF-8 pair stays the raw pair, read back
    // as one scalar); only the sentinel-pattern triple is borne as three Latin-1 scalars, so it
    // cannot be mistaken for a generated lone-surrogate half.
    let sh = shell(1, &[], 0, &[]);
    let mut f = fib(&sh, "echo -e '\\xf5\\x98\\x81'; echo -e '\\xc3\\xa9'");
    let result = run_done(&mut f);
    if result.exit != 0 || drain(&mut f, false) != "\u{00f5}\u{0098}\u{0081}\n\u{00e9}\n" {
        return Err("echo -e escape bytes were not borne raw except for the sentinel pattern");
    }
    Ok(())
}

#[test]
fn path_lookup_resumes_inside_one_stage() {
    let sh = shell(1, &[], 0, &[]);
    let path = "missing:".repeat(1024) + "/bin";
    let mut f = Fiber::spawn(
        sh,
        None,
        &Opts {
            script: b"echo resolved",
            env: &[(b"PATH", path.as_bytes(), true)],
            ..Opts::default()
        },
    ).unwrap();
    assert!(matches!(f.run(1), Step::OutOfFuel));
    assert!(drain(&mut f, false).is_empty());
    assert_eq!(run_done(&mut f).exit, 0);
    assert_eq!(drain(&mut f, false), "resolved\n");
}

#[test]
fn shared_prefix_lookup_pays_before_expanding_the_value() {
    let sh = shell(1, &[], 0, &[]);
    let prefix = "a".repeat(8192);
    let name = prefix.clone() + "b";
    let other = prefix + "a";
    let script = std::format!("echo \"${name}\"");
    let mut f = Fiber::spawn(sh, None, &Opts {
        script: script.as_bytes(),
        env: &[(other.as_bytes(), b"wrong", true), (name.as_bytes(), b"found", true)],
        ..Opts::default()
    }).unwrap();
    assert!(matches!(f.run(1), Step::OutOfFuel));
    assert!(drain(&mut f, false).is_empty());
    assert_eq!(run_done(&mut f).exit, 0);
    assert_eq!(drain(&mut f, false), "found\n");
}

#[test]
fn a_relative_explicit_path_pays_for_cwd_before_resolving() {
    let sh = shell(1, &[], 0, &[]);
    let cwd = "/".to_owned() + &"sub/".repeat(16_384);
    let mut f = Fiber::spawn(sh, None, &Opts {
        script: b"./missing",
        cwd: Some(cwd.as_bytes()),
        ..Opts::default()
    }).unwrap();
    assert!(matches!(f.run(1), Step::OutOfFuel));
    assert!(drain(&mut f, true).is_empty());
    assert_eq!(run_done(&mut f).exit, 127);
    assert_eq!(drain(&mut f, true), "bash: ./missing: No such file or directory\n");
}

#[test]
fn pipeline_snapshot_yields_and_keeps_stage_assignments_isolated() {
    let sh = shell(1, &[("maxCommandCount", 3)], 0, &[]);
    let names: std::vec::Vec<_> = (0..64).map(|i| std::format!("VAR{i}")).collect();
    let env: std::vec::Vec<_> = names
        .iter()
        .map(|n| (n.as_bytes(), b"value".as_slice(), true))
        .collect();
    let mut f = Fiber::spawn(
        sh,
        None,
        &Opts {
            script: b"A=inner | echo \"$A\"; echo \"$A\"",
            env: &env,
            ..Opts::default()
        },
    )
    .unwrap();
    assert!(matches!(f.run(2), Step::OutOfFuel));
    assert!(drain(&mut f, false).is_empty());
    let result = run_done(&mut f);
    assert_eq!(result.exit, 0);
    assert_eq!(result.env.get(b"VAR63").unwrap().value.as_slice(), b"value");
    assert_eq!(drain(&mut f, false), "1\n1\n");
}

#[test]
fn a_long_function_definition_spends_multiple_fuel_units() {
    let sh = shell(1, &[("maxCommandCount", 1)], 0, &[]);
    let name = "f".repeat(64 * 1024);
    let script = std::format!("{name}() {{ echo unused; }}");
    let mut f = fib(&sh, &script);
    assert!(matches!(f.run(1), Step::OutOfFuel));
    assert_eq!(run_done(&mut f).exit, 0);
}

fn drain(f: &mut Fiber, err: bool) -> std::string::String {
    let mut out = std::vec::Vec::new();
    loop {
        let c = if err { f.stderr_chunk(1 << 20) } else { f.stdout_chunk(1 << 20) };
        if c.is_empty() {
            break;
        }
        out.extend_from_slice(c);
        let n = c.len();
        if err { f.stderr_consume(n) } else { f.stdout_consume(n) }
    }
    std::string::String::from_utf8(out).unwrap()
}

#[test]
fn empty_and_unknown() {
    let sh = shell(1, &[], 0, &[]);
    let mut f = fib(&sh, "  \n\t\n");
    let r = run_done(&mut f);
    assert_eq!((r.exit, r.status), (0, Status::Completed));
    assert_eq!(drain(&mut f, false) + &drain(&mut f, true), "");
    let mut f = fib(&sh, "nosuch arg");
    let r = run_done(&mut f);
    assert_eq!(r.exit, 127);
    assert_eq!(drain(&mut f, true), "bash: nosuch: command not found\n");
    assert_eq!(r.env.get(b"?").unwrap().value.as_slice(), b"127");
    assert_eq!(r.env.get(b"A").unwrap().value.as_slice(), b"1");
}

#[test]
fn source_size_checks() {
    let sh = shell(1, &[("maxSourceBytes", 100)], 0, &[]);
    let mut f = fib(&sh, &"x".repeat(205));
    let r = run_done(&mut f);
    assert_eq!((r.exit, r.status), (126, Status::LimitExceeded));
    assert_eq!(drain(&mut f, true), "bash: script input size limit exceeded (100 bytes)\n");
    let sh = shell(1, &[], 0, &[]);
    let mut f = fib(&sh, &" ".repeat(1_000_006));
    let r = run_done(&mut f);
    assert_eq!(r.exit, 0);
    assert_eq!(drain(&mut f, true), "");
    let mut f = Fiber::spawn(sh.clone(), None, &Opts { script: b"", overflow: Some((1_048_577, 3_145_729)), env: &[], replace_env: false, cwd: None, bypass_custom: None, ..Opts::default() }).unwrap();
    assert_eq!(run_done(&mut f).exit, 2);
}

#[test]
fn custom_command_epochs() {
    let sh = shell(1, &[], G_CUSTOM, &["foo"]);
    let mut f = fib(&sh, "foo a b\nnosuch");
    let Step::Host { epoch, req } = f.run(10) else { panic!() };
    assert_eq!(epoch, 1);
    assert!(matches!(req, HostReq::Custom { .. }));
    assert_eq!(f.resume(9, Outcome::CommandExit(0)).err(), Some(CallError::StaleEpoch));
    assert_eq!(f.read_call_input(2, 0, 10).err(), Some(CallError::StaleEpoch));
    f.push_call_data(1, Chan::Stdout, b"hi").unwrap();
    let Step::Done(r) = f.resume(1, Outcome::CommandExit(3)).unwrap() else { panic!() };
    assert_eq!(r.exit, 127);
    assert_eq!(drain(&mut f, false), "hi");
    // After the end every stateful call is bad-state.
    assert_eq!(f.resume(1, Outcome::CommandExit(0)).err(), Some(CallError::BadState));
}

#[test]
fn cancel_ends_and_keeps_buffers() {
    let sh = shell(1, &[], G_CUSTOM, &["foo"]);
    let mut f = fib(&sh, "foo");
    let Step::Host { epoch, .. } = f.run(10) else { panic!() };
    f.push_call_data(epoch, Chan::Stdout, b"kept").unwrap();
    let r = f.cancel(CancelReason::Aborted);
    assert_eq!((r.exit, r.status), (124, Status::Aborted));
    assert_eq!(f.resume(epoch, Outcome::CommandExit(0)).err(), Some(CallError::BadState));
    assert_eq!(drain(&mut f, false), "kept");
    assert_eq!(drain(&mut f, true), "bash: execution aborted\n");
    assert!(matches!(f.run(1), Step::Done(_)));
}

#[test]
fn stdin_beyond_the_input_limit() {
    let sh = shell(1, &[("maxInputBytes", 10)], 0, &[]);
    let mut f = fib(&sh, "nosuch");
    f.write_stdin(&[0u8; 8], false).unwrap();
    f.write_stdin(&[0u8; 8], true).unwrap();
    let r = run_done(&mut f);
    assert_eq!((r.exit, r.status), (126, Status::LimitExceeded));
    assert_eq!(r.limit_name.as_ref().unwrap().as_str(), "maxInputBytes");
}

#[cfg(feature = "test-commands")]
mod commands {
    use super::*;

    #[test]
    fn output_cap_and_fill() {
        let sh = shell(1, &[("maxOutputSize", 10)], 0, &[]);
        let mut f = fib(&sh, "__out 8\n__err 2");
        let r = run_done(&mut f);
        assert_eq!(r.exit, 0);
        assert_eq!((drain(&mut f, false), drain(&mut f, true)), ("aaaaaaaa".into(), "aa".into()));
        let mut f = fib(&sh, "__out 16");
        let r = run_done(&mut f);
        assert_eq!((r.exit, r.status), (126, Status::LimitExceeded));
        assert_eq!(r.limit_name.as_ref().unwrap().as_str(), "maxOutputSize");
        assert_eq!(drain(&mut f, true), "bash: pipeline: total output size exceeded (>10 bytes), increase executionLimits.maxOutputSize\n");
    }

    #[test]
    fn alloc_beyond_live_budget_then_usable() {
        let sh = shell(1, &[("maxLiveBytes", 10000)], 0, &[]);
        let mut f = fib(&sh, "__alloc 20000");
        let r = run_done(&mut f);
        assert_eq!(r.exit, 126);
        assert_eq!(r.limit_name.as_ref().unwrap().as_str(), "maxLiveBytes");
        assert_eq!(drain(&mut f, true), "bash: execution: live byte limit exceeded (10000 bytes)\n");
        let mut g = fib(&sh, "__alloc 4000\n__out 3");
        assert_eq!(run_done(&mut g).exit, 0);
        
    }

    #[test]
    fn nested_budget_charges_the_parent() {
        let sh = shell(1, &[("maxLiveBytes", 10000)], 0, &[]);
        let mut p = fib(&sh, "__alloc 6000\n__spin");
        assert!(matches!(p.run(10), Step::OutOfFuel));
        let mut c = Fiber::spawn(sh.clone(), Some(&p), &Opts { script: b"__alloc 6000", overflow: None, env: &[], replace_env: false, cwd: None, bypass_custom: None, ..Opts::default() }).unwrap();
        let r = run_done(&mut c);
        assert_eq!(r.exit, 126);
        assert_eq!(r.limit_name.as_ref().unwrap().as_str(), "maxLiveBytes");
    }

    #[test]
    fn spin_runs_out_of_fuel_until_cancelled() {
        let sh = shell(1, &[], 0, &[]);
        let mut f = fib(&sh, "__out 2\n__spin\n__out 3");
        for _ in 0..5 {
            assert!(matches!(f.run(100), Step::OutOfFuel));
        }
        let r = f.cancel(CancelReason::Deadline);
        assert_eq!((r.exit, r.status), (124, Status::Deadline));
        assert_eq!(drain(&mut f, false), "aa");
    }

    #[test]
    fn fuel_slices_resume_where_they_stopped() {
        let sh = shell(1, &[], 0, &[]);
        let mut f = fib(&sh, "__out 1\n__out 1\n__out 1\n__exit 7");
        assert!(matches!(f.run(2), Step::OutOfFuel));
        assert_eq!(drain(&mut f, false), "aa");
        let Step::Done(r) = f.run(100) else { panic!() };
        assert_eq!(r.exit, 7);
        assert_eq!(drain(&mut f, false), "a");
    }

    #[test]
    fn exit_ends_the_script() {
        let sh = shell(1, &[], 0, &[]);
        let mut f = fib(&sh, "__exit 7; echo after");
        let r = run_done(&mut f);
        assert_eq!((r.exit, r.status), (7, Status::Completed));
        assert_eq!(drain(&mut f, false), "");
        let mut f = fib(&sh, "if true; then __exit 5; fi; __out 1");
        let r = run_done(&mut f);
        assert_eq!((r.exit, r.status), (5, Status::Completed));
        assert_eq!(drain(&mut f, false), "");
    }

    #[test]
    fn default_deny_and_virtual_behaviour() {
        let sh = shell(1, &[], 0, &[]);
        for cmd in ["__hostfs 1 /x", "__lazy /x", "__fetch http://x"] {
            let mut f = fib(&sh, cmd);
            let r = run_done(&mut f);
            assert_eq!(r.exit, 126, "{cmd}");
            assert_eq!(drain(&mut f, true), "denied\n");
        }
        let mut f = fib(&sh, "__sleep 5000\n__clock");
        assert_eq!(run_done(&mut f).exit, 0);
        assert_eq!(drain(&mut f, false), "5000\n");
        let mut entropy = fib(&sh, "__entropy 16");
        let r = run_done(&mut entropy);
        assert_eq!(r.exit, 0);
        assert!(r.stdout_bytes);
        assert_eq!(entropy.stdout_chunk(16), &[0xad, 0x4d, 0xf3, 0x0b, 0xae, 0x77, 0x1b, 0xdc, 0x76, 0x60, 0x6e, 0x02, 0xb9, 0xee, 0xf0, 0x64]);
    }

    #[test]
    fn granted_host_calls_are_issued() {
        struct StatReply;
        impl<'a> BatchList<'a, BatchResult<'a>> for StatReply {
            fn len(&self) -> usize { 1 }
            fn at(&'a self, index: usize) -> Option<BatchResult<'a>> {
                (index == 0).then_some(Ok(crate::fs::BatchOk::None))
            }
        }
        let sh = shell(1, &[], crate::shell::G_HOST_FS | crate::shell::G_REAL_CLOCK, &[]);
        let mut f = fib(&sh, "__hostfs 4 /p\n__clock");
        let Step::Host { epoch, req } = f.run(100) else { panic!() };
        assert!(matches!(req, HostReq::FsBatch { mount_id: 4, ops } if matches!(&ops[..], [BatchOp::Stat(p)] if p.as_slice() == b"/p")));
        let Step::Host { epoch: e2, .. } = f.resume(epoch, Outcome::Fs(&StatReply)).unwrap() else { panic!() };
        assert_eq!(e2, 2);
        let Step::Done(_) = f.resume(e2, Outcome::Clock { wall_ms: 42, monotonic_ns: 0 }).unwrap() else { panic!() };
        assert_eq!(drain(&mut f, false), "ok\n42\n");
    }

    #[test]
    fn stdin_env_and_files() {
        let sh = shell(1, &[], 0, &[]);
        let mut f = fib(&sh, "__stdin\n__setenv B 2\n__write /f hello\n__cat /f\n__cat /nope");
        f.write_stdin(b"in", true).unwrap();
        let r = run_done(&mut f);
        assert_eq!(r.exit, 1);
        assert_eq!(drain(&mut f, false), "inhello");
        assert_eq!(drain(&mut f, true), "cat: /nope: No such file or directory\n");
        assert_eq!(r.env.get(b"B").unwrap().value.as_slice(), b"2");
        assert!(sh.env.get(b"B").is_none(), "the shell's environment is untouched");
    }

    #[test]
    fn chained_reads_park_on_empty_fuel_and_resume() {
        let sh = mounted(b"/");
        let mut f = fib(&sh, "__cat /big");
        let (epoch, req) = run_until_test(&mut f);
        assert!(matches!(req, HostReq::FsBatch { .. }));
        // A full 1 MiB chunk wants to chain: with no fuel left the fiber parks
        // instead of chaining at fuel zero.
        f.fuel.set(0);
        f.fuel_credit.set(0);
        let full = FsStub { stat: None, data: std::vec![0u8; 1 << 20], err: None };
        assert!(matches!(f.resume(epoch, Outcome::Fs(&full)).unwrap(), Step::OutOfFuel));
        // The next slice re-emits the parked chain for offset 1 MiB.
        let Step::Host { epoch: chained, req } = f.run(100) else { panic!("expected the parked chain") };
        match req {
            HostReq::FsBatch { mount_id, ops } => {
                assert_eq!(mount_id, 1);
                match &ops[..] {
                    [BatchOp::ReadFile { offset, len, .. }] => assert_eq!((*offset, *len), (1 << 20, 1 << 20)),
                    _ => panic!("expected a chained read"),
                }
            }
            _ => panic!("expected an fs-batch host call"),
        }
        let tail = FsStub { stat: None, data: std::vec![b'x'; 17], err: None };
        let Step::Done(r) = f.resume(chained, Outcome::Fs(&tail)).unwrap() else { panic!() };
        assert_eq!(r.exit, 0);
        assert_eq!(drain(&mut f, false).len(), (1 << 20) + 17);
    }
}

// A single-op `Fs` answer for resolve tests: a stat, a read, or an error.
struct FsStub {
    stat: Option<(bool, u32)>,
    data: std::vec::Vec<u8>,
    err: Option<Code>,
}

impl<'a> BatchList<'a, BatchResult<'a>> for FsStub {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, index: usize) -> Option<BatchResult<'a>> {
        if index != 0 {
            return None;
        }
        if let Some(code) = self.err {
            return Some(Err((code, b"/probe")));
        }
        if !self.data.is_empty() {
            return Some(Ok(BatchOk::Data(&self.data)));
        }
        match self.stat {
            Some((true, mode)) => Some(Ok(BatchOk::Info(HostStat {
                kind: HostKind::File, size: 0, mode, mtime_ms: 0, dev: 0, ino: 7,
            }))),
            Some((false, mode)) => Some(Ok(BatchOk::Info(HostStat {
                kind: HostKind::Directory, size: 0, mode, mtime_ms: 0, dev: 0, ino: 8,
            }))),
            None => Some(Err((Code::NotFound, b"/probe"))),
        }
    }
}

fn file_stub(mode: u32) -> FsStub {
    FsStub { stat: Some((true, mode)), data: std::vec::Vec::new(), err: None }
}

fn dir_stub() -> FsStub {
    FsStub { stat: Some((false, 0o755)), data: std::vec::Vec::new(), err: None }
}

fn mounted(at: &[u8]) -> KRc<Shell> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = Vfs::create(1 << 20, LimitId(30)).unwrap();
    vfs.mount_host(at, 1).unwrap();
    let vfs = KRc::try_new_in(vfs, &meta).ok().unwrap();
    let cfg = Config {
        profile: 1, overrides: &[], grants: G_HOST_FS, custom_commands: &[],
        env: &[], cwd: Some(b"/"), ..Config::default()
    };
    let sh = Shell::create(vfs, &cfg, CEIL).unwrap();
    KRc::try_new_in(sh, &meta).ok().unwrap()
}

fn stat_path(req: &HostReq) -> std::vec::Vec<u8> {
    match req {
        HostReq::FsBatch { mount_id, ops } => {
            assert_eq!(*mount_id, 1);
            match &ops[..] {
                [BatchOp::Stat(p)] => p.as_slice().to_vec(),
                other => panic!("expected one stat op, got {}", other.len()),
            }
        }
        _ => panic!("expected an fs-batch host call"),
    }
}

fn drive_resolve(f: &mut Fiber, path: &[u8], stub: &FsStub) -> Step {
    let Step::Host { epoch, req } = f.run(100_000) else { panic!("expected a host stat call") };
    assert_eq!(stat_path(&req), path);
    f.resume(epoch, Outcome::Fs(stub)).unwrap()
}

/// Drives `f` until it emits a non-resolve host call, answering command-path
/// probes as missing (bare `__` test commands resolve like any other name).
#[cfg(feature = "test-commands")]
fn run_until_test(f: &mut Fiber) -> (u64, HostReq) {
    let missing = FsStub { stat: None, data: std::vec::Vec::new(), err: None };
    let mut step = f.run(100_000);
    loop {
        match step {
            Step::Host { epoch, req } if f.resolve_want.is_some() => {
                step = f.resume(epoch, Outcome::Fs(&missing)).unwrap();
            }
            Step::Host { epoch, req } => return (epoch, req),
            Step::OutOfFuel => step = f.run(100_000),
            Step::Done(r) => panic!("finished early with {}", r.exit),
        }
    }
}

#[test]
fn explicit_host_path_resolves_through_a_stat_batch() {
    let sh = mounted(b"/");
    // The stub exists on the host mount: dispatch it instead of failing 127.
    let mut f = fib(&sh, "/bin/echo hi");
    let Step::Done(r) = drive_resolve(&mut f, b"/bin/echo", &file_stub(0o644)) else { panic!() };
    assert_eq!(r.exit, 0);
    assert_eq!(drain(&mut f, false), "hi\n");
    // A host directory is not executable: 126, like the kernel map.
    let mut f = fib(&sh, "/bin");
    let Step::Done(r) = drive_resolve(&mut f, b"/bin", &dir_stub()) else { panic!() };
    assert_eq!(r.exit, 126);
    // An unreadable host path reads as missing: 127.
    let mut f = fib(&sh, "/bin/echo");
    let Step::Done(r) = drive_resolve(&mut f, b"/bin/echo", &FsStub { stat: None, data: std::vec::Vec::new(), err: None }) else { panic!() };
    assert_eq!(r.exit, 127);
    assert_eq!(drain(&mut f, true), "bash: /bin/echo: No such file or directory\n");
}

#[test]
fn path_search_and_usrbin_fallback_read_the_host_mount() {
    // A `PATH` hit on the mount dispatches without touching the fallback.
    // Each case uses a fresh shell: the path table is per shell, and a recorded
    // hit would answer before `/usr/bin` is consulted.
    let sh = mounted(b"/");
    let mut f = fib(&sh, "echo hi");
    let Step::Done(r) = drive_resolve(&mut f, b"/usr/bin/echo", &file_stub(0o644)) else { panic!() };
    assert_eq!(r.exit, 0);
    assert_eq!(drain(&mut f, false), "hi\n");
    // With `PATH=''` and a host `/usr/bin`, the registry fallback must not fire.
    let sh = mounted(b"/");
    let mut f = fib(&sh, "PATH='' echo hi");
    let Step::Host { epoch, req } = f.run(100_000) else { panic!() };
    assert_eq!(stat_path(&req), b"/usr/bin");
    let Step::Done(r) = f.resume(epoch, Outcome::Fs(&dir_stub())).unwrap() else { panic!() };
    assert_eq!(r.exit, 127);
    // Without a host `/usr/bin`, the fallback still runs host-less commands.
    let sh = mounted(b"/");
    let mut f = fib(&sh, "PATH='' echo hi");
    let Step::Done(r) = drive_resolve(&mut f, b"/usr/bin", &FsStub { stat: None, data: std::vec::Vec::new(), err: None }) else { panic!() };
    assert_eq!(r.exit, 0);
    assert_eq!(drain(&mut f, false), "hi\n");
}

#[test]
fn host_fs_batch_charges_fuel_per_op() {
    let sh = shell(1, &[], G_HOST_FS, &[]);
    let f = fib(&sh, "true");
    f.fuel.set(1000);
    f.fuel_credit.set(0);
    let mut ops = KVec::new_in(&f.scratch);
    for _ in 0..10 {
        ops.try_push(BatchOp::Stat(bytes_in(b"/x", &f.scratch).unwrap())).unwrap();
    }
    f.host_fs_batch(1, ops).unwrap();
    assert!(f.fuel.get() < 1000, "ten ops must spend fuel");
}

struct StatReply(Option<HostStat>);
impl<'a> BatchList<'a, BatchResult<'a>> for StatReply {
    fn len(&self) -> usize { 1 }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
        if i != 0 { return None; }
        Some(match &self.0 {
            Some(s) => Ok(BatchOk::Info(HostStat { kind: match s.kind { HostKind::File => HostKind::File, HostKind::Directory => HostKind::Directory, HostKind::Symlink => HostKind::Symlink }, ..*s })),
            None => Err((Code::NotFound, b"/probe")),
        })
    }
}

fn seeded_vfs_shell() -> KRc<Shell> {
    use crate::fs::Op;
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let v = Vfs::create(1 << 20, LimitId(30)).unwrap();
    v.op(Op::Mkdir { path: b"/d", recursive: true, mode: None }).unwrap();
    v.op(Op::WriteFile { path: b"/f", data: b"hi", offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    v.op(Op::WriteFile { path: b"/e", data: b"", offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    v.op(Op::WriteFile { path: b"/x", data: b"#!", offset: None, truncate: true, mode: Some(0o755), mtime_ms: None }).unwrap();
    v.op(Op::WriteFile { path: b"/z", data: b"no", offset: None, truncate: true, mode: Some(0o000), mtime_ms: None }).unwrap();
    v.op(Op::Symlink { source: b"/f", target: b"/l" }).unwrap();
    v.op(Op::Symlink { source: b"/missing", target: b"/b" }).unwrap();
    let vfs = KRc::try_new_in(v, &meta).ok().unwrap();
    let cfg = Config { profile: 0, cwd: Some(b"/"), ..Config::default() };
    KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap()
}

fn run_vfs(sh: &KRc<Shell>, script: &str) -> (i32, std::string::String, std::string::String) {
    let mut f = fib(sh, script);
    let r = run_done(&mut f);
    (r.exit, drain(&mut f, false), drain(&mut f, true))
}

#[test]
fn vfs_file_predicates_agree_across_test_bracket_and_conditional() {
    let sh = seeded_vfs_shell();
    // Order: /d (dir 755), /f (file 644 len 2), /e (empty 644), /x (exec 755), /z (000), /l (->/f), /b (dangling), /missing.
    let cases = [
        ("-d", [0, 1, 1, 1, 1, 1, 1, 1]),
        ("-e", [0, 0, 0, 0, 0, 0, 1, 1]),
        ("-a", [0, 0, 0, 0, 0, 0, 1, 1]),
        ("-f", [1, 0, 0, 0, 0, 0, 1, 1]),
        ("-r", [0, 0, 0, 0, 1, 0, 1, 1]),
        ("-w", [0, 0, 0, 0, 1, 0, 1, 1]),
        ("-x", [0, 1, 1, 0, 1, 1, 1, 1]),
        ("-s", [1, 0, 1, 0, 0, 0, 1, 1]),
        ("-L", [1, 1, 1, 1, 1, 0, 0, 1]),
        ("-h", [1, 1, 1, 1, 1, 0, 0, 1]),
    ];
    for (op, want) in cases {
        let script = std::format!(
            "for p in /d /f /e /x /z /l /b /missing; do test {op} $p; echo -n \"$? \"; \
             [ {op} $p ]; echo -n \"$? \"; [[ {op} $p ]]; echo $?; done"
        );
        let (exit, out, err) = run_vfs(&sh, &script);
        assert_eq!((exit, err.as_str()), (0, ""), "{op}");
        let expected: std::string::String = want.iter().map(|w| std::format!("{w} {w} {w}\n")).collect();
        assert_eq!(out, expected, "{op}");
    }
    // Empty unary paths are false across the predicate forms.
    let (exit, out, err) = run_vfs(&sh,
        "[ -d \"\" ]; echo $?; [[ -d \"\" ]]; echo $?; \
         [ ! -d /missing -a -f /f ]; echo $?; [ \\( -d /missing -o -f /f \\) -a -x /x ]; echo $?; \
         [[ -d \"$(echo /d)\" && abc =~ ^a.c$ ]]; echo $?; \
         test -Q /; echo $?; [ -z a -a ]; echo $?; [[ 2 -lt 10 ]]; echo $?"
    );
    assert_eq!((exit, err.as_str()), (0, ""));
    assert_eq!(out, "1\n1\n0\n0\n0\n1\n1\n0\n");
}

#[test]
fn host_mount_predicates_suspend_and_resume_across_all_three_forms() {
    let sh = mounted(b"/");
    let entries = |path: &[u8], lstat: bool| -> Option<HostStat> {
        match (path, lstat) {
            (b"/d", _) => Some(HostStat { kind: HostKind::Directory, size: 0, mode: 0o755, mtime_ms: 0, dev: 0, ino: 1 }),
            (b"/f", _) => Some(HostStat { kind: HostKind::File, size: 5, mode: 0o644, mtime_ms: 0, dev: 0, ino: 2 }),
            (b"/x", _) => Some(HostStat { kind: HostKind::File, size: 2, mode: 0o755, mtime_ms: 0, dev: 0, ino: 3 }),
            (b"/l", true) => Some(HostStat { kind: HostKind::Symlink, size: 2, mode: 0o777, mtime_ms: 0, dev: 0, ino: 4 }),
            (b"/l", false) => Some(HostStat { kind: HostKind::File, size: 5, mode: 0o644, mtime_ms: 0, dev: 0, ino: 2 }),
            _ => None,
        }
    };
    let run_host = |script: &str| -> (i32, usize) {
        let mut f = fib(&sh, script);
        let mut calls = 0usize;
        let mut step = f.run(100_000);
        loop {
            match step {
                Step::Done(r) => return (r.exit, calls),
                Step::OutOfFuel => step = f.run(100_000),
                Step::Host { epoch, req } => {
                    calls += 1;
                    let (path, lstat) = match &req {
                        HostReq::FsBatch { ops, .. } => match &ops[..] {
                            [BatchOp::Stat(p)] => (p.as_slice(), false),
                            [BatchOp::Lstat(p)] => (p.as_slice(), true),
                            _ => panic!("expected stat/lstat"),
                        },
                        _ => panic!("expected fs-batch"),
                    };
                    step = f.resume(epoch, Outcome::Fs(&StatReply(entries(path, lstat)))).unwrap();
                }
            }
        }
    };
    for (op, path, want) in [
        ("-d", "/d", 0), ("-d", "/f", 1), ("-d", "/missing", 1),
        ("-e", "/d", 0), ("-e", "/missing", 1), ("-f", "/f", 0), ("-f", "/d", 1),
        ("-r", "/f", 0), ("-w", "/f", 0), ("-x", "/f", 1), ("-x", "/x", 0),
        ("-s", "/f", 0), ("-s", "/d", 1), ("-L", "/l", 0), ("-h", "/l", 0), ("-L", "/f", 1),
    ] {
        for form in [std::format!("test {op} {path}"), std::format!("[ {op} {path} ]"), std::format!("[[ {op} {path} ]]")] {
            let (code, calls) = run_host(&form);
            assert_eq!((code, calls), (want, 1), "{form}");
        }
    }
    // Multi-probe and short-circuiting over a host mount.
    assert_eq!(run_host("[ -d /d -a -f /f ]"), (0, 2));
    assert_eq!(run_host("[[ -d /d && -f /f ]]"), (0, 2));
    assert_eq!(run_host("[ -d /missing -a -f /f ]"), (1, 1));
    assert_eq!(run_host("[[ -d /missing && -f /f ]]"), (1, 1));
    // NUL bytes in paths fail closed without calling the host.
    assert_eq!(run_host("test -d $'/d\\x00x'"), (1, 0));
    assert_eq!(run_host("[ -d $'/d\\x00x' ]"), (1, 0));
    assert_eq!(run_host("[[ -d $'/d\\x00x' ]]"), (1, 0));
}

#[test]
fn conditional_globs_regex_escapes_arith_and_test_operands() {
    let sh = seeded_vfs_shell();
    // NUL paths fail closed on VFS too.
    let (exit, out, err) = run_vfs(&sh,
        "test -d $'/d\\x00x'; echo $?; [ -e $'/f\\x00x' ]; echo $?; [[ -f $'/f\\x00x' ]]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "1\n1\n1\n"));

    // [[ == ]], [[ = ]], [[ != ]]: pattern matching, quote escaping, and extglob.
    let (exit, out, err) = run_vfs(&sh,
        "[[ hello == h* ]]; echo $?; [[ hello = h* ]]; echo $?; \
         [[ hello != h* ]]; echo $?; [[ world != h* ]]; echo $?; \
         [[ hello == 'h*' ]]; echo $?; [[ 'h*' == 'h*' ]]; echo $?; \
         [[ hello == \"h*\" ]]; echo $?; [[ hello == h\\* ]]; echo $?; \
         [[ a == !(b) ]]; echo $?; [[ b == !(b) ]]; echo $?; \
         [[ a == '!(b)' ]]; echo $?; [[ aaab == +(a)b ]]; echo $?; \
         p='h*'; [[ hello == $p ]]; echo $?; [[ hello == \"$p\" ]]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "0\n0\n1\n0\n1\n0\n1\n1\n0\n1\n1\n0\n0\n1\n"));

    // [[ =~ ]]: backslash escapes preserved, fully-quoted RHS is literal (L5-2 §5.7.2),
    // unsupported backreference regex exits 2 with stderr.
    let (exit, out, err) = run_vfs(&sh,
        "[[ axb =~ a\\.b ]]; echo $?; [[ a.b =~ a\\.b ]]; echo $?; \
         [[ 'a(b' =~ a\\(b ]]; echo $?; [[ 'a b' =~ a\\ b ]]; echo $?; \
         [[ abc =~ \"(\" ]]; echo $?; [[ 'a(b' =~ \"(\" ]]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "1\n0\n0\n0\n1\n0\n"));
    let (exit, _, err) = run_vfs(&sh, "br='^(a)b\\1$'; [[ aba =~ $br ]]");
    assert_eq!(exit, 2);
    assert!(!err.is_empty());

    // [[ ]] integer ops evaluate arithmetic expressions; [ keeps plain integers.
    let (exit, out, err) = run_vfs(&sh,
        "x=5; [[ x -eq 5 ]]; echo $?; [[ 1+1 -eq 2 ]]; echo $?; \
         [[ x*2 -ne 9 && x-1 -lt 5 && x -le 5 && x+1 -gt 5 && x -ge 5 ]]; echo $?; \
         [[ 1+1 -gt 5 ]]; echo $?; [ 1+1 -eq 2 ]; echo $?; [ x -eq 5 ]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "0\n0\n0\n1\n1\n1\n"));

    // [ / test: POSIX 1..4 arg rules, precedence (! > -a > -o), and -a/-o as operands.
    let (exit, out, err) = run_vfs(&sh,
        "[ -z -a -o -n x ]; echo $?; [ a = -a -a b = b ]; echo $?; \
         [ -n x -a -z -o -a -n y ]; echo $?; [ -a = -a -a b = b ]; echo $?; \
         [ -a /d -a -f /f ]; echo $?; [ -n -a -a -n -o ]; echo $?; \
         [ ! a = b ]; echo $?; [ ! '' -o x ]; echo $?; [ \\( -z -a \\) ]; echo $?; \
         [ -n x -o -z y -a '' ]; echo $?; [ ! -n x -o -n y ]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "0\n1\n1\n0\n0\n0\n0\n1\n1\n0\n0\n"));
}

#[test]
fn conditional_regex_charges_work_budget() {
    let hay = "a".repeat(64_000);
    // Cheap mismatch fits in 200 units, proving expansion alone does not trip the cap.
    let sh_cheap = shell(1, &[("maxWorkUnits", 200)], 0, &[]);
    let mut f = Fiber::spawn(
        sh_cheap,
        None,
        &Opts { script: b"[[ $HAY =~ ^b ]]", env: &[(b"HAY", hay.as_bytes(), false)], ..Opts::default() },
    ).unwrap();
    let r = run_done(&mut f);
    assert_eq!((r.exit, r.status), (1, Status::Completed));

    // Full scan over 64 KiB charges >250 units in `re.is_match` and trips `maxWorkUnits`.
    let sh_tight = shell(1, &[("maxWorkUnits", 200)], 0, &[]);
    let mut f = Fiber::spawn(
        sh_tight,
        None,
        &Opts { script: b"[[ $HAY =~ (a+)+b ]]", env: &[(b"HAY", hay.as_bytes(), false)], ..Opts::default() },
    ).unwrap();
    let r = run_done(&mut f);
    assert_eq!(r.exit, 126);
    assert_eq!(r.status, Status::LimitExceeded);
    assert_eq!(r.limit_name.as_deref(), Some("maxWorkUnits"));
}

#[test]
fn conditional_rhs_substitutions_and_arith_errors() {
    let sh = seeded_vfs_shell();
    // Resumable $(...) on RHS of ==, !=, =~ with pattern/regex quoting semantics.
    let (exit, out, err) = run_vfs(&sh,
        "[[ hello == \"$(echo hello)\" ]]; echo $?; \
         [[ hello == $(echo 'h*') ]]; echo $?; \
         [[ hello == \"$(echo 'h*')\" ]]; echo $?; \
         [[ 'h*' == \"$(echo 'h*')\" ]]; echo $?; \
         [[ hello != $(echo 'h*') ]]; echo $?; \
         [[ world != $(echo 'h*') ]]; echo $?; \
         [[ hello =~ $(echo '^h') ]]; echo $?; \
         [[ hello =~ \"$(echo '^h')\" ]]; echo $?; \
         [[ '^h' =~ \"$(echo '^h')\" ]]; echo $?; \
         [[ world =~ $(echo '^h') ]]; echo $?; \
         [[ hello == $(echo 'h*')$(echo 'o') ]]; echo $?"
    );
    assert_eq!((exit, err.as_str(), out.as_str()), (0, "", "0\n0\n1\n0\n1\n0\n0\n1\n0\n1\n0\n"));

    // Arithmetic errors on every [[ ]] operand path exit 1 (Completed), never 126 (LimitExceeded).
    for script in [
        "[[ $((1+)) -eq 1 ]]",
        "[[ 1 -eq $((1+)) ]]",
        "[[ -d $((1+)) ]]",
        "[[ $((1+)) ]]",
        "[[ hello == $((1+)) ]]",
        "[[ hello =~ $((1+)) ]]",
    ] {
        let mut f = fib(&sh, script);
        let r = run_done(&mut f);
        assert_eq!((r.exit, r.status), (1, Status::Completed), "{script}");
        assert!(!drain(&mut f, true).is_empty(), "{script}");
    }
    let (exit, out, err) = run_vfs(&sh, "[[ $((1+)) -eq 1 ]]; echo $?");
    assert_eq!((exit, out.as_str()), (0, "1\n"));
    assert!(!err.is_empty());

    // Host-mount $(cat ...) on RHS of == and =~ suspends to host and resumes cleanly.
    struct CatReply(&'static [u8]);
    impl<'a> BatchList<'a, BatchResult<'a>> for CatReply {
        fn len(&self) -> usize { 2 }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            match i {
                0 => Some(Ok(BatchOk::Info(HostStat {
                    kind: HostKind::File, size: self.0.len() as u64, mode: 0o644, mtime_ms: 0, dev: 0, ino: 1,
                }))),
                1 => Some(Ok(BatchOk::Data(self.0))),
                _ => None,
            }
        }
    }
    let host_sh = mounted(b"/m");
    let run_host_cat = |script: &str| -> (i32, Status, usize) {
        let mut f = fib(&host_sh, script);
        let mut calls = 0usize;
        let mut step = f.run(100_000);
        loop {
            match step {
                Step::Done(r) => return (r.exit, r.status, calls),
                Step::OutOfFuel => step = f.run(100_000),
                Step::Host { epoch, req } => {
                    calls += 1;
                    let body: &'static [u8] = match &req {
                        HostReq::FsBatch { ops, .. } => match &ops[..] {
                            [BatchOp::Stat(_), BatchOp::ReadFile { path, offset: 0, .. }] => match path.as_slice() {
                                b"/pat" => b"h*\n",
                                b"/re" => b"^h\n",
                                b"/lit" => b"hello\n",
                                _ => panic!("unexpected path"),
                            },
                            _ => panic!("unexpected fs op"),
                        },
                        _ => panic!("expected fs-batch"),
                    };
                    step = f.resume(epoch, Outcome::Fs(&CatReply(body))).unwrap();
                }
            }
        }
    };
    for (script, want) in [
        ("[[ hello == $(cat /m/pat) ]]", 0),
        ("[[ hello == \"$(cat /m/pat)\" ]]", 1),
        ("[[ hello == \"$(cat /m/lit)\" ]]", 0),
        ("[[ hello =~ $(cat /m/re) ]]", 0),
        ("[[ world =~ $(cat /m/re) ]]", 1),
    ] {
        let (code, status, calls) = run_host_cat(script);
        assert_eq!((code, status), (want, Status::Completed), "{script}");
        assert!(calls >= 1, "expected host fs call for {script}");
    }
}

#[test]
fn awk_capture_unwind_restores_each_stdin_in_stack_order() -> Result<(), std::string::String> {
    use std::{format, string::String};
    use crate::shell::G_REAL_SLEEP;

    // C has its own redirect, B borrows stdin, D reads an explicit descriptor.
    // S enters a forwarding script. Nested captures start with empty stdin.
    // Stop at the same host request in every layout, before any caller resumes.
    for layout in ["C", "SC", "CS", "CC", "SSC", "SCS", "CSS", "CSC", "SCC", "CCS", "CCC", "SCSC",
                   "B", "SB", "BS", "BC", "CB", "SBC", "BSB", "BB", "D", "DC"] {
        for reason in ["timeout", "abort", "work", "error", "unwind", "normal"] {
            let mut cmd = String::from("sleep 5 <<< child");
            for (i, layer) in layout.bytes().rev().enumerate() {
                let quote = |s: &str| format!("'{}'", s.replace('\'', "'\\''"));
                cmd = if layer == b'S' {
                    format!("sh -c {}", quote(&cmd))
                } else {
                    let child = cmd.replace('\\', "\\\\").replace('"', "\\\"");
                    let phase = if layer == b'C' { "BEGIN" } else { "END" };
                    let prog = format!("{phase} {{ \"{child}\" | getline x }}");
                    let redirect = if layer == b'C' { format!(" <<< parked{i}") } else { String::new() };
                    format!("awk {}{redirect}", quote(&prog))
                };
            }
            let seconds = if reason == "timeout" { 1 } else { 10 };
            let script = if layout.starts_with('D') {
                format!("exec 3<<< header; timeout {seconds} {cmd} <&3; echo rc=$?; cat <&3; cat")
            } else {
                format!("timeout {seconds} {cmd}; echo rc=$?; cat")
            };
            let sh = shell(1, &[], G_REAL_SLEEP, &[]);
            let mut f = fib(&sh, &script);
            f.write_stdin(b"prior\n", true).map_err(|e| format!("{e:?}"))?;
            let epoch = loop {
                match f.run(1) {
                    Step::OutOfFuel => continue,
                    Step::Host { epoch, req: HostReq::Sleep(ms) } if ms == 5000.min(seconds * 1000) => break epoch,
                    _ => return Err(format!("{layout}/{reason} missed sleep: {script} {}", drain(&mut f, true))),
                }
            };
            if reason == "unwind" {
                // Inspect the fatal path before finish clears the entire VM and stdin.
                f.unwind_scopes(1);
                let mut input = [0; 7];
                let n = f.stdin.read_at(0, &mut input);
                if f.vm.io.stdin_lease.is_some() || f.exec_depth != 0 || &input[..n] != b"prior\n" {
                    return Err(format!("{layout} left a mounted input or lost prior stdin"));
                }
                continue;
            }
            let result = if reason == "abort" {
                f.cancel(CancelReason::Aborted)
            } else {
                // A shell error handled inside the child would resume the caller.
                // Deliver a fatal error at the pending host boundary instead.
                if reason == "error" {
                    let name = bytes_in(b"MISSING", &f.live).map_err(|e| format!("{e:?}"))?;
                    f.failed = Some(Fail::Nounset(name));
                }
                let work = if reason == "work" { u64::MAX } else { 0 };
                let mut step = f.resume_charged(epoch, Outcome::Completed, work).map_err(|e| format!("{e:?}"))?;
                loop {
                    match step {
                        Step::OutOfFuel => step = f.run(1),
                        Step::Done(r) => break r,
                        Step::Host { .. } => return Err(format!("{layout}/{reason} replayed child")),
                    }
                }
            };
            let stdout = drain(&mut f, false);
            let stderr = drain(&mut f, true);
            let ok = match reason {
                "normal" => result.status == Status::Completed && result.exit == 0 && stdout == "rc=0\nprior\n" && stderr.is_empty(),
                "timeout" => result.status == Status::Completed && result.exit == 0 && stdout == "rc=124\nprior\n" && stderr.is_empty(),
                "abort" => result.status == Status::Aborted && result.exit == 124 && stdout.is_empty(),
                "work" => result.status == Status::LimitExceeded && result.exit == 126
                    && result.limit_name.as_deref() == Some("maxWorkUnits") && stdout.is_empty(),
                _ => result.exit == 1 && stdout.is_empty() && stderr.contains("MISSING: unbound variable"),
            };
            if !ok || !f.stdin.is_empty() || f.vm.io.stdin_lease.is_some() || !f.vm.frames.is_empty() {
                return Err(format!("{layout}/{reason}: {:?} {} {stdout:?} {stderr:?}", result.status, result.exit));
            }
        }
    }
    Ok(())
}

#[test]
fn awk_cancel_accounts_only_the_descriptor_it_opened() -> Result<(), &'static str> {
    use crate::shell::G_REAL_SLEEP;
    for (body, consumed) in [
        ("awk 'END { \"sleep 5\" | getline x }' <&3", 7),
        ("{ awk 'END { \"sleep 5\" | getline x }'; } <&3", 0),
        ("awk 'BEGIN { \"sleep 5\" | getline x }' <&3", 0),
    ] {
        let sh = shell(1, &[], G_REAL_SLEEP, &[]);
        let mut f = fib(&sh, &std::format!("exec 3<<< header; {body}"));
        let mut fd = None;
        loop {
            match f.run(1) {
                Step::OutOfFuel => {
                    if let Some(FdEntry::Input(file)) = f.fds.get(3) { fd = Some(file.clone()); }
                }
                Step::Host { req: HostReq::Sleep(5000), .. } => break,
                _ => return Err("missing sleep"),
            }
        }
        let fd = fd.ok_or("missing descriptor")?;
        f.cancel(CancelReason::Aborted);
        if fd.pos.get() != consumed { return Err(body); }
    }
    Ok(())
}
