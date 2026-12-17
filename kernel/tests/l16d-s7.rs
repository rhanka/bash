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
            } else if !path.ends_with(".ts") {
                // S1 owns type data. This fixture contains only one TS extension.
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
