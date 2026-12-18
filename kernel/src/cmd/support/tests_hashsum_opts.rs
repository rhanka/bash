// Operand diagnostics and the option grammar of the checksum commands (spec L9c-hash §2, §3, §5).
use super::tests_hashsum::{run, same, HELP_MD5, HELP_SHA1, HELP_SHA256, Res};

#[test]
fn hashsum_unreadable_operand_is_stdout_in_place() -> Res {
    for (script, want) in [
        ("md5sum /missing", (1, "md5sum: /missing: No such file or directory\n", "")),
        (
            "md5sum /a.txt /missing /b.txt",
            (
                1,
                "0bee89b07a248e27c83fc3d5951213c1  /a.txt\nmd5sum: /missing: No such file or directory\nd41d8cd98f00b204e9800998ecf8427e  /b.txt\n",
                "",
            ),
        ),
        ("md5sum /missing /missing", (1, "md5sum: /missing: No such file or directory\nmd5sum: /missing: No such file or directory\n", "")),
        ("md5sum /d", (1, "md5sum: /d: No such file or directory\n", "")),
        ("md5sum ''", (1, "md5sum: : No such file or directory\n", "")),
        ("sha256sum /missing /a.txt", (1, "sha256sum: /missing: No such file or directory\nedeaaff3f1774ad2888673770c6d64097e391bc362d7d6fb34982ddf0efd18cb  /a.txt\n", "")),
        ("md5sum /a.txt/", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt/\n", "")),
    ] {
        same(script, run(script, b"", 1_000_000)?, want)?;
    }
    Ok(())
}

#[test]
fn hashsum_options_invalid_and_help_wins() -> Res {
    for (script, want) in [
        ("md5sum -x", (1, "", "md5sum: invalid option -- 'x'\n")),
        ("md5sum -z /a.txt", (1, "", "md5sum: invalid option -- 'z'\n")),
        ("md5sum -tb /a.txt", (1, "", "md5sum: invalid option -- 'tb'\n")),
        ("md5sum -- /a.txt", (1, "", "md5sum: unrecognized option '--'\n")),
        ("md5sum --bogus", (1, "", "md5sum: unrecognized option '--bogus'\n")),
        ("md5sum --tag /a.txt", (1, "", "md5sum: unrecognized option '--tag'\n")),
        ("md5sum --check=/a.txt", (1, "", "md5sum: unrecognized option '--check=/a.txt'\n")),
        ("sha1sum -q", (1, "", "sha1sum: invalid option -- 'q'\n")),
        ("sha256sum --quiet", (1, "", "sha256sum: unrecognized option '--quiet'\n")),
        ("md5sum --help", (0, HELP_MD5, "")),
        ("sha1sum --help", (0, HELP_SHA1, "")),
        ("sha256sum --help", (0, HELP_SHA256, "")),
        ("md5sum /a.txt --help", (0, HELP_MD5, "")),
        ("md5sum -c --help", (0, HELP_MD5, "")),
        ("md5sum -x --help", (0, HELP_MD5, "")),
        ("md5sum /a.txt -c", (0, "", "")),
        ("md5sum -b -c /ck-ok", (0, "/a.txt: OK\n/raw.bin: OK\n", "")),
    ] {
        same(script, run(script, b"", 1_000_000)?, want)?;
    }
    Ok(())
}
