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
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) { return Err("s4b2 case"); }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s4b2_case_terminators_and_status_rules_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"for w in a b zz ''; do case $w in a) echo A;& b) echo B;;& *) echo s;; esac; done", 0, b"A\nB\ns\nB\ns\ns\ns\n")?;
    agree(b"false; case x in x) echo $?;; esac; case q in x) ;; esac; echo $?; false; case a in a) ;& b) echo $?;; esac", 0, b"1\n0\n0\n")?;
    agree(b"case a in (b|a) false;;& *) ;; esac; echo $?; case a in\na)\necho x\n;;\nesac\ncase a in esac; echo $?", 0, b"1\nx\n0\n")?;
    agree(b"p='a*'; case 'a*' in \"$p\") echo lit;; esac; case abc in $p) echo glob;; esac | cat", 0, b"lit\nglob\n")?;
    agree(b"case a in a) case b in b) echo n; esac;; esac; case a in a) (echo s) esac", 0, b"n\ns\n")?;
    agree(b"case a in a) echo x", 2, b"")
}

#[test]
fn s4b2_loop_forms_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"set -- p q; for x; do echo $x; done; for y do echo $y; done; for z\nin a; do echo $z; done", 0, b"p\nq\np\nq\na\n")?;
    // The implicit list splits, drops empty fields and keeps an unmatched glob, like unquoted `$@`.
    agree(b"set -- 'a b' '' 'zq*'; for x; do echo \"[$x]\"; done; IFS=:; set -- 'a:b' ' c ' ''; for x do echo \"[$x]\"; done", 0, b"[a]\n[b]\n[zq*]\n[a]\n[b]\n[ c ]\n")?;
    agree(b"set --; for x; do echo $x; done; IFS=; set -- 'a b' ''; for x\ndo echo \"[$x]\"; done; echo $?", 0, b"[a b]\n0\n")?;
    agree(b"for (( i = 0 ; i < 3 ; i++ )); do echo $i; done; echo $?; for ((;;)); do echo a; exit 3; done", 3, b"0\n1\n2\n0\na\n")?;
    agree(b"for ((i=0;i<1;i=1/0)); do echo a; done; echo $?; for ((;1/0;)); do :; done; echo $?", 0, b"a\n1\n1\n")?;
    agree(b"false; if then echo no; else echo e; fi; if (false) then :; else echo f; fi; { (echo g) }", 0, b"e\nf\ng\n")?;
    agree(b"select x; echo $?", 0, b"127\n")?;
    // A long C-style loop runs for longer than 255 ticks.
    agree(b"n=0; for ((i=0; i<300; i++)); do n=$((n+1)); done; echo $n", 0, b"300\n")
}
