use super::*;
use crate::{fs::Vfs, mem::testing, shell::Config};

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

pub(super) fn spawn(script: &[u8], overrides: &[(&str, u64)]) -> Result<Fiber, &'static str> {
    testing::reset(1 << 30);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "meta")?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId::new(30)).map_err(|_| "vfs")?, &meta).map_err(|_| "vfs")?;
    let cfg = Config { profile: 1, grants: G_CUSTOM, custom_commands: &["foo"], overrides, ..Config::default() };
    let shell = KRc::try_new_in(Shell::create(vfs, &cfg, 1 << 30).map_err(|_| "shell")?, &meta).map_err(|_| "owner")?;
    Fiber::spawn(shell, None, &Opts { script, ..Opts::default() }).map_err(|_| "fiber")
}

pub(super) fn finish(f: &mut Fiber, fuel: u64) -> Result<ExecResult, &'static str> {
    for _ in 0..4000 {
        let before = f.work.get();
        let step = f.run(fuel);
        if f.work.get() > before.saturating_add(fuel.max(16).saturating_mul(16)) { return Err("slice overrun"); }
        match step {
            Step::Done(r) => return Ok(r),
            Step::Host { epoch, .. } => if let Step::Done(r) = f.resume(epoch, Outcome::CommandExit(0)).map_err(|_| "resume")? { return Ok(r); },
            Step::OutOfFuel => {}
        }
    }
    Err("no progress")
}

pub(super) fn out(f: &Fiber) -> std::vec::Vec<u8> { f.stdout.chunks().flatten().copied().collect() }

#[test]
fn s4a_quoting_continuations_nul_surrogates_and_late_errors_agree_across_fuels() -> Test {
    let cases: &[(&[u8], i32, &[u8])] = &[
        (b"echo $'a\\nb\\tc\\\\\\'\"'", 0, b"a\nb\tc\\'\"\n"),
        (b"echo -n $'\\a\\b\\e\\E\\f\\r\\v' $'\\x41\\x9\\xz\\xc3\\xa9\\xff'", 0, b"\x07\x08\x1b\x1b\x0c\x0d\x0b A\txz\xc3\xa9\xc3\xbf"),
        (b"echo -n $'\\u03b1-\\u41' $'\\u41'x $'\\x9\\'' $'\\101-\\0101-\\061' $'\\cA\\c@\\c'", 0, b"\xce\xb1-A Ax \t' A-\x081-1 \x01\x00\x07"),
        (b"echo -n $'\\U0041-\\?\\q' $'a\\\nb' \"$'a\\nb'\" $ $\"+$\" $/ '' \"\" $'' $\"\"", 0, b"\\U0041-\\?\\q a\\\nb $'a\\nb' $ +$ $/    "),
        (b"u=bob; echo $\"hi $u\" $\"a\\\n  b\" \"$(echo $'x\\'y')\" \\; echo \\", 0, b"hi bob a  b x'y ; echo \\\n"),
        (b"echo a\\ b \\; \\' \\\" \\` \\$ \"\\`\\$\\\"\\\\\\a\"", 0, b"a b ; ' \" ` $ `$\"\\\\a\n"),
        (b"ec\\\nho hi; i\\\nf true; th\\\nen echo ok; f\\\ni", 0, b"hi\nok\n"),
        (b"xy=B; x=A; a\\\nb=1; echo $x\\\ny \"$x\\\ny\" $x\\\n\\\ny $ab \"${u:-a\\\nb}\" $((1\\\n+2)) \"$(ec\\\nho hi)\" \"$(echo a # )\n)\"", 0, b"B B B 1 ab 3 hi a\n"),
        (b"\"echo\" a; \\echo b; $'ec\\x68o' c; $\"echo\" d; a\"\"=1; echo $?; [[ $'a\\nb' == $'a\\nb' ]] && [[ $\"hi\" == 'hi' ]] && echo eq", 0, b"a\nb\nc\nd\n127\neq\n"),
        (b"printf '%s' 'a\0b' \"c\0d\" $'e\\0f\\x00g\\u0000h\\c@i' a\\\0b", 0, b"a\0bc\0de\0f\0g\0h\0ia\0b"),
        (b"x=$'a\\0b'; [[ \"$x\" == $'a\\0b' ]] && echo ok", 0, b"ok\n"),
        (b"printf '%s' $'\\uD800\\uDFFF\\xED\\xA0\\x80\\xF0\\x9F\\x98\\x80'", 0, b"\xef\xbf\xbd\xef\xbf\xbd\xc3\xad\xc2\xa0\xc2\x80\xf0\x9f\x98\x80"),
        (b"echo \\\xf0\x9f\x98\x80 \\\xc0a a\xe3\x80\x80b", 0, b"\xf0\x9f\x98\x80 \xc0a a\xe3\x80\x80b\n"),
        (b"echo \\$\\\n'a\\' \"$\\\n'a\\'\"", 0, b"$a\\ $'a\\'\n"),
    ];
    for &(script, exit, want) in cases {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
            if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s4a case"); }
            first = Some(seen);
        }
    }
    for (script, want_err) in [
        (b"foo; echo $'unclosed\\'".as_slice(), b"bash: line 1: unexpected EOF while looking for matching `''\n".as_slice()),
        (b"foo; echo $\"unclosed\\\"".as_slice(), b"bash: line 1: unexpected EOF while looking for matching `\"'\n"),
        (b"foo; echo ${x:-'abc}".as_slice(), b"bash: line 1: unexpected EOF while looking for matching `''\n"),
        (b"foo; echo \"$(echo hi\"".as_slice(), b"bash: line 1: unexpected EOF while looking for matching `\"'\n"),
        (b"foo; echo a\xe3\x80\x80# it's\n echo b".as_slice(), b"bash: line 1: unexpected EOF while looking for matching `''\n"),
        (b"foo; echo \xf0\x9f\x98\x80; fi".as_slice(), b"bash: syntax error: Parse error at 1:15: syntax error near unexpected token `fi'\n"),
        (b"foo; \"set\" -e; echo no".as_slice(), b"sh2: unsupported\n"),
        (b"foo; $'s\\x65t' -e".as_slice(), b"sh2: unsupported\n"),
        (b"foo; b\\ash -c 'echo a'".as_slice(), b"sh2: unsupported\n"),
        (b"foo; echo $\\\n'a\\'", b"sh2: unsupported\n"),
        (b"foo; x=$\\\n'a\\'", b"sh2: unsupported\n"),
        (b"foo; [[ $\\\n'a\\' == \"a'\" ]] && echo y", b"sh2: unsupported\n"),
        (b"foo; echo $\\\n\\\n'a\\'", b"sh2: unsupported\n"),
        (b"foo; echo \"$(echo $\\\n'a\\')\"'b)'", b"sh2: unsupported\n"),
    ] {
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty() || f.stderr_chunk(128) != want_err { return Err("late fail"); }
        }
    }
    // UTF-16 maxStringLength boundary on astral ANSI-C scalar (2 UTF-16 units, 4 UTF-8 bytes) and long bounded scans.
    for (lim, exit) in [(1, 126), (2, 0), (3, 0)] {
        let mut f = spawn(b": $'\\xF0\\x9F\\x98\\x80'", &[("maxStringLength", lim)])?;
        if finish(&mut f, 1)?.exit != exit { return Err("utf16 lim"); }
    }
    let long_ansic = [b"echo -n $'".as_slice(), &b"\\x41".repeat(2048), b"'"].concat();
    let long_cont = [b"echo ".as_slice(), &[b'a'; 4096], b"\\\nb"].concat();
    for (script, expect) in [(long_ansic.as_slice(), 2048usize), (long_cont.as_slice(), 4098)] {
        let mut first = None;
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            let seen = (r.exit, out(&f).len(), f.work.get());
            if seen.0 != 0 || seen.1 != expect || first.as_ref().is_some_and(|v| *v != seen) { return Err("long slice"); }
            first = Some(seen);
        }
    }
    let mut p = Pool::new(&Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "pool")?);
    p.src.try_extend_from_slice(b"ab").map_err(|_| "p")?; p.src_len = 2; p.extra.try_extend_from_slice(b"cd").map_err(|_| "p")?;
    if p.slice(0, 2) != Some(b"ab") || p.slice(2, 4) != Some(b"cd") || p.slice(1, 3).is_some() { return Err("pool slice"); }
    Ok(())
}
