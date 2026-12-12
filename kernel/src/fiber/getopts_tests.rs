//! Native tests of the `getopts` builtin (§5.3): cursor walks over
//! `OPTIND` / `__GETOPTS_CHARINDEX`, terminators, bad names, optstring
//! edges, and function-scope cursor sharing.
use super::super::*;
use crate::fs::Vfs;
use crate::shell::{Config, Shell};
use std::string::String;

const CEIL: u64 = 1 << 30;

fn run(script: &str) -> Result<(i32, String, String), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| format!("{e:?}"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let cfg = Config { profile: 1, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() })
        .map_err(|e| format!("{e:?}"))?;
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err("unexpected host call".into()),
        }
    };
    let mut out: Vec<u8> = Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    let mut err: Vec<u8> = Vec::new();
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    Ok((res.exit, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned()))
}

fn eq(got: (i32, String, String), want: (i32, &str, &str)) -> Result<(), String> {
    let w = (want.0, want.1.to_string(), want.2.to_string());
    if got == w {
        Ok(())
    } else {
        Err(format!("got {got:?} want {w:?}"))
    }
}

#[test]
fn getopts_basic_bundled_and_attached_loops() -> Result<(), String> {
    eq(
        run("set -- -a -b val -c rest; OPTIND=1; __GETOPTS_CHARINDEX=; while getopts \"ab:c\" o; do echo \"o:$o:$OPTARG:$OPTIND\"; done; echo \"final:$o:$OPTARG:$OPTIND:$@\"; set -- -abval; OPTIND=1; __GETOPTS_CHARINDEX=; while getopts \"ab:c\" o; do echo \"b2:$o:$OPTARG:$OPTIND:$__GETOPTS_CHARINDEX\"; done; echo \"end2:$OPTIND\"")?,
        (0, "o:a::2\no:b:val:4\no:c::5\nfinal:?::5:-a -b val -c rest\nb2:a::1:2\nb2:b:val:2:0\nend2:2\n", ""),
    )
}

#[test]
fn getopts_verbose_errors_continue_scan() -> Result<(), String> {
    eq(
        run("set -- -x; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"u:$?:$o:$OPTARG:$OPTIND\"; getopts \"a\" o; echo \"e:$?:$o:$OPTARG:$OPTIND\"; set -- -b; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"b:\" o; echo \"m:$?:$o:$OPTARG:$OPTIND\"; set -- -x -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"c1:$?:$o:$OPTIND\"; getopts \"a\" o; echo \"c2:$?:$o:$OPTIND\"")?,
        (
            0,
            "u:0:?::2\ne:1:?::2\nm:0:?::2\nc1:0:?:2\nc2:0:a:3\n",
            "bash: illegal option -- x\nbash: option requires an argument -- b\nbash: illegal option -- x\n",
        ),
    )
}

#[test]
fn getopts_silent_mode_results() -> Result<(), String> {
    eq(
        run("set -- -x -b; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \":ab:\" o; echo \"1:$?:$o:$OPTARG:$OPTIND\"; getopts \":ab:\" o; echo \"2:$?:$o:$OPTARG:$OPTIND\"; getopts \":ab:\" o; echo \"3:$?:$o:$OPTARG:$OPTIND\"; set -- -b; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \":b:\" o; echo \"m:$?:$o:$OPTARG:$OPTIND\"")?,
        (0, "1:0:?:x:2\n2:0:::b:3\n3:1:?::3\nm:0:::b:2\n", ""),
    )
}

#[test]
fn getopts_terminators_and_explicit_args() -> Result<(), String> {
    eq(
        run("OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"ab\" o -a -b; echo \"1:$?:$o:$OPTIND\"; getopts \"ab\" o -a -b; echo \"2:$?:$o:$OPTIND\"; set -- -- -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"dd:$?:$o:$OPTIND\"; getopts \"a\" o; echo \"dd2:$?:$o:$OPTIND\"; set -- - -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"dash:$?:$o:$OPTIND\"; set -- word -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"nw:$?:$o:$OPTIND\"; set -- -+ -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"+a\" o; echo \"p1:$?:$o:$OPTIND\"; getopts \"+a\" o; echo \"p2:$?:$o:$OPTIND\"")?,
        (0, "1:0:a:2\n2:0:b:3\ndd:1:?:2\ndd2:0:a:3\ndash:1:?:1\nnw:1:?:1\np1:0:+:2\np2:0:a:3\n", ""),
    )
}

#[test]
fn getopts_cursor_clamps_and_hand_set_index() -> Result<(), String> {
    eq(
        run("set -- -abc; OPTIND=1; __GETOPTS_CHARINDEX=3; getopts \"abc\" o; echo \"h:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"; set -- -a; OPTIND=abc; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"abc:$?:$o:$OPTARG:$OPTIND:${__GETOPTS_CHARINDEX-unset}\"; set -- -a; OPTIND=1x; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"px:$?:$o:$OPTARG:$OPTIND:$__GETOPTS_CHARINDEX\"; set -- -a; OPTIND=; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"em:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"; set -- -a; OPTIND=0; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"z:$?:$o:$OPTIND\"; set -- -a; OPTIND=99; __GETOPTS_CHARINDEX=; getopts \"a\" o; echo \"big:$?:$o:$OPTARG:$OPTIND:$__GETOPTS_CHARINDEX\"; set -- -ab -c; OPTIND=1; __GETOPTS_CHARINDEX=abc; getopts \"abc\" o; echo \"adv:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"")?,
        (0, "h:0:c:2:0\nabc:1:?::abc:\npx:0:a::2:0\nem:0:a:2:0\nz:0:a:2\nbig:1:?::2:0\nadv:0:c:3:0\n", ""),
    )
}

#[test]
fn getopts_utf8_option_cursor_is_scalar_index() -> Result<(), String> {
    eq(
        run("set -- -éx; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"éx\" o; echo \"u1:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"; getopts \"éx\" o; echo \"u2:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"")?,
        (0, "u1:0:é:1:2\nu2:0:x:2:0\n", ""),
    )
}

#[test]
fn getopts_bad_names_consume_and_usage_writes_nothing() -> Result<(), String> {
    eq(
        run("set -- -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" 1bad; echo \"b1:$?:$OPTIND:$OPTARG:$__GETOPTS_CHARINDEX\"; set -- -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" arr[0]; echo \"b2:$?:$OPTIND:$OPTARG\"; OPTIND=7; getopts; echo \"u0:$?:$OPTIND\"; getopts \"a\"; echo \"u1:$?:$OPTIND\"; readonly ro=preset; set -- -a; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a\" ro; echo \"ro:$?:$ro:$OPTIND\"")?,
        (
            0,
            "b1:2:2::0\nb2:2:2:\nu0:1:7\nu1:1:7\nro:0:a:2\n",
            "bash: getopts: usage: getopts optstring name [arg ...]\nbash: getopts: usage: getopts optstring name [arg ...]\n",
        ),
    )
}

#[test]
fn getopts_optstring_edges() -> Result<(), String> {
    eq(
        run("set -- -ax -b; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"a::b\" o; echo \"1:$?:$o:$OPTARG:$OPTIND\"; getopts \"a::b\" o; echo \"2:$?:$o:$OPTARG:$OPTIND\"; set -- -Wfoo; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"W;\" o; echo \"w1:$?:$o:$OPTARG:$OPTIND:$__GETOPTS_CHARINDEX\"; getopts \"W;\" o; echo \"w2:$?:$o:$OPTARG:$OPTIND:$__GETOPTS_CHARINDEX\"; set -- -a -b; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"\" o; echo \"e1:$?:$o:$OPTARG:$OPTIND\"; getopts \"\" o; echo \"e2:$?:$o:$OPTARG:$OPTIND\"")?,
        (
            0,
            "1:0:a:x:2\n2:0:b::3\nw1:0:W::1:2\nw2:0:?::1:3\ne1:0:?::2\ne2:0:?::3\n",
            "bash: illegal option -- f\nbash: illegal option -- a\nbash: illegal option -- b\n",
        ),
    )
}

#[test]
fn getopts_optind_unicode_whitespace_prefix() -> Result<(), String> {
    eq(
        run("set -- -a -b; OPTIND=\" 1\"; __GETOPTS_CHARINDEX=; getopts \"ab\" o; echo \"1:$?:$o:$OPTIND\"; set -- -a -b; OPTIND=\" 2\"; __GETOPTS_CHARINDEX=; getopts \"ab\" o; echo \"2:$?:$o:$OPTIND\"; set -- -a -b; OPTIND=\" 1\"; __GETOPTS_CHARINDEX=; getopts \"ab\" o; echo \"ls:$?:$o\"; set -- -a -b; OPTIND=\"1\"; __GETOPTS_CHARINDEX=; getopts \"ab\" o; echo \"nel:$?:$o:${#OPTIND}\"; set -- -a -b; OPTIND=\"﻿1\"; __GETOPTS_CHARINDEX=; getopts \"ab\" o; echo \"bom:$?:$o\"; set -- -ab; OPTIND=1; __GETOPTS_CHARINDEX=\" 2\"; getopts \"ab\" o; echo \"ci:$?:$o:$OPTIND:$__GETOPTS_CHARINDEX\"")?,
        (0, "1:0:a:2\n2:0:b:3\nls:0:a\nnel:1:?:2\nbom:0:a\nci:0:b:2:0\n", ""),
    )
}

#[test]
fn getopts_function_scope_shared_cursor() -> Result<(), String> {
    eq(
        run("f(){ local OPTIND; OPTIND=1; set -- -x -y; while getopts \"xy\" q; do echo \"in:$q\"; done; }; set -- -ab -c; OPTIND=1; __GETOPTS_CHARINDEX=; getopts \"abc\" o; echo \"o1:$o:$OPTIND:$__GETOPTS_CHARINDEX\"; f; echo \"mid:$OPTIND:$__GETOPTS_CHARINDEX\"; getopts \"abc\" o; echo \"o2:$o:$OPTIND:$__GETOPTS_CHARINDEX\"; getopts \"abc\" o; echo \"o3:$o:$OPTIND\"; set -- -a -b; OPTIND=1; __GETOPTS_CHARINDEX=; out=$(getopts \"ab\" o; echo \"sub:$o:$OPTIND\"); echo \"cap:$out:$OPTIND\"")?,
        (0, "o1:a:1:2\nin:y\nmid:1:0\no2:a:1:2\no3:b:2\ncap:sub:a:2:1\n", ""),
    )
}

#[test]
fn getopts_wide_cursor_is_not_truncated() -> Result<(), String> {
    eq(
        run("OPTIND=1; __GETOPTS_CHARINDEX=4294967297; getopts abc o -ab -c; echo \"$?:$o:$OPTIND\"")?,
        (0, "0:c:3\n", ""),
    )
}

fn run_args(script: &str, args: &[&[u8]], work: u64) -> Result<(i32, Option<String>, String, String), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| format!("{e:?}"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let cfg = Config { profile: 1, overrides: &[("maxWorkUnits", work)], ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), args, ..Opts::default() })
        .map_err(|e| format!("{e:?}"))?;
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err("unexpected host call".into()),
        }
    };
    let mut out: Vec<u8> = Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    let mut err: Vec<u8> = Vec::new();
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    let lim = res.limit_name.as_ref().map(|s| String::from(s.as_str()));
    Ok((res.exit, lim, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned()))
}

#[test]
fn getopts_separate_argument_is_charged_before_writing_state() -> Result<(), String> {
    // The 16384-byte separate argument alone costs 65 units, above the budget
    // of 40, so the charge must fail the call before any state is written.
    let large = "x".repeat(16384);
    let script = "OPTIND=1; __GETOPTS_CHARINDEX=; getopts 'b:' o";
    let got = run_args(script, &[b"-b", large.as_bytes()], 40)?;
    if got != (126, Some("maxWorkUnits".to_string()), String::new(), "bash: execution: aggregate work limit exceeded (40)\n".to_string()) {
        return Err(format!("large separate argument: got {got:?}"));
    }
    let got = run_args(script, &[b"-b", b"v"], 40)?;
    if got != (0, None, String::new(), String::new()) {
        return Err(format!("small separate argument: got {got:?}"));
    }
    Ok(())
}
