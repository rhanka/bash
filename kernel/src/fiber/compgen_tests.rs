//! Native unit tests for `compgen` (L6b-1 slice S5, spec 7 item 6): wordlist pipeline per
//! step, generation order, exit matrix, `-F`/`-C` frames, and the candidate cap.
use super::super::case_tests::{run, run_with};
use crate::fiber::Status;
use crate::fs::Op;

fn wf(v: &crate::fs::Vfs, path: &'static [u8], data: &[u8]) {
    v.op(Op::WriteFile { path, data, offset: None, truncate: true, mode: Some(0o644), mtime_ms: None }).unwrap();
}

const KW_LIST: &str = "!\n[[\n]]\ncase\ndo\ndone\nelif\nelse\nesac\nfi\nfor\nfunction\nif\nin\nthen\ntime\nuntil\nwhile\n{\n}\n";

#[test]
fn wordlist_prefix_and_no_match_exit() {
    let (code, out, err) = run("compgen -W 'aa bb cc' -- a; echo rc:$?; compgen -W 'aa bb cc' -- zz; echo rc:$?");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "aa\nrc:0\nrc:1\n", ""));
}

#[test]
fn wordlist_no_operand_and_empty_list() {
    let (code, out, err) = run("compgen -W 'aa bb'; echo rc:$?; compgen -W ''; echo rc:$?; compgen -- a; echo rc:$?");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "aa\nbb\nrc:0\nrc:0\nrc:1\n", ""));
}

#[test]
fn wordlist_last_wins_and_extra_operands_ignored() {
    let (code, out, err) = run("compgen -W 'aa bb' -W 'cc dd' -- c; compgen -W 'aa bb cc' a zz; echo rc:$?");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "cc\naa\nrc:0\n", ""));
}

#[test]
fn glued_and_bundled_option_words_are_ignored() {
    let (code, out, err) = run("compgen -W'aa bb' -- b; echo rc:$?; compgen -fa -- ''; echo rc:$?; compgen -Afile -- a; echo rc:$?");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "rc:1\nrc:1\nrc:1\n", ""));
}

#[test]
fn scan_errors_unknown_action_and_option() {
    let (code, out, err) = run("compgen -A nosuchact -- x; echo rc:$?; compgen -o nosort; echo rc:$?; compgen -o nosuchopt; echo rc:$?");
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (0, "rc:2\nrc:2\nrc:2\n", "compgen: nosuchact: invalid action name\ncompgen: nosort: invalid option name\ncompgen: nosuchopt: invalid option name\n")
    );
}

#[test]
fn scan_errors_missing_option_values() {
    let (code, out, err) = run("compgen -W; echo rc:$?; compgen -F; echo rc:$?; compgen -A; echo rc:$?; compgen -o; echo rc:$?");
    assert_eq!(
        (code, out.as_str(), err.as_str()),
        (
            0,
            "rc:2\nrc:2\nrc:2\nrc:2\n",
            "compgen: -W: option requires an argument\ncompgen: -F: option requires an argument\ncompgen: -A: option requires an argument\ncompgen: -o: option requires an argument\n"
        )
    );
}

#[test]
fn unknown_options_and_g_are_ignored() {
    let (code, out, err) = run("compgen -Z -W 'aa' -- a; compgen --foo -W 'bb' -- b; compgen -G '/w' -W 'cc' -- c; compgen -Z; echo rc:$?");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "aa\nbb\ncc\nrc:0\n", ""));
}

#[test]
fn files_listing_includes_dotfiles_sorted() {
    let (code, _, _, out, err, _) = run_with("compgen -f -- /w/; echo rc:$?", &[], |v| {
        v.op(Op::Mkdir { path: b"/w/d", recursive: true, mode: Some(0o755) }).unwrap();
        wf(v, b"/w/f", b"x");
        wf(v, b"/w/.hid", b"");
        wf(v, b"/w/a.txt", b"");
    });
    assert_eq!((code, out.as_str(), err.as_str()), (0, "/w/.hid\n/w/a.txt\n/w/d\n/w/f\nrc:0\n", ""));
}

#[test]
fn files_dirpart_base_and_missing_directory() {
    let (code, _, _, out, err, _) = run_with(
        "compgen -f -- /w/d/; compgen -f -- /w/d/.; compgen -f -- /w/none/; echo rc:$?; compgen -f -- /w/d/..; echo rc:$?",
        &[],
        |v| {
            v.op(Op::Mkdir { path: b"/w/d", recursive: true, mode: Some(0o755) }).unwrap();
            wf(v, b"/w/d/k", b"");
            wf(v, b"/w/d/.h", b"");
        },
    );
    assert_eq!((code, out.as_str(), err.as_str()), (0, "/w/d/.h\n/w/d/k\n/w/d/.h\nrc:1\nrc:1\n", ""));
}

#[test]
fn dirnames_prints_before_default_with_duplicates_kept() {
    let (code, _, _, out, err, _) = run_with("compgen -o default -o dirnames -- /w/; echo rc:$?", &[], |v| {
        v.op(Op::Mkdir { path: b"/w/d", recursive: true, mode: Some(0o755) }).unwrap();
        wf(v, b"/w/f", b"");
    });
    assert_eq!((code, out.as_str(), err.as_str()), (0, "/w/d\n/w/d\n/w/f\nrc:0\n", ""));
}

#[test]
fn wordlist_expansion_substitutions_split_fields() {
    for (script, want) in [
        ("V='alpha beta'; compgen -W '$V gamma'", "alpha\nbeta\ngamma\n"),
        ("compgen -W '$(echo gen1 gen2)'", "gen1\ngen2\n"),
        ("compgen -W '$((1+2)) x'", "3\nx\n"),
        ("compgen -W 'pre$(echo hi)post'", "prehipost\n"),
    ] {
        let (code, out, err) = run(script);
        assert_eq!((code, out.as_str(), err.as_str()), (0, want, ""), "script: {script}");
    }
}

#[test]
fn wordlist_expansion_quotes_backslash_and_glob_literal() {
    for (script, want) in [
        ("compgen -W '\"a b\"'", "a\nb\n"),
        ("compgen -W 'x\\ y z'", "x y\nz\n"),
        ("compgen -W '*.txt'", "*.txt\n"),
    ] {
        let (code, out, err) = run(script);
        assert_eq!((code, out.as_str(), err.as_str()), (0, want, ""), "script: {script}");
    }
}

#[test]
fn wordlist_brace_comma_family() {
    let (code, out, err) = run("compgen -W 'a{b,c}d x{1,2,3}y {a,b} a{b}d a{b,c{d,e}}'");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "ab\ncd\nx1\n2\n3y\na\nb\na{b}d\nab\ncd\ne\n", ""));
}

#[test]
fn wordlist_tilde_rules() {
    let (code, out, err) = run("HOME=/h compgen -W '~/x ~ ~root'");
    assert_eq!((code, out.as_str(), err.as_str()), (0, "/h/x\n~\n~root\n", ""));
}

#[test]
fn wordlist_custom_ifs_splitting() {
    for (script, want) in [
        ("IFS=: compgen -W 'a:b c:d'", "a\nb c\nd\n"),
        ("IFS=: compgen -W 'a\\:b:c'", "a:b\nc\n"),
        ("IFS=: compgen -W 'x::y'", "x\ny\n"),
        ("IFS= compgen -W 'a b'", "a b\n"),
        ("compgen -W 'a:b c'", "a:b\nc\n"),
    ] {
        let (code, out, err) = run(script);
        assert_eq!((code, out.as_str(), err.as_str()), (0, want, ""), "script: {script}");
    }
}
