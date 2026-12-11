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

