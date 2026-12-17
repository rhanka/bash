//! Native unit tests for L6b-1 S6 `complete`/`compopt` (spec section 7 item 6).
use super::case_tests::run;

fn check(script: &str, code: i32, out: &str, err: &str) -> Result<(), String> {
    let (c, o, e) = run(script);
    if c == code && o == out && e == err {
        Ok(())
    } else {
        Err(format!("script {script}\n got ({c}, {o:?}, {e:?})\n want ({code}, {out:?}, {err:?})"))
    }
}

#[test]
fn register_prints_fields_in_snapshot_order() -> Result<(), String> {
    check(
        "complete -o bashdefault -o nospace -A file -W 'aa ab' -C 'echo hi' -F myfn mycmd; complete -p mycmd; echo rc:$?",
        0,
        "complete -o bashdefault -o nospace -A file -W 'aa ab' -F myfn -C 'echo hi' mycmd\nrc:0\n",
        "",
    )
}

#[test]
fn quoting_bare_spaced_empty_and_tab() -> Result<(), String> {
    check(
        "complete -W dd a; complete -p a; complete -W '' b; complete -p b; complete -W $'x\\ty' c; complete -p c; complete -W w 'my cmd'; complete -p 'my cmd'",
        0,
        "complete -W dd a\ncomplete -W '' b\ncomplete -W $'x\\ty' c\ncomplete -W w 'my cmd'\n",
        "",
    )
}

#[test]
fn empty_spec_and_replacement_keeps_insertion_position() -> Result<(), String> {
    check(
        "complete -W x delta; complete -W y alpha; complete emptyspec; complete -W first delta; complete -p",
        0,
        "complete -W first delta\ncomplete -W y alpha\ncomplete emptyspec\n",
        "",
    )
}

#[test]
fn print_with_names_stops_at_first_missing() -> Result<(), String> {
    check(
        "complete -W x delta; complete -W y alpha; complete -p delta nosuch alpha; echo rc:$?",
        0,
        "complete -W x delta\nrc:1\n",
        "complete: nosuch: no completion specification\n",
    )
}

#[test]
fn dropped_options_consume_and_vanish() -> Result<(), String> {
    check(
        "complete -G '*.txt' -X '!*.md' -P pre -S suf -W w cmd1; complete -p cmd1",
        0,
        "complete -W w cmd1\n",
        "",
    )
}

#[test]
fn invalid_o_aborts_and_registers_nothing() -> Result<(), String> {
    check(
        "complete -o nosuchopt -W w cmd3; echo rc:$?; complete -p cmd3; echo rc:$?",
        0,
        "rc:2\nrc:1\n",
        "complete: nosuchopt: invalid option name\ncomplete: cmd3: no completion specification\n",
    )
}

#[test]
fn missing_value_per_option_is_exit2() -> Result<(), String> {
    check(
        "complete -W; echo a:$?; complete -F; echo b:$?; complete -A; echo c:$?; complete -o; echo d:$?; complete -G; echo e:$?",
        0,
        "a:2\nb:2\nc:2\nd:2\ne:2\n",
        "complete: -W: option requires an argument\ncomplete: -F: option requires an argument\ncomplete: -A: option requires an argument\ncomplete: -o: option requires an argument\ncomplete: -G: option requires an argument\n",
    )
}

#[test]
fn no_name_forms_and_f_requirement() -> Result<(), String> {
    check(
        "complete -W onlyspec; echo a:$?; complete -A onlyact; echo b:$?; complete -F onlyfn; echo c:$?; complete; echo d:$?",
        0,
        "a:0\nb:0\nc:2\nd:0\n",
        "complete: -F: option requires a command name\n",
    )
}

#[test]
fn default_spec_prints_last_and_satisfies_f() -> Result<(), String> {
    check(
        "complete -D -W d0; complete -W w1 n1; complete -p; complete -D -F dfn; echo a:$?; complete -p -D; echo b:$?; complete -p -D n1",
        0,
        "complete -W w1 n1\ncomplete -W d0 -D\na:0\ncomplete -W w1 n1\ncomplete -F dfn -D\nb:0\ncomplete -W w1 n1\n",
        "",
    )
}

#[test]
fn remove_modes_and_bundled_pr_word() -> Result<(), String> {
    check(
        "complete -W w cmd1; complete -pr cmd1; complete -p cmd1; echo a:$?; complete -W w2 cmd2; complete -r cmd2; complete -p cmd2; echo b:$?; complete -W w3 cmd3; complete -D -W d0; complete -r -D; complete -p; echo c:$?",
        0,
        "complete cmd1\na:0\nb:1\nc:0\n",
        "complete: cmd2: no completion specification\n",
    )
}

#[test]
fn glued_and_unknown_dash_words_are_ignored() -> Result<(), String> {
    check(
        "complete -Wglued cmdg; complete -p cmdg; complete -Z -W w cmd4; complete -p cmd4; complete -- wc; complete -p wc",
        0,
        "complete cmdg\ncomplete -W w cmd4\ncomplete wc\n",
        "",
    )
}

#[test]
fn compopt_add_remove_create_and_dedupe() -> Result<(), String> {
    check(
        "compopt -o nospace -o nospace newcmd; complete -p newcmd; compopt -o bashdefault newcmd; compopt +o nospace newcmd; complete -p newcmd; compopt -o nosort other; complete -p other",
        0,
        "complete -o nospace newcmd\ncomplete -o bashdefault newcmd\ncomplete -o nosort other\n",
        "",
    )
}

#[test]
fn compopt_errors() -> Result<(), String> {
    check(
        "compopt; echo a:$?; compopt -o nospace; echo b:$?; compopt -o; echo c:$?; compopt -o nosuchopt x; echo d:$?; compopt +o; echo e:$?",
        0,
        "a:1\nb:1\nc:2\nd:2\ne:2\n",
        "compopt: not currently executing completion function\ncompopt: not currently executing completion function\ncompopt: -o: option requires an argument\ncompopt: nosuchopt: invalid option name\ncompopt: +o: option requires an argument\n",
    )
}

#[test]
fn compopt_remove_drops_every_duplicate() -> Result<(), String> {
    check(
        "complete -o nospace -o bashdefault -o nospace dupcmd; compopt +o nospace dupcmd; complete -p dupcmd; compopt -o nospace -o nospace dupcmd; complete -p dupcmd; compopt +o bashdefault dupcmd; complete -p dupcmd",
        0,
        "complete -o bashdefault dupcmd\ncomplete -o bashdefault -o nospace dupcmd\ncomplete -o nospace dupcmd\n",
        "",
    )
}

#[test]
fn scope_redirected_subshell_isolates_registry() -> Result<(), String> {
    check(
        "complete -W outer outcmd; (complete -W x y; complete -p y; echo in:$?) >redir.txt; echo rc:$?; complete -p y; echo a:$?; cat redir.txt; complete -p outcmd",
        0,
        "rc:0\na:1\ncomplete -W x y\nin:0\ncomplete -W outer outcmd\n",
        "complete: y: no completion specification\n",
    )
}

#[test]
fn scope_subshell_isolates_pipeline_and_substitution_leak() -> Result<(), String> {
    check(
        "complete -W outer outcmd; (complete -W inner incmd; complete -p incmd); complete -p incmd; echo a:$?; complete -p outcmd; complete -W pipe pipe1 | cat; complete -p pipe1; x=$(complete -W sub subcmd); complete -p subcmd; f(){ complete -W fnw fncmd; }; f; complete -p fncmd",
        0,
        "complete -W inner incmd\na:1\ncomplete -W outer outcmd\ncomplete -W pipe pipe1\ncomplete -W sub subcmd\ncomplete -W fnw fncmd\n",
        "complete: incmd: no completion specification\n",
    )
}

#[test]
fn compopt_touch_dedupes_o_options_even_without_edits() -> Result<(), String> {
    check(
        "complete -o nospace -o bashdefault -o nospace d1; compopt +o plusdirs d1; complete -p d1; complete -o nospace -o bashdefault -o nospace d2; compopt d2; echo rc:$?; complete -p d2; compopt -o bashdefault d1; complete -p d1",
        0,
        "complete -o nospace -o bashdefault d1\nrc:0\ncomplete -o nospace -o bashdefault d2\ncomplete -o nospace -o bashdefault d1\n",
        "",
    )
}

#[test]
fn dash_led_names_print_after_double_dash_separator() -> Result<(), String> {
    check(
        "complete -- -p; complete -p -- -p; complete -- -; complete -p -- -; complete -- -9x; complete -- '-a b'; complete -p -- '-a b'; complete -p; echo rc:$?",
        0,
        "complete -- -p\ncomplete -- -\ncomplete -- '-a b'\ncomplete -- -p\ncomplete -- -\ncomplete -- -9x\ncomplete -- '-a b'\nrc:0\n",
        "",
    )
}

#[test]
fn multiple_a_actions_accumulate_in_scan_order() -> Result<(), String> {
    check(
        "complete -A file -A user -W w -A file multi; complete -p multi; complete -D -A file -A user; complete -p",
        0,
        "complete -A file -A user -A file -W w multi\ncomplete -A file -A user -A file -W w multi\ncomplete -A file -A user -D\n",
        "",
    )
}
