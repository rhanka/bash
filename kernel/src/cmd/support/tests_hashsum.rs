// Native checks for `md5sum`, `sha1sum` and `sha256sum` (spec L9c-hash). Every expectation here is
// the behaviour recorded from the reference adapter; the module deliberately adds no panic site, so
// the R4 count stays inside the ceiling of `size-budget.json`. The operand and option tables live in
// `tests_hashsum_opts` and the check-mode tables in `tests_hashsum_check`.
use super::tests_wc::run_with_vfs;
use crate::fs::{Op, Vfs};
use std::{format, string::String, vec::Vec};

pub(super) type Res = Result<(), String>;

const MD5_ABC: &str = "0bee89b07a248e27c83fc3d5951213c1";
const MD5_EMPTY: &str = "d41d8cd98f00b204e9800998ecf8427e";
const MD5_BIN: &str = "d05374dc381d9b52806446a71c8e79b1";

pub(super) const HELP_MD5: &str = "md5sum - compute MD5 message digest\n\nUsage: md5sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";
pub(super) const HELP_SHA1: &str = "sha1sum - compute SHA1 message digest\n\nUsage: sha1sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";
pub(super) const HELP_SHA256: &str = "sha256sum - compute SHA256 message digest\n\nUsage: sha256sum [OPTION]... [FILE]...\n\nOptions:\n  -c, --check    read checksums from FILEs and check them\n      --help     display this help and exit\n";

fn put(v: &Vfs, path: &[u8], data: &[u8]) -> Res {
    let op = Op::WriteFile { path, data, offset: None, truncate: true, mode: None, mtime_ms: None };
    v.op(op).map(|_| ()).map_err(|e| format!("fixture write: {e:?}"))
}

fn fixtures(v: &Vfs) -> Res {
    put(v, b"/a.txt", b"abc\n")?;
    put(v, "/a\u{fffd}.txt".as_bytes(), b"abc\n")?;
    put(v, b"/ck-bytes", b"0bee89b07a248e27c83fc3d5951213c1\xa0/a.txt\n0bee89b07a248e27c83fc3d5951213c1  /a\xff.txt\n")?;
    put(v, b"/b.txt", b"")?;
    put(v, b"/raw.bin", &[0, 1, 2, 3, 4])?;
    put(v, b"/d/f", b"x\n")?;
    put(v, b"/big", &b"0123456789abcdef".repeat(2_500))?;
    for (path, list) in [
        ("/ck-stdin", "75a79e1ab731954e9a4c3cca65b7ada0  -\n".repeat(2)),
        ("/ck-ok", format!("{MD5_ABC}  /a.txt\n{MD5_BIN}  /raw.bin\n")),
        ("/ck-bad", format!("{MD5_ABC}  /b.txt\n")),
        ("/ck-many", format!("{MD5_EMPTY}  /a.txt\n00000000000000000000000000000000  /a.txt\n{MD5_ABC}  /nope\n")),
        ("/ck-upper", format!("{}  /a.txt\n", MD5_ABC.to_ascii_uppercase())),
        ("/ck-grammar", format!("{MD5_ABC}  /a.txt  \n{MD5_ABC} * /a.txt\n{MD5_ABC}  \n")),
        ("/ck-skip", format!("{MD5_ABC} \n{MD5_ABC}\n {MD5_ABC}  /a.txt\n{MD5_ABC}*/a.txt\n{MD5_ABC}**/a.txt\n# comment\n\n")),
        ("/ck-mixed", format!("{MD5_ABC}  /a.txt\n{MD5_ABC}  /nope\n")),
    ] {
        put(v, path.as_bytes(), list.as_bytes())?;
    }
    Ok(())
}

pub(super) fn run(script: &str, stdin: &[u8], fuel: u64) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let mut setup = Ok(());
    let (code, _, _, out, err) = run_with_vfs(script.as_bytes(), stdin, &[], fuel, |v| setup = fixtures(v));
    setup?;
    Ok((code, out, err))
}

pub(super) fn same(script: &str, got: (i32, Vec<u8>, Vec<u8>), want: (i32, &str, &str)) -> Res {
    let (code, out, err) = got;
    if code == want.0 && out == want.1.as_bytes() && err == want.2.as_bytes() {
        return Ok(());
    }
    Err(format!(
        "{script}\n  code {code} want {}\n  out  {:?}\n  want {:?}\n  err  {:?}\n  want {:?}",
        want.0,
        String::from_utf8_lossy(&out),
        want.1,
        String::from_utf8_lossy(&err),
        want.2
    ))
}

#[test]
fn hashsum_data_mode_names_and_markers() -> Res {
    for (script, stdin, want) in [
        ("md5sum", "abc\n", (0, "0bee89b07a248e27c83fc3d5951213c1  -\n", "")),
        ("md5sum -", "abc\n", (0, "0bee89b07a248e27c83fc3d5951213c1  -\n", "")),
        ("md5sum - -", "abc\n", (0, "0bee89b07a248e27c83fc3d5951213c1  -\n0bee89b07a248e27c83fc3d5951213c1  -\n", "")),
        ("md5sum", "", (0, "d41d8cd98f00b204e9800998ecf8427e  -\n", "")),
        ("sha1sum", "abc\n", (0, "03cfd743661f07975fa2f1220c5194cbaff48451  -\n", "")),
        ("sha256sum", "abc\n", (0, "edeaaff3f1774ad2888673770c6d64097e391bc362d7d6fb34982ddf0efd18cb  -\n", "")),
        ("md5sum /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum /b.txt", "", (0, "d41d8cd98f00b204e9800998ecf8427e  /b.txt\n", "")),
        ("md5sum /raw.bin", "", (0, "d05374dc381d9b52806446a71c8e79b1  /raw.bin\n", "")),
        ("md5sum /big", "", (0, "75a79e1ab731954e9a4c3cca65b7ada0  /big\n", "")),
        ("sha256sum /big", "", (0, "49b5147f78225eabab7fb57a6e7d2b40eb5f78495ec830db98b81ab452885769  /big\n", "")),
        (
            "md5sum /a.txt /b.txt",
            "",
            (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\nd41d8cd98f00b204e9800998ecf8427e  /b.txt\n", ""),
        ),
        ("md5sum -b /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum --binary /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum -t /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum --text /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum -b -t /a.txt", "", (0, "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n", "")),
        ("md5sum -b /big", "", (0, "75a79e1ab731954e9a4c3cca65b7ada0  /big\n", "")),
    ] {
        same(script, run(script, stdin.as_bytes(), 1_000_000)?, want)?;
    }
    Ok(())
}
