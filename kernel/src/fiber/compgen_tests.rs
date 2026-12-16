//! Native unit tests for `compgen` (L6b-1 slice S5, spec 7 item 6): wordlist pipeline per
//! step, generation order, exit matrix, `-F`/`-C` frames, and the candidate cap.
use super::super::case_tests::{run, run_with};
use super::{bytes_in, CompgenCollect, Fail, Fiber, HostReq, KVec, Opts, Outcome, ShellArray, Step};
use crate::fiber::Status;
use crate::fs::{Op, Vfs};
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, G_CUSTOM, Shell};

fn wf(v: &crate::fs::Vfs, path: &'static [u8], data: &[u8]) -> Result<(), &'static str> {
    v.op(Op::WriteFile { path, data, offset: None, truncate: true, mode: Some(0o644), mtime_ms: None })
        .map(|_| ())
        .map_err(|_| "fixture file creation failed")
}

fn wd(v: &crate::fs::Vfs, path: &'static [u8]) -> Result<(), &'static str> {
    v.op(Op::Mkdir { path, recursive: true, mode: Some(0o755) })
        .map(|_| ())
        .map_err(|_| "fixture directory creation failed")
}

fn completion_fiber(script: &[u8], overrides: &[(&str, u64)], custom: &[&str]) -> Result<Fiber, &'static str> {
    let ceiling = super::super::case_tests::CEIL;
    crate::mem::testing::reset(ceiling);
    let budget = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
    let vfs = KRc::try_new_in(vfs, &budget).map_err(|_| "vfs allocation")?;
    let config = Config { profile: 1, overrides, grants: G_CUSTOM, custom_commands: custom, ..Config::default() };
    let shell = Shell::create(vfs, &config, ceiling).map_err(|_| "shell")?;
    let shell = KRc::try_new_in(shell, &budget).map_err(|_| "shell allocation")?;
    Fiber::spawn(shell, None, &Opts { script, ..Opts::default() }).map_err(|_| "fiber")
}

const KW_LIST: &str = "!\n[[\n]]\ncase\ndo\ndone\nelif\nelse\nesac\nfi\nfor\nfunction\nif\nin\nthen\ntime\nuntil\nwhile\n{\n}\n";

#[test]
fn wordlist_prefix_and_no_match_exit() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'aa bb cc' -- a; echo rc:$?; compgen -W 'aa bb cc' -- zz; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "aa\nrc:0\nrc:1\n", "") { return Err("wordlist_prefix_and_no_match_exit"); }
    Ok(())
}

#[test]
fn wordlist_no_operand_and_empty_list() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'aa bb'; echo rc:$?; compgen -W ''; echo rc:$?; compgen -- a; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "aa\nbb\nrc:0\nrc:0\nrc:1\n", "") { return Err("wordlist_no_operand_and_empty_list"); }
    Ok(())
}

#[test]
fn wordlist_last_wins_and_extra_operands_ignored() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'aa bb' -W 'cc dd' -- c; compgen -W 'aa bb cc' a zz; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "cc\naa\nrc:0\n", "") { return Err("wordlist_last_wins_and_extra_operands_ignored"); }
    Ok(())
}

#[test]
fn glued_and_bundled_option_words_are_ignored() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W'aa bb' -- b; echo rc:$?; compgen -fa -- ''; echo rc:$?; compgen -Afile -- a; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "rc:1\nrc:1\nrc:1\n", "") { return Err("glued_and_bundled_option_words_are_ignored"); }
    Ok(())
}

#[test]
fn scan_errors_unknown_action_and_option() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -A nosuchact -- x; echo rc:$?; compgen -o nosort; echo rc:$?; compgen -o nosuchopt; echo rc:$?");
    if (code, out.as_str(), err.as_str()) != (0, "rc:2\nrc:2\nrc:2\n", "compgen: nosuchact: invalid action name\ncompgen: nosort: invalid option name\ncompgen: nosuchopt: invalid option name\n") {
        return Err("scan_errors_unknown_action_and_option");
    }
    Ok(())
}

#[test]
fn scan_errors_missing_option_values() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W; echo rc:$?; compgen -F; echo rc:$?; compgen -A; echo rc:$?; compgen -o; echo rc:$?");
    if (code, out.as_str(), err.as_str()) != (0, "rc:2\nrc:2\nrc:2\nrc:2\n", "compgen: -W: option requires an argument\ncompgen: -F: option requires an argument\ncompgen: -A: option requires an argument\ncompgen: -o: option requires an argument\n") {
        return Err("scan_errors_missing_option_values");
    }
    Ok(())
}

#[test]
fn unknown_options_and_g_are_ignored() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -Z -W 'aa' -- a; compgen --foo -W 'bb' -- b; compgen -G '/w' -W 'cc' -- c; compgen -Z; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "aa\nbb\ncc\nrc:0\n", "") { return Err("unknown_options_and_g_are_ignored"); }
    Ok(())
}

#[test]
fn files_listing_includes_dotfiles_sorted() -> Result<(), &'static str> {
    let mut fixture = Ok(());
    let (code, _, _, out, err, _) = run_with("compgen -f -- /w/; echo rc:$?", &[], |v| {
        fixture = wd(v, b"/w/d")
            .and_then(|()| wf(v, b"/w/f", b"x"))
            .and_then(|()| wf(v, b"/w/.hid", b""))
            .and_then(|()| wf(v, b"/w/a.txt", b""));
    });
    fixture?;
    if (code, out.as_str(), err.as_str()) !=  (0, "/w/.hid\n/w/a.txt\n/w/d\n/w/f\nrc:0\n", "") { return Err("files_listing_includes_dotfiles_sorted"); }
    Ok(())
}

#[test]
fn files_dirpart_base_and_missing_directory() -> Result<(), &'static str> {
    let mut fixture = Ok(());
    let (code, _, _, out, err, _) = run_with(
        "compgen -f -- /w/d/; compgen -f -- /w/d/.; compgen -f -- /w/none/; echo rc:$?; compgen -f -- /w/d/..; echo rc:$?",
        &[],
        |v| {
            fixture = wd(v, b"/w/d")
                .and_then(|()| wf(v, b"/w/d/k", b""))
                .and_then(|()| wf(v, b"/w/d/.h", b""));
        },
    );
    fixture?;
    if (code, out.as_str(), err.as_str()) !=  (0, "/w/d/.h\n/w/d/k\n/w/d/.h\nrc:1\nrc:1\n", "") { return Err("files_dirpart_base_and_missing_directory"); }
    Ok(())
}

#[test]
fn dirnames_prints_before_default_with_duplicates_kept() -> Result<(), &'static str> {
    let mut fixture = Ok(());
    let (code, _, _, out, err, _) = run_with("compgen -o default -o dirnames -- /w/; echo rc:$?", &[], |v| {
        fixture = wd(v, b"/w/d").and_then(|()| wf(v, b"/w/f", b""));
    });
    fixture?;
    if (code, out.as_str(), err.as_str()) !=  (0, "/w/d\n/w/d\n/w/f\nrc:0\n", "") { return Err("dirnames_prints_before_default_with_duplicates_kept"); }
    Ok(())
}

#[test]
fn wordlist_expansion_substitutions_split_fields() -> Result<(), &'static str> {
    for (script, want) in [
        ("V='alpha beta'; compgen -W '$V gamma'", "alpha\nbeta\ngamma\n"),
        ("compgen -W '$(echo gen1 gen2)'", "gen1\ngen2\n"),
        ("compgen -W '$((1+2)) x'", "3\nx\n"),
        ("compgen -W 'pre$(echo hi)post'", "prehipost\n"),
    ] {
        let (code, out, err) = run(script);
        if (code, out.as_str(), err.as_str()) !=  (0, want, "") { return Err("wordlist_expansion_substitutions_split_fields"); }
    }
    Ok(())
}

#[test]
fn wordlist_expansion_quotes_backslash_and_glob_literal() -> Result<(), &'static str> {
    for (script, want) in [
        ("compgen -W '\"a b\"'", "a\nb\n"),
        ("compgen -W 'x\\ y z'", "x y\nz\n"),
        ("compgen -W '*.txt'", "*.txt\n"),
    ] {
        let (code, out, err) = run(script);
        if (code, out.as_str(), err.as_str()) !=  (0, want, "") { return Err("wordlist_expansion_quotes_backslash_and_glob_literal"); }
    }
    Ok(())
}

#[test]
fn wordlist_brace_comma_family() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'a{b,c}d x{1,2,3}y {a,b} a{b}d a{b,c{d,e}}'");
    if (code, out.as_str(), err.as_str()) !=  (0, "ab\ncd\nx1\n2\n3y\na\nb\na{b}d\nab\ncd\ne\n", "") { return Err("wordlist_brace_comma_family"); }
    Ok(())
}

#[test]
fn wordlist_tilde_rules() -> Result<(), &'static str> {
    let (code, out, err) = run("HOME=/h compgen -W '~/x ~ ~root'");
    if (code, out.as_str(), err.as_str()) !=  (0, "/h/x\n~\n~root\n", "") { return Err("wordlist_tilde_rules"); }
    Ok(())
}

#[test]
fn wordlist_custom_ifs_splitting() -> Result<(), &'static str> {
    for (script, want) in [
        ("IFS=: compgen -W 'a:b c:d'", "a\nb c\nd\n"),
        ("IFS=: compgen -W 'a\\:b:c'", "a:b\nc\n"),
        ("IFS=: compgen -W 'x::y'", "x\ny\n"),
        ("IFS= compgen -W 'a b'", "a b\n"),
        ("compgen -W 'a:b c'", "a:b\nc\n"),
    ] {
        let (code, out, err) = run(script);
        if (code, out.as_str(), err.as_str()) !=  (0, want, "") { return Err("wordlist_custom_ifs_splitting"); }
    }
    Ok(())
}

#[test]
fn actions_state_variable_export_function_alias() -> Result<(), &'static str> {
    let (code, out, err) = run("A1=1; arr=(x y); compgen -A variable -- A; compgen -v -- arr; export EX1=1; compgen -A export -- E; myfn(){ :; }; compgen -A function -- my; BASH_ALIAS_myali='echo hi'; BASH_ALIAS_empty=''; compgen -A alias -- my; compgen -A alias -- empty; compgen -A arrayvar -- arr; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "A1\narr\nEX1\nmyfn\nmyali\nempty\nrc:1\n", "") { return Err("actions_state_variable_export_function_alias"); }
    Ok(())
}

#[test]
fn actions_variable_includes_pipestatus_after_pipeline() -> Result<(), &'static str> {
    let (code, out, err) = run("true | true; compgen -A variable -- PIPESTATUS; compgen -v -- PIPESTATUS; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "PIPESTATUS\nPIPESTATUS\nrc:0\n", "") { return Err("actions_variable_includes_pipestatus_after_pipeline"); }
    Ok(())
}

#[test]
fn actions_keyword_full_list() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -k -- ''");
    if (code, out.as_str(), err.as_str()) !=  (0, KW_LIST, "") { return Err("actions_keyword_full_list"); }
    Ok(())
}

#[test]
fn actions_shopt_and_user_tables() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -A shopt -- assoc; compgen -A shopt -- globskipdots; echo rc:$?; compgen -A shopt -- xpg; compgen -A user -- ''");
    if (code, out.as_str(), err.as_str()) !=  (0, "assoc_expand_once\nrc:1\nxpg_echo\nnobody\nroot\n", "") { return Err("actions_shopt_and_user_tables"); }
    Ok(())
}

#[test]
fn actions_builtin_helptopic_command_stable_prefixes() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -A builtin -- hi; compgen -A helptopic -- hi; compgen -A builtin -- ec; PATH= compgen -A command -- ec; BASH_ALIAS_echotest='echo x'; echofn(){ :; }; PATH= compgen -A command -- echo");
    if (code, out.as_str(), err.as_str()) !=  (0, "history\nhistory\necho\necho\necho\nechofn\nechotest\n", "") { return Err("actions_builtin_helptopic_command_stable_prefixes"); }
    Ok(())
}

#[test]
fn actions_empty_sets_and_dead_shorthands() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -A job; echo rc:$?; compgen -A setopt; echo rc:$?; compgen -A signal; echo rc:$?; compgen -A binding; echo rc:$?; compgen -b -- ''; echo rc:$?; compgen -c -- e; echo rc:$?; compgen -a -- e; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "rc:0\nrc:0\nrc:0\nrc:0\nrc:1\nrc:1\nrc:1\n", "") { return Err("actions_empty_sets_and_dead_shorthands"); }
    Ok(())
}

#[test]
fn filter_x_exclude_and_include() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'aa ab bb' -X 'a*' -- ''; compgen -W 'aa ab bb' -X '!a*' -- ''");
    if (code, out.as_str(), err.as_str()) !=  (0, "bb\naa\nab\n", "") { return Err("filter_x_exclude_and_include"); }
    Ok(())
}

#[test]
fn filter_x_over_function_output_and_decoration() -> Result<(), &'static str> {
    let (code, out, err) = run("f(){ COMPREPLY=(aa bb); }; compgen -F f -X 'a*' -- ''; compgen -W 'aa bb' -P 'pre:' -S ':suf' -- a");
    if (code, out.as_str(), err.as_str()) !=  (0, "bb\npre:aa:suf\n", "") { return Err("filter_x_over_function_output_and_decoration"); }
    Ok(())
}

#[test]
fn exit_code_matrix() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -W 'zz' -X 'z*'; echo rc:$?; compgen -W 'zz' -X 'z*' -- ''; echo rc:$?; compgen -W 'aa' -- zz; echo rc:$?; compgen -W 'aa' -P 'x' -- aa; echo rc:$?; compgen -P 'x' -- ''; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "rc:0\nrc:1\nrc:1\nxaa\nrc:0\nrc:1\n", "") { return Err("exit_code_matrix"); }
    Ok(())
}

#[test]
fn f_invocation_sets_comp_vars_and_restores() -> Result<(), &'static str> {
    let (code, out, err) = run("COMP_CWORD=99; f(){ echo \"1=$1 2=$2 3=$3 cw=$COMP_CWORD pt=$COMP_POINT ln=[$COMP_LINE] words=${#COMP_WORDS[@]} reply=${#COMPREPLY[@]}\"; COMPREPLY=(zeta alpha); }; compgen -F f -- pre; echo restored:$COMP_CWORD");
    if (code, out.as_str(), err.as_str()) !=  (0, "1=compgen 2=pre 3= cw=-1 pt=0 ln=[] words=0 reply=0\nzeta\nalpha\nrestored:99\n", "") { return Err("f_invocation_sets_comp_vars_and_restores"); }
    Ok(())
}

#[test]
fn wordlist_astral_ifs_splits_utf16_units() -> Result<(), &'static str> {
    // Reference (just-bash) tokenising is by UTF-16 code unit: a lone surrogate half is a
    // piece, carried in kernel bytes with the sentinel lead (DE01 = F5 98 81, D83D = F5 80 BD).
    let cases: [(&str, &[u8]); 5] = [
        ("IFS=\u{1F600} compgen -W '\u{1F601}\u{1F600}x'", b"\xF5\x98\x81\nx\n"),
        ("IFS=\u{1F600} compgen -W 'x\u{1F601}y'", b"x\n\xF5\x98\x81y\n"),
        ("IFS=\u{1F601} compgen -W '\u{1F601}\u{1F600}x'", b"\xF5\x98\x80x\n"),
        ("IFS=\u{1F600} compgen -W 'a\\\u{1F600}b'", b"a\xF5\x80\xBD\nb\n"),
        ("IFS=\u{1F600} compgen -W 'a\u{1F600}b'", b"a\nb\n"),
    ];
    for (script, want) in cases {
        let mut fiber = completion_fiber(script.as_bytes(), &[], &[])?;
        let Step::Done(result) = fiber.run(100_000) else {
            return Err("astral wordlist run did not finish without a host call");
        };
        if result.exit != 0 || fiber.stdout_chunk(1024) != want || !fiber.stderr_chunk(1024).is_empty() {
            return Err("astral IFS split did not produce the reference code-unit pieces");
        }
    }
    Ok(())
}

#[test]
fn astral_piece_keeps_its_sentinel_on_the_exec_text_stdout() -> Result<(), &'static str> {
    // The exec text stdout is a text sink: the generated half keeps its sentinel form (DE01 = F5 98 81).
    let mut fiber = completion_fiber(
        b"v=$(IFS=\xF0\x9F\x98\x80 compgen -W '\xF0\x9F\x98\x81\xF0\x9F\x98\x80x'); echo \"$v\"",
        &[],
        &[],
    )?;
    let Step::Done(result) = fiber.run(100_000) else {
        return Err("astral text run did not finish without a host call");
    };
    if result.exit != 0 || fiber.stdout_chunk(1024) != b"\xF5\x98\x81\nx\n" || !fiber.stderr_chunk(1024).is_empty() {
        return Err("a generated lone surrogate must keep its sentinel form on the exec text stdout");
    }
    Ok(())
}

#[test]
fn astral_piece_takes_the_replacement_form_in_byte_sinks() -> Result<(), &'static str> {
    // A file, a command pipe and a here-string are byte streams: the half takes the byte form a
    // reference encoder substitutes for an unpaired surrogate (U+FFFD = EF BF BD, base64 "77+9"),
    // where the sentinel form (F5 98 81) would encode as "9ZiB".
    let cases: [(&str, &str); 3] = [
        ("v=$(IFS=\u{1F600} compgen -W '\u{1F601}\u{1F600}x'); echo \"$v\" > /w/f; base64 /w/f", "77+9CngK\n"),
        ("v=$(IFS=\u{1F600} compgen -W '\u{1F601}\u{1F600}x'); echo \"$v\" | base64", "77+9CngK\n"),
        ("v=$(IFS=\u{1F600} compgen -W '\u{1F601}\u{1F600}x'); cat <<< \"$v\" | base64", "77+9CngK\n"),
    ];
    for (script, want) in cases {
        let (code, _, _, out, err, _) = run_with(script, &[], |v| { let _ = wd(v, b"/w"); });
        if (code, out.as_str(), err.as_str()) != (0, want, "") {
            return Err("a generated lone surrogate must take the U+FFFD byte form in a byte sink");
        }
    }
    Ok(())
}

#[test]
fn f_global_assoc_and_missing_function() -> Result<(), &'static str> {
    let (code, out, err) = run("f(){ declare -gA COMPREPLY; COMPREPLY[k]=first; COMPREPLY[z]=second; }; compgen -F f -- x; compgen -F nosuchfn -- x; echo rc:$?");
    if (code, out.as_str(), err.as_str()) != (0, "first\nsecond\nrc:1\n", "") {
        return Err("expected both associative values and status 1 for a missing function");
    }
    Ok(())
}

#[test]
fn f_collects_a_scalar_after_the_reply_array_is_removed() -> Result<(), &'static str> {
    // The kernel unset builtin removes the reply array the completion call initialized.
    let script = b"f(){ unset COMPREPLY; COMPREPLY=solo; }; COMPREPLY=before; compgen -F f -- x; echo rc:$?; echo $COMPREPLY";
    let mut fiber = completion_fiber(script, &[], &[])?;
    let Step::Done(result) = fiber.run(100_000) else {
        return Err("completion did not finish");
    };
    let restored = result.env.get(b"COMPREPLY").map(|v| v.value.as_slice());
    if result.exit != 0 || restored != Some(b"before") ||
        fiber.stdout_chunk(1024) != b"solo\nrc:0\nbefore\n" || !fiber.stderr_chunk(1024).is_empty() {
        return Err("expected the scalar candidate, immediate compgen status 0, and the restored caller value");
    }
    // With no caller scalar to restore, the function-created scalar stays (recorded oracle shape).
    let script = b"f(){ unset COMPREPLY; COMPREPLY=solo; }; compgen -F f -- x; echo rc:$?";
    let mut fiber = completion_fiber(script, &[], &[])?;
    let Step::Done(result) = fiber.run(100_000) else {
        return Err("completion did not finish");
    };
    let kept = result.env.get(b"COMPREPLY").map(|v| v.value.as_slice());
    if result.exit != 0 || kept != Some(b"solo") ||
        fiber.stdout_chunk(1024) != b"solo\nrc:0\n" || !fiber.stderr_chunk(1024).is_empty() {
        return Err("expected the scalar candidate, immediate compgen status 0, and the kept function scalar");
    }
    Ok(())
}

#[test]
fn work_is_charged_before_option_values_and_wordlist_scans() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let long = [b'x'; 256];
    let option = bytes_in(b"-G", &fiber.live).map_err(|_| "option")?;
    let value = bytes_in(&long, &fiber.live).map_err(|_| "value")?;
    if !matches!(fiber.compgen_scan(&[option, value]), Err(Fail::Work)) {
        return Err("a long option value must exhaust the available work");
    }
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    state.wordlist = Some(bytes_in(&[b' '; 256], &fiber.live).map_err(|_| "wordlist")?);
    if !matches!(fiber.compgen_wordlist_pieces(&mut state), Err(Fail::Work)) {
        return Err("a long list of delimiters must exhaust work even with no candidates");
    }
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 3)], &[])?;
    let mut pieces = KVec::new_in(&fiber.live);
    if !matches!(fiber.compgen_brace_expand(b"{{{{x}}}}", &mut pieces), Err(Fail::Work)) || !pieces.is_empty() {
        return Err("repeated brace scans must exhaust work before producing a piece");
    }
    Ok(())
}

#[test]
fn action_tables_charge_before_materializing_candidates() -> Result<(), &'static str> {
    let cases: [(&[u8], u64); 4] = [(b"builtin", 2), (b"keyword", 2), (b"user", 1), (b"shopt", 2)];
    for (action, limit) in cases {
        let mut fiber = completion_fiber(b"", &[("maxWorkUnits", limit)], &[])?;
        let state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
        let mut out = KVec::new_in(&fiber.live);
        if !matches!(fiber.compgen_action_set(&state, action, &mut out), Err(Fail::Work)) || out.len() as u64 > limit {
            return Err("a table generator must exhaust work before producing its full candidate set");
        }
    }
    Ok(())
}

#[test]
fn path_split_charges_the_whole_path_before_materializing_dirs() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 3)], &[])?;
    let mut path = [b'a'; 300].to_vec();
    path.push(b':');
    path.extend([b'b'; 300]);
    fiber.env.set(b"PATH", &path, false).map_err(|_| "PATH seed")?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    if !matches!(fiber.compgen_path_dirs(&mut state), Err(Fail::Work)) || !state.path_dirs.is_empty() {
        return Err("the PATH split must charge the full scan before materializing the first directory");
    }
    Ok(())
}

#[test]
fn alias_generator_charges_long_names_before_copying() -> Result<(), &'static str> {
    let mut key = b"BASH_ALIAS_".to_vec();
    key.extend_from_slice(&[b'x'; 600]);
    let mut probe = completion_fiber(b"", &[], &[])?;
    probe.env.set(&key, b"echo hi", false).map_err(|_| "alias seed")?;
    let mut before: u64 = 0;
    for (name, _) in probe.env.iter() {
        if name.bytes() == key.as_slice() {
            break;
        }
        before += 1 + (name.bytes().len() / 256) as u64;
    }
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", before + 1)], &[])?;
    fiber.env.set(&key, b"echo hi", false).map_err(|_| "alias seed")?;
    let state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    let mut out = KVec::new_in(&fiber.live);
    if !matches!(fiber.compgen_action_set(&state, b"alias", &mut out), Err(Fail::Work)) || !out.is_empty() {
        return Err("a long alias name must exhaust work before its candidate is copied");
    }
    Ok(())
}

#[test]
fn listing_set_charges_long_names_before_copying() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    let entry = bytes_in(&[b'y'; 768], &fiber.live).map_err(|_| "entry")?;
    state.main_entries.try_push((entry, crate::fs::Kind::File)).map_err(|_| "entry")?;
    let mut out = KVec::new_in(&fiber.live);
    if !matches!(fiber.compgen_listing_set(&state, false, &mut out), Err(Fail::Work)) || !out.is_empty() {
        return Err("a long directory candidate must exhaust work before it is copied");
    }
    Ok(())
}

#[test]
fn listing_set_charges_rejected_long_names_before_prefix_compare() -> Result<(), &'static str> {
    // Entry differs from the 768-byte word only at its final byte, so the prefix
    // comparison scans the whole name before rejecting it.
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 5)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    state.word = Some(bytes_in(&[b'y'; 768], &fiber.live).map_err(|_| "word")?);
    let mut entry = [b'y'; 768];
    entry[767] = b'z';
    let entry = bytes_in(&entry, &fiber.live).map_err(|_| "entry")?;
    state.main_entries.try_push((entry, crate::fs::Kind::File)).map_err(|_| "entry")?;
    let mut out = KVec::new_in(&fiber.live);
    if !matches!(fiber.compgen_listing_set(&state, false, &mut out), Err(Fail::Work)) || !out.is_empty() {
        return Err("a rejected long directory name must be charged byte-proportionally before the prefix compare");
    }
    Ok(())
}

#[test]
fn advance_and_ifs_charges_precede_piece_copies() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    state.pieces_on = true;
    let piece = bytes_in(&[b'x'; 768], &fiber.live).map_err(|_| "piece")?;
    state.pieces.try_push(piece).map_err(|_| "piece")?;
    if !matches!(fiber.compgen_advance(&mut state), Err(Fail::Work)) || !state.candidates.is_empty() {
        return Err("a long wordlist piece must be charged before it is copied");
    }
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    fiber.env.set(b"IFS", &[b'x'; 768], false).map_err(|_| "IFS seed")?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    state.wordlist = Some(bytes_in(b"ab", &fiber.live).map_err(|_| "wordlist")?);
    if !matches!(fiber.compgen_wordlist_pieces(&mut state), Err(Fail::Work)) || state.pieces_on {
        return Err("a long IFS value must be charged before it is copied");
    }
    Ok(())
}

#[test]
fn step_charges_the_word_before_the_listing_probe() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    state.opt_default = true;
    state.word = Some(bytes_in(&[b'y'; 768], &fiber.live).map_err(|_| "word")?);
    let res = {
        let mut ctx = crate::cmd::CmdCtx { fiber: &mut fiber, xpg_echo: false };
        state.step(&mut ctx, None)
    };
    if !matches!(res, Err(Fail::Work)) || state.probe.is_some() {
        return Err("a long listing operand must exhaust work before any directory probe starts");
    }
    Ok(())
}

#[test]
fn path_names_charge_long_names_before_copying() -> Result<(), &'static str> {
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", 2)], &[])?;
    let mut state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    let mut list = KVec::new_in(&fiber.live);
    let name = bytes_in(&[b'z'; 768], &fiber.live).map_err(|_| "name")?;
    let stat = crate::fs::Stat { kind: crate::fs::Kind::File, size: 0, mode: 0o755, mtime_ms: 0, dev: 0, ino: 0 };
    list.try_push((name, stat)).map_err(|_| "entry")?;
    let res = Ok(crate::cmd::VfsReply::EntriesPlus(list));
    if !matches!(state.store(&mut fiber, 1, res), Err(Fail::Work)) || !state.path_names.is_empty() {
        return Err("a long PATH candidate must exhaust work before it is copied");
    }
    Ok(())
}

#[test]
fn variable_generator_spends_no_second_scan_for_pipestatus() -> Result<(), &'static str> {
    let seed = |fiber: &mut Fiber| -> Result<(), &'static str> {
        for name in [b"PIPESTATUS".as_slice(), b"zarr".as_slice()] {
            let key = bytes_in(name, &fiber.live).map_err(|_| "array name")?;
            let arr = ShellArray::Indexed(KVec::new_in(&fiber.live));
            fiber.arrays.arrays.try_insert(key, arr).map_err(|_| "array seed")?;
        }
        Ok(())
    };
    let mut probe = completion_fiber(b"", &[], &[])?;
    seed(&mut probe)?;
    let mut total: u64 = 0;
    for (name, _) in probe.env.iter() {
        total += 1 + (name.bytes().len() / 256) as u64;
    }
    for name in probe.arrays.arrays.keys() {
        total += 1 + (name.len() / 256) as u64;
    }
    let mut fiber = completion_fiber(b"", &[("maxWorkUnits", total)], &[])?;
    seed(&mut fiber)?;
    let state = CompgenCollect::new(&fiber.live).map_err(|_| "completion state")?;
    let mut out = KVec::new_in(&fiber.live);
    if !matches!(fiber.compgen_action_set(&state, b"variable", &mut out), Ok(())) {
        return Err("the variable generator must fit the exact prospective charges of its loops");
    }
    if !out.iter().any(|c| c.as_slice() == b"PIPESTATUS") {
        return Err("a materialized PIPESTATUS array must be listed as a variable");
    }
    Ok(())
}

#[test]
fn c_capture_lines_partial_line_and_stderr() -> Result<(), &'static str> {
    let mut fixture = Ok(());
    let (code, _, _, out, err, _) = run_with("compgen -C 'echo out1; echo out2' -- zz; echo rc:$?; compgen -C 'cat /w/f'", &[], |v| {
        fixture = wf(v, b"/w/f", b"x");
    });
    fixture?;
    if (code, out.as_str(), err.as_str()) !=  (0, "out1\nout2\nrc:0\nx\n", "") { return Err("c_capture_lines_partial_line_and_stderr"); }
    Ok(())
}

#[test]
fn c_parse_error_is_compgen_diag_rc2() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -C 'for do done' -- ''; echo rc:$?");
    if (code, out.as_str(), err.as_str()) !=  (0, "rc:2\n", "compgen: -C: Parse error at 1:8: Expected DO, got DONE\n") { return Err("c_parse_error_is_compgen_diag_rc2"); }
    Ok(())
}

#[test]
fn c_state_is_shared_not_isolated() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -C 'X=inner; echo $X'; echo outer:${X-unset}");
    if (code, out.as_str(), err.as_str()) !=  (0, "inner\nouter:inner\n", "") { return Err("c_state_is_shared_not_isolated"); }
    Ok(())
}

#[test]
fn c_exit_inside_ends_exec_with_candidates_printed() -> Result<(), &'static str> {
    let (code, out, err) = run("compgen -C 'echo out; echo err >&2; exit 3' -- ''; echo unreachable");
    if (code, out.as_str(), err.as_str()) !=  (3, "out\n", "err\n") { return Err("c_exit_inside_ends_exec_with_candidates_printed"); }
    Ok(())
}

#[test]
fn candidate_cap_fires_at_max_array_elements() -> Result<(), &'static str> {
    let (code, st, lim, out, err, _) = run_with("compgen -W 'a b c d'; echo unreachable", &[("maxArrayElements", 2)], |_| {});
    if (code, st, lim.as_deref(), out.as_str(), err.as_str()) != (126, Status::LimitExceeded, Some("maxArrayElements"), "", "bash: compgen: array element limit exceeded (2)\n") {
        return Err("candidate_cap_fires_at_max_array_elements");
    }
    Ok(())
}
