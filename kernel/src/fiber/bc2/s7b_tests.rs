use super::s4a_tests::{finish, out, spawn};

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn agree(script: &[u8], over: &[(&str, u64)], exit: i32, want: &[u8]) -> Test {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, over)?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s7b case"); }
        first = Some(seen);
    }
    Ok(())
}

fn reject(script: &[u8]) -> Test {
    for fuel in FUELS {
        let mut f = spawn(script, &[])?;
        let r = finish(&mut f, fuel)?;
        if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty() || f.stderr_chunk(64) != b"sh2: unsupported\n" {
            return Err("s7b pre-effect reject");
        }
    }
    Ok(())
}

#[test]
fn s7b_function_lifetime_unset_redef_nested_and_limits() -> Test {
    agree(b"f() { echo 1; }; f; f() { echo 2; }; f; unset -f f; f; echo $?", &[], 0, b"1\n2\n127\n")?;
    agree(b"f() { echo a; }; unset f; f; echo $?", &[], 0, b"127\n")?;
    agree(b"unset f; f() { echo a; }; f", &[], 0, b"a\n")?;
    agree(b"f() { g() { echo in; }; g; }; f; g; unset -f g; g; echo $?", &[], 0, b"in\nin\n127\n")?;
    agree(b"f() { echo 1; }; ( f() { echo 2; }; f ); f", &[], 0, b"2\n1\n")?;
    agree(b"( h() { echo sub; }; h ); h; echo $?", &[], 0, b"sub\n127\n")?;
    agree(b"f() { unset -f f; echo alive; }; f; f; echo $?", &[], 0, b"alive\n127\n")?;
    agree(b"f() { f() { echo 2; }; echo 1; }; f; f", &[], 0, b"1\n2\n")?;
    agree(b"f() { echo -n .; f; }; f", &[("maxCallDepth", 4)], 126, b"....")?;
    agree(b"a() { echo -n a; b; }; b() { echo -n b; a; }; a", &[("maxCallDepth", 4)], 126, b"abab")?;
    agree(b"f() { echo hi; }; type f; f() { echo bye; }; type f; unset -f f; type -t f; echo $?", &[], 0,
        b"f is a function\nf () \n{ \n    echo hi\n}\nf is a function\nf () \n{ \n    echo bye\n}\n1\n")?;
    Ok(())
}

#[test]
fn s7b_alias_lifetime_expansion_and_limits() -> Test {
    agree(b"alias z='echo Z' a='echo A'; alias; alias z='echo Z2'; alias z; unalias a; alias a; echo $?", &[], 0,
        b"alias z='echo Z'\nalias a='echo A'\nalias z='echo Z2'\n1\n")?;
    agree(b"alias ev=; alias; alias ev; echo $?", &[], 0, b"alias ev=''\n1\n")?;
    agree(b"alias a='echo A'; unalias -a nosuch; echo $?; alias", &[], 0, b"0\n")?;
    agree(b"alias pf='printf'; pf '[%s]' hi; echo off:$?; shopt -s expand_aliases; pf '[%s]' 'x  y' z; echo; 'pf' '[%s]' hi; echo q:$?", &[], 0,
        b"off:127\n[x  y][z]\nq:127\n")?;
    agree(b"shopt -s expand_aliases; alias a='b pre'; alias b='echo BEE'; a sub", &[], 0, b"BEE pre sub\n")?;
    agree(b"shopt -s expand_aliases; alias p='echo '; alias q='hi'; p q", &[], 127, b"")?;
    agree(b"shopt -s expand_aliases; alias p='echo '; alias q='echo hi'; p q", &[], 0, b"hi\n")?;
    agree(b"shopt -s expand_aliases; alias echo='echo pre'; echo hi", &[], 0, b"pre hi\n")?;
    agree(b"shopt -s expand_aliases; alias a='echo 1; echo 2'; a x", &[], 0, b"1\n2 x\n")?;
    agree(b"shopt -s expand_aliases; f() { echo FN; }; alias f='echo ALIAS'; f; (alias f='echo SUB'; f); f", &[], 0,
        b"ALIAS\nSUB\nALIAS\n")?;
    agree(b"shopt -s expand_aliases; alias def='g() { echo from-alias; }'; def; g; type -t g", &[], 0,
        b"from-alias\nfunction\n")?;
    agree(b"shopt -s expand_aliases; alias bad='if'; (bad; echo no); echo rc:$?", &[], 0, b"rc:1\n")?;
    agree(b"shopt -s expand_aliases; alias big='echo AAAAAAAAAA'; big xxxxxxxxxx", &[("maxStringLength", 16)], 126, b"")?;
    for s in [
        &b"echo pre; shopt -s expand_aliases; alias bad='eval echo x'; bad"[..],
        b"echo pre; shopt -s expand_aliases; alias al='alias'; v='echo $LINENO'; al e=\"$v\"; e",
        b"echo pre; shopt -s expand_aliases; alias d='declare'; d BASH_ALIAS_e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; alias d=\"'declare'\"; d BASH_ALIAS_e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; alias t='typeset'; t BASH_ALIAS_e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; alias e='export'; e BASH_ALIAS_x='echo $LINENO'; x",
        b"echo pre; shopt -s expand_aliases; alias r='readonly'; r BASH_ALIAS_x='echo $LINENO'; x",
        b"echo pre; shopt -s expand_aliases; alias l='local'; f() { l BASH_ALIAS_x='echo $LINENO'; x; }; f",
        b"echo pre; shopt -s expand_aliases; alias a2='a1'; alias a1='alias'; v='echo $LINENO'; a2 e=\"$v\"; e",
        b"echo pre; shopt -s expand_aliases; alias a='b'; alias b='echo $LINENO'; a",
        b"echo pre; shopt -s expand_aliases; alias c='command'; c alias e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; alias b='builtin'; b declare BASH_ALIAS_e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; alias s='set'; s -e",
        b"echo pre; shopt -s expand_aliases; alias o='shopt'; o -o errexit",
        b"echo pre; shopt -s expand_aliases; alias u='unset'; u a*",
        b"echo pre; shopt -s expand_aliases; f() { alias al='alias'; }; f; al e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; f() { alias bad='echo $LINENO'; }; f; bad",
        b"echo pre; shopt -s expand_aliases; 'declare' BASH_ALIAS_e='echo $LINENO'; e",
        b"echo pre; shopt -s expand_aliases; command declare BASH_ALIAS_e='echo $LINENO'; e",
    ] { reject(s)?; }
    Ok(())
}
