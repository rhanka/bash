//! Lot L6b-3 S6: the help-topic index. Literal lookup, byte-ordered
//! iteration and L8a glob selection, checked against the recorded
//! `l6b3-s6/13-index` oracle expectations (case snapshots stay the
//! authority; the strings below are its `help -s` lines).
pub use sentropic_bash_kernel::glob;
pub use sentropic_bash_kernel::mem;

#[path = "../src/cmd/parts/topics.rs"]
mod topics;

use sentropic_bash_kernel::glob::{GlobError, GlobOptions};
use sentropic_bash_kernel::mem::{Budget, LimitId};
use topics::{for_each, index_of, lookup, select, TOPICS};

fn budget() -> Budget {
    Budget::root(LimitId::HEADROOM, 64 * 1024 * 1024).expect("root budget")
}

fn free() -> impl FnMut(u64) -> Result<(), ()> {
    |_| Ok(())
}

/// Runs one pattern selection and collects the emitted synopsis lines.
fn run(pattern: &[u8]) -> Result<(Vec<String>, usize), GlobError> {
    let b = budget();
    let mut lines: Vec<String> = Vec::new();
    let mut charge = free();
    let count = select(pattern, GlobOptions::default(), &b, &mut charge, |_, synopsis| {
        lines.push(synopsis.to_string());
    })?;
    Ok((lines, count))
}

fn lines(pattern: &[u8]) -> Vec<String> {
    match run(pattern) {
        Ok((lines, count)) => {
            assert_eq!(count, lines.len());
            lines
        }
        Err(e) => panic!("pattern {pattern:?}: {e:?}"),
    }
}

#[test]
fn table_is_sorted_ascii_and_synopsis_prefixed() {
    assert_eq!(TOPICS.len(), 59);
    for (i, &(name, synopsis)) in TOPICS.iter().enumerate() {
        assert!(!name.is_empty() && name.is_ascii(), "topic {name:?}");
        assert!(
            synopsis.starts_with(&format!("{name}: ")),
            "synopsis for {name:?}: {synopsis:?}"
        );
        if i > 0 {
            let prev = TOPICS[i - 1].0;
            assert!(prev.as_bytes() < name.as_bytes(), "order: {prev} < {name}");
        }
    }
    assert_eq!(TOPICS.first().map(|e| e.0), Some("."));
    assert_eq!(TOPICS.last().map(|e| e.0), Some("wait"));
}

#[test]
fn literal_lookup_is_exact() {
    assert_eq!(lookup(b"cd"), Some("cd: cd [-L|-P] [dir]"));
    assert_eq!(lookup(b"alias"), Some("alias: alias [-p] [name[=value] ... ]"));
    assert_eq!(lookup(b"false"), Some("false: false"));
    assert_eq!(lookup(b"true"), Some("true: true"));
    assert_eq!(
        lookup(b"history"),
        Some("history: history [-c] [-d offset] [n] or history -anrw [filename] or history -ps arg [arg...]")
    );
    assert_eq!(lookup(b"."), Some(".: . filename [arguments]"));
    assert_eq!(lookup(b":"), Some(":: : [arguments]"));
    assert_eq!(lookup(b"["), Some("[: [ arg... ]"));
    // Plain prefixes, unknown and differently-cased names are not topics.
    for miss in [&b"ec"[..], b"c", b"nosuch", b"missing", b"", b"CD", b"cd "] {
        assert_eq!(lookup(miss), None, "miss {miss:?}");
    }
    assert_eq!(lookup(&[0xff, 0xfe]), None);
    assert_eq!(lookup(b"help"), Some("help: help [-s] [pattern ...]"));
}

#[test]
fn index_of_agrees_with_lookup() {
    for (i, &(name, synopsis)) in TOPICS.iter().enumerate() {
        assert_eq!(index_of(name.as_bytes()), Some(i), "index of {name}");
        assert_eq!(lookup(name.as_bytes()), Some(synopsis), "lookup of {name}");
    }
    assert_eq!(index_of(b"missing"), None);
    assert_eq!(index_of(b""), None);
}

#[test]
fn for_each_walks_in_order_and_stops() {
    let mut seen: Vec<String> = Vec::new();
    for_each(|name, _| {
        seen.push(name.to_string());
        true
    });
    assert_eq!(seen.len(), TOPICS.len());
    assert_eq!(seen.first().map(|s| s.as_str()), Some("."));
    assert_eq!(seen.last().map(|s| s.as_str()), Some("wait"));

    let mut head: Vec<String> = Vec::new();
    for_each(|name, _| {
        head.push(name.to_string());
        head.len() < 3
    });
    assert_eq!(head, [".", ":", "["]);
}

#[test]
fn select_replays_the_recorded_index_case() {
    // `help -s 'e*'` (13-index step 1).
    assert_eq!(
        lines(b"e*"),
        [
            "echo: echo [-neE] [arg ...]",
            "enable: enable [-a] [-dnps] [-f filename] [name ...]",
            "eval: eval [arg ...]",
            "exec: exec [-cl] [-a name] [command [arguments ...]] [redirection ...]",
            "exit: exit [n]",
            "export: export [-fn] [name[=value] ...] or export -p",
        ]
    );
    // `help -s false true` (step 2, one selection per operand).
    assert_eq!(lines(b"false"), ["false: false"]);
    assert_eq!(lines(b"true"), ["true: true"]);
    // `help -s missing true` (step 3): no match, count zero.
    assert_eq!(lines(b"missing"), Vec::<String>::new());
    // `help -s alias` (step 4).
    assert_eq!(lines(b"alias"), ["alias: alias [-p] [name[=value] ... ]"]);
    // `help -s 'c?'` (step 5): exactly one two-letter c-topic.
    assert_eq!(lines(b"c?"), ["cd: cd [-L|-P] [dir]"]);
    // `help -s history` (step 6).
    assert_eq!(
        lines(b"history"),
        ["history: history [-c] [-d offset] [n] or history -anrw [filename] or history -ps arg [arg...]"]
    );
}

#[test]
fn select_wildcards_keep_table_order() {
    assert_eq!(
        lines(b"c*"),
        [
            "caller: caller [expr]",
            "cd: cd [-L|-P] [dir]",
            "command: command [-pVv] command [arg ...]",
            "compgen: compgen [-abcdefgjksuv] [-o option] [-A action] [-G globpat] [-W wordlist]  [-F function] [-C command] [-X filterpat] [-P prefix] [-S suffix] [word]",
            "complete: complete [-abcdefgjksuv] [-pr] [-DEI] [-o option] [-A action] [-G globpat] [-W wordlist]  [-F function] [-C command] [-X filterpat] [-P prefix] [-S suffix] [name ...]",
            "continue: continue [n]",
        ]
    );
    // Bracket class through the same L8a matcher.
    let bracket = lines(b"[eh]*");
    assert_eq!(bracket.len(), 9);
    assert_eq!(bracket.first().map(|s| s.as_str()), Some("echo: echo [-neE] [arg ...]"));
    assert_eq!(bracket.last().map(|s| s.as_str()), Some("history: history [-c] [-d offset] [n] or history -anrw [filename] or history -ps arg [arg...]"));
    // `*` selects the whole table in order, including `.`, `:` and `[`.
    let all = lines(b"*");
    assert_eq!(all.len(), TOPICS.len());
    for (line, &(_, synopsis)) in all.iter().zip(TOPICS.iter()) {
        assert_eq!(line, synopsis);
    }
    // Empty and prefix patterns select nothing.
    assert_eq!(lines(b""), Vec::<String>::new());
    assert_eq!(lines(b"ec"), Vec::<String>::new());
}

#[test]
fn select_propagates_glob_and_budget_failures() {
    let b = budget();
    let mut charge = free();
    let bad = select(b"[z-a]*", GlobOptions::default(), &b, &mut charge, |_, _| {});
    assert_eq!(bad, Err(GlobError::InvalidCharacterRange));

    // A starved budget refuses the compiled pattern instead of matching.
    let tiny = Budget::root(LimitId::HEADROOM, 8).expect("tiny budget");
    let mut charge = free();
    let starved = select(b"e*", GlobOptions::default(), &tiny, &mut charge, |_, _| {});
    assert!(matches!(starved, Err(GlobError::Mem(_))), "starved: {starved:?}");

    // A charge closure that always refuses fails the matcher with fuel.
    let b = budget();
    let mut refuse = |_| Err(());
    let fueled = select(b"*", GlobOptions::default(), &b, &mut refuse, |_, _| {});
    assert_eq!(fueled, Err(GlobError::FuelExhausted));
}
