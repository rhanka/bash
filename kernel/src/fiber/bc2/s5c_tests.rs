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
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s5c case"); }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s5c_command_substitutions_and_backquotes_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"touch a1 a2; echo $(echo a  b) x$(printf \"a\\n\\nb\\n\\n\")y $(echo \"a*\") \"$(echo \"a*\")\" `echo c` \"`echo \\\"q\\\"`\"", &[], 0, b"a b xa by a1 a2 a* c q\n")?;
    agree(b"echo `echo \\`echo n\\`` $(echo `echo m`); for i in $(echo 1 2) `echo 3`; do echo -n $i; done; echo a $(true) b", &[], 0, b"n m\n123a b\n")?;
    agree(b"echo $(exit 3) $?; x=`exit 4`; echo $?; echo $(echo a > o) \"$(cat o)\"; x=$(cat < /no); echo $? \"$x\"", &[], 0, b"3\n4\na\n1 \n")?;
    agree(b"IFS=x; echo $(echo axbxc) \"$(echo axb)\"; cat <<E\na `echo b` $(echo c)\nE", &[], 0, b"a b c axb\na b c\n")?;
    // A loop of substitutions and a long capture run for longer than 255 ticks.
    agree(b"n=0; while [ $n -lt 150 ]; do n=$(echo $((n+1))); done; echo $n `printf \"%0300d\" 0 | wc -c`", &[], 0, b"150 300\n")
}

#[test]
fn s5c_limits_and_rejections_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"echo pre; echo \"$(echo a \"$(echo b)\")\"; echo post", &[("maxSubstitutionDepth", 1)], 126, b"pre\n")?;
    agree(b"echo pre; x=`echo q`; echo $x", &[("maxSubstitutionDepth", 0)], 126, b"pre\n")?;
    // Captured text obeys maxStringLength in UTF-16 units after newline stripping; nothing runs after the trip.
    for (script, n, want) in [(b"echo $(echo ab; echo cd; echo ef) `echo post > f`; cat f".as_slice(), 8, b"ab cd ef\npost\n".as_slice()),
        (b"for i in $(echo -n \xf0\x9f\x98\x80\xf0\x9f\x98\x80; echo -n \xc3\xa9; echo); do echo $i; done", 5, b"\xf0\x9f\x98\x80\xf0\x9f\x98\x80\xc3\xa9\n"),
        (b"echo $(echo -n \xe2\x82\xac\xe2\x82\xac\xe2\x82\xac; echo -n \xe2\x82\xac\xe2\x82\xac\xe2\x82\xac)", 6, b"\xe2\x82\xac\xe2\x82\xac\xe2\x82\xac\xe2\x82\xac\xe2\x82\xac\xe2\x82\xac\n")] {
        agree(script, &[("maxStringLength", n)], 0, want)?;
        agree(script, &[("maxStringLength", n - 1)], 126, b"")?;
    }
    agree(b"echo $(echo -n abcd; echo -n efgh; echo -n ijkl; echo -n mnop)", &[("maxStringLength", 4)], 126, b"")?;
    // Rejected before any effect: a fourth level, process substitutions, a command name, a body opening with a redirect.
    for script in [b"echo pre; echo $(echo $(echo $(echo $(echo d))))".as_slice(), b"echo pre; cat <(echo a)", b"echo pre; echo x > >(cat)", b"echo pre; `echo ls`",
        b"echo c > f; echo $(< f)", b"echo c > f; x=`< f`; echo $x", b"echo c > f; echo $(echo a; 0<f)", b"echo c > f; cat <<E\n$( < f)\nE"] {
        agree(script, &[], 2, b"")?;
    }
    Ok(())
}
