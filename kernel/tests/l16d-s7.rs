use sentropic_bash_kernel::{cmd, fiber, glob, limits, mem};
#[path = "../src/cmd/parts/rg_ignore.rs"]
mod rg_ignore;

use core::task::Poll;
use fiber::Fail;
use mem::{Budget, LimitId, MemError};
use rg_ignore::{Rules, Source, Work};

type Test = Result<(), &'static str>;

fn budget() -> Result<Budget, &'static str> {
    Budget::root(LimitId(42), 512 * 1024).map_err(|_| "budget")
}

fn push(rules: &mut Rules, raw: &[u8], depth: usize) -> Test {
    rules
        .push(raw, depth, &mut |_| Ok(()))
        .map_err(|_| "compile")
}

// Give the matcher only one transition at a time, as at a fuel boundary.
fn decision(rules: &Rules, path: &[u8], dir: bool) -> Result<Option<bool>, &'static str> {
    let mut cursor = rules.start();
    let mut work = Work::new(&limits::Resolved::of_profile(0));
    loop {
        match rules.advance(&mut cursor, path, dir, &mut work, &mut |_| Ok(())) {
            Ok(Poll::Ready(result)) => return Ok(result),
            Ok(Poll::Pending) => continue,
            Err(_) => return Err("matching failed"),
        }
    }
}

#[test]
fn four_recorded_selections() -> Test {
    let case = include_str!("../../test/cases/l16d-s7/13-ignore-rules.case.json");
    let snap = include_str!("../../test/cases/l16d-s7/13-ignore-rules.snap.json");
    let b = budget()?;
    let mut ignores = Rules::new(Source::Ignore, &b);
    for prefix in ["\"/s/.gitignore\":\"", "\"/s/.ignore\":\""] {
        let data = case
            .split_once(prefix)
            .and_then(|(_, tail)| tail.split_once('"'))
            .ok_or("missing ignore data")?
            .0;
        for line in data.split("\\n") {
            push(&mut ignores, line.as_bytes(), 0)?;
        }
    }
    let mut globs = Rules::new(Source::Glob, &b);
    let pattern = case
        .split_once("-g '")
        .and_then(|(_, tail)| tail.split_once('\''))
        .ok_or("missing command glob")?
        .0;
    push(&mut globs, pattern.as_bytes(), 0)?;
    // S1 supplies the type globs. Only this extension occurs in case 13.
    let mut types = Rules::new(Source::Glob, &b);
    push(&mut types, b"*.ts", 0)?;
    let mut files = case
        .split("\"/s/")
        .skip(1)
        .filter_map(|s| s.split_once('"').map(|(path, _)| path))
        .collect::<Vec<_>>();
    files.sort_unstable();
    let mut observations = snap.split("\"stdout\": \"").skip(1);
    for mode in 0..4 {
        let mut output = String::new();
        for &path in &files {
            if mode < 2 {
                if mode == 0 && path.starts_with('.') {
                    continue;
                }
                if let Some((dir, _)) = path.split_once('/') {
                    if decision(&ignores, dir.as_bytes(), true)? == Some(false) {
                        continue;
                    }
                }
                if decision(&ignores, path.as_bytes(), false)? == Some(false) {
                    continue;
                }
            } else if mode == 2 {
                if decision(&globs, path.as_bytes(), false)? == Some(false) {
                    continue;
                }
            } else if decision(&types, path.as_bytes(), false)? != Some(true) {
                continue;
            }
            output.push_str(path);
            output.push_str("\\n");
        }
        let expected = observations
            .next()
            .and_then(|s| s.split_once('"'))
            .ok_or("stdout")?
            .0;
        if output != expected {
            return Err("selection differs from case 13");
        }
    }
    if observations.next().is_some() {
        return Err("uncovered observation");
    }
    Ok(())
}

#[test]
fn scoped_overrides_and_directory_cutoffs() -> Test {
    let b = budget()?;
    let mut rules = Rules::new(Source::Ignore, &b);
    for line in [
        "# skip",
        "",
        "*.ts",
        "build/\r",
        "\\#tag",
        "\\!literal",
        "file  ",
    ] {
        push(&mut rules, line.as_bytes(), 0)?;
    }
    let parent = rules.cutoff();
    push(&mut rules, b"!ok.ts", 1)?;
    push(&mut rules, b"/private", 1)?;
    for (path, directory, expected) in [
        ("d/ok.ts", false, Some(true)),
        ("d/more/ok.ts", false, Some(true)),
        ("d/bad.ts", false, Some(false)),
        ("d/build", true, Some(false)),
        ("d/build", false, None),
        ("d/private", false, Some(false)),
        ("d/more/private", false, None),
        ("d/#tag", false, Some(false)),
        ("!literal", false, Some(false)),
        ("file", false, Some(false)),
    ] {
        if decision(&rules, path.as_bytes(), directory)? != expected {
            return Err("wrong ignore decision");
        }
    }
    if parent != 5
        || rules.pop_to(parent)
        || !rules.pop_to(parent)
        || decision(&rules, b"sibling/ok.ts", false)? != Some(false)
        || decision(&rules, b"sibling/private", false)?.is_some()
        || !rules.default_include()
    {
        return Err("child rules leaked");
    }
    Ok(())
}

#[test]
fn ordered_command_globs() -> Test {
    let b = budget()?;
    let mut rules = Rules::new(Source::Glob, &b);
    push(&mut rules, b"!cache/*", 0)?;
    if !rules.default_include() || decision(&rules, b"cache/a/b", false)?.is_some() {
        return Err("negative glob or separator");
    }
    push(&mut rules, b"**/src/**/a[0-9]?.rs", 0)?;
    push(&mut rules, b"!a7*.rs", 0)?;
    push(&mut rules, b"src/a70.rs", 0)?;
    if rules.default_include() {
        return Err("positive glob must restrict files");
    }
    for (path, expected) in [
        ("src/a70.rs", Some(true)),
        ("src/sub/a70.rs", Some(false)),
        ("src/a42.rs", Some(true)),
        (".hidden/src/more/a42.rs", Some(true)),
        ("src/a42.rs/sub/a42.rs", Some(true)),
        ("src/a42.rs/sub", None),
        ("src/a.rs", None),
        ("cache/.x", Some(false)),
    ] {
        if decision(&rules, path.as_bytes(), false)? != expected {
            return Err("wrong glob decision");
        }
    }
    Ok(())
}

#[test]
fn exact_limits_and_interruption() -> Test {
    let b = budget()?;
    let mut rules = Rules::new(Source::Ignore, &b);
    push(&mut rules, b"**/**/**/**/**", 0)?;
    if !matches!(
        rules.push(b"**/**/**/**/**/**", 0, &mut |_| Ok(())),
        Err(Fail::GlobStarsCap)
    ) || !matches!(rules.push(b"x", 0, &mut |_| Err(())), Err(Fail::Work))
        || rules.cutoff() != 1
    {
        return Err("failed compile modified stack");
    }
    push(&mut rules, b"a/b", 0)?;
    let mut limits = limits::Resolved::of_profile(0);
    for cap in ["maxGlobOperations", "maxTraversalWork"] {
        limits.set(cap, 2);
        let mut work = Work::new(&limits);
        let mut cursor = rules.start();
        let mut tick = || rules.advance(&mut cursor, b"a/b", false, &mut work, &mut |_| Ok(()));
        if !matches!(tick(), Ok(Poll::Pending)) || !matches!(tick(), Ok(Poll::Ready(Some(false)))) {
            return Err("two ticks should suffice");
        }
        let error = rules.advance(
            &mut rules.start(),
            b"a/b",
            false,
            &mut work,
            &mut |_| Ok(()),
        );
        match error {
            Err(Fail::GlobLimit(2)) if cap == "maxGlobOperations" => {}
            Err(Fail::Mem(MemError::Limit(id))) if limits::name_of(id) == cap => {}
            _ => return Err("incorrect limit"),
        }
        limits.set(cap, 100);
    }
    // A directory visit leaves only one of the two required traversal ticks.
    limits.set("maxTraversalWork", 2);
    let mut work = Work::new(&limits);
    work.visit().map_err(|_| "directory visit")?;
    let mut cursor = rules.start();
    let mut tick = || rules.advance(&mut cursor, b"a/b", false, &mut work, &mut |_| Ok(()));
    if !matches!(tick(), Ok(Poll::Pending))
        || !matches!(tick(), Err(Fail::Mem(MemError::Limit(id))) if limits::name_of(id) == "maxTraversalWork")
    {
        return Err("directory visits and matching must share the traversal limit");
    }
    let before = b.used();
    let mut work = Work::new(&limits);
    let mut fuel = 1u64;
    let interrupted = rules.advance(&mut rules.start(), b"a/b", false, &mut work, &mut |n| {
        fuel = fuel.checked_sub(n).ok_or(())?;
        Ok(())
    });
    if !matches!(interrupted, Err(Fail::Work)) || b.used() != before {
        return Err("matcher ignored exhaustion or leaked scratch");
    }
    drop(rules);
    if b.used() != 0 {
        return Err("rules leaked");
    }
    let tiny = Budget::root(LimitId(43), 1).map_err(|_| "tiny budget")?;
    let mut rules = Rules::new(Source::Ignore, &tiny);
    if !matches!(
        rules.push(b"*", 0, &mut |_| Ok(())),
        Err(Fail::Mem(MemError::Limit(LimitId(43))))
    ) || tiny.used() != 0
    {
        return Err("allocation failure");
    }
    Ok(())
}

#[test]
fn missing_rules_binary_input_and_cancelled_cursor() -> Test {
    let b = budget()?;
    {
        let mut rules = Rules::new(Source::Ignore, &b);
        if decision(&rules, b"file", false)?.is_some() {
            return Err("empty stack");
        }
        push(&mut rules, &[b' '; 4096], 0)?;
        if !matches!(
            rules.push(&[b' '; 4097], 0, &mut |_| Ok(())),
            Err(Fail::Work)
        ) {
            return Err("oversized line");
        }
        push(&mut rules, b"ab\0cd", 0)?;
        if decision(&rules, b"ab", false)?.is_some() {
            return Err("NUL truncated the rule");
        }
        if decision(&rules, &[b'x'; 4096], false)?.is_some() {
            return Err("unexpected long basename match");
        }
        let mut work = Work::new(&limits::Resolved::of_profile(0));
        let oversized = rules.advance(
            &mut rules.start(),
            &[b'x'; 4097],
            false,
            &mut work,
            &mut |_| Ok(()),
        );
        if !matches!(oversized, Err(Fail::Work)) {
            return Err("oversized component");
        }
        push(&mut rules, b"**/file", 0)?;
        let mut work = Work::new(&limits::Resolved::of_profile(0));
        let mut cursor = rules.start();
        let step = rules.advance(&mut cursor, b"sub/file", false, &mut work, &mut |_| Ok(()));
        if !matches!(step, Ok(Poll::Pending)) {
            return Err("expected suspension");
        }
    }
    if b.used() != 0 {
        return Err("cancelled cursor leaked memory");
    }
    Ok(())
}

#[test]
fn invalid_ranges_keep_the_allowlist_and_stack_positions() -> Test {
    let b = budget()?;
    let mut globs = Rules::new(Source::Glob, &b);
    // just-bash 3.6.0 lists neither file for -g '[z-a]*', both for -g '[a-z]*'.
    for (pattern, expected) in [("[z-a]*", None), ("[a-z]*", Some(true))] {
        push(&mut globs, pattern.as_bytes(), 0)?;
        if globs.default_include() || globs.cutoff() != 1 {
            return Err("positive range lost its allowlist");
        }
        for file in [b"a", b"b"] {
            if decision(&globs, file, false)? != expected {
                return Err("range selection differs from oracle");
            }
        }
        if !globs.pop_to(0) || !globs.default_include() {
            return Err("allowlist survived pop");
        }
    }

    for source in [Source::Glob, Source::Ignore] {
        let mut rules = Rules::new(source, &b);
        push(&mut rules, b"a", 0)?;
        let parent = rules.cutoff();
        push(&mut rules, b"d/**/[z-a]*/file", 0)?;
        if rules.cutoff() != parent + 1
            || decision(&rules, b"d/sub/file", false)?.is_some()
            || decision(&rules, b"d", false)?.is_some()
            || decision(&rules, b"a", false)? != Some(source == Source::Glob)
            || !rules.pop_to(parent)
            || rules.cutoff() != parent
        {
            return Err("invalid segment matched a prefix or changed the parent stack");
        }
    }
    Ok(())
}
