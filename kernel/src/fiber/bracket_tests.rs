//! Native unit tests for expansions and quotes inside unquoted `[...]` and extglob groups.
//! Every expected value was checked against GNU bash 5.3.
use super::case_tests::run_with;

const FILES: &str = "mkdir /w; cd /w; : > 1; : > f1.txt; : > fa.txt; : > fb; : > f-; : > 'f!'; ";

const ROWS: &[(&str, &str)] = &[
    // Arguments, assignments, redirections.
    ("A=9; echo [$A] x[$A]y [${A}] [$A][$A]", "[9] x[9]y [9] [9][9]\n"),
    ("echo [$(echo 9)] [`echo 9`] [$((1+8))] x[$(echo 7)$((1+1))]", "[9] [9] [9] x[72]\n"),
    ("A=1; echo f[$A].txt f[$((A))].txt f[$(echo $A)].txt", "f1.txt f1.txt f1.txt\n"),
    ("A=9; v=[$A]; echo \"$v\"; echo hi > f[$A]; echo f*]; read x < f[$A]; echo $x", "[9]\nf[9]\nhi\n"),
    ("A='x y'; echo [$A] [$empty] x[$empty]y", "[x y] [] x[]y\n"),
    ("A=9; echo item[$A]=ok [$A]=v", "item[9]=ok [9]=v\n"),
    ("a=(5 6); echo [${a[0]}] [${a[1]}] [${z:-d}]", "[5] [6] [d]\n"),
    ("A=1; echo {[$A],b}", "1 b\n"),
    // The value is glob-active unless quoted; `set -f` still expands it.
    ("A=a-c; echo f[$A]* f[\"$A\"]* f[a'-'c]*", "fa.txt fb f- fa.txt f- fa.txt\n"),
    ("echo f['!'1]* f[\\!1]* f['^'1]* f[!1]*", "f! f1.txt f! f1.txt f1.txt f! f- fa.txt fb\n"),
    ("set -f; A=1; echo f[$A]* [$A] [\\$A] ['$A']", "f[1]* [1] [$A] [$A]\n"),
    ("A=9; echo \"[$A]\" [\\$A] ['$x'] [$'$x'] [a\"]\"", "[9] [$A] [$x] [$x] [a]\n"),
    ("A=1; echo [[$A] [[:digit:]$A] [$A[$A]] [$A", "1 1 [1[1]] [1\n"),
    // Array literals: a keyed element keeps its key, any other element expands.
    ("A=9; a=([$A]=z x[$A] [$A]); echo ${!a[@]} ${a[@]}", "9 10 11 z x[9] [9]\n"),
    ("A=9; declare -a a=([$A]=z x[$A] [$A] ['$A']); echo ${!a[@]} ${a[@]}", "9 10 11 12 z x[9] [9] [$A]\n"),
    ("declare -A m=(['k 1']=v [\"it's\"]+=w [z]=\"[q]\"); echo \"${m[k 1]} ${#m[@]} ${m[z]}\"", "v 3 [q]\n"),
    // `case`, `[[ ]]` and parameter patterns.
    ("A=1; case 1 in [$A]) echo set;; esac; case b in @($A|b)) echo ext;; esac", "set\next\n"),
    ("A=x; [[ x == @($A) ]]; echo $?; [[ y != @($(echo x)|z) ]]; echo $?", "0\n0\n"),
    ("A='x|y'; [[ y == @($A) ]]; echo $?; [[ y == @(\"$A\") ]]; echo $?", "0\n1\n"),
    ("A=b; [[ abab == +(a@($A|c)) ]]; echo $?; [[ 'a)' == @(\"a)\"|$A) ]]; echo $?", "0\n0\n"),
    ("[[ - == [a'-'c] ]]; echo $?; [[ b == [a'-'c] ]]; echo $?", "0\n1\n"),
    ("A=a; [[ a =~ ^[$A]$ ]]; echo $?; [[ . =~ ^[\\.]$ ]]; echo $?", "0\n0\n"),
    ("A=b; x=abc; echo ${x#a[$A]} ${x/[$A]/Z} ${x%%@($A|z)c}", "c aZc a\n"),
    ("A=1; echo @(f$A|fa).txt f!($A*)", "f1.txt fa.txt f! f- fa.txt fb\n"),
];

#[test]
fn bracket_and_extglob_contents_expand() {
    let got = ROWS.iter().map(|&(script, _)| {
        let (code, _, _, out, err, _) = run_with(&std::format!("shopt -s extglob; {FILES}\n{script}"), &[], |_| {});
        (script, code, out, err)
    });
    let want = ROWS.iter().map(|&(script, out)| (script, 0, out.into(), std::string::String::new()));
    assert_eq!(got.collect::<std::vec::Vec<_>>(), want.collect::<std::vec::Vec<_>>());
}
