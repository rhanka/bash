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

