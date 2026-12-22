use super::s4a_tests::{finish, out, spawn};

const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn agree(script: &[u8], over: &[(&str, u64)], exit: i32, want: &[u8]) -> Result<(), &'static str> {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, over)?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) {
            return Err("s7a case");
        }
        first = Some(seen);
    }
    Ok(())
}

fn reject_pre_effect(script: &[u8]) -> Result<(), &'static str> {
    for fuel in FUELS {
        let mut f = spawn(script, &[])?;
        let r = finish(&mut f, fuel)?;
        if r.exit != 2 || f.work.cmds.get() != 0 || !f.stdout.is_empty()
            || f.stderr_chunk(64) != b"sh2: unsupported\n"
        {
            return Err("s7a pre-effect reject");
        }
    }
    Ok(())
}

#[test]
fn s7a_builtins_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"shopt -s extglob; shopt -q extglob; echo $?; shopt -p extglob", &[], 0, b"0\nshopt -s extglob\n")?;
    agree(b"shopt -s -o nounset; shopt -qo nounset; echo $?", &[], 0, b"0\n")?;
    agree(b"set -- a b c; shift 2; echo $1 $#; wait; echo $?", &[], 0, b"c 1\n0\n")?;
    agree(b"pushd /; dirs; popd; cd /; echo $PWD $?", &[], 0, b"/ /\n/ /\n/\n/ 0\n")?;
    agree(b"let 'a=2+3' 'a*=2'; echo $a $?; let 0; echo $?", &[], 0, b"10 0\n1\n")?;
    agree(b"getopts 'ab:' opt -a -b v; echo $opt $OPTIND; getopts 'ab:' opt -a -b v; echo $opt $OPTARG $OPTIND", &[], 0, b"a 2\nb v 4\n")?;
    agree(b"while read line; do echo \"[$line]\"; done <<< $'a\\nb\\nc'", &[], 0, b"[a]\n[b]\n[c]\n")?;
    agree(b"mapfile -t arr <<< $'x\\ny'; echo \"${arr[@]}\" ${#arr[@]}", &[], 0, b"x y 2\n")?;
    agree(b"f() { echo hi; echo bye; }; type f; type -t f; command -v f; command -V f", &[], 0, b"f is a function\nf () \n{ \n    echo hi; echo bye\n}\nfunction\nf\nf is a function\n")?;
    agree(b"command -v echo; command -V echo; command -v if; builtin echo ok; builtin; command", &[], 0, b"echo\necho is a shell builtin\nif\nok\n")?;
    agree(b"f() { command return 7; echo no; }; f; echo $?; g() { builtin return 9; echo no; }; g; echo $?", &[], 0, b"7\n9\n")?;
    agree(b"help -s cd", &[], 0, b"cd: cd [-L|-P] [dir]\n")?;
    agree(b"declare; typeset; export; export -p; readonly; readonly -p; echo $?", &[], 0, b"?=0\n0\n")?;
    agree(b"declare -p; echo $?", &[], 0, b"0\n")?;
    agree(b"builtin nope; echo $?", &[], 0, b"1\n")?;
    agree(b"f() { echo -n .; f; }; f", &[("maxCallDepth", 5)], 126, b".....")
}

#[test]
fn s7a_rejects_unmodelled_wrappers_and_combos_pre_effect() -> Result<(), &'static str> {
    for script in [
        b"echo pre; command eval 'echo x'".as_slice(),
        b"echo pre; builtin eval 'echo x'",
        b"echo pre; x=eval; command $x hi",
        b"echo pre; builtin 'echo' hi",
        b"echo pre; shopt -s -o noclobber",
        b"echo pre; cd /dev; echo x > null",
        b"a=1; declare -n ref=a; echo $ref",
        b"a=1; declare -n ref=a; ref=2; echo $a",
        b"declare -n ref=missing; echo $ref",
        b"a=1; declare -n r1=a; declare -n r2=r1; echo $r2",
        b"arr=(1 2 3); declare -n ref=arr; echo $ref",
        b"a=1; export -n ref=a; echo $ref",
        b"a=1; readonly -n ref=a; echo $ref",
        b"a=1; declare -nx ref=a; echo $ref",
        b"a=1; declare -nr ref=a; echo $ref; ref=2; echo $?",
        b"a=1; declare -p -n ref=a",
        b"a=1; declare -pn ref=a",
        b"a=1; declare -np ref=a",
        b"a=1; export -p -n ref=a",
        b"a=1; readonly -p -n ref=a",
        b"a=1; export -p '-n' ref=a",
        b"a=1; declare +n ref=a",
        b"a=1; export +n ref=a",
        b"a=1; readonly +n ref=a",
        b"a=1; export -z ref=a",
        b"a=1; export -i -p ref=a",
        b"a=1; readonly -r -p ref=a",
        b"a=1; declare -n",
    ] {
        reject_pre_effect(script)?;
    }
    Ok(())
}
