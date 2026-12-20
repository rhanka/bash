use super::s5c_tests::agree;

#[test]
fn s5c3_output_process_substitutions_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"echo x > >(cat); echo st:$?", &[], 0, b"x\nst:0\n")?;
    agree(b"echo x > >(cat > /o); cat /o; ls /dev", &[], 0, b"x\nfd\nnull\nstderr\nstdin\nstdout\nzero\n")?;
    agree(b"tee >(echo A) >(echo B) <<< hi; echo $?", &[], 0, b"hi\nB\nA\n0\n")?;
    agree(b"echo a > >(echo 1) > >(echo 2); echo $?; echo hi > >(echo a; echo b) > /out; cat /out", &[], 0, b"2\n1\n0\na\nb\nhi\n")?;
    agree(b"false; echo >(true) $?; echo hi > >(false; echo c); echo $?", &[], 0, b"/dev/fd/63 1\nc\n0\n")?;
    Ok(())
}

#[test]
fn s5c3_scopes_pipelines_unwinds_and_limits_agree_across_fuels() -> Result<(), &'static str> {
    agree(b"f(){ z=1; echo hi | tee $1 > /dev/null; return 4; }; f >(cat; echo \"[$z]\"); echo $?", &[], 0, b"hi\n[1]\n4\n")?;
    agree(b"echo hi > >(x=2; echo $x; exit 7); echo \"[$x]\" $?", &[], 0, b"2\n[] 0\n")?;
    agree(b"echo hi | tee >(cat) | wc -l; echo hi > >(tee >(tr a-z A-Z))", &[], 0, b"2\nhi\nHI\n")?;
    agree(b"echo hi > >(cat; readonly r=1; r=2); echo $?", &[], 0, b"hi\n0\n")?;
    agree(b"cat <(echo x) >(echo ran) $((1/0)); echo $?; echo hi > >(echo ran) $((1/0)); echo $?", &[], 0, b"ran\n1\n1\n")?;
    agree(b"mkdir /d; echo hi > >(echo ran) > /d; echo $?; ls /dev", &[], 0, b"ran\n1\nfd\nnull\nstderr\nstdin\nstdout\nzero\n")?;
    agree(b"echo pre; tee >(echo a) >(echo b) >(echo c) <<< x", &[("maxFileDescriptors", 12)], 126, b"pre\n")?;
    agree(b"echo pre; echo hi > >(cat)", &[("maxSubstitutionDepth", 0)], 126, b"pre\n")?;
    agree(b"echo hi > >(echo $(cat))", &[("maxSubstitutionDepth", 1)], 0, b"hi\n")?;
    agree(b"echo pre; echo $(echo hi > >(cat))", &[("maxSubstitutionDepth", 1)], 126, b"pre\n")?;
    // Pre-effect rejections: non-output redirect, compound redirect, assignment, list, joined word.
    for script in [b"echo pre; cat < >(echo a)".as_slice(), b"echo pre; { echo a; } > >(cat)",
        b"echo pre; x=>(true)", b"echo pre; echo a>(true)", b"echo pre; echo hi > >(cat)x"] {
        agree(script, &[], 2, b"")?;
    }
    Ok(())
}

#[test]
fn s5c3_long_runs_and_many_iterations_complete_at_every_fuel() -> Result<(), &'static str> {
    agree(b"for i in $(seq 60); do echo $i > >(cat >> /o); done; wc -l < /o", &[], 0, b"60\n")?;
    agree(b"printf '%06000d' 0 > /in; cat /in > >(wc -c)", &[], 0, b"6000\n")?;
    Ok(())
}
