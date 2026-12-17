// Check mode of the checksum commands (spec L9c-hash §4): verdicts, the warning and resumption.
use super::tests_hashsum::{run, same, Res};

#[test]
fn hashsum_check_verdicts_and_warning() -> Res {
    for (script, stdin, want) in [
        ("md5sum -c /ck-ok", "", (0, "/a.txt: OK\n/raw.bin: OK\n", "")),
        ("md5sum --check /ck-ok", "", (0, "/a.txt: OK\n/raw.bin: OK\n", "")),
        ("md5sum /ck-ok -c", "", (0, "/a.txt: OK\n/raw.bin: OK\n", "")),
        ("md5sum -c /ck-bad", "", (1, "/b.txt: FAILED\nmd5sum: WARNING: 1 computed checksum did NOT match\n", "")),
        (
            "md5sum -c /ck-many",
            "",
            (
                1,
                "/a.txt: FAILED\n/a.txt: FAILED\n/nope: FAILED open or read\nmd5sum: WARNING: 3 computed checksums did NOT match\n",
                "",
            ),
        ),
        ("md5sum -c /ck-upper", "", (0, "/a.txt: OK\n", "")),
        (
            "md5sum -c /ck-grammar",
            "",
            (
                1,
                "/a.txt  : FAILED open or read\n /a.txt: FAILED open or read\n : FAILED open or read\nmd5sum: WARNING: 3 computed checksums did NOT match\n",
                "",
            ),
        ),
        ("md5sum -c /ck-skip", "", (0, "", "")),
        ("md5sum -c /ck-mixed", "", (1, "/a.txt: OK\n/nope: FAILED open or read\nmd5sum: WARNING: 1 computed checksum did NOT match\n", "")),
        ("md5sum -c", "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", (0, "/a.txt: OK\n", "")),
        (
            "md5sum -c -",
            "0bee89b07a248e27c83fc3d5951213c1  /b.txt\n0bee89b07a248e27c83fc3d5951213c1  /a.txt\n",
            (1, "/b.txt: FAILED\n/a.txt: OK\nmd5sum: WARNING: 1 computed checksum did NOT match\n", ""),
        ),
        ("md5sum -c /ck-ok /missing", "", (1, "", "md5sum: /missing: No such file or directory\n")),
        ("md5sum -c /ck-ok /d", "", (1, "", "md5sum: /d: No such file or directory\n")),
        ("md5sum -c /m1 /m2", "", (1, "", "md5sum: /m1: No such file or directory\n")),
        ("sha1sum -c /ck-ok", "", (1, "/a.txt: FAILED\n/raw.bin: FAILED\nsha1sum: WARNING: 2 computed checksums did NOT match\n", "")),
    ] {
        same(script, run(script, stdin.as_bytes(), 1_000_000)?, want)?;
    }
    Ok(())
}

#[test]
fn hashsum_resumption_matches_the_fast_run() -> Res {
    for script in ["md5sum /big /a.txt /missing", "sha256sum -c /ck-many /ck-ok", "md5sum -c /ck-grammar"] {
        let slow = run(script, b"", 1)?;
        let fast = run(script, b"", 1_000_000)?;
        if slow != fast {
            return Err(format!("{script}: resumption diverges\n  slow {slow:?}\n  fast {fast:?}"));
        }
    }
    let script = "md5sum -c /ck-bytes";
    same(script, run(script, b"", 1)?, (0, "/a\u{fffd}.txt: OK\n", ""))?;
    let list = b"\xef\xbb\xbf0bee89b07a248e27c83fc3d5951213c1  /a.txt\n";
    same("md5sum -c - -", run("md5sum -c - -", list, 1)?, (0, "/a.txt: OK\n/a.txt: OK\n", ""))
}

#[test]
fn hashsum_restarts_checked_stdin_after_yields() -> Res {
    let script = "md5sum -c /ck-stdin";
    let data = b"0123456789abcdef".repeat(2500);
    same(script, run(script, &data, 1)?, (0, "-: OK\n-: OK\n", ""))
}

#[test]
fn hashsum_suspended_check_releases_its_budget() -> Res {
    use crate::fiber::{CancelReason, Fiber, Opts, Step};
    let base = super::tests::setup_fiber(None, 0, &[], |_| {});
    let opts = Opts { script: b"md5sum -c", ..Opts::default() };
    for cancel in [false, true] {
        let mut f = Fiber::spawn(base.shell.clone(), None, &opts).map_err(|e| format!("{e:?}"))?;
        let live = f.live_budget().clone();
        let list = b"d41d8cd98f00b204e9800998ecf8427e  -\n".repeat(2000);
        f.write_stdin(&list, true).map_err(|_| "stdin")?;
        let mut pauses = 0;
        for _ in 0..1000 {
            if !matches!(f.run(1), Step::OutOfFuel) { break; }
            if f.active.is_some() {
                pauses += 1;
                if pauses == 4 { break; }
            }
        }
        if pauses != 4 { return Err("check did not suspend".into()); }
        if cancel { let _ = f.cancel(CancelReason::Aborted); }
        drop(f);
        if live.ref_count() != 1 { return Err("suspended check retained a live budget".into()); }
    }
    Ok(())
}
