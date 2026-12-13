//! Native unit tests for L9a-2 S1 (§3.1, §3.2): same-fiber nested argv entry, return and unwind.
//! The requester is the test-only `__nested`/`__nestede` command, so nothing here ships.
use super::super::*;
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, HostKind, HostStat, Ok_, Op, Vfs};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::{string::String, vec::Vec};

const CEIL: u64 = 1 << 30;

/// What one script left behind: both channels, its status and the limit label.
struct Out {
    exit: i32,
    status: Status,
    limit: Option<String>,
    out: String,
    err: String,
}

fn shell(files: &[(&[u8], &[u8])], overrides: &[(&str, u64)], grants: u8) -> (KRc<Shell>, KRc<Vfs>) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    for &(path, data) in files {
        vfs.op(Op::WriteFile { path, data, offset: None, truncate: true, mode: None, mtime_ms: None })
            .ok()
            .unwrap();
    }
    let cfg = Config {
        profile: 1,
        overrides,
        grants,
        env: &[
            (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true),
            (b"BASHOPTS", b"globskipdots", true),
            (b"PATH", b"/usr/bin:/bin", true),
            (b"PWD", b"/", true),
        ],
        ..Config::default()
    };
    let shell = KRc::try_new_in(Shell::create(vfs.clone(), &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    (shell, vfs)
}

fn collect(f: &mut Fiber, res: ExecResult) -> Out {
    let (mut out, mut err) = (Vec::new(), Vec::new());
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    Out {
        exit: res.exit,
        status: res.status,
        limit: res.limit_name.map(|s| String::from(s.as_str())),
        out: String::from_utf8_lossy(&out).into_owned(),
        err: String::from_utf8_lossy(&err).into_owned(),
    }
}

/// Runs a script on slices of `fuel` commands, so a fuel-1 run exercises every suspension.
fn run_fuel(shell: KRc<Shell>, script: &str, fuel: u64) -> Out {
    let mut f = Fiber::spawn(shell, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(fuel) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    collect(&mut f, res)
}

fn run(shell: KRc<Shell>, script: &str) -> Out {
    run_fuel(shell, script, 100_000)
}

fn read(vfs: &Vfs, path: &[u8]) -> String {
    match vfs.op(Op::ReadFile { path, offset: 0, len: 1 << 20 }).ok().unwrap() {
        Ok_::Data(data) => String::from_utf8_lossy(&data).into_owned(),
        _ => panic!("not a regular file"),
    }
}

/// 01: the argv crosses as literal words, and explicit-path diagnostics keep the typed word.
#[test]
fn nested_argv_words_stay_literal() {
    let (sh, _) = shell(&[], &[], 0);
    let r = run(
        sh,
        "__nested printf '[%s]' 'a b' '' '$HOME' '\"q\"' -n; echo \" st=$?\"; \
         __nested -x; echo \"st=$?\"; __nested ./nope; echo \"st=$?\"",
    );
    assert_eq!(r.out, "[a b][][$HOME][\"q\"][-n] st=0\nst=127\nst=127\n");
    assert_eq!(r.err, "bash: -x: command not found\nbash: ./nope: No such file or directory\n");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}

/// 02: the child owns its variables, cwd and exit, and the next call still resolves normally.
#[test]
fn nested_scope_isolates_state_and_exit() {
    let (sh, _) = shell(&[(b"/rel", b"root\n"), (b"/usr/bin/rel", b"bin\n")], &[], 0);
    let r = run(
        sh,
        "X=outer; __nested export Y=inner; echo \"[$Y][$X]\"; __nested eval 'Z=inner'; __nested eval 'echo \"in=$X\"'; \
         echo \"[$Z]\"; __nested cd /usr/bin; cat rel; __nested exit 7; echo \"st=$?\"; __nested echo ok; echo \"st=$?\"",
    );
    assert_eq!(
        (r.exit, r.status, r.limit.clone(), r.out.clone(), r.err.clone()),
        (
            0,
            Status::Completed,
            None,
            String::from("[][outer]\nin=outer\n[]\nroot\nst=7\nok\nst=0\n"),
            String::new()
        )
    );
}

/// 03: pipelines, redirections and the stdin lease move with the parked wrapper, once.
#[test]
fn nested_shares_streams_and_filesystem() {
    let (sh, vfs) = shell(&[(b"/f", b"x\ny\nz\n")], &[], 0);
    let r = run(
        sh,
        "echo data | __nested cat; __nested cat < f; __nested echo written > g; cat g; \
         printf 'ab\\ncd\\n' | { __nested cat; cat; }",
    );
    assert_eq!(r.out, "data\nx\ny\nz\nwritten\nab\ncd\n");
    assert_eq!(r.err, "");
    assert_eq!(read(&vfs, b"/g"), "written\n");
    assert_eq!((r.exit, r.status), (0, Status::Completed));
}
