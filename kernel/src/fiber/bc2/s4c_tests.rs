use super::s4a_tests::{finish, out, spawn};
use super::*;

type Test = Result<(), &'static str>;
const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn err(f: &Fiber) -> &[u8] { f.stderr_chunk(256) }

fn agree(script: &[u8], exit: i32, want_out: &[u8], want_err: &[u8]) -> Test {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, &[])?;
        let r = finish(&mut f, fuel)?;
        let seen = (r.exit, out(&f), err(&f).to_vec(), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want_out || seen.2 != want_err
            || first.as_ref().is_some_and(|v| *v != seen)
        {
            return Err("s4c case");
        }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s4c_heredoc_eof_and_nested_eof_agree_across_fuels() -> Test {
    let cases: &[(&[u8], i32, &[u8], &[u8])] = &[
        (b"cat <<EOF\nno end", 0, b"no end\n", b""),
        (b"cat <<EOF\nno end\n", 0, b"no end\n", b""),
        (b"cat <<EOF", 0, b"", b""),
        (b"cat <<EOF\n", 0, b"", b""),
        (b"cat <<-EOF\n\tbody", 0, b"body\n", b""),
        (b"cat <<-EOF\n\t", 0, b"\n", b""),
        (b"cat <<-EOF\n\tEOF", 0, b"", b""),
        (b"cat <<EOF\n\tEOF", 0, b"\tEOF\n", b""),
        (b"x=hi; cat <<EOF\n$x", 0, b"hi\n", b""),
        (b"cat <<'EOF'\n$x", 0, b"$x\n", b""),
        (b"cat <<A <<B\n1\nA\n2", 0, b"2\n", b""),
        (b"cat <<A <<B\n1\n2", 0, b"", b""),
        (b"echo \"$(foo", 2, b"", b"bash: syntax error: Parse error at 1:12: unexpected EOF while looking for matching `)'\n"),
        (b"echo $(echo \"foo", 2, b"", b"bash: line 1: unexpected EOF while looking for matching `\"'\n"),
        (b"echo $(echo ${x", 2, b"", b"bash: syntax error: Parse error at 0:0: unexpected EOF while looking for matching '}'\n"),
        (b"echo ${x", 2, b"", b"bash: syntax error: Parse error at 0:0: unexpected EOF while looking for matching '}'\n"),
        (b"echo ${x:-$(foo", 2, b"", b"bash: syntax error: Parse error at 1:16: unexpected EOF while looking for matching `)'\n"),
        (b"echo $((1+", 2, b"", b"bash: syntax error: Parse error at 1:11: unexpected EOF while looking for matching `)'\n"),
        (b"echo $(echo # cmt", 2, b"", b"bash: syntax error: Parse error at 1:18: unexpected EOF while looking for matching `)'\n"),
        (b"x=$(cat <<EOF\nbody", 2, b"", b"bash: syntax error: Parse error at 2:5: unexpected EOF while looking for matching `)'\n"),
    ];
    for &(s, code, want_o, want_e) in cases { agree(s, code, want_o, want_e)?; }
    Ok(())
}

#[test]
fn s4c_syntax_nul_braces_lineno_and_late_failures() -> Test {
    let cases: &[(&[u8], i32, &[u8], &[u8])] = &[
        (b"echo a; }", 2, b"", b"bash: syntax error: Parse error at 1:1: syntax error near unexpected token `}'\n"),
        (b"echo a )", 2, b"", b"bash: syntax error: Parse error at 1:1: syntax error near unexpected token `)'\n"),
        (b"a=(1 2", 2, b"", b"bash: syntax error: Parse error at 1:7: Expected RPAREN, got EOF\n"),
        (b"if true; then echo a; }\nfi", 2, b"", b"bash: syntax error: Parse error at 1:23: Expected FI, got RBRACE\n"),
        (b"for x in a; do echo $x; fi", 2, b"", b"bash: syntax error: Parse error at 1:25: Expected DONE, got FI\n"),
        (b"{ echo a; fi", 2, b"", b"bash: syntax error: Parse error at 1:11: Expected RBRACE, got FI\n"),
        (b"( echo a; }", 2, b"", b"bash: syntax error: Parse error at 1:11: Expected RPAREN, got RBRACE\n"),
        (b"if ; then echo a; fi", 2, b"", b"bash: syntax error: Parse error at 1:4: Expected THEN, got SEMICOLON\n"),
        (b"while ; do echo a; done", 2, b"", b"bash: syntax error: Parse error at 1:7: Expected DO, got SEMICOLON\n"),
        (b"echo a; esac", 2, b"", b"bash: syntax error: Parse error at 1:9: syntax error near unexpected token `esac'\n"),
        (b"echo $\0(x)", 2, b"", b"bash: syntax error: Parse error at 1:8: syntax error near unexpected token `('\n"),
        (b"echo $\0{x}", 0, b"$\0{x}\n", b""),
        (b"echo {a}", 0, b"{a}\n", b""),
        (b"echo {a,b}", 0, b"a b\n", b""),
        (b"echo a\necho ${LINENO:-d}", 0, b"a\n2\n", b""),
        (b"echo a\necho b\nv=$(echo ${LINENO:-0})\necho \"${LINENO:-0}:$v\"", 0, b"a\nb\n4:1\n", b""),
        (b"echo before; foo; echo ${x", 2, b"", b"bash: syntax error: Parse error at 0:0: unexpected EOF while looking for matching '}'\n"),
        (b"echo before; foo; a=(1 2", 2, b"", b"bash: syntax error: Parse error at 1:25: Expected RPAREN, got EOF\n"),
        (b"echo before; foo; echo $LINENO", 2, b"", b"sh2: unsupported\n"),
        (b"if ;; do\na", 2, b"", b"sh2: unsupported\n"),
        (b"while ;; do\na", 2, b"", b"sh2: unsupported\n"),
    ];
    for &(s, code, want_o, want_e) in cases { agree(s, code, want_o, want_e)?; }
    Ok(())
}
