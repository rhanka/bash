use super::s4a_tests::out;
use super::*;
use crate::fs::{Op, Vfs};
use crate::mem::testing;
use crate::shell::{Config, G_CUSTOM, G_HOST_FS, G_REAL_SLEEP};

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn spawn_s6b(script: &[u8], grants: u8, overrides: &[(&str, u64)], files: &[(&[u8], &[u8])]) -> Result<Fiber, &'static str> {
    testing::reset(1 << 30);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId::new(30)).map_err(|_| "vfs")?, &meta).map_err(|_| "vfs")?;
    for &(p, d) in files {
        if let Some(i) = p.iter().rposition(|&b| b == b'/').filter(|&i| i > 0) {
            let _ = vfs.op(Op::Mkdir { path: &p[..i], recursive: true, mode: None });
        }
        vfs.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).map_err(|_| "write")?;
    }
    let cfg = Config { profile: 1, grants, custom_commands: &["foo", "source", "."], overrides, ..Config::default() };
    Fiber::spawn(KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|_| "shell")?, &meta).map_err(|_| "owner")?, None, &Opts { script, ..Opts::default() }).map_err(|_| "fiber")
}

fn drive(f: &mut Fiber, fuel: u64, custom_exit: i32, custom_out: &[u8], check_delay: bool, cancel_at: usize) -> Result<(ExecResult, usize), &'static str> {
    let (mut step, mut calls) = (f.run(fuel), 0usize);
    for _ in 0..20000 {
        match step {
            Step::Done(r) => {
                if !f.vm.frames.is_empty() || !f.vm.bc.saved.is_empty() || f.fds.open_count() != 0 || f.vm.io.has_pending_writes() || f.active.is_some() {
                    return Err("s6b leak");
                }
                return Ok((r, calls));
            }
            Step::OutOfFuel => step = f.run(fuel),
            Step::Host { epoch, req } => {
                calls += 1;
                if check_delay {
                    if !matches!(f.run(fuel), Step::OutOfFuel) { return Err("pending run"); }
                    if !matches!(f.resume(epoch - 1, Outcome::Completed), Err(CallError::StaleEpoch)) { return Err("stale"); }
                    let bad = if matches!(req, HostReq::Custom { .. }) { Outcome::Completed } else { Outcome::CommandExit(0) };
                    if !matches!(f.resume(epoch, bad), Err(CallError::BadState)) { return Err("bad reply"); }
                }
                if cancel_at == calls { return Ok((f.cancel(CancelReason::Aborted), calls)); }
                step = match req {
                    HostReq::Custom { .. } => {
                        if !custom_out.is_empty() { f.push_call_data(epoch, Chan::Stdout, custom_out).map_err(|_| "push")?; }
                        f.resume(epoch, Outcome::CommandExit(custom_exit)).map_err(|_| "custom")?
                    }
                    HostReq::Sleep(_) => f.resume(epoch, Outcome::Completed).map_err(|_| "sleep")?,
                    _ => return Err("unexpected req"),
                };
            }
        }
    }
    Err("s6b timeout")
}

#[test]
fn s6b_nested_argv_custom_and_timeout_across_fuels() -> Result<(), std::string::String> {
    let files: &[(&[u8], &[u8])] = &[(b"/d/a", b"1"), (b"/d/b", b"2")];
    let cases: &[(&[u8], u8, &[(&str, u64)], i32, &[u8])] = &[
        (b"timeout 1 echo a", G_CUSTOM, &[], 0, b"a\n"),
        (b"echo a | timeout 1 cat", G_CUSTOM, &[], 0, b"a\n"),
        (b"timeout 1 foo", G_CUSTOM, &[], 0, b"ok\n"),
        (b"timeout 1 foo", 0, &[], 126, b""),
        (b"timeout 0.05 sleep 2; echo rc=$?", G_CUSTOM | G_REAL_SLEEP, &[], 0, b"rc=124\n"),
        (b"timeout 1 sleep 0.05; echo rc=$?", G_CUSTOM | G_REAL_SLEEP, &[], 0, b"rc=0\n"),
        (b"timeout 0.05 timeout 0.2 sleep 1; echo rc=$?", G_CUSTOM | G_REAL_SLEEP, &[], 0, b"rc=124\n"),
        (b"timeout 1 env A=1 echo hi", G_CUSTOM, &[], 0, b"hi\n"),
        (b"X=1; env A=2 echo $X; env -i foo; echo $X", G_CUSTOM, &[], 0, b"1\nok\n1\n"),
        (b"echo a | xargs echo", G_CUSTOM, &[], 0, b"a\n"),
        (b"printf 'a b\\n' | xargs -n 1", G_CUSTOM, &[], 0, b"a\nb\n"),
        (b"printf 'x y\\n' | xargs -n 1 foo", G_CUSTOM, &[], 0, b"ok\nok\n"),
        (b"find /d -type f -exec echo {} \\; | sort", G_CUSTOM, &[], 0, b"/d/a\n/d/b\n"),
        (b"find /d -type f -exec foo {} +", G_CUSTOM, &[], 0, b"ok\n"),
        (b"'time' echo timed", G_CUSTOM, &[], 0, b"timed\n"),
        (b"timeout 1 echo a", G_CUSTOM, &[("maxExecDepth", 0)], 126, b""),
        (b"timeout 1 echo a", G_CUSTOM, &[("maxCommandCount", 1)], 126, b""),
        (b"timeout 1 sh -c 'echo inner; sleep 2; echo no'; echo rc=$?", G_CUSTOM | G_REAL_SLEEP, &[], 0, b"rc=124\n"),
        (b"timeout 0.05 sh -c 'sleep 2'; echo rc=$?", G_CUSTOM | G_REAL_SLEEP, &[], 0, b"rc=124\n"),
        (b"timeout 1 sh -c 'exit 3'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=3\n"),
        (b"timeout 1 sh -c 'echo ok'; echo rc=$?", G_CUSTOM, &[], 0, b"ok\nrc=0\n"),
        (b"env sh -c 'echo before; exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"before\nrc=5\n"),
        (b"env sh -c 'exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=5\n"),
        (b"env sh -c 'x=1; exit 5; echo $x'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=5\n"),
        (b"timeout 1 sh -c 'echo before; exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"before\nrc=5\n"),
        (b"env bash -c 'echo before; exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"before\nrc=5\n"),
        (b"env sh -c 'if true; then exit 7; fi; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=7\n"),
        (b"env sh -c 'for i in 1 2; do exit 4; done; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=4\n"),
        (b"env sh -c '{ exit 6; }; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=6\n"),
        (b"env sh -c 'while true; do exit 9; done; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=9\n"),
        (b"env sh -c \"env sh -c 'echo deep; exit 5; echo deepafter'\"; echo rc=$?", G_CUSTOM, &[], 0, b"deep\nrc=5\n"),
        (b"env sh -c 'false; exit; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=1\n"),
        (b"env sh -c 'command exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=5\n"),
        (b"env sh -c 'builtin exit 5; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=5\n"),
        (b"env sh -c '(exit 6); echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"after\nrc=0\n"),
        (b"env sh -c 'exit 5 | cat; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"after\nrc=0\n"),
        (b"env A=1 sh -c 'echo $A'; echo \"outer=[$A]\"", G_CUSTOM, &[], 0, b"1\nouter=[]\n"),
        (b"export A=0; env A=1 sh -c 'echo $A; exit 5; echo no'; echo \"rc=$? A=$A\"", G_CUSTOM, &[], 0, b"1\nrc=5 A=0\n"),
        (b"export A=0; env -u A sh -c 'echo \"[$A]\"'; echo \"outer=$A\"", G_CUSTOM, &[], 0, b"[]\nouter=0\n"),
        (b"export A=0; env -i sh -c 'echo \"[$A]\"'; echo \"outer=$A\"", G_CUSTOM, &[], 0, b"[]\nouter=0\n"),
        (b"env A=1 timeout 1 sh -c 'echo $A'; echo \"outer=[$A]\"", G_CUSTOM, &[], 0, b"1\nouter=[]\n"),
        (b"env sh -c 'set -u; echo $UNSET; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=1\n"),
        (b"env sh -c 'echo ${UNSET?boom}; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=1\n"),
        (b"env sh -c 'echo a; echo ${UNSET?boom}; echo b'; echo rc=$?", G_CUSTOM, &[], 0, b"a\nrc=1\n"),
        (b"timeout 1 sh -c 'set -u; echo $UNSET; echo after'; echo rc=$?", G_CUSTOM, &[], 0, b"rc=1\n"),
        (b"env sh -c ''; echo rc=$?", G_CUSTOM, &[], 0, b"rc=0\n"),
        (b"for i in 1 2 3; do env sh -c 'echo loop'; done", G_CUSTOM, &[], 0, b"loop\nloop\nloop\n"),
        (b"env A=1 B=2 sh -c 'env B=3 sh -c '\\''echo $A$B'\\'''; echo \"outer=[$A][$B]\"", G_CUSTOM, &[], 0, b"13\nouter=[][]\n"),
    ];
    for &(script, grants, over, exit, want) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn_s6b(script, grants, over, files).map_err(|e| e.to_string())?;
            let (r, calls) = drive(&mut f, fuel, 0, b"ok\n", true, 0).map_err(|e| format!("{}: {e}", std::string::String::from_utf8_lossy(script)))?;
            let seen = (r.exit, out(&f), calls);
            if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) {
                let err = f.stderr_chunk(256);
                return Err(format!("{} @{fuel}: got exit={} out={:?} err={:?} calls={} want exit={exit} out={:?} first={first:?}",
                    std::string::String::from_utf8_lossy(script), seen.0, std::string::String::from_utf8_lossy(&seen.1),
                    std::string::String::from_utf8_lossy(&err), calls, std::string::String::from_utf8_lossy(want)));
            }
            first = Some(seen);
        }
    }
    Ok(())
}

#[test]
fn s6b_cancel_denied_failed_and_long_timeout_pipe() -> Test {
    for cancel_at in [1, 2] {
        let mut f = spawn_s6b(b"timeout 1 foo; timeout 1 foo", G_CUSTOM, &[], &[])?;
        let (r, _) = drive(&mut f, 1, 0, b"ok\n", true, cancel_at)?;
        if r.status != Status::Aborted || !f.vm.frames.is_empty() || !f.vm.bc.saved.is_empty() { return Err("s6b cancel custom"); }
    }
    let mut f = spawn_s6b(b"timeout 10 sleep 10", G_REAL_SLEEP, &[], &[])?;
    let (r, _) = drive(&mut f, 1, 0, b"", true, 1)?;
    if r.status != Status::Aborted || !f.vm.frames.is_empty() { return Err("s6b cancel sleep"); }

    // Denied and Failed custom outcomes restore enclosing timeout and lease cleanly.
    for (outcome_kind, want_exit) in [(0u8, 126), (1u8, 1), (2u8, 7)] {
        let mut f = spawn_s6b(b"timeout 1 foo; echo rc=$?", G_CUSTOM | G_HOST_FS, &[], &[])?;
        let mut step = f.run(1);
        loop {
            match step {
                Step::OutOfFuel => step = f.run(1),
                Step::Host { epoch, req: HostReq::Custom { .. } } => {
                    let o = match outcome_kind { 0 => Outcome::Denied, 1 => Outcome::Failed(b"boom\n"), _ => Outcome::CommandExit(7) };
                    step = f.resume(epoch, o).map_err(|_| "resume")?;
                }
                Step::Done(r) => {
                    let want = format!("rc={want_exit}\n");
                    if r.exit != 0 || out(&f) != want.as_bytes() || !f.vm.frames.is_empty() { return Err("s6b custom outcome"); }
                    break;
                }
                _ => return Err("unexpected step"),
            }
        }
    }

    // Timeout stdout larger than 16 * 256 B yields cleanly while flushing at fuel 1.
    let mut big = std::vec::Vec::from(&b"timeout 1 echo "[..]);
    big.extend(core::iter::repeat_n(b'z', 10_000));
    let mut f = spawn_s6b(&big, G_CUSTOM, &[], &[])?;
    let (r, _) = drive(&mut f, 1, 0, b"", false, 0)?;
    if r.exit != 0 || out(&f).len() != 10_001 { return Err("s6b long flush"); }

    // B1/B2: dynamic/eval/source/./script nested targets and custom source/. reject pre-effect.
    for s in [
        b"echo PRE; env eval 'echo hi'".as_slice(),
        b"echo PRE; timeout 1 eval 'echo hi'",
        b"echo PRE; env source /d/s.sh",
        b"echo PRE; env . /d/s.sh",
        b"echo PRE; echo hi | xargs eval",
        b"echo PRE; find /d -type f -exec eval {} \\;",
        b"echo PRE; timeout 1 /d/s.sh",
        b"CMD=eval; echo PRE; env $CMD 'echo hi'",
        b"echo PRE; source /d/s.sh",
        b"echo PRE; . /d/s.sh",
        b"echo PRE; env sh -c 'set -e; false'",
        b"echo PRE; env sh -c 'set -e; false; echo after'",
        b"echo PRE; timeout 1 sh -c 'set -e; false'",
        b"echo PRE; env bash -c 'set -e; false'",
        b"echo ONE; echo TWO; env sh -c 'set -e; false'",
        b"echo PRE; X='set -e; false'; env sh -c \"$X\"",
        b"echo PRE; env sh -c 'eval echo hi'",
        b"echo PRE; env sh -c 'eval \"echo hi\"'",
        b"echo PRE; env sh -c 'echo inner1; set -e; false'",
        b"echo PRE; env sh -c 'env sh -c \"set -e; false\"'",
        b"echo PRE; timeout 1 sh -c 'if'; echo rc=$?",
        b"echo PRE; env sh -c",
        b"echo PRE; env sh",
        b"echo PRE; env sh /d/s.sh",
        b"echo PRE; echo 'set -e; false' | xargs -I {} sh -c '{}'",
        b"echo PRE; find /d -type f -exec sh -c '{}' \\;",
        b"echo PRE; 'time' sh -c 'set -e; false'",
        b"env A=1 B=2 sh -c 'env B=3 sh -c \"echo $A$B\"'; echo \"outer=[$A][$B]\"",
    ] {
        for fuel in FUELS {
            let mut f = spawn_s6b(s, G_CUSTOM, &[], &[(b"/d/s.sh", b"echo s\n")])?;
            let (r, calls) = drive(&mut f, fuel, 0, b"", false, 0)?;
            if r.exit != 2 || r.status != Status::Completed || !out(&f).is_empty() || calls != 0 || f.stderr_chunk(64) != b"sh2: unsupported\n" {
                return Err("s6b pre-effect reject");
            }
        }
    }
    Ok(())
}
