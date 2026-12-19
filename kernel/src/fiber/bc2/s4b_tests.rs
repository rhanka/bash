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
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s4b case"); }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s4b_groups_subshells_and_here_docs_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"{ echo a; }; ( x=1; exit 3 ); echo $? \"${x:-u}\"; true && ( echo b ) | cat; ( )", 0, b"a\n3 u\nb\n")?;
    agree(b"x=1; cat <<EOF | cat\n$x \\$x \"$(echo s)\"\nEOF\ncat <<-'E'\n\t$x\n\tE\ncat <<< \"$x y\"", 0, b"1 $x \"s\"\n$x\n1 y\n")?;
    agree(b"{ echo a", 2, b"")?;
    // A long body and a long here-string complete across many polls.
    let mut long = b"x=ab; cat <<EOF\n".to_vec();
    for _ in 0..400 { long.extend_from_slice(b"$x\t\\$ \"q\"\n"); }
    long.extend_from_slice(b"EOF\ncat <<< \"$x\"");
    let mut want = std::vec::Vec::new();
    for _ in 0..400 { want.extend_from_slice(b"ab\t$ \"q\"\n"); }
    want.extend_from_slice(b"ab\n");
    agree(&long, 0, &want)
}
