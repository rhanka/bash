//! Native tests of the `history` builtin (L6b-1 S4, spec section 5.5 plus the
//! oracle-pinned rulings recorded in cases 32-35).
use crate::fiber::{Fiber, Opts, Step};
use crate::fs::Vfs;
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell};
use std::string::String;

const CEIL: u64 = 1 << 30;

fn run(script: &str, env: &[(&[u8], &[u8], bool)]) -> Result<(i32, String, String, Option<bool>), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
    let vfs = KRc::try_new_in(
        Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?,
        &meta,
    )
    .map_err(|(_, e)| std::format!("{e:?}"))?;
    let cfg = Config { profile: 0, env, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| std::format!("{e:?}"))?;
    let mut fiber =
        Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() })
            .map_err(|e| std::format!("{e:?}"))?;
    let res = loop {
        match fiber.run(200_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err("unexpected host call".into()),
        }
    };
    let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
    fiber.drain_output(false, 65536, |c| out.extend_from_slice(c));
    fiber.drain_output(true, 65536, |c| err.extend_from_slice(c));
    let exported = res.env.get(b"BASH_HISTORY").map(|entry| entry.exported);
    Ok((res.exit, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned(), exported))
}

fn check_stdout(script: &str, env: &[(&[u8], &[u8], bool)], want: &str) -> Result<(), String> {
    let (_, got, ..) = run(script, env)?;
    if got == want {
        Ok(())
    } else {
        Err(std::format!("stdout mismatch for {script:?}: got {got:?}, want {want:?}"))
    }
}

const PRESET: &[(&[u8], &[u8], bool)] = &[(b"BASH_HISTORY", b"[\"a1\",\"b2\",\"c3\"]", false)];

#[test]
fn unset_lists_nothing_and_clear_creates_var() -> Result<(), String> {
    check_stdout(
        "history; echo rc:$?; history -s -c; echo rc:$?; echo ${BASH_HISTORY-unset}; \
         history -c; echo rc:$?; echo ${BASH_HISTORY-unset}; history; echo rc:$?",
        &[],
        "rc:0\nrc:0\nunset\nrc:0\n[]\nrc:0\n",
    )
}

#[test]
fn preset_list_all_and_counts() -> Result<(), String> {
    check_stdout(
        "history; history 99; history 1; history 0; history abc; history -3; history 1.5; history 2 extra",
        PRESET,
        "    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    2  b2\n    3  c3\n",
    )
}

#[test]
fn inert_flag_forms_list_without_side_effects() -> Result<(), String> {
    check_stdout(
        "history -a; history -r; history -w; history -n; history -d; history -p; history -s; history -z; history --; echo v:$BASH_HISTORY",
        PRESET,
        "    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\n    1  a1\n    2  b2\n    3  c3\nv:[\"a1\",\"b2\",\"c3\"]\n",
    )
}

#[test]
fn clear_only_for_exact_first_dash_c() -> Result<(), String> {
    let reset = "BASH_HISTORY='[\"x\",\"y\"]'; ";
    check_stdout(
        &std::format!(
            "{reset}history -c; echo v:$BASH_HISTORY; {reset}history -c extra; echo v:$BASH_HISTORY; \
             {reset}history -awrnpdsc; echo v:$BASH_HISTORY; {reset}history -clean; echo v:$BASH_HISTORY; \
             {reset}history -cc; echo v:$BASH_HISTORY; {reset}history -ac; echo v:$BASH_HISTORY; \
             {reset}history -s -c; echo v:$BASH_HISTORY; {reset}history 1 -c; echo v:$BASH_HISTORY"
        ),
        &[],
        "v:[]\nv:[]\n    1  x\n    2  y\nv:[\"x\",\"y\"]\n    1  x\n    2  y\nv:[\"x\",\"y\"]\n    1  x\n    2  y\nv:[\"x\",\"y\"]\n    1  x\n    2  y\nv:[\"x\",\"y\"]\n    1  x\n    2  y\nv:[\"x\",\"y\"]\n    2  y\nv:[\"x\",\"y\"]\n",
    )
}

#[test]
fn json_string_escapes_decode() -> Result<(), String> {
    check_stdout(
        "history",
        &[(b"BASH_HISTORY", b"[\"a\\nb\",\"q\\\"x\",\"back\\\\slash\",\"slash\\/y\",\"\\u0041\\u00e9\",\"pair\\ud83d\\ude00\"]", false)],
        "    1  a\nb\n    2  q\"x\n    3  back\\slash\n    4  slash/y\n    5  A\u{e9}\n    6  pair\u{1f600}\n",
    )
}

#[test]
fn json_lone_surrogates_become_replacement() -> Result<(), String> {
    check_stdout(
        "history",
        &[(b"BASH_HISTORY", b"[\"lone\\ud83dX\",\"low\\ude00\",\"\\ud83d\\u0041\"]", false)],
        "    1  lone\u{fffd}X\n    2  low\u{fffd}\n    3  \u{fffd}A\n",
    )
}

#[test]
fn json_nul_escape_prints_nul_byte() -> Result<(), String> {
    check_stdout("history", &[(b"BASH_HISTORY", b"[\"a\\u0000b\"]", false)], "    1  a\0b\n")
}

#[test]
fn json_numbers_use_js_formatting() -> Result<(), String> {
    check_stdout(
        "history",
        &[(b"BASH_HISTORY", b"[1,-1,1.5,0,-0,1e21,1e-7,123456789012345678,1e999,-1e999,0.1,100]", false)],
        "    1  1\n    2  -1\n    3  1.5\n    4  0\n    5  0\n    6  1e+21\n    7  1e-7\n    8  123456789012345680\n    9  Infinity\n   10  -Infinity\n   11  0.1\n   12  100\n",
    )
}

#[test]
fn json_literals_and_compound_entries() -> Result<(), String> {
    check_stdout(
        "history",
        &[(b"BASH_HISTORY", b"[true,false,null,[1,2],{\"a\":1},[],{},[1,[2,null],true]]", false)],
        "    1  true\n    2  false\n    3  null\n    4  1,2\n    5  [object Object]\n    6  \n    7  [object Object]\n    8  1,2,,true\n",
    )
}

#[test]
fn json_non_array_top_level_values() -> Result<(), String> {
    for value in [&b"{}"[..], b"{\"a\":1}", b"42", b"true", b"1.5"] {
        check_stdout("history; echo rc:$?", &[(b"BASH_HISTORY", value, false)], "rc:0\n")?;
    }
    check_stdout(
        "history; echo rc:$?; history 2; echo rc:$?",
        &[(b"BASH_HISTORY", b"\"text\"", false)],
        "    1  t\n    2  e\n    3  x\n    4  t\nrc:0\n    3  x\n    4  t\nrc:0\n",
    )
}

#[test]
fn json_top_level_string_indexes_utf16_units() -> Result<(), String> {
    check_stdout(
        "history; echo rc:$?; history 2; echo rc:$?; history 99; echo rc:$?",
        &[(b"BASH_HISTORY", "\"a\u{1f600}b\"".as_bytes(), false)],
        "    1  a\n    2  \u{fffd}\n    3  \u{fffd}\n    4  b\nrc:0\n    3  \u{fffd}\n    4  b\nrc:0\n    1  a\n    2  \u{fffd}\n    3  \u{fffd}\n    4  b\nrc:0\n",
    )?;
    check_stdout(
        "history; echo rc:$?; history 0; echo rc:$?",
        &[(b"BASH_HISTORY", "\"\u{1f600}\"".as_bytes(), false)],
        "    1  \u{fffd}\n    2  \u{fffd}\nrc:0\nrc:0\n",
    )
}

#[test]
fn json_top_level_null_reports_reference_diagnostic() -> Result<(), String> {
    let (code, out, err, _) = run("history; echo rc:$?", &[(b"BASH_HISTORY", b"null", false)])?;
    let want_err = "history: Cannot read properties of null (reading 'length')\n";
    if (code, out.as_str(), err.as_str()) == (0, "rc:1\n", want_err) {
        Ok(())
    } else {
        Err(std::format!("null top level: got code={code} out={out:?} err={err:?}"))
    }
}

#[test]
fn json_invalid_texts_list_nothing() -> Result<(), String> {
    for value in [
        &b"notjson"[..],
        b"",
        b"   ",
        b"[\"a\"] trailing",
        b"[\"a\",]",
        b"[1,2",
        b"[\"a\"]x",
        b"[\"a\tb\"]",
        b"[01]",
        b"{\"a\":}",
        b"nul",
        b"[1e]",
    ] {
        check_stdout("history; echo rc:$?", &[(b"BASH_HISTORY", value, false)], "rc:0\n")?;
    }
    check_stdout("history", &[(b"BASH_HISTORY", b"[ \"a\" , \"b\" ]", false)], "    1  a\n    2  b\n")
}

#[test]
fn json_deep_nesting_is_bounded() -> Result<(), String> {
    let deep = std::format!("[{}1{}]", "[".repeat(300), "]".repeat(300));
    check_stdout("history; echo rc:$?", &[(b"BASH_HISTORY", deep.as_bytes(), false)], "rc:0\n")?;
    let nested = std::format!("[{}1{}]", "[".repeat(10), "]".repeat(10));
    check_stdout("history", &[(b"BASH_HISTORY", nested.as_bytes(), false)], "    1  1\n")
}

#[test]
fn clear_preserves_exported_flag() -> Result<(), String> {
    let (_, _, _, exported) = run("export BASH_HISTORY='[\"a\"]'; history -c", &[])?;
    if exported != Some(true) {
        return Err(std::format!("exported after clear of exported var: {exported:?}"));
    }
    let (_, _, _, created) = run("history -c", &[])?;
    if created != Some(false) {
        return Err(std::format!("exported after clear creating the var: {created:?}"));
    }
    Ok(())
}
