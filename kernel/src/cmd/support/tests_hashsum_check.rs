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
    Ok(())
}
