use super::s4a_tests::{finish, out, spawn};
use super::*;

const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

// Same exit, output, work and command count at every fuel, within the slice bound.
fn agree(script: &[u8], exit: i32, want: &[u8]) -> Result<(), &'static str> {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, &[])?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s5b case"); }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s5b_brace_words_are_classified_before_effects() -> Result<(), &'static str> {
    let live = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let cases: &[(&[u8], bool, Option<u8>)] = &[
        (b"{a,b}", false, Some(1)), (b"x{1..3}y", true, Some(1)), (b"{a,b}$x", false, Some(3)), (b"{a}", false, Some(0)),
        (b"[{a,b}]", false, Some(0)), (b"{a..Z}", false, Some(1)), (b"{a..Z}", true, None), (b"{a,$(b)}", false, None),
        (b"{a,b}${x:-y}", false, None), (b"~{a,b}", false, None),
    ];
    for &(raw, list, want) in cases {
        if brace::admit(raw, list, &live).map_err(|_| "admit")? != want { return Err("brace class"); }
    }
    Ok(())
}

#[test]
fn s5b_splitting_braces_and_globs_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"IFS=': '; x=' a : b::c '; printf '<%s>' $x; echo; echo {a,b}{1..2} x{,}", 0, b"<a><b><><c>\na1 a2 b1 b2 x x\n")?;
    agree(b"touch ab ac .h; echo a*; echo ??; echo .*; echo {a..Z}; echo $?; for i in a?; do echo $i; done", 0, b"ab ac\nab ac\n.h\n1\nab\nac\n")
}

// Each abort path clears every per-word register: the next word splits and globs normally.
#[test]
fn s5b_aborted_words_leave_no_word_state() -> Result<(), &'static str> {
    agree(b"x='a b'; echo {a..Z}; for i in $x; do echo \"[$i]\"; done", 0, b"[a]\n[b]\n")?;
    agree(b"touch ab ac; echo {a..Z}; for i in a*; do echo \"[$i]\"; done; echo {a..Z}; x=$x; echo \"[$x]\"", 0, b"[ab]\n[ac]\n[]\n")?;
    agree(b"x='a b'; echo $((1/0)); for i in $x {c,d}; do echo \"<$i>\"; done", 0, b"<a>\n<b>\n<c>\n<d>\n")
}
