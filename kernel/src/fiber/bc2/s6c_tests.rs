use super::s4a_tests::{finish, out, spawn};

const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn agree(script: &[u8], over: &[(&str, u64)], exit: i32, want: &[u8]) -> Result<(), &'static str> {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, over)?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) {
            return Err("s6c case");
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
            return Err("s6c pre-effect reject");
        }
    }
    Ok(())
}

#[test]
fn s6c_traps_exit_and_err_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"trap 'echo bye:$?' EXIT; false", &[], 1, b"bye:1\n")?;
    agree(b"trap 'echo bye:$?; exit 9; echo nope' EXIT; exit 3", &[], 9, b"bye:3\n")?;
    agree(b"trap 'trap \"echo twice\" EXIT; echo once' EXIT; exit 0", &[], 0, b"once\n")?;
    agree(b"trap 'echo err:$?; false' ERR; false; echo after:$?; if false; then :; fi; while false; do :; done; ! true; false || echo or; false && echo no; echo done", &[], 0, b"err:1\nafter:1\nor\ndone\n")?;
    agree(b"trap 'echo e:$?' ERR; { false; }; if true; then false; fi; for i in 1; do false; done; echo ok", &[], 0, b"e:1\ne:1\ne:1\nok\n")?;
    agree(b"trap 'echo bye:$?' EXIT; trap 'echo err:$?' ERR; false; ( trap 'echo sub' EXIT; exit 2 ); trap -p EXIT; exit 3", &[], 3, b"err:1\nsub\nerr:2\ntrap -- 'echo bye:$?' EXIT\nbye:3\n")?;
    agree(b"trap 'echo e' ERR; trap '' ERR; trap -p ERR; false; trap - ERR; trap -p ERR; false; echo ok", &[], 0, b"trap -- '' ERR\nok\n")?;
    agree(b"trap 'echo top_err:$?' ERR; f(){ false; echo f_ok; }; f; g(){ false; }; g; h(){ trap 'echo fn_err:$?' ERR; false; echo h_done; }; h; k(){ false; echo k_ok; }; k; m(){ trap 'echo from_m:$?' EXIT; }; m; exit 4", &[], 4, b"f_ok\ntop_err:1\nfn_err:1\nh_done\nk_ok\nfrom_m:4\n")?;
    agree(b"cleanup(){ echo clean:$?; }; trap cleanup EXIT; exit 5", &[], 5, b"clean:5\n")?;
    agree(b"f(){ trap 'echo ret; return 5' ERR; false; echo no; }; f; echo s:$?", &[], 0, b"ret\ns:5\n")?;
    agree(b"trap 'echo hit; break; echo after_brk' ERR; for i in 1 2; do echo i:$i; false; done; echo done", &[], 0, b"i:1\nhit\nafter_brk\ni:2\nhit\nafter_brk\ndone\n")?;
    agree(b"trap '( trap \"echo inner:\\$?\" EXIT; exit 5 ); echo outer:$?' EXIT; exit 2", &[], 2, b"inner:5\nouter:5\n")?;
    agree(b"(trap 'echo T' EXIT; echo B) >/f; cat /f", &[], 0, b"B\nT\n")?;
    agree(b"(trap 'echo T' EXIT; echo B; exit 2) >/g; echo s:$?; cat /g", &[], 0, b"s:2\nB\nT\n")?;
    agree(b"{ trap 'echo T' EXIT; echo B; } | cat", &[], 0, b"B\nT\n")?;
    agree(b"{ trap 'echo T' EXIT; echo B; } >/h; cat /h", &[], 0, b"B\nT\n")?;
    agree(b"cap=$(trap 'echo cap' EXIT; echo body); echo \"cap:$cap\"", &[], 0, b"cap:body\ncap\n")?;
    Ok(())
}

#[test]
fn s6c_errexit_all_contexts_and_fatal_exit_trap() -> Result<(), &'static str> {
    agree(b"set -e; false; echo no", &[], 1, b"")?;
    agree(b"set -e; trap 'echo err:$?' ERR; trap 'echo bye:$?' EXIT; false; echo no", &[], 1, b"err:1\nbye:1\n")?;
    agree(b"set -o errexit; true | false; echo no", &[], 1, b"")?;
    agree(b"set -o pipefail -e; false | true; echo no", &[], 1, b"")?;
    agree(b"set -e; false | true; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; ! true; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; ! false; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; false && echo no; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; true && false; echo no", &[], 1, b"")?;
    agree(b"set -e; false || echo ok; echo yes", &[], 0, b"ok\nyes\n")?;
    agree(b"set -e; false || false; echo no", &[], 1, b"")?;
    agree(b"set -e; if false; then echo no; fi; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; while false; do echo no; done; echo ok", &[], 0, b"ok\n")?;
    agree(b"set -e; f(){ false; echo in; }; if f; then echo yes; else echo no; fi; echo after", &[], 0, b"in\nyes\nafter\n")?;
    agree(b"set -e; f(){ false; echo in; }; f && echo yes; echo after", &[], 1, b"")?;
    agree(b"set -e; f(){ false; echo in; }; f; echo no", &[], 1, b"")?;
    agree(b"set -e; (false; echo no); echo no", &[], 1, b"")?;
    agree(b"set -e; (false; echo no) || echo caught", &[], 0, b"caught\n")?;
    agree(b"set -e; x=$(echo hi; false; echo no); echo no", &[], 1, b"")?;
    agree(b"x=$(set -e; echo hi; false; echo no); echo \"[$x]:$?\"", &[], 0, b"[hi]:1\n")?;
    agree(b"set -e; set +e; false; echo ok", &[], 0, b"ok\n")?;
    agree(b"readonly R=1; trap 'echo ro:$?' EXIT; R=2; echo no", &[], 1, b"ro:1\n")?;
    agree(b"trap 'echo pe:$?' EXIT; echo ${UNSET:?boom}; echo no", &[], 1, b"pe:1\n")?;
    agree(b"trap 'echo LEAK' EXIT; while :; do :; done", &[("maxLoopIterations", 10)], 126, b"")?;
    Ok(())
}

#[test]
fn s6c_trap_syntax_error_and_pre_effect_rejections() -> Result<(), &'static str> {
    for fuel in FUELS {
        let mut f = spawn(b"trap 'if then' EXIT; exit 7", &[])?;
        let r = finish(&mut f, fuel)?;
        if r.exit != 7 || !out(&f).is_empty() || !f.stderr_chunk(128).starts_with(b"bash: trap: Parse error") {
            return Err("s6c trap syntax error");
        }
    }
    agree(b"trap 'timeout 1 echo x' EXIT; exit 2", &[], 2, b"x\n")?;
    for (script, exit, want_out, want_err) in [
        (b"echo pre; trap 'fi' EXIT; echo top".as_slice(), 0, b"pre\ntop\n".as_slice(), b"bash: trap: Parse error at 1:1: syntax error near unexpected token `fi'\n".as_slice()),
        (b"echo pre; trap 'echo \"unterm' EXIT; echo top", 2, b"pre\ntop\n", b"bash: line 1: unexpected EOF while looking for matching `\"'\n"),
        (b"echo pre; trap 'if true; then }; fi' EXIT; exit 7", 7, b"pre\n", b"bash: trap: Parse error at 1:15: syntax error near unexpected token `fi'\n"),
        (b"echo pre; trap 'echo > )' EXIT; exit 7", 7, b"pre\n", b"bash: trap: Parse error at 1:8: Expected redirection target\n"),
        (b"echo pre; trap 'echo \"unterm' ERR; false; echo after", 2, b"pre\n", b"bash: line 1: unexpected EOF while looking for matching `\"'\n"),
    ] {
        for fuel in FUELS {
            let mut f = spawn(script, &[])?;
            let r = finish(&mut f, fuel)?;
            if r.exit != exit || out(&f) != want_out || f.stderr_chunk(256) != want_err {
                return Err("s6c trap diag parity");
            }
        }
    }
    for script in [
        b"echo pre; cmd='echo hi'; trap \"$cmd\" EXIT".as_slice(),
        b"echo pre; trap 'eval echo x' EXIT",
        b"echo pre; trap \"sh -c 'echo x'\" EXIT",
        b"echo pre; trap \"echo $(date)\" EXIT",
        b"echo pre; f=-p; trap $f EXIT",
        b"echo pre; set -ex; echo ok",
        b"echo pre; trap 'echo )' EXIT; echo top",
        b"echo pre; trap 'echo a; }' EXIT; echo top",
        b"echo pre; trap 'echo )' ERR; false; echo after",
        b"echo pre; trap 'echo )' 0; echo top",
        b"echo pre; trap 'echo )' INT; echo top",
        b"echo pre; trap -- 'echo )' EXIT; echo top",
        b"echo pre; trap \"echo )\" EXIT; echo top",
        b"echo pre; trap 'trap \"echo )\" EXIT' EXIT; echo top",
    ] {
        reject_pre_effect(script)?;
    }
    Ok(())
}

#[test]
fn s6c_nested_trap_actions_prevalidated_from_child_fronts() -> Result<(), &'static str> {
    // A trap set inside a substitution child front must reach the parent's
    // compile-time pre-validation: valid actions still agree with the
    // reference behaviour, unparsable ones reject before any effect.
    agree(b"x=`trap 'echo ok' EXIT; echo cap`; echo \"[$x]:$?\"", &[], 0, b"[cap\nok]:0\n")?;
    agree(b"x=$(echo outer $(trap 'echo ok' EXIT; echo inner)); echo \"[$x]:$?\"", &[], 0, b"[outer inner ok]:0\n")?;
    agree(b"cap=$(trap 'echo cap' EXIT; echo body); echo \"cap:$cap\"", &[], 0, b"cap:body\ncap\n")?;
    for script in [
        b"x=$(trap 'echo hi; echo )' EXIT; echo cap); echo \"[$x]:$?\"".as_slice(),
        b"x=`trap 'echo hi; echo )' EXIT; echo cap`; echo \"[$x]:$?\"",
        b"cat <(trap 'echo hi; echo )' EXIT; echo cap)",
        b"x=$(cat <(trap 'echo hi; echo )' EXIT; echo cap)); echo \"[$x]:$?\"",
        b"echo pre; x=$(foo; trap 'echo )' EXIT; echo cap); echo \"[$x]:$?\"",
        b"x=$(trap 'echo hi; echo )' INT; echo cap); echo \"[$x]:$?\"",
        b"x=$(trap 'trap \"echo inner; echo )\" EXIT; echo outer' EXIT; echo cap); echo \"[$x]:$?\"",
        b"x=$(trap 'echo hi > /f; echo )' EXIT; echo cap); echo \"[$x]:$?\"",
    ] {
        reject_pre_effect(script)?;
    }
    Ok(())
}
