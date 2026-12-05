//! Native tests of L4-3: substitutions, pathname expansion, redirections and pattern words.
use crate::fiber::syntax::{Ast, Command};
use crate::fiber::{Fiber, Opts, Step};
use crate::fs::Vfs;
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell};
use std::string::String;

const CEIL: u64 = 1 << 30;

fn spawn(script: &str, lim: &[(&str, u64)]) -> (Fiber, i32) {
    spawn_env(script, lim, &[])
}

fn spawn_env(script: &str, lim: &[(&str, u64)], env: &[(&[u8], &[u8], bool)]) -> (Fiber, i32) {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 0, overrides: lim, env, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let res = loop {
        match f.run(200_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("unexpected host call"),
        }
    };
    (f, res.exit)
}

fn run_lim(script: &str, lim: &[(&str, u64)]) -> (i32, String, String) {
    let (mut f, exit) = spawn(script, lim);
    let (mut out, mut err) = (std::vec::Vec::new(), std::vec::Vec::new());
    f.drain_output(false, 65536, |c| out.extend_from_slice(c));
    f.drain_output(true, 65536, |c| err.extend_from_slice(c));
    (exit, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned())
}

fn out(script: &str) -> String {
    run_lim(script, &[]).1
}

/// Expands the first argument of `: <word>` after running `setup`.
fn word(env: &[(&[u8], &[u8], bool)], word: &str, regex: bool) -> String {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config { profile: 0, env, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: b":", ..Opts::default() }).unwrap();
    let src = std::format!(": {word}");
    let ast = Ast::parse(src.as_bytes(), u64::MAX, &f.live, &mut |_| Ok(())).ok().unwrap();
    let w = ast.commands.iter().find_map(|c| match c {
        Command::Simple(s) => Some(ast.word_lists[s.args.range()][0]),
        _ => None,
    });
    let w = w.unwrap();
    let r = if regex { f.expand_regex_word(&ast, w) } else { f.expand_pattern_word(&ast, w) };
    String::from_utf8_lossy(&r.ok().unwrap()).into_owned()
}

#[test]
fn pattern_words_escape_quoted_parts() {
    assert_eq!(word(&[], "a*'b*'\"[c]\"", false), "a*b\\*\\[c\\]");
    assert_eq!(word(&[(b"v", b"x?", false)], "$v\"$v\"\\|", false), "x?x\\?\\|");
}

#[test]
fn regex_words_escape_only_backslash_and_tilde() {
    assert_eq!(word(&[], "a.'b.'\"c+\"\\.", true), "a.b.c+\\.");
    assert_eq!(word(&[(b"HOME", b"/h.x", true)], "~", true), "/h\\.x");
}
