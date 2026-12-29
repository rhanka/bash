use super::*;
use crate::{fs::Vfs, mem::testing, shell::Config};

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn spawn(script: &[u8], overrides: &[(&str, u64)]) -> Result<Fiber, &'static str> {
    spawn_with_coverage(script, overrides, false)
}

fn spawn_with_coverage(script: &[u8], overrides: &[(&str, u64)], coverage: bool) -> Result<Fiber, &'static str> {
    let ceiling = 1 << 30;
    testing::reset(ceiling);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
    let volume = Vfs::create(1 << 20, LimitId::new(30)).map_err(|_| "volume")?;
    let vfs = KRc::try_new_in(volume, &meta).map_err(|_| "vfs")?;
    let cfg = Config { profile: 1, grants: G_CUSTOM, custom_commands: &["foo"], overrides, coverage, ..Config::default() };
    let shell = Shell::create(vfs, &cfg, ceiling).map_err(|_| "shell")?;
    let shell = KRc::try_new_in(shell, &meta).map_err(|_| "owner")?;
    Fiber::spawn(shell, None, &Opts { script, ..Opts::default() }).map_err(|_| "fiber")
}

fn finish(f: &mut Fiber, fuel: u64) -> Result<ExecResult, &'static str> {
    for _ in 0..1000 {
        let before = f.work.get();
        let step = f.run(fuel);
        // One crossing shared call (s_last) may pass the slice. Finishing releases the machine.
        let cap = before.saturating_add(fuel.max(16).saturating_mul(16)).saturating_add(f.vm.bc.s_last);
        if f.work.get() > cap && !matches!(step, Step::Done(_)) { return Err("slice overrun"); }
        match step {
            Step::Done(result) => return Ok(result),
            // A custom command leaves a long IFS behind for the next split word.
            Step::Host { mut epoch, .. } => loop {
                f.assign_variable(epoch, b"IFS", &[b':'; 4096], None).map_err(|_| "assign")?;
                match f.resume(epoch, Outcome::CommandExit(0)).map_err(|_| "resume")? {
                    Step::Done(result) => return Ok(result),
                    Step::Host { epoch: next, .. } => epoch = next,
                    Step::OutOfFuel => break,
                }
            },
            Step::OutOfFuel => {}
        }
    }
    Err("no progress")
}

#[test]
fn alias_coverage_chains_only_the_tail_invocation() -> Test {
    let echo = crate::cmd::coverage_id("bash:builtin:echo").ok_or("missing echo coverage ID")?;
    let printf =
        crate::cmd::coverage_id("bash:builtin:printf").ok_or("missing printf coverage ID")?;
    let script = b"shopt -s expand_aliases; alias n='echo nested'; \
        alias m='n early one; n middle; n tail'; m $(printf sub)";
    let mut f = spawn_with_coverage(script, &[], true)?;
    let (mut last_child, mut children) = (None, 0);
    for _ in 0..4000 {
        match f.run(1) {
            Step::Done(result) => {
                if result.exit != 0 {
                    return Err("alias coverage chain exited nonzero");
                }
                if children != 3 {
                    return Err("alias coverage chain expected three child invocations");
                }
                // Both frames can pop in one slice. The parent's rotation leaves
                // the substitution's printf hit immediately before the tail echo hit.
                let propagated = f
                    .coverage
                    .as_slice()
                    .iter()
                    .copied()
                    .filter(|&id| id == echo || id == printf)
                    .eq([echo, echo, printf, echo]);
                if !propagated {
                    return Err("alias coverage endpoint did not propagate to the parent tail");
                }
                if output(&f) != b"nested early one\nnested middle\nnested tail sub\n" {
                    return Err("alias coverage chain produced unexpected output");
                }
                return Ok(());
            }
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err("unexpected host request"),
        }
        if let [parent, child] = f.vm.alias_cov_stack.as_slice() {
            if last_child != Some(child.prog) {
                last_child = Some(child.prog);
                children += 1;
            }
            if parent.chained != (children == 3) {
                return Err("chained the wrong alias invocation");
            }
            if children < 3 && parent.dispatch_at != 0 {
                return Err("marked the parent before its tail invocation");
            }
            if children == 3 && parent.dispatch_at != child.dispatch_at {
                return Err("missing chain endpoint");
            }
        }
    }
    Err("alias coverage chain did not finish")
}

#[test]
fn alias_coverage_marks_only_the_negated_tail_dispatch() -> Test {
    let echo = crate::cmd::coverage_id("bash:builtin:echo").ok_or("missing echo coverage ID")?;
    for script in [
        b"shopt -s expand_aliases; alias m='echo one; ! echo two'; m $(echo sub)".as_slice(),
        b"shopt -s expand_aliases; alias m='echo one && ! echo two'; m $(echo sub)",
    ] {
        let mut f = spawn_with_coverage(script, &[], true)?;
        let mut marked = false;
        let mut exit = None;
        for _ in 0..4000 {
            match f.run(1) {
                Step::Done(result) => {
                    exit = Some(result.exit);
                    break;
                }
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err("unexpected host request"),
            }
            if let [rec] = f.vm.alias_cov_stack.as_slice() {
                if rec.dispatch_at == 0 { continue; }
                // Dispatch records its endpoint before adding the builtin hit.
                // Only the first echo's hit should precede the endpoint inside the alias.
                let before_dispatch = f.coverage.as_slice().get(rec.entered_at..rec.dispatch_at)
                    .ok_or("invalid alias dispatch endpoint")?;
                if before_dispatch.iter().filter(|&&id| id == echo).count() != 1 {
                    return Err("marked the wrong alias invocation");
                }
                marked = true;
            }
        }
        if exit != Some(1) || output(&f) != b"one\ntwo sub\n" {
            return Err("negated alias did not finish with the expected output and status");
        }
        if !marked { return Err("negated alias tail was not marked"); }
    }
    Ok(())
}

#[test]
fn slices_preserve_ticks_and_command_starts() -> Test {
    for script in [b"echo hi".as_slice(), b"echo one; echo two", b"cat"] {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            if script == b"cat" {
                f.write_stdin(&[b'x'; 16384], true).map_err(|_| "stdin")?;
            }
            let before = f.work.get();
            if !matches!(f.run(0), Step::OutOfFuel) || before != f.work.get()
                || f.work.cmds.get() != 0 || f.script.is_none() { return Err("zero fuel"); }
            let result = finish(&mut f, fuel)?;
            let seen = (f.work.get(), f.work.cmds.get(), f.stdout.len());
            if result.exit != 0 || first.is_some_and(|v| v != seen) { return Err("slicing"); }
            if script == b"cat" && seen.2 != 16384 { return Err("short read"); }
            first = Some(seen);
        }
    }
    Ok(())
}

#[test]
fn work_refusal_is_exact_and_does_not_restart_invocation() -> Test {
    let ticks = {
        let mut f = spawn(b"echo hi", &[])?;
        finish(&mut f, 1)?;
        f.work.get()
    };
    for limit in [ticks.saturating_sub(1), ticks, ticks.saturating_add(1)] {
        for fuel in FUELS {
            let mut f = spawn(b"echo hi", &[("maxWorkUnits", limit)])?;
            let result = finish(&mut f, fuel)?;
            if f.work.get() > limit || f.work.cmds.get() != 1 { return Err("work meter"); }
            if limit < ticks {
                if result.exit != 126 || result.limit_name.as_ref().map(KString::as_str) != Some("maxWorkUnits") {
                    return Err("hard refusal");
                }
            } else if result.exit != 0 { return Err("last ticks"); }
        }
    }
    Ok(())
}

#[test]
fn overflow_cannot_wrap_into_a_fresh_slice() -> Test {
    let mut f = spawn(b"foo", &[])?;
    f.work.set(u64::MAX);
    if !matches!(f.charge_work(1), Err(Fail::Work)) { return Err("counter wrapped"); }
    let result = finish(&mut f, u64::MAX)?;
    if result.exit != 126 || f.work.get() != u64::MAX || f.work.cmds.get() != 0 {
        return Err("work limit");
    }
    Ok(())
}

#[test]
fn suspended_native_frame_and_vm_are_released_exactly_once() -> Test {
    struct Probe(KRc<Cell<u8>>);
    impl CmdFrame for Probe {
        fn resume(&mut self, _: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            Ok(CmdPoll::Yield)
        }
        fn release(&mut self) {
            self.0.set(self.0.get().saturating_add(1));
        }
    }
    for cancel in [false, true] {
        let mut f = spawn(b"cat", &[])?;
        let seen = KRc::try_new_in(Cell::new(0), &f.scratch).map_err(|_| "counter")?;
        let frame = KBox::try_new_in(Probe(seen.clone()), &f.live).map_err(|_| "frame")?;
        f.active = Some(crate::cmd::dyn_frame(frame));
        if !matches!(f.run(1), Step::OutOfFuel) || seen.get() != 0 { return Err("early release"); }
        if cancel {
            let r = f.cancel(CancelReason::Aborted);
            f.cancel(CancelReason::Deadline);
            if seen.get() != 1 || r.status != Status::Aborted || f.active.is_some()
                || f.vm.cur.is_some() || f.vm.bc.chunk.is_some() { return Err("cancel"); }
        }
        drop(f);
        if seen.get() != 1 { return Err("release count"); }
    }
    Ok(())
}

#[test]
fn cancelling_a_partial_read_retains_prior_bytes_and_discards_the_cursor() -> Test {
    let mut f = spawn(b"cat", &[])?;
    f.write_stdin(&[b'a'; 16384], true).map_err(|_| "stdin")?;
    for _ in 0..100 {
        if !matches!(f.run(1), Step::OutOfFuel) { return Err("read did not yield"); }
        if f.active.is_some() && !f.stdout.is_empty() { break; }
    }
    let bytes = f.stdout.len();
    if bytes == 0 || bytes >= 16384 || f.work.cmds.get() != 1 { return Err("read progress"); }
    let r = f.cancel(CancelReason::Aborted);
    if r.status != Status::Aborted || f.active.is_some() || !f.stdin.is_empty()
        || !matches!(f.run(1), Step::Done(_)) || f.stdout.len() != bytes { return Err("read cleanup"); }
    Ok(())
}

#[test]
fn cursor_bounds_tokens_and_bytes_per_poll_across_long_inputs() -> Test {
    let mut long = std::vec::Vec::from(&b"echo "[..]);
    long.extend(core::iter::repeat_n(b'x', 4096));
    let many = b"echo a b c d e f g h i j k l m n o p q r s t u v w x";
    for (script, expect_len) in [(long.as_slice(), 4097u64), (many.as_slice(), 48)] {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            for _ in 0..4000 {
                let (at, count, w) = (f.vm.bc.front.lex.at, f.vm.bc.front.lex.count, f.work.get());
                let step = f.run(fuel);
                if f.work.get() > w.saturating_add(fuel.saturating_mul(16)) { return Err("slice overrun"); }
                if fuel == 1 && f.vm.bc.chunk.is_none() && matches!(step, Step::OutOfFuel)
                    && (f.vm.bc.front.lex.at.saturating_sub(at) > 2048 || f.vm.bc.front.lex.count.saturating_sub(count) > 8) {
                    return Err("quantum bound");
                }
                if let Step::Done(res) = step {
                    let seen = (res.exit, f.work.get(), f.work.cmds.get(), f.stdout.len());
                    if seen.0 != 0 || seen.3 != expect_len || first.is_some_and(|v| v != seen) { return Err("cursor parity"); }
                    first = Some(seen); break;
                }
            }
            if first.is_none() { return Err("unfinished"); }
        }
    }
    Ok(())
}

#[test]
fn late_errors_and_exact_work_limits_precede_effects() -> Test {
    let mut late_syn = std::vec::Vec::from(&b"foo; echo "[..]);
    late_syn.extend(core::iter::repeat_n(b'x', 4096));
    let mut late_q = std::vec::Vec::from(&b"foo; echo '"[..]);
    late_q.extend(core::iter::repeat_n(b'x', 4096));
    let mut late_unsup = late_syn.clone();
    late_syn.extend_from_slice(b"; ("); late_unsup.extend_from_slice(b"; echo ~");
    for script in [late_syn.as_slice(), late_q.as_slice(), late_unsup.as_slice(), b"foo; echo a b c d e f g h; ;"] {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || first.is_some_and(|w| w != f.work.get()) { return Err("late err"); }
            first = Some(f.work.get());
        }
    }
    let long_echo = late_syn.get(5..4106).ok_or("slice")?;
    for script in [b"echo a b c d e f g h i j".as_slice(), long_echo] {
        let ticks = { let mut f = spawn(script, &[])?; finish(&mut f, 1)?; f.work.get() };
        for limit in [10, ticks - 1, ticks, ticks + 1] {
            for fuel in FUELS {
                let mut f = spawn(script, &[("maxWorkUnits", limit)])?;
                let r = finish(&mut f, fuel)?;
                if f.work.get() > limit || (limit < ticks && (r.exit != 126 || r.limit_name.as_ref().map(KString::as_str) != Some("maxWorkUnits"))) { return Err("work"); }
                if limit == 10 && f.work.cmds.get() != 0 { return Err("early cmd"); }
                if limit >= ticks && r.exit != 0 { return Err("exact work"); }
            }
        }
    }
    Ok(())
}

fn output(f: &Fiber) -> std::vec::Vec<u8> {
    f.stdout.chunks().flatten().copied().collect()
}

// Each script must give the same streams, ticks and command starts at every
// fuel, with no slice above its 16-tick credit, including 4 KiB split values.
#[test]
fn words_lists_branches_and_loops_agree_at_every_slice() -> Test {
    let long = [b"x=".as_slice(), &[b'y'; 4000], b"' z'; echo $x \"$x\""].concat();
    let want = [&[b'y'; 4000][..], b" z ", &[b'y'; 4000], b" z\n"].concat();
    let star = [b"x='*".as_slice(), &[b'a'; 4000], b"'; echo \"$x\" $?"].concat();
    let want2 = [b"*".as_slice(), &[b'a'; 4000], b" 0\n"].concat();
    let (c4, c8) = [4096, 8192].map(|n| [b"for IFS in '".as_slice(), &std::vec![b':'; n], b"'; do echo $? $#; done"].concat()).into();
    let cases: [(&[u8], i32, &[u8], &[(&str, u64)]); 25] = [
        (b"x='a  b'; echo $x \"$x\" ${x}c", 0, b"a b a  b a bc\n", &[]),
        (b"x=; echo \"\" $x \"$x\" a$x", 0, b"  a\n", &[]),
        (b"IFS=:; x=a::b; for i in $x; do echo \"[$i]\"; done; echo $?", 0, b"[a]\n[]\n[b]\n0\n", &[]),
        (b"false && echo a || echo b; true || echo c; echo $?", 0, b"b\n0\n", &[]),
        (b"if false; then echo a; elif cat /none; then echo b; else echo c; fi; if false; then echo d; fi; echo $?", 0, b"c\n0\n", &[]),
        (b"i=; for n in 1 2 3; do i=$i$n; done; echo $i; while false; do echo; done; echo $?", 0, b"123\n0\n", &[]),
        (b"until true; do echo; done; echo \"$#\" \"$@\"", 0, b"0\n", &[]),
        (&long, 0, &want, &[]),
        (b"while true; do echo; done", 126, b"\n\n\n", &[("maxLoopIterations", 3)]),
        (b"for i in a b c d; do echo $i; done", 126, b"a\nb\nc\n", &[("maxLoopIterations", 3)]),
        (b"for i in 1 2 3; do echo $i; done", 126, b"1\n2\n", &[("maxCommandCount", 3)]),
        (b"for i in 1 2 3; do echo $i; done", 0, b"1\n2\n3\n", &[("maxCommandCount", 4)]),
        // Review rows: multiline quoted words and long IFS values from every source.
        (&star, 0, &want2, &[]), (b"foo; echo $? $#", 0, b"0 0\n", &[]), (b"IFS=:; echo $?", 0, b"0\n", &[]), (&c4, 0, b"0 0\n", &[]),
        (&c8, 0, b"0 0\n", &[]), (b"echo 'a\nb' x", 0, b"a\nb x\n", &[]), (b"echo \"a\nb\" x", 0, b"a\nb x\n", &[]),
        (b"echo \"\\\n\" \"a\\\nb\"", 0, b" ab\n", &[]), (b"echo \"a\nb\" # c", 0, b"a\nb\n", &[]),
        (b"for i in 'a\nb' c; do echo \"[$i]\"; done", 0, b"[a\nb]\n[c]\n", &[]), (b"echo a; if", 2, b"", &[]),
        (b"for i in \"a\nb\" c; do echo \"[$i]\"; done", 0, b"[a\nb]\n[c]\n", &[]), (b"echo hi; x=1; echo \"[$_]\"", 0, b"hi\n[]\n", &[]),
    ];
    for (script, exit, stdout, overrides) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, overrides)?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout { return Err("result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("slice parity"); }
            first = Some(seen);
        }
    }
    Ok(())
}

// Quoted positional lists keep one field per parameter, joined only at their edges.
#[test]
fn positional_lists_keep_empty_fields_and_edges() -> Test {
    let script = b"echo \"$#\" \"$@\" \"x$@y\" \"$*\" $1 \"$2\"; for p in \"$@\"; do echo \"[$p]\"; done; for p in \"$@\"x; do echo \"<$p>\"; done; IFS=:; x=\"$*\"; echo \"$x\"";
    for fuel in FUELS {
        let mut f = spawn(script, &[])?;
        for p in [b"a b".as_slice(), b"", b"c"] {
            let v = bytes_in(p, &f.live).map_err(|_| "param")?;
            f.params.try_push(v).map_err(|_| "params")?;
        }
        let r = finish(&mut f, fuel)?;
        if r.exit != 0 || output(&f) != b"3 a b  c xa b  cy a b  c a b \n[a b]\n[]\n[c]\n<a b>\n<>\n<cx>\na b::c\n" { return Err("positional"); }
    }
    Ok(())
}

// Rejected or malformed control flow leaves no command start or output.
#[test]
fn control_flow_errors_and_rejections_precede_effects() -> Test {
    for (script, err) in [
        (b"echo a; if true; then fi".as_slice(), b"near unexpected token `fi'".as_slice()),
        (b"echo a; for x in a; do done", b"near unexpected token `done'"),
        (b"echo a; if true; then echo; else echo; else echo; fi", b"Expected FI, got ELSE"),
        (b"echo a; while true; do echo", b"Expected DONE, got EOF"),
        (b"echo a; for", b"Expected NAME, got EOF"),
        (b"echo a; x=1 echo $x", b"sh2: unsupported"),
        (b"echo a; echo $x && ", b"sh2: unsupported"),
        (b"echo a; for ((a;b)); do echo; done", b"sh2: unsupported"),
        (b"echo a; echo x$@", b"sh2: unsupported"),
    ] {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let stderr = f.stderr_chunk(128);
            if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty() || !stderr.windows(err.len()).any(|w| w == err) {
                return Err("control err");
            }
        }
    }
    Ok(())
}

#[test]
fn out_of_stage_and_unmodeled_errors_return_unsupported_without_effects() -> Test {
    let cases: &[&[u8]] = &[
        b"f() ( echo a ); f", b"foo() { local a; }; foo", b"cat <<EOF; echo\n it's\nEOF",
        b"echo `x",
        b"foo ( )", b"<<<\"`` `", b"{> { do",
        b"]] && $x\n time time \tdo", b"f() { declare x=1; }; f",
        b"for i in a; echo hi; do echo $i; done", b"while true; do break | cat; done",
        b"echo $LINENO", b"echo $PIPESTATUS",
    ];
    for &script in cases {
        for fuel in [1, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty()
                || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("unsup"); }
        }
    }
    let mut over_stmts = std::vec::Vec::new();
    for _ in 0..10_001 { over_stmts.extend_from_slice(b"echo a;"); }
    let mut f = spawn(&over_stmts, &[])?;
    let r = finish(&mut f, u64::MAX)?;
    if r.exit != 2 || f.work.cmds.get() != 0 || f.stderr_chunk(64) != b"sh2: unsupported\n" {
        return Err("stmt cap");
    }
    Ok(())
}

// Isolated stages, buffered pipes, negation, Stage A builtins and pipeline cleanup
// must agree across all four fuels without slice overruns.
#[test]
fn pipelines_isolate_stages_propagate_errors_and_clean_up_on_cancel() -> Test {
    let cases: [(&[u8], i32, &[u8], &[(&str, u64)]); 14] = [
        (b"echo hi | cat", 0, b"hi\n", &[]),
        (b"printf 'a\\nb\\n' | cat | wc -l", 0, b"2\n", &[]),
        (b"false | true; echo $?", 0, b"0\n", &[]),
        (b"set -o pipefail; false | true; echo $?", 0, b"1\n", &[]),
        (b"! false; echo $?; ! true | false; echo $?", 0, b"0\n0\n", &[]),
        (b"x=1; x=2 | echo $x; echo $x", 0, b"1\n1\n", &[]),
        (b"set -- a b; set -- c | echo $#; echo $# $1 $2", 0, b"2\n2 a b\n", &[]),
        (b"exit 3 | echo ok; echo $?", 0, b"ok\n0\n", &[]),
        (b"if true; then exit 4; echo no; fi | cat; echo $?", 0, b"0\n", &[]),
        (b"exit 3; echo no", 3, b"", &[]),
        (b"v=1; while [ \"$v\" = 1 ]; do echo once; v=0; done", 0, b"once\n", &[]),
        (b"for w in; do echo never; done; echo after", 0, b"after\n", &[]),
        (b"nosuchcmd", 127, b"", &[]),
        (b"echo aaaaaaaaaaaa | cat", 126, b"", &[("maxOutputSize", 8)]),
    ];
    for (script, exit, stdout, overrides) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, overrides)?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout { return Err("pipe result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("pipe slice"); }
            first = Some(seen);
        }
    }
    let mut big = std::vec::Vec::from(&b"echo "[..]);
    big.extend(core::iter::repeat_n(b'z', 8192));
    big.extend_from_slice(b" | cat | cat");
    let mut f = spawn(&big, &[])?;
    let mut saw_pipe = false;
    for _ in 0..2000 {
        if !matches!(f.run(1), Step::OutOfFuel) { return Err("did not yield"); }
        if !f.vm.pipes.is_empty() { saw_pipe = true; break; }
    }
    if !saw_pipe { return Err("no pipe buffer"); }
    let r = f.cancel(CancelReason::Aborted);
    if r.status != Status::Aborted || !f.vm.pipes.is_empty() || f.active.is_some()
        || f.vm.bc.chunk.is_some() { return Err("pipe cleanup"); }
    Ok(())
}

#[test]
fn review_329_rows_reject_or_match_with_bounded_slices() -> Test {
    let unsup: &[&[u8]] = &[
        b"bash -c \"echo a\"", b"sh -c \"echo a\"", b"echo \"echo a\" | sh", b"bash a b",
        b"set -u; if true; then echo $nope; fi; echo after",
        b"set -x; echo hi | cat", b"set -v; echo a", b"set -n; echo a", b"'set' -x", b"x=-e; set $x",
        b"false | true; echo \"[$PIPESTATUS]\"; echo \"[$PIPESTATUS]\"", b"PIPESTATUS=1; set",
        b"echo | ;", b"echo | ; echo b", b"true|;", b"x=1||;", b"cat|;", b"echo a |\n;",
        b"if true; then echo | ; fi", b"if echo | ; then echo; fi", b"! !;", b"! !", b"true && ; echo a",
    ];
    for &script in unsup {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty()
                || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("r329 unsup"); }
        }
    }
    let long_ifs = [b"for IFS in '".as_slice(), &[b':'; 4096], b"'; do echo $?; done"].concat();
    let ok_cases: [(&[u8], i32, &[u8]); 8] = [
        (b"echo \"$*\" x", 0, b" x\n"),
        (b"for i in \"$*\"; do echo \"[$i]\"; done", 0, b"[]\n"),
        (b"printf '[%s]' \"$*\"; echo", 0, b"[]\n"),
        (b"set -o pipefail -- -e; printf '%s\\n' \"$1\"", 0, b"-e\n"),
        (b"echo 'a\nb' x", 0, b"a\nb x\n"),
        (b"echo \"a\nb\" x", 0, b"a\nb x\n"),
        (b"for i in 'a\nb' c; do echo \"[$i]\"; done", 0, b"[a\nb]\n[c]\n"),
        (&long_ifs, 0, b"0\n"),
    ];
    for (script, exit, want) in ok_cases {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != exit || output(&f) != want { return Err("r329 ok"); }
        }
    }
    for (script, want) in [
        (b"echo a; set".as_slice(), b"PIPESTATUS=([0]=\"0\")\n".as_slice()),
        (b"x=1; set", b"PIPESTATUS=([0]=\"0\")\n"),
        (b"true; set | cat", b"PIPESTATUS=([0]=\"0\")\n"),
        (b"false | true; true; set", b"PIPESTATUS=([0]=\"0\")\n"),
        (b"false | true; set", b"PIPESTATUS=([0]=\"1\" [1]=\"0\")\n"),
    ] {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let out = output(&f);
            if r.exit != 0 || !out.windows(want.len()).any(|w| w == want) { return Err("pipestatus"); }
        }
    }
    for (script, want) in [
        (b"true &&\n y=1".as_slice(), &[b"y".as_slice(), b"?"][..]),
        (b"x=1 &&\n y=2", &[b"x", b"y", b"?"]),
        (b"false ||\n y=1", &[b"y", b"?"]),
        (b"true ||\n y=1", &[b"?"]),
        (b"true | cat &&\n y=1", &[b"y", b"?"]),
        (b"true || true &&\n y=1", &[b"y", b"?"]),
        (b"! true ||\n y=1", &[b"y", b"?"]),
        (b"true &&\n set -o pipefail", &[b"SHELLOPTS", b"?"]),
    ] {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let keys: std::vec::Vec<&[u8]> = (0..r.env.len()).filter_map(|i| r.env.entry(i).map(|(k, _)| k.bytes())).collect();
            if r.exit != 0 || keys != want { return Err("env order"); }
        }
    }
    let mut f = spawn(b"echo a", &[])?;
    let mut ops = KVec::new_in(&f.live);
    ops.try_push(crate::fs::BatchOp::Walk { root: KBytes::new_in(&f.live), max_depth: 2, max_entries: 8 }).map_err(|_| "push")?;
    f.arm_request(&HostReq::FsBatch { mount_id: 1, ops }).map_err(|_| "arm walk")?;
    struct EmptyE;
    impl<'a> crate::fs::BatchList<'a, (&'a [u8], crate::fs::HostStat)> for EmptyE { fn len(&self) -> usize { 0 } fn at(&'a self, _: usize) -> Option<(&'a [u8], crate::fs::HostStat)> { None } }
    struct EmptyP;
    impl<'a> crate::fs::BatchList<'a, &'a [u8]> for EmptyP { fn len(&self) -> usize { 0 } fn at(&'a self, _: usize) -> Option<&'a [u8]> { None } }
    struct OneWalk(bool);
    impl<'a> crate::fs::BatchList<'a, crate::fs::BatchResult<'a>> for OneWalk {
        fn len(&self) -> usize { 1 }
        fn at(&'a self, _: usize) -> Option<crate::fs::BatchResult<'a>> {
            Some(Ok(if self.0 { crate::fs::BatchOk::EntriesPlus(&EmptyE) } else { crate::fs::BatchOk::Paths(&EmptyP) }))
        }
    }
    if f.check_reply(Pending::Kernel, &Outcome::Fs(&OneWalk(true))).is_err()
        || f.check_reply(Pending::Kernel, &Outcome::Fs(&OneWalk(false))).is_ok() { return Err("walk tag"); }
    let mut two = KVec::new_in(&f.live);
    two.try_push(crate::fs::BatchOp::Exists(KBytes::new_in(&f.live))).map_err(|_| "push")?;
    two.try_push(crate::fs::BatchOp::Chmod { path: KBytes::new_in(&f.live), mode: 0o644 }).map_err(|_| "push")?;
    f.arm_request(&HostReq::FsBatch { mount_id: 1, ops: two }).map_err(|_| "arm two")?;
    struct TwoSlot(bool);
    impl<'a> crate::fs::BatchList<'a, crate::fs::BatchResult<'a>> for TwoSlot {
        fn len(&self) -> usize { 2 }
        fn at(&'a self, i: usize) -> Option<crate::fs::BatchResult<'a>> {
            Some(Ok(if i == 0 { if self.0 { crate::fs::BatchOk::Flag(true) } else { crate::fs::BatchOk::None } } else { crate::fs::BatchOk::None }))
        }
    }
    if f.check_reply(Pending::Kernel, &Outcome::Fs(&TwoSlot(true))).is_err()
        || f.check_reply(Pending::Kernel, &Outcome::Fs(&TwoSlot(false))).is_ok() { return Err("slot 0"); }
    f.arm_request(&HostReq::Clock).map_err(|_| "arm clock")?;
    if f.check_reply(Pending::Kernel, &Outcome::Clock { wall_ms: 0, monotonic_ns: 0 }).is_err()
        || f.check_reply(Pending::Kernel, &Outcome::Completed).is_ok() { return Err("clock"); }
    f.arm_request(&HostReq::Sleep(1)).map_err(|_| "arm sleep")?;
    if f.check_reply(Pending::Kernel, &Outcome::Completed).is_err() { return Err("sleep"); }
    Ok(())
}

// Stage B rows: echo flags, then each later seam, agree at all four fuels.
#[test]
fn stage_b_rows_agree_at_every_slice() -> Test {
    let cases: &[(&[u8], i32, &[u8])] = &[
        (b"echo -n hi; echo -e 'a\\tb'; echo -E 'a\\tb'; echo -ne 'x\\ny'", 0, b"hia\tb\na\\tb\nx\ny"),
        (b"x=-n; echo \"$x\" a; echo -- -n; echo -nn y", 0, b"a-- -n\n-nn y\n"),
        (b"a=4; echo $((2+3)) $((7-2)) $((a+1)) \"$((a - 10))x\"; echo $((0+0)) $?", 0, b"5 5 5 -6x\n0 0\n"),
        (b"a=b; b=3; x=$((a+1)); echo \"$x\"; a='1 2'; echo $((a+1)) && echo y || echo n; echo $?", 0, b"4\nn\n0\n"),
        (b"v=a; [[ a == a ]] && echo y; [[ \"$v\" = b ]] || echo n; [[ $u == \"\" ]]; echo $?; ! [[ a == a ]] | cat; echo $?", 0, b"y\nn\n0\n1\n"),
        (b"v=$(false); echo $?; x=1; v=$(x=2; echo \"$x\"; exit 3); echo \"$x$v\" $?; echo \"[$(printf 'a\\n\\n')]$(echo b | cat)\"", 0, b"1\n12 3\n[a]b\n"),
        (b"v=\"$(echo \"a$(echo \"b$(echo c; exit 4)\" $?)\")\"; echo \"$v\" $?; echo \"[$(echo \"$(false | echo in)\")]\"", 0, b"abc 4 0\n[in]\n"),
        (b"v=; w=1; x=${u:-d}; echo \"${v:-e}\" \"${w:-f}\" \"$x\" \"${u:-a b}\"; set -- p; echo \"${1:-z}${2:-z}\"", 0, b"e 1 d a b\npz\n"),
    ];
    for &(script, exit, stdout) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout { return Err("stage b result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("stage b slice"); }
            first = Some(seen);
        }
    }
    // A long capture moves one block per tick; cancelling inside the body releases its stage.
    let body = [b"v=\"$(echo ".as_slice(), &[b'z'; 8192], b")\"; echo \"$v\""].concat();
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(&body, &[])?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, output(&f), f.work.get());
        if seen.1.len() != 8193 { return Err("capture"); }
        if first.as_ref().is_some_and(|v| *v != seen) { return Err("capture slice"); }
        first = Some(seen);
    }
    let mut f = spawn(&body, &[])?;
    let mut inside = false;
    for _ in 0..4000 {
        if !matches!(f.run(1), Step::OutOfFuel) { return Err("capture did not yield"); }
        if !f.vm.pipes.is_empty() { inside = true; break; }
    }
    let r = f.cancel(CancelReason::Aborted);
    if !inside || r.status != Status::Aborted || !f.vm.pipes.is_empty() || f.active.is_some() { return Err("capture cleanup"); }
    Ok(())
}

// Review 330: an arithmetic abort skips inline bodies, a capture status stays with its
// command, `[[ ! ...` is rejected and a one-shot shared call is the one crossing step.
#[test]
fn review_330_rows_match_or_reject_with_bounded_slices() -> Test {
    let long = [b"a='1".as_slice(), &b"+1".repeat(2000), b"'"].concat();
    let arith = [long.as_slice(), b"; echo $((a+1))"].concat();
    let chain = [b"a=b; b".as_slice(), long.get(1..).unwrap_or(b""), b"; echo $((a+1))"].concat();
    let args = |n: usize| [b"set --".as_slice(), &b" x".repeat(n), b"; echo $#"].concat();
    let (few, many) = (args(20), args(2000));
    let cases: [(&[u8], i32, &[u8]); 17] = [
        (b"echo $((08+1)) \"$(echo one; echo two)\"", 1, b""),
        (b"a=$((08+1)) b=\"$(echo one)\"; echo \"$a:$b\" $?", 0, b": 1\n"),
        (b"for i in x y; do echo $((08+1)) \"$(echo a)\"; echo \"$i\"; done", 0, b"x\ny\n"),
        (b"echo \"$((08+1))$(echo boom)\"; echo $?", 0, b"1\n"),
        (b"[[ \"$(exit 3)\" == x ]]; a=1; echo $?", 0, b"0\n"),
        (b"if [[ \"$(exit 3)\" == x ]]; then echo y; else a=1; fi; echo $?", 0, b"0\n"),
        (b"for i in \"$(exit 3)\"; do a=1; done; echo $?", 0, b"0\n"),
        (b"echo \"$(exit 3)\" $((08+1)); a=1; echo $?", 0, b"0\n"),
        (b"a=$(exit 3) b=$((08+1)); c=1; echo $?", 0, b"0\n"),
        (b"[[ x = a\\* ]] || [[ $(echo a) = \"\" ]] | x=\"a b\"; echo $?", 0, b"0\n"),
        (b"if for i in \"$(echo p)\"; do [[ a=b = $# ]]; done; then echo A; else if v=a; then echo T; else echo E; fi; fi", 0, b"T\n"),
        (b"[[ \"!\" == ! ]]; echo $?; [[ a == ! ]]; echo $?", 0, b"0\n1\n"),
        (b"a='1+1+1+1+1+1'; echo $((a+1))", 0, b"7\n"),
        // A one-shot shared call past a slice completes as its one crossing step.
        (&arith, 0, b"2002\n"),
        (&chain, 0, b"2002\n"),
        (&few, 0, b"20\n"),
        (&many, 0, b"2000\n"),
    ];
    for (script, exit, stdout) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout { return Err("r330 result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("r330 slice"); }
            first = Some(seen);
        }
    }
    for script in [b"[[ ! == a ]]; echo $?".as_slice(), b"[[ ! == ! ]]", b"[[ -n == a ]]", b"set -- p; echo \"[${#:-$(echo f)}]\""] {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("r330 unsup"); }
        }
    }
    Ok(())
}

#[test]
fn vfs_redirections_bound_slices_and_unwind_fds() -> Test {
    use crate::fs::{Ok_, Op};
    let big = [b"echo ".as_slice(), &[b'z'; 8192], b" | cat > /o"].concat();
    let long_lit = [b"echo hi > \"".as_slice(), &[b'a'; 1500], b"\""].concat();
    let cases: [(&[u8], i32, &[u8], &[(&str, u64)]); 21] = [
        (b"echo hi > /a; echo bye >> /a; cat < /a; > /a echo ok; echo x > /a y >> /b z; cat 0< /a; cat 0< /b", 0, b"hi\nbye\nx y z\n", &[]),
        (b"nosuch 2> /e; cat /e; cat 2> /e < /no; echo $?; cat /e", 0, b"bash: nosuch: command not found\n1\nbash: /no: No such file or directory\n", &[]),
        (b"x=$(exit 2) > /a; echo $?; x=$(exit 2) < /a; echo $?; echo hi; > /a; echo \"[$_]\"", 0, b"2\n0\nhi\n[]\n", &[]),
        (b"echo hi > /a > \"/b\"; cat /a; cat /b; echo hi 1< /a; echo $?; echo hi 3> /a; echo $?; echo ok > '/$f'; cat '/$f'", 0, b"hi\n1\nhi\n0\nok\n", &[]),
        (b"exit 3 > /a | cat; echo $?; cat < /no | echo ok; echo $?; set -o pipefail; cat < /no | echo ok; echo $?", 0, b"0\nok\n0\nok\n1\n", &[]),
        (b"echo $((08+1)) > /no; cat /no; echo $?", 0, b"1\n", &[]), (b"echo hi > /d; echo $?; cat < /d; echo $?; echo hi > /no; (", 2, b"", &[]),
        (b"echo hi >", 2, b"", &[]), (b"cat < /big > /o", 0, b"", &[]), (&big, 0, b"", &[]), (&long_lit, 126, b"", &[]),
        (b"echo hi 3> /o", 126, b"", &[("maxFileDescriptors", 0)]), (b"cat < /big > /o", 126, b"", &[("maxInputBytes", 1024)]),
        (b"echo hi > /o", 126, b"", &[("maxArrayElements", 0)]), (b"echo a b c > /o; cat /o", 126, b"", &[("maxArrayElements", 1)]),
        (b"echo a > /o b c", 126, b"", &[("maxArrayElements", 2)]), (b"cat < /big > /o; cat /o", 126, b"", &[("maxArrayElements", 0)]),
        (b"cat < /big", 126, b"", &[("maxArrayElements", 0)]), (b"nosuch > /o", 126, b"", &[("maxArrayElements", 0)]),
        (b"[ -f /d ] 1> \"\"", 126, b"", &[("maxArrayElements", 2)]),
        (b"exit 3 2>> /a 1> .\n[ -f /a ] 2< . || wc -c 2>/o 2< /big; echo done", 126, b"", &[("maxArrayElements", 2)]),
    ];
    for (script, exit, stdout, overrides) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, overrides)?;
            let _ = f.shell.root.op(Op::Mkdir { path: b"/d", recursive: true, mode: None });
            let _ = f.shell.root.op(Op::WriteFile { path: b"/big", data: &[b'q'; 8192], offset: None, truncate: true, mode: None, mtime_ms: None });
            let mut res = None;
            for _ in 0..2000 {
                let before = f.work.get(); let step = f.run(fuel);
                if f.work.get() > before.saturating_add(fuel.max(16).saturating_mul(16)).saturating_add(f.vm.bc.s_last) && !matches!(step, Step::Done(_)) { return Err("slice overrun"); }
                if let Step::Done(r) = step { res = Some(r); break; }
            }
            let r = res.ok_or("no progress")?;
            let (has_o, sz) = match f.shell.root.op(Op::Stat(b"/o")) { Ok(Ok_::Info(s)) => (true, s.size), _ => (false, 0) };
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get(), has_o, sz);
            if seen.0 != exit || seen.1 != stdout || first.as_ref().is_some_and(|v| *v != seen)
                || (exit == 126 && has_o) || (script == b"cat < /big > /o" && overrides.is_empty() && sz != 8192)
            { return Err("s2c1"); }
            first = Some(seen);
        }
    }
    let mut f = spawn(b"cat < /big > /o", &[])?;
    let _ = f.shell.root.op(Op::WriteFile { path: b"/big", data: &[b'q'; 8192], offset: None, truncate: true, mode: None, mtime_ms: None });
    for _ in 0..8 { if !matches!(f.run(1), Step::OutOfFuel) { return Err("cancel yield"); } }
    if f.cancel(CancelReason::Aborted).status != Status::Aborted || f.active.is_some() || f.vm.bc.chunk.is_some() { return Err("s2c1 cancel"); }
    // S2c-2 admits literal device, host-mount and descriptor targets; S6a adds `0<&3`; dynamic targets still reject.
    for script in [b"echo a; f=/m/f; echo hi > \"$f\"".as_slice(), b"echo a; f=/dev/null; echo hi > \"$f\"",
        b"echo a > /o; f=/dev/null; echo hi > \"$f\"", b"f=/dev/null; echo hi > /o > \"$f\"", b"echo a; echo hi > \"$(echo /o)\"",
        b"echo a; echo hi > \"${u:-/o}\"", b"[ -f /d ] 1> \"$x\"", b"foo; echo hi >&$x",
        b"foo; echo hi {fd}>/a", b"foo; echo hi 16>/a", b"foo; if true; then echo a; fi > /a | cat", b"foo; f() { echo a; } > /a; f"] {
        for fuel in [1, u64::MAX] {
            let mut f = spawn(script, &[])?; f.shell.root.mount_host(b"/m", 7).map_err(|_| "mount")?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || !output(&f).is_empty() || f.stderr_chunk(64) != b"sh2: unsupported\n"
                || matches!(f.shell.root.op(Op::Stat(b"/a")), Ok(Ok_::Info(_))) || matches!(f.shell.root.op(Op::Stat(b"/o")), Ok(Ok_::Info(_)))
            { return Err("s2c1 unsup"); }
        }
    }
    // Noclobber, devices and descriptor duplication run through the shared services at each slice.
    for fuel in [1, 7, u64::MAX] {
        let mut f = spawn(b"echo a > /o; set -C; echo b > /o; echo $?; echo c >| /o 2>/dev/null; echo d 1>&2 2>&-; cat < /o >&2", &[])?;
        let r = finish(&mut f, fuel)?;
        if r.exit != 0 || output(&f) != b"1\n" || f.stderr_chunk(128) != b"bash: /o: cannot overwrite existing file\nd\nc\n" { return Err("s2c2 noclobber"); }
    }
    Ok(())
}

// Stage D: arithmetic precedence and short circuit, `(( ))` statuses and errors, and
// `[[ ]]` logic, patterns and regex agree at every slice; unmodelled forms reject first.
#[test]
fn stage_d_rows_agree_at_every_slice_or_reject() -> Test {
    let cases: &[(&[u8], i32, &[u8])] = &[
        (b"a=5; echo $(( 1 + 2 * 3 )) $(( 2**3**2 )) $(( a > 3 ? a * 2 : 0 )) $(( a += 2, a << 1 )) $a", 0, b"7 512 10 14 7\n"),
        (b"x=0; (( x++ || x++ )); echo $x $?; echo $(( 0 && y++ )) $(( 1 || (y=5) )); (( 0 )); echo $?", 0, b"2 0\n0 1\n1\n"),
        (b"echo $(( 1 / 0 )) x; echo $?; (( 5 % 0 )); echo $?; (( 08 == 1 )); echo $?", 0, b"1\n1\n1\n"),
        (b"i=0; while (( i < 3 )); do echo $i; (( i++ )); done; ! (( i - 3 )) && echo t", 0, b"0\n1\n2\nt\n"),
        (b"[[ a < b && 3 -lt 10 ]]; echo $?; [[ ( a == b || c == c ) && ! ( d == e ) ]]; echo $?; [[ -z '' && -n x ]]; echo $?", 0, b"0\n0\n0\n"),
        (b"p='a?c'; [[ abc == $p ]]; echo $?; [[ abc == \"$p\" ]]; echo $?; [[ abc =~ ^a.c$ ]]; echo $?; [[ a.c =~ 'a.c' ]]; echo $?", 0, b"0\n1\n0\n0\n"),
    ];
    for &(script, exit, stdout) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout { return Err("stage d result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("stage d slice"); }
            first = Some(seen);
        }
    }
    for script in [b"(( $x ))".as_slice(), b"echo ((1))", b"(( 1 )) x", b"[[ a == b ) ]]", b"[[ x =~ (a) ]]", b"[[ -f x ]]", b"echo $(( LINENO ))"] {
        let mut f = spawn(&[b"echo a; ".as_slice(), script].concat(), &[])?;
        let r = finish(&mut f, 1)?;
        if r.exit != 2 || f.work.cmds.get() != 0 || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("stage d unsup"); }
    }
    Ok(())
}

// S5a smoke: arrays and attribute scopes agree on streams and ticks at every fuel.
#[test]
fn s5a_arrays_and_attributes_smoke() -> Test {
    let cases: &[(&[u8], i32, &[u8], &[u8])] = &[
        (b"a=(1 2 3); echo \"${a[@]}\"; echo \"${#a[@]}\"; echo \"${a[0]}${a[2]}\"", 0, b"1 2 3\n3\n13\n", b""),
        (b"a=([3]=x [1]=y); a[0]=p; a[4]=q; echo \"${a[@]} ${#a}\"", 0, b"p y x q 1\n", b""),
        (b"declare -A m=([k]='v v' [z]=''); echo \"${m[k]}|${m[z]}|${#m[@]}\"", 0, b"v v||2\n", b""),
        (b"a=(1); a=(2) | echo \"${a[@]}\"; v=$(a=(3); echo \"${a[@]}\"); echo \"${a[@]} $v\"", 0, b"1\n1 3\n", b""),
        (b"readonly r=1; r=2; echo never", 1, b"", b"bash: r: readonly variable\n"),
        (b"local x=1; echo after", 0, b"after\n", b"bash: local: can only be used in a function\n"),
        (b"export e=1; declare -i n=5; echo \"$e $n\"", 0, b"1 5\n", b""),
    ];
    for &(script, exit, stdout, stderr) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.stderr_chunk(512).to_vec(), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1.as_slice() != stdout || seen.2.as_slice() != stderr { return Err("s5a"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("s5a slice"); }
            first = Some(seen);
        }
    }
    // maxArrayElements stops a literal build before any output.
    for fuel in [1, 4096, u64::MAX] {
        let mut f = spawn(b"a=(1 2 3); echo ok", &[("maxArrayElements", 2)])?;
        let r = finish(&mut f, fuel)?;
        if r.exit != 126 || !output(&f).is_empty() { return Err("s5a cap"); }
    }
    // Unmodelled listing and slice forms reject before any effect.
    for script in [b"echo \"${a[@]:0:2}\"".as_slice()] {
        for fuel in [1, 4096, u64::MAX] {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty()
                || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("s5a unsup"); }
        }
    }
    Ok(())
}
// Every maxWorkUnits value trips at one point for every fuel: same streams, limit,
// ticks, command starts and host exchanges. Long one-shot calls complete.
#[test]
fn work_limits_trip_at_one_point_for_every_fuel() -> Test {
    let tree: std::vec::Vec<u8> = (b'a'..b'o').flat_map(|c| [c, b'=', b'\'', c + 1, b'+', c + 1, b'\'', b';', b' ']).collect();
    let tree = [tree.as_slice(), b"o='1+1'; echo $((a+1))"].concat();
    let set = |n: usize| [b"set --".as_slice(), &b" x".repeat(n), b"; echo $#"].concat();
    let scripts: [&[u8]; 9] = [
        b"a=4; echo $((a+1)) $((a-9)); [[ $a == 4 ]] && echo y", b"set -- a b c; echo $#; test a = a -a b = b; echo $?",
        b"foo; v=$(echo x; foo); echo \"$v\" \"${u:-d}\" $?", b"for i in 1 2 3; do echo $((i+1)) | cat; done; set -o pipefail; false | true; echo $?",
        b"echo $((08+1)) \"$(echo one)\"; echo $?; exit 3", &set(40), &tree, &set(300),
        b"x=3; (( x * 2 > 4 )) && [[ $x -eq 3 && ab == a* && ab =~ ^a. ]]; echo $?",
    ];
    for script in scripts {
        let total = { let mut f = spawn(script, &[])?; finish(&mut f, u64::MAX)?; f.work.get() };
        for limit in (1..total + 2).step_by((total / 400).max(1) as usize) {
            let mut first = None;
            for fuel in FUELS {
                let mut f = spawn(script, &[("maxWorkUnits", limit)])?;
                let r = finish(&mut f, fuel)?;
                let seen = (r.exit, r.limit_name.as_ref().map(|n| n.as_str().len()), output(&f), f.stderr_chunk(4096).to_vec(), f.work.get(), f.work.cmds.get(), f.epoch);
                if seen.4 > limit || first.as_ref().is_some_and(|v| *v != seen) { return Err("work trip"); }
                first = Some(seen);
            }
        }
        let mut f = spawn(script, &[])?;
        if finish(&mut f, 1)?.exit == 2 { return Err("step"); }
    }
    Ok(())
}

// Review 332: command-like and blank-run `(( ))` bodies and `-z`/`-n` before a binary
// operator reject first; operand escapes and `(( ))` bodies escape the string cap;
// long arithmetic, pattern and regex tests complete as one crossing step.
#[test]
fn review_332_rows_match_or_reject_with_bounded_slices() -> Test {
    let tree: std::vec::Vec<u8> = (b'a'..b'p').flat_map(|c| [c, b'=', b'\'', c + 1, b'+', c + 1, b'\'', b';', b' ']).collect();
    let tree = |tail: &[u8]| [tree.as_slice(), b"p='1+1'; ", tail].concat();
    let big = |n: usize, tail: &[u8]| [b"big='".as_slice(), &b"a".repeat(n), b"'; ", tail].concat();
    let err = b"bash: arithmetic expression: syntax error in expression (error token is \"= 2\")\n";
    let long = [b"a='".as_slice(), &"\u{e9}x".repeat(30000).into_bytes(), b"'; "].concat();
    let cases: [(&[u8], &[(&str, u64)], i32, &[u8], &[u8]); 14] = [
        (b"[[ 'a*b' == 'a*''b' ]]", &[("maxStringLength", 3)], 0, b"", b""),
        (b"x='a.'; [[ 'a.b' =~ \"${x}b\" ]]", &[("maxStringLength", 3)], 0, b"", b""),
        (b"((  1 + 2  ))", &[("maxStringLength", 5)], 0, b"", b""),
        (b"(( 1 + = 2 )); echo $?", &[], 0, b"1\n", err),
        (&tree(b"(( a + 1 ))"), &[], 0, b"", b""),
        (&tree(b"[[ a -eq 0 ]]"), &[], 1, b"", b""),
        (&tree(b"echo $(( a + 1 ))"), &[], 0, b"65537\n", b""),
        (&big(2000, b"[[ $big == *a*a*a*a*a*b ]]"), &[], 1, b"", b""),
        (&big(60000, b"[[ $big =~ a.*b ]]"), &[], 1, b"", b""),
        // Primaries keep their status private; operands see only real effects.
        (b"false; [[ x && $? == 1 ]]; echo $?", &[], 0, b"0\n", b""),
        (b"true; [[ '' || $? == 0 ]]; echo $?", &[], 0, b"0\n", b""),
        (b"false; [[ \"$(exit 7)\" == \"\" && $? == 7 ]]; echo $?", &[], 0, b"0\n", b""),
        // A long common prefix is compared one chunk per tick.
        (&[long.as_slice(), b"[[ $a < ${a}y ]]; echo $?; [[ ${a}y < $a ]]"].concat(), &[], 1, b"0\n", b""),
        (&[long.as_slice(), "[[ ${a}\u{e9} > ${a}x ]]".as_bytes()].concat(), &[], 0, b"", b""),
    ];
    for (script, lim, exit, stdout, stderr) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, lim)?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, output(&f), f.stderr_chunk(256).to_vec(), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != stdout || seen.2 != stderr { return Err("r332 result"); }
            if first.as_ref().is_some_and(|v| *v != seen) { return Err("r332 slice"); }
            first = Some(seen);
        }
    }
    for script in [
        b"((echo hi))".as_slice(), b"(( (echo hi) ))", b"(( ! echo hi ))", b"(( echo a && echo b ))", b"(( 1 2 ))", b"(( a b ))",
        b"((  /= 1 +   2 ))", b"(( 1\t+\t=\t2 ))", b"(( 1 #2 ))", b"[[ -n == ]]", b"[[ -z == ]]", b"[[ -n != ]]", b"[[ -z = ]]",
        b"[[ -n -eq ]]", b"[[ -n -nt ]]", b"[[ -n -ef ]]", b"[[ -n == && a ]]", b"[[ ( -n == ) ]]", b"[[ -z == || a ]]", b"[[ ! -n == ]]",
        [b"[[ a =~ ".as_slice(), &b"a".repeat(129), b" ]]"].concat().as_slice(), [b"[[ a".as_slice(), &b" && a".repeat(129), b" ]]"].concat().as_slice(),
    ] {
        for fuel in FUELS {
            let mut f = spawn(&[b"echo a; ".as_slice(), script].concat(), &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || f.stderr_chunk(64) != b"sh2: unsupported\n" { return Err("r332 unsup"); }
        }
    }
    Ok(())
}
