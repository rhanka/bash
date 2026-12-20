use super::s5c_tests::agree;

#[test]
fn s5c2_process_substitutions_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"cat <(echo a) <(printf 'b\\n\\n'); echo <(true) <(true)x; ls /dev", &[], 0, b"a\nb\n\n/dev/fd/63 /dev/fd/62x\nfd\nnull\nstderr\nstdin\nstdout\nzero\n")?;
    agree(b"cat <(ls /dev/fd) <(cat <(echo in)); false; echo <(exit 3) $?", &[], 0, b"63\nin\n/dev/fd/63 1\n")?;
    // Cleanup at command end, after an abort, a function return and an exit in a subshell.
    agree(b"f(){ cat $1; cat $1; return 2; }; f <(echo r); echo $?; echo <(true) $((1/0)); (exit <(true)); ls /dev/fd", &[], 0, b"r\nr\n2\n")?;
    // More iterations than descriptors: each command releases its own.
    agree(b"for i in $(seq 60); do cat <(echo $i) >> o; done; wc -l < o", &[], 0, b"60\n")
}

#[test]
fn s5c2_file_shorthand_and_limits_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"x=$(< f); echo \"[$x]\" $?; printf 'hi\\n\\n' > f; echo $(< f) \"$( <f )\"x $?; mkdir d; y=$(<d); echo $?", &[], 0, b"[] 1\nhi hix 0\n1\n")?;
    agree(b"echo pre; cat <(echo a) <(echo b) <(echo c)", &[("maxFileDescriptors", 12)], 126, b"pre\n")?;
    agree(b"echo pre; cat <(cat <(echo a))", &[("maxSubstitutionDepth", 1)], 126, b"pre\n")?;
    agree(b"seq 6 > f; echo pre; echo $(< f)", &[("maxStringLength", 9)], 126, b"pre\n")?;
    agree(b"seq 20 > f; echo pre; echo $(< f)", &[("maxStringLength", 9)], 126, b"pre\n")?;
    // Rejected before any effect: `/dev` targets, an output or redirected substitution, a joined second one.
    for script in [b"echo pre; echo $(< /dev/null)".as_slice(), b"echo pre; cat < <(echo a)", b"echo pre; echo a<(true)b<(true)"] {
        agree(script, &[], 2, b"")?;
    }
    Ok(())
}

#[test]
fn s5c2_review_rows_agree_across_fuels() -> Result<(), &'static str> {
    // The shorthand counts as a substitution level; a subshell body is not arithmetic.
    agree(b"echo hi > f; echo pre; echo $(< f)", &[("maxSubstitutionDepth", 0)], 126, b"pre\n")?;
    agree(b"echo hi > f; echo pre; echo $(echo $(< f))", &[("maxSubstitutionDepth", 1)], 126, b"pre\n")?;
    agree(b"echo <((true)); cat <((echo hi))", &[], 0, b"/dev/fd/63\nhi\n")?;
    // Shorthand forms that are not modelled and words joined to a process substitution are rejected.
    for script in [b"echo pre; echo \"[$(< \"f\")]\"".as_slice(), b"echo pre; echo $(0< f)", b"echo pre; echo $(< f;)",
        b"echo pre; echo `< f`", b"echo pre; echo $(< f\n)", b"echo pre; echo $(< a!b)", b"echo pre; cat <(< f)",
        b"echo pre; echo \"a\"<(true)", b"echo pre; echo x=<(true)", b"echo pre; echo a<(true)", b"echo pre; echo a>(true)"] {
        agree(script, &[], 2, b"")?;
    }
    Ok(())
}
