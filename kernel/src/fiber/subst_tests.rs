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
fn command_substitution_strips_newlines_and_keeps_status() {
    assert_eq!(out("x=$(printf 'a\\n\\n'); echo \"[$x]\""), "[a]\n");
    assert_eq!(out("x=$(exit 3); echo $?"), "3\n");
    assert_eq!(out("$(exit 5); echo $?"), "5\n");
    assert_eq!(out("echo `echo back`"), "back\n");
}

#[test]
fn command_substitution_nests_on_the_frame_stack() {
    assert_eq!(out("echo $(echo $(echo $(echo deep)))"), "deep\n");
    assert_eq!(out("x=1; y=$(x=2; echo $x); echo $x $y"), "1 2\n");
}

#[test]
fn command_substitution_splits_unquoted() {
    assert_eq!(out("for w in $(echo a b); do echo $w; done"), "a\nb\n");
    assert_eq!(out("set -- $(echo 'x  y'); echo $#"), "2\n");
}

#[test]
fn substitution_depth_cap_is_fatal() {
    let (code, _, err) = run_lim("echo $(echo $(echo $(echo x)))", &[("maxSubstitutionDepth", 2)]);
    assert_eq!(code, 126);
    assert!(!err.is_empty());
}

#[test]
fn file_shorthand_reads_the_vfs() {
    assert_eq!(out("echo hi > /f; echo \"$(</f)\""), "hi\n");
    assert_eq!(out("x=$(</nope); echo \"[$x] $?\""), "[] 1\n");
}

#[test]
fn process_substitution_reads_and_cleans_up() {
    assert_eq!(out("cat <(echo a) <(echo b)"), "a\nb\n");
    assert_eq!(out("echo <(true)"), "/dev/fd/63\n");
    assert_eq!(out("cat <(echo a); shopt -s nullglob; echo /dev/fd/*"), "a\n\n");
    assert_eq!(out("false; cat <(true); echo $?"), "0\n");
}

#[test]
fn output_process_substitution_drains_after_the_command() {
    assert_eq!(out("echo x > >(cat); echo st:$?"), "x\nst:0\n");
}

#[test]
fn process_substitution_cap_uses_file_descriptors() {
    let (code, _, _) = run_lim("cat <(echo a) <(echo b) <(echo c)", &[("maxFileDescriptors", 12)]);
    assert_eq!(code, 126);
}

#[test]
fn pathname_expansion_sorts_and_filters() {
    let setup = ": > /b; : > /a; : > /.h; : > /a.x; ";
    assert_eq!(out(&std::format!("{setup}echo /a*")), "/a /a.x\n");
    assert_eq!(out(&std::format!("{setup}echo /?")), "/a /b\n");
    assert_eq!(out(&std::format!("{setup}shopt -s dotglob; echo /.?")), "/.h\n");
    assert_eq!(out(&std::format!("{setup}echo z*; shopt -s nullglob; echo z*")), "z*\n\n");
    assert_eq!(out(&std::format!("{setup}GLOBIGNORE=/a; echo /?")), "/b\n");
}

#[test]
fn failglob_and_noglob() {
    let (code, o, err) = run_lim("shopt -s failglob; echo /nope*; echo after", &[]);
    assert_eq!((code, o.as_str()), (0, "after\n"));
    assert_eq!(err, "bash: no match: /nope*\n");
    assert_eq!(out(": > /q1; set -f; echo /q*"), "/q*\n");
}

#[test]
fn glob_operations_cap_is_fatal() {
    let (code, _, _) = run_lim("mkdir /g; : > /g/a; : > /g/b; : > /g/c; echo /g/*", &[("maxGlobOperations", 2)]);
    assert_eq!(code, 126);
}

#[test]
fn redirections_write_append_and_read() {
    assert_eq!(out("echo a > /f; echo b >> /f; cat < /f"), "a\nb\n");
    assert_eq!(out("{ echo a; echo b >&2; } &> /f; cat /f"), "a\nb\n");
    assert_eq!(out("echo gone > /dev/null; echo x 2>&1"), "x\n");
}

#[test]
fn redirection_errors_fail_closed() {
    let (_, o, err) = run_lim("x='a b'; echo hi > $x; echo s:$?", &[]);
    assert_eq!((o.as_str(), err.as_str()), ("s:1\n", "bash: $x: ambiguous redirect\n"));
    let (_, o, err) = run_lim("echo a {v}>/x; echo s:$?:$v", &[]);
    assert_eq!((o.as_str(), err.as_str()), ("a\ns:0:10\n", ""));
    assert_eq!(out("cat < /nope; echo s:$?"), "s:1\n");
}

#[test]
fn nounset_applies_to_redirect_targets_and_heredocs() {
    let (code, _, err) = run_lim("set -u; echo hi > $u", &[]);
    assert_eq!((code, err.as_str()), (1, "bash: u: unbound variable\n"));
    let (code, _, _) = run_lim("set -u; cat <<E\n$u\nE\n", &[]);
    assert_eq!(code, 1);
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

#[test]
fn arithmetic_splices_expansions_as_text() {
    assert_eq!(out("a=(1 2 3); x=4; echo $(( ${#a[@]} - 1 + ${a[1]} * ${x} ))"), "10\n");
    assert_eq!(out("set -- a b; s=abc; echo $(( ${#} + ${#s} ))"), "5\n");
    assert_eq!(out("y=x+1; x=2; echo $(( ${y}*3 )) \"$[${y}*2]\"; (( z = ${y}*3 )); echo $z"), "5 4\n5\n");
    assert_eq!(out("x=5; echo $(( \"${x}\" + ${u:-1} )) $(( $(echo 2)*`echo 3` ))"), "6 6\n");
    assert_eq!(run_lim("echo $(( ${u?boom} )); echo after", &[]).2, run_lim("echo ${u?boom}; echo after", &[]).2);
}

#[test]
fn random_is_seeded_and_seconds_follow_the_virtual_clock() {
    let first = out("echo $RANDOM $RANDOM $SECONDS");
    assert_eq!(first, out("echo $RANDOM $RANDOM $SECONDS"));
    assert!(first.ends_with(" 0\n"));
    assert_eq!(out("RANDOM=7; a=$RANDOM$RANDOM; RANDOM=7; b=$RANDOM$RANDOM; echo $((a==b)); SECONDS=9; echo $SECONDS $((SECONDS+1))"), "1\n9 10\n");
}

#[test]
fn declare_operands_and_array_elements_substitute() {
    assert_eq!(out("declare x=$(echo hi) y=\"$(echo a b)\"; f() { local v=$(echo in) w=$(false); echo $v $?; }; f; echo \"$x|$y\""), "in 0\nhi|a b\n");
    // L6a §5.1.2: `declare` on a readonly variable is fatal (was recoverable pre-L6a).
    assert_eq!(out("readonly r=1; declare r=$(echo q) s=$(echo 2); echo $? $r $s"), "");
    assert_eq!(out("a=( $(echo 1 2) x \"$(echo y z)\" `echo q` ); echo ${#a[@]} \"${a[3]}\""), "5 y z\n");
    assert_eq!(out("(( $(echo 2) > 1 )) && echo big; (( $(echo 0) )); echo $?"), "big\n1\n");
    let (_, _, err) = run_lim("declare -A m=( [k]=$(echo v) )", &[]);
    assert_eq!(err, "bash: substitution: not supported in this context\n");
}

#[test]
fn redirect_targets_report_braces_noclobber_and_length() {
    let (_, o, err) = run_lim("echo hi > {a,b}; echo $?; set -C; echo a > /nc; echo b > /nc; echo $?; echo c >| /nc; echo d >> /nc", &[]);
    assert_eq!(o, "1\n1\n");
    assert_eq!(err, "bash: {a,b}: ambiguous redirect\nbash: /nc: cannot overwrite existing file\n");
    let long = std::format!("echo hi > /{}", "a".repeat(1024));
    assert_eq!(run_lim(&long, &[]).2, "bash: redirection target: length limit exceeded (1024 bytes)\n");
}

#[test]
fn reference_glob_and_empty_word_rules() -> Result<(), String> {
    let setup = "cd /; : > ab; : > ac; : > k1; : > k2; ";
    for (script, want) in [
        (std::format!("{setup}echo a? a[^b] a[!b]; x='a[!b]'; echo $x a[\\!b]"), "ab ac ac ac\nac ab\n"),
        (std::format!("{setup}p=k; echo k{{1,2}}* $p{{1,2}}* {{k1,\"x\"}}* 'k'{{1,2}}*"), "k1 k2 k1 k2 k1 x* k1* k2*\n"),
        ("x=; printf '<%s>' $x \"$x\" ''$x ${x:-}'' $(true)\"\"; IFS=; printf '<%s>' ''$x; echo".into(), "<><>\n"),
        ("x=; set --; printf '<%s>' ''$@ \"$x\"'' $x''x; for i in ''$x; do echo n; done; echo".into(), "<><x>\n"),
    ] {
        let got = out(&script);
        if got != want {
            return Err(std::format!("{script}: got {got:?}, want {want:?}"));
        }
    }
    Ok(())
}
