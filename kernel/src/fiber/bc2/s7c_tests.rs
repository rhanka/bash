use super::s4a_tests::{finish, out, spawn};

const FUELS: [u64; 4] = [1, 7, 4096, u64::MAX];

fn agree(script: &[u8], exit: i32, want: &[u8]) -> Result<(), String> {
    let mut first = None;
    for fuel in FUELS {
        let mut f = spawn(script, &[]).map_err(String::from)?;
        let r = finish(&mut f, fuel).map_err(|e| format!("{e}: {}", String::from_utf8_lossy(script)))?;
        let seen = (r.exit, out(&f), f.work.get(), f.work.cmds.get());
        if seen.0 != exit || seen.1 != want || first.as_ref().is_some_and(|v| *v != seen) {
            return Err(format!("fuel={fuel} script={} got=({},{:?},{},{}) want=({},{:?})",
                String::from_utf8_lossy(script), seen.0, String::from_utf8_lossy(&seen.1), seen.2, seen.3,
                exit, String::from_utf8_lossy(want)));
        }
        first = Some(seen);
    }
    Ok(())
}

#[test]
fn s7c_complete_compopt_history_agree_across_fuels() -> Result<(), String> {
    agree(b"complete -W 'a b' -o nospace c1; complete -p c1; compopt -o bashdefault +o nospace c1; complete -p c1; complete -r c1; complete -p c1; echo $?", 0, b"complete -o nospace -W 'a b' c1\ncomplete -o bashdefault -W 'a b' c1\n1\n")?;
    agree(b"complete -W outer out; (complete -W inner in; complete -p in); complete -p in; echo $?; complete -W pipe p1 | :; complete -p p1; complete -p out", 0, b"complete -W inner in\n1\ncomplete -W pipe p1\ncomplete -W outer out\n")?;
    agree(b"complete -D -W d; (complete -D -W s; complete -p); complete -p", 0, b"complete -W s -D\ncomplete -W d -D\n")?;
    agree(b"BASH_HISTORY='[\"a\",\"b\"]'; history; echo rc:$?", 0, b"    1  a\n    2  b\nrc:0\n")?;
    agree(b"compgen -W 'foo bar baz' -X '*a*' -P '<' -S '>'; echo $?", 0, b"<foo>\n0\n")?;
    agree(b"myfn() { :; }; compgen -A function -- my; compgen -k -- fi; compgen -A user", 0, b"myfn\nfi\nnobody\nroot\n")?;
    agree(b"f() { COMPREPLY=(x y); }; compgen -F f -- p; echo $?", 0, b"x\ny\n0\n")?;
    agree(b"compgen -C 'X=in; echo $X'; echo out:$X", 0, b"in\nout:in\n")?;
    agree(b"compgen -W '$(echo g1 g2)'; echo ---; compgen -W 'p$(echo 1 2)s' -- p1", 0, b"g1\ng2\n---\np1\n")?;
    agree(b"f() { COMPREPLY=(a); return 5; }; g() { compgen -F f; echo g:$?; return 9; }; g; echo $?", 0, b"a\ng:0\n9\n")?;
    agree(b"compgen -C 'for do done' -- ''; echo $?; compgen -C '' -- x; echo $?", 0, b"2\n1\n")?;
    agree(b"f() { echo in-f; }; compgen -C 'f' -- ''; compgen -C 'f() { echo i; }; f'; f", 0, b"in-f\ni\ni\n")?;
    agree(b"g() { echo G; }; f() { echo F; compgen -C 'g'; }; compgen -C 'f'", 0, b"F\nG\n")?;
    agree(b"f() { echo hi; }; compgen -C 'f; exit 3'; echo after:$?", 3, b"hi\n")?;
    agree(b"f() { echo F; }; echo pre; compgen -C 'unset -f f'; echo after; f", 127, b"pre\nafter\n")?;
    agree(b"f() { echo F; }; compgen -C 'unset -f f; f() { echo F2; }'; f", 0, b"F2\n")?;
    agree(b"echo pre; compgen -W '$(echo case)'; compgen -W 'a$(echo xcasey)b'", 0, b"pre\ncase\naxcaseyb\n")?;
    agree(b"f() { echo F; }; compgen -C 'compgen -W \"a\"'; compgen -C 'compgen -C \"f\"'; compgen -C 'compgen -A function -- \"\"'", 0, b"a\nF\nf\n")?;
    Ok(())
}
