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

