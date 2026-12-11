//! Native tests of the `let` builtin (§5.2): exit matrix, forms, error
//! termination, nounset, and the V31/V32 divergence behaviours.
use super::super::*;
use crate::fs::Vfs;
use crate::shell::{Config, Shell};
use std::string::String;

const CEIL: u64 = 1 << 30;

fn run(script: &str) -> Result<(i32, String, String), String> {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| format!("{e:?}"))?;
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let cfg = Config { profile: 1, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| format!("{e:?}"))?, &meta)
        .map_err(|(_, e)| format!("{e:?}"))?;
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() })
        .map_err(|e| format!("{e:?}"))?;
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err("unexpected host call".into()),
        }
    };
    let mut out: Vec<u8> = Vec::new();
    f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
    let mut err: Vec<u8> = Vec::new();
    f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
    Ok((res.exit, String::from_utf8_lossy(&out).into_owned(), String::from_utf8_lossy(&err).into_owned()))
}

fn eq(got: (i32, String, String), want: (i32, &str, &str)) -> Result<(), String> {
    let w = (want.0, want.1.to_string(), want.2.to_string());
    if got == w {
        Ok(())
    } else {
        Err(format!("got {got:?} want {w:?}"))
    }
}

#[test]
fn let_assign_and_exit_matrix() -> Result<(), String> {
    eq(
        run("let a=1; echo \"1:$a:$?\"; let a+=4; echo \"2:$a:$?\"; let 0; echo \"3:$?\"; let a=0; echo \"4:$?:$a\"; let 1 0; echo \"5:$?\"; let 0 1; echo \"6:$?\"; let 'm=1' 'm+=2' 'm*10'; echo \"7:$m:$?\"")?,
        (0, "1:1:0\n2:5:0\n3:1\n4:1:0\n5:1\n6:0\n7:3:0\n", ""),
    )
}

#[test]
fn let_ternary_increments_and_unset_read() -> Result<(), String> {
    eq(
        run("c=0; let 's = c ? 42 : 9'; echo \"a:$s\"; c=1; let 's = c ? 42 : 9'; echo \"b:$s\"; let x=3; let x++; echo \"c:$?:$x\"; let ++x; echo \"d:$?:$x\"; let 'qq=never_defined+2'; echo \"e:$qq:$?\"")?,
        (0, "a:9\nb:42\nc:0:4\nd:0:5\ne:2:0\n", ""),
    )
}

#[test]
fn let_forms_dashdash_empty_and_dash_expressions() -> Result<(), String> {
    eq(
        run("let; echo \"0:$?\"; let --; echo \"1:$?\"; let -- x=5; echo \"2:$x:$?\"; x=7; let -x; echo \"3:$?\"; let --help; echo \"4:$help:$?\"; let \"\"; echo \"5:$?\"; let \" \"; echo \"6:$?\"")?,
        (0, "0:1\n1:1\n2:5:0\n3:0\n4:-1:0\n5:1\n6:1\n", "bash: let: expression expected\n"),
    )
}

#[test]
fn let_syntax_and_division_errors_stop_evaluation() -> Result<(), String> {
    eq(
        run("let '1 2'; echo \"7:$?\"; let a = 1; echo \"8:$?:${a-unset}\"; let a=1/0 b=2; echo \"9:$?:${b-unset}\"")?,
        (
            0,
            "7:1\n8:1:unset\n9:1:unset\n",
            "bash: let: 1 2: 2: syntax error: invalid arithmetic operator (error token is \"2\")\nbash: let: =: =: syntax error: invalid arithmetic operator (error token is \"=\")\nbash: let: a=1/0: division by 0\n",
        ),
    )
}

#[test]
fn let_division_by_zero_plain_forms() -> Result<(), String> {
    eq(
        run("x=7; let 'x/0'; echo \"1:$?:$x\"; let 'x%0'; echo \"2:$?:$x\"; let 'x=x/0'; echo \"3:$?:$x\"; let 'y=1/0'; echo \"4:$?:${y-unset}\"")?,
        (
            0,
            "1:1:7\n2:1:7\n3:1:7\n4:1:unset\n",
            "bash: let: x/0: division by 0\nbash: let: x%0: division by 0\nbash: let: x=x/0: division by 0\nbash: let: y=1/0: division by 0\n",
        ),
    )
}

#[test]
fn let_compound_div_zero_preserves_target_v32() -> Result<(), String> {
    eq(
        run("x=7; let 'x/=0'; echo \"1:$?:$x\"; let 'x%=0'; echo \"2:$?:$x\"")?,
        (0, "1:1:7\n2:1:7\n", "bash: let: x/=0: division by 0\nbash: let: x%=0: division by 0\n"),
    )
}

#[test]
fn let_nounset_read_fails_assignment_succeeds() -> Result<(), String> {
    eq(
        run("set -u; let 'novar + 1'; echo \"5:$?\"; let 'newvar=3'; echo \"6:$?:$newvar\"")?,
        (0, "5:1\n6:0:3\n", "bash: let: novar + 1: novar: unbound variable\n"),
    )
}

#[test]
fn let_readonly_assignment_is_fatal_v31() -> Result<(), String> {
    eq(
        run("readonly R=5; (let R=0; echo \"in:$R\"); echo \"out:$?:$R\"")?,
        (0, "out:1:5\n", "bash: R: readonly variable\n"),
    )
}

#[test]
fn let_local_subshell_and_pipeline_state() -> Result<(), String> {
    eq(
        run("f(){ local lv=1; let 'lv=8'; echo \"f:$lv:$?\"; let 'glob=4'; }; f; echo \"g:${lv-unset}:$glob\"; sv=1; (let 'sv=9'; echo \"sub:$sv\"); echo \"outer:$sv\"; pv=1; let 'pv=9' | cat >/dev/null; echo \"pipe:$pv\"")?,
        (0, "f:8:0\ng:unset:4\nsub:9\nouter:1\npipe:1\n", ""),
    )
}

#[test]
fn let_array_elements_and_integer_attribute() -> Result<(), String> {
    eq(
        run("declare -i di=3; let 'di+=4'; echo \"i:$di:$?\"; let 'arr[1]=7'; let 'arr[9]=1'; echo \"a:${arr[1]}:${arr[9]}:${#arr[@]}:${!arr[@]}\"")?,
        (0, "i:7:0\na:7:1:2:1 9\n", ""),
    )
}

#[test]
fn let_unterminated_quote_reports_eof() -> Result<(), String> {
    eq(
        run("let 'a \"'; echo \"1:$?\"; let '\"'; echo \"2:$?\"; let 'a \"x'; echo \"3:$?\"; let \"a '\"; echo \"4:$?\"; let '1 2'; echo \"5:$?\"; let 'a=\"x\"'; echo \"6:$a:$?\"")?,
        (
            0,
            "1:1\n2:1\n3:1\n4:1\n5:1\n6:0:1\n",
            "bash: let: a \": line 1: unexpected EOF while looking for matching `\"'\nbash: let: \": line 1: unexpected EOF while looking for matching `\"'\nbash: let: a \"x: line 1: unexpected EOF while looking for matching `\"'\nbash: let: a ': line 1: unexpected EOF while looking for matching `''\nbash: let: 1 2: 2: syntax error: invalid arithmetic operator (error token is \"2\")\n",
        ),
    )
}

#[test]
fn let_shadowed_by_function() -> Result<(), String> {
    eq(run("let q=1; echo \"1:$q\"; let(){ echo F; }; let q=2; echo \"2:$q\"")?, (0, "1:1\nF\n2:1\n", ""))
}
