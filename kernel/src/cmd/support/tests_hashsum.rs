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

/// The fixture tree: four data files and the checksum lists of the grammar corners.
fn fixtures() -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut big = Vec::with_capacity(40_000);
    for _ in 0..2_500 {
        big.extend_from_slice(b"0123456789abcdef");
    }
    let ck = |a: &str, b: &str| Vec::from(format!("{a}{b}").into_bytes());
    Vec::from([
        (Vec::from(b"/a.txt".as_slice()), Vec::from(b"abc\n".as_slice())),
        (Vec::from(b"/b.txt".as_slice()), Vec::new()),
        (Vec::from(b"/raw.bin".as_slice()), Vec::from([0u8, 1, 2, 3, 4].as_slice())),
        (Vec::from(b"/d/f".as_slice()), Vec::from(b"x\n".as_slice())),
        (Vec::from(b"/big".as_slice()), big),
        (Vec::from(b"/ck-ok".as_slice()), ck(MD5_ABC, "  /a.txt\n").into_iter().chain(ck(MD5_BIN, "  /raw.bin\n")).collect()),
        (Vec::from(b"/ck-bad".as_slice()), ck(MD5_ABC, "  /b.txt\n")),
        (
            Vec::from(b"/ck-many".as_slice()),
            ck(MD5_EMPTY, "  /a.txt\n")
                .into_iter()
                .chain(ck("00000000000000000000000000000000", "  /a.txt\n"))
                .chain(ck(MD5_ABC, "  /nope\n"))
                .collect(),
        ),
        (Vec::from(b"/ck-upper".as_slice()), ck("0BEE89B07A248E27C83FC3D5951213C1", "  /a.txt\n")),
        (
            Vec::from(b"/ck-grammar".as_slice()),
            ck(MD5_ABC, "  /a.txt  \n")
                .into_iter()
                .chain(ck(MD5_ABC, " * /a.txt\n"))
                .chain(ck(MD5_ABC, "  \n"))
                .collect(),
        ),
        (
            Vec::from(b"/ck-skip".as_slice()),
            ck(MD5_ABC, " \n")
                .into_iter()
                .chain(ck(MD5_ABC, "\n"))
                .chain(ck(" ", "0bee89b07a248e27c83fc3d5951213c1  /a.txt\n"))
                .chain(ck(MD5_ABC, "*/a.txt\n"))
                .chain(ck(MD5_ABC, "**/a.txt\n"))
                .chain(ck("# comment", "\n"))
                .chain(ck("", "\n"))
                .collect(),
        ),
        (Vec::from(b"/ck-mixed".as_slice()), ck(MD5_ABC, "  /a.txt\n").into_iter().chain(ck(MD5_ABC, "  /nope\n")).collect()),
    ])
}

pub(super) fn run(script: &str, stdin: &[u8], fuel: u64) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    let mut bad: Option<String> = None;
    let (code, _, _, out, err) = run_with_vfs(script.as_bytes(), stdin, &[], fuel, |v| {
        for (path, data) in fixtures() {
            if bad.is_none() {
                if let Err(m) = put(v, &path, &data) {
                    bad = Some(m);
                }
            }
        }
    });
    match bad {
        Some(m) => Err(m),
        None => Ok((code, out, err)),
    }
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
