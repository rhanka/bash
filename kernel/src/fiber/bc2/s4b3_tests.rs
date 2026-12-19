use super::s4a_tests::{finish, out, spawn};
use super::*;

const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

// Same exit, output, work and command count at every fuel, within the slice bound.
fn agree(script: &[u8], over: &[(&str, u64)], exit: i32, want: &[u8]) -> Result<(), &'static str> {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, over)?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s4b3 case"); }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s4b3_functions_and_return_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"f() { echo $1 $#; return 3; echo no; }; f x y; echo $? $#; function g { echo g; }; g", &[], 0, b"x 2\n3 0\ng\n")?;
    agree(b"f(){ for i in 1 2 3; do [ $i = 2 ] && return 7; echo $i; done; }; for k in a b; do f; echo $? $k; done", &[], 0, b"1\n7 a\n1\n7 b\n")?;
    agree(b"f(){ echo in; }; f > o; cat o; x=$(f); echo \"[$x]\"; (h(){ :; }); h", &[], 127, b"in\n[in]\n")?;
    agree(b"f(){ return x; echo after; }; f; echo $?; return; echo $?", &[], 0, b"after\n0\n1\n")?;
    agree(b"f(){ echo -n .; f; }; f", &[("maxCallDepth", 5)], 126, b".....")?;
    // A deep recursion runs for longer than 255 ticks.
    agree(b"f(){ n=$1; [ $n -gt 0 ] && f $((n-1)); echo -n $1; }; f 40", &[], 0, b"012345678910111213141516171819202122232425262728293031323334353637383940")?;
    agree(b"f(){ exit 1; }; f", &[], 2, b"")
}

#[test]
fn s4b3_loop_jumps_and_compound_redirects_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"for i in 1 2; do for j in a b; do echo $i$j; continue 2; done; done; while :; do while :; do break 2; done; done; echo $?", &[], 0, b"1a\n2a\n0\n")?;
    agree(b"for i in 1 2 3; do case $i in 2) continue;; esac; echo $i; [ $i = 3 ] && break; done > o; cat o", &[], 0, b"1\n3\n")?;
    agree(b"{ echo a; } > o; ( echo s ) >> o; cat o; { cat; } <<< hi; { echo n; } < nofile; echo $?", &[], 0, b"a\ns\nhi\n1\n")?;
    agree(b"n=0; while :; do n=$((n+1)); [ $n -lt 300 ] && continue; break; done; echo $n", &[], 0, b"300\n")?;
    agree(b"for i in 1; do { break; } > o; done", &[], 2, b"")
}
