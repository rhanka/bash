//! Associative subscripts: the key is expanded once, wherever it is read or written. Expected
//! output is that of GNU bash 5.3 unless a test says otherwise.
use super::case_tests::run_with;

/// Lists `m` as `<key>=value`, in key order.
const LIST: &str = "; for i in \"${!m[@]}\"; do echo \"<$i>=${m[$i]}\"; done";

/// The one assertion of this file: exit code, stdout and stderr of `script` under `limits`.
fn check_run(script: &str, limits: &[(&str, u64)], code: i32, out: &str, err: &str) {
    let (c, _, _, o, e, _) = run_with(script, limits, |_| {});
    assert_eq!((c, o.as_str(), e.as_str()), (code, out, err), "{script}");
}

fn check(cases: &[(&str, &str)]) {
    for (script, want) in cases {
        check_run(&std::format!("declare -A m; {script}"), &[], 0, want, "");
    }
}

/// Like `check`, on the final content of `m`.
fn check_list(cases: &[(&str, &str)]) {
    for (script, want) in cases {
        check_run(&std::format!("declare -A m; {script}{LIST}"), &[], 0, want, "");
    }
}

#[test]
fn assoc_key_assignment_expands() {
    check_list(&[
        ("for k in a b; do m[$k]=$k; done", "<a>=a\n<b>=b\n"),
        ("k=q; m[\"$k\"]=1; m[$k]+=x", "<q>=1x\n"),
        ("k=q; m['$k']=lit; m[\\$j]=esc", "<$j>=esc\n<$k>=lit\n"),
        ("k=q; m[x$k-${k}y]=1; m[$((1+2))]=2; m[1+2]=3", "<1+2>=3\n<3>=2\n<xq-qy>=1\n"),
        ("m[a\"b\"c]=1; m[a\\ b]=2; m[$'t\\tu']=3", "<a b>=2\n<abc>=1\n<t\tu>=3\n"),
        ("set -- p1 'p 2'; m[$1]=1; m[$2]=2; m[$#]=3; m[\"$@\"]=4", "<2>=3\n<p 2>=2\n<p1>=1\n<p1 p 2>=4\n"),
        ("n=q; declare -A o; o[a]=b; m[${o[a]}]=1; m[${o[${n/q/a}]}2]=2", "<b>=1\n<b2>=2\n"),
        ("f() { m[$1]=$2; }; f 'x y' 3; f k 4", "<k>=4\n<x y>=3\n"),
    ]);
}

#[test]
fn assoc_key_read_expands() {
    check(&[
        ("m[q]=5; k=q; echo ${m[$k]} \"${m[\"$k\"]}\" ${m[${k}]} \"[${m['$k']}]\"", "5 5 5 []\n"),
        ("k=q; echo \"${m[$k]:-def}\" \"${m[$k]:=set}\" ${#m[$k]} ${m[$k]^^} ${m[$k]/s/S} ${m[$k]:1:1} ${m[$k]#s} \"${!m[@]}\"", "def set 3 SET Set e et q\n"),
        ("m[a]=1; k=a; echo ${m[$k]+yes} ${m[z$k]+no}; [[ -n ${m[$k]} ]] && echo ok; case ${m[$k]} in 1) echo one;; esac", "yes\nok\none\n"),
        ("m[k]='v w'; k=k; set -- ${m[$k]}; echo $#; set -- \"${m[$k]}\"; echo $#; cat <<< \"${m[$k]}\"", "2\n1\nv w\n"),
        ("m[q]=5; k=q; r='m[$k]'; echo ${!r}; r=\"m[$k]\"; echo ${!r}", "5\n5\n"),
    ]);
}

/// An expanded key is final: its own quotes, dollars and brackets are not read again.
#[test]
fn assoc_key_special_characters_are_literal() {
    for key in ["a b", "a]b", "a[0]", "$x`y\"z'", "\"q\"", "'q'", "@", "*", "it's", "$(echo no)", "a\\b", "\u{e9}\u{65e5}"] {
        let script = std::format!("declare -A m; m[$k]=1; m[$k]+=2; echo \"${{m[$k]}}\" ${{#m[$k]}} ${{#m[@]}}; [[ -v m[$k] ]]; echo $?{LIST}; unset 'm[$k]'; echo ${{#m[@]}}");
        // `$'...'` carries every byte of the key into `k`.
        let quoted: std::string::String = key.bytes().map(|b| std::format!("\\x{b:02x}")).collect();
        let want = std::format!("12 2 1\n0\n<{key}>=12\n0\n");
        check_run(&std::format!("k=$'{quoted}'; {script}"), &[], 0, &want, "");
    }
}

/// `unset` takes ordinary words: an unquoted `m[$k]` is split on the blanks of the key, so no
/// element is removed. GNU bash 5.3.9 is silent there and returns 0; this engine rejects each field.
#[test]
fn assoc_key_unset_word_splitting() {
    check(&[
        ("k='a b'; m[$k]=1; m[z]=2; unset \"m[$k]\"; echo $? ${!m[@]}", "0 z\n"),
        ("k='a b'; m[$k]=1; m[z]=2; unset 'm[$k]'; echo $? ${!m[@]}", "0 z\n"),
        ("k='a]b'; m[$k]=1; m[z]=2; unset m[$k]; echo $? ${!m[@]}", "0 z\n"),
    ]);
    for (key, first, last) in [("a b", "m[a", "b]"), ("$(echo no)", "m[$(echo", "no)]")] {
        let script = std::format!("declare -A m; k='{key}'; m[$k]=1; unset m[$k]; echo ${{#m[@]}} \"${{m[$k]}}\"");
        let err = std::format!("bash: unset: `{first}': not a valid identifier\nbash: unset: `{last}': not a valid identifier\n");
        check_run(&script, &[], 0, "1 1\n", &err);
    }
}

#[test]
fn assoc_key_substitution_suspends_and_resumes() {
    check(&[
        ("m[$(echo hi)]=1; echo ${!m[@]} ${m[$(echo hi)]}; m[`echo hi`]+=2; echo ${m[`echo hi`]}", "hi 1\n12\n"),
        ("m[\"$(echo 'a b')\"]=1; echo \"${m[\"$(echo 'a b')\"]}\" \"${m[a b]}\"", "1 1\n"),
        ("m[$(echo k)]=$(echo v) m[r]=$(echo w); echo ${m[k]}$(echo -)${m[$(echo r)]}", "v-w\n"),
        ("m[$(echo k)]+=$(echo a); m[k]+=$(echo b); x=${m[$(echo k)]}; for i in ${m[$(echo k)]}; do echo $x $i; done", "ab ab\n"),
        ("m[k]=$(false); echo $?; m[$(echo k; exit 3)]=1; echo $?", "1\n3\n"),
    ]);
    // The value expands before the key.
    check_run("declare -A m; m[$(echo k >&2; echo k)]=$(echo v >&2; echo v); echo ${m[k]}", &[], 0, "v\n", "v\nk\n");
}

#[test]
fn assoc_key_arithmetic() {
    check(&[
        ("k=q; ((m[$k]++)); ((m[\"$k\"]+=4)); ((++m[${k}])); echo ${!m[@]} ${m[q]} $((m[$k]+1)) $((m[q])) $((m[\"$k\"]))", "q 6 7 6 6\n"),
        ("k=q; echo $((m[$k]=3, m[$k]*2)) $((m[$k]++)) $((--m[$k])) $((m[$k]<<=1))", "6 3 3 6\n"),
        ("q=7; ((m[q]=3)); ((m['$k']++)); echo ${m[q]} ${m['$k']} ${#m[@]}", "3 1 2\n"),
        ("k=q; let 'm[$k]+=2' \"m[$k]+=2\"; echo ${m[q]}", "4\n"),
        ("for w in a b a c a; do ((m[$w]++)); done; echo ${m[a]} ${m[b]} ${m[c]}", "3 1 1\n"),
        ("for w in a b a; do m[$w]=$((${m[$w]:-0}+1)); m[$w]=$((m[$w]+1)); done; echo ${m[a]} ${m[b]}", "4 2\n"),
        ("k='a b'; ((m[$k]++)); ((m[${k}]++)); ((m[$(echo $k)]++)); echo ${#m[@]} ${m[a b]}", "1 3\n"),
        ("k='a$b'; b=z; ((m[$k]++)); ((m[${k}]++)); echo ${#m[@]} \"${m[$k]}\"", "1 2\n"),
        ("k='a]b'; ((m[$k]=4)); echo $((m[$k]+1)); k=\"it's\"; echo $((m[$k]+1))", "5\n1\n"),
        ("for ((m[i]=0; m[i]<3; m[i]++)); do echo -n ${m[i]}; done; echo; a=(5 6); k=q; ((m[$k]=a[1])); ((a[m[$k]-6]=9)); echo ${a[@]}", "012\n9 6\n"),
    ]);
}

#[test]
fn assoc_key_builtins() {
    check(&[
        ("m=([q]=1 [r]=2 [s]=3 [t]=4); k=q; unset \"m[$k]\"; echo ${!m[@]}; k=r; unset m[$k]; echo ${!m[@]}; k=s; unset 'm[$k]'; echo ${!m[@]}", "r s t\ns t\nt\n"),
        ("m=([a]=1 [b]=2); for k in \"${!m[@]}\"; do unset \"m[$k]\"; done; echo ${#m[@]}", "0\n"),
        ("m[q]=; k=q; [[ -v m[$k] ]]; echo $?; test -v m[$k]; echo $?; [ -v 'm[$k]' ]; echo $?; k=z; [[ -v m[$k] ]]; echo $?", "0\n0\n0\n1\n"),
        ("k=q; declare m[$k]=v; declare 'm[$k]+=w'; echo ${!m[@]} ${m[q]}", "q vw\n"),
    ]);
}

#[test]
fn assoc_key_compound_literal() {
    check_list(&[
        ("k=q; m=([$k]=v [\"$k 2\"]=w ['$k']=l)", "<$k>=l\n<q>=v\n<q 2>=w\n"),
        ("k=q; m=([$k]=v); m+=([${k}2]=w)", "<q>=v\n<q2>=w\n"),
    ]);
    check_run("k=q; declare -A m=([$k]=v); echo ${!m[@]} ${m[$k]}", &[], 0, "q v\n", "");
}

/// GNU bash refuses an empty key (`bad array subscript`); like the reference, this engine stores it.
#[test]
fn assoc_key_empty() {
    check(&[
        ("k=; m[$k]=1; m[\"$k\"]+=2; echo \"$? ${#m[@]} ${m[$k]} ${m['']}\"; unset 'm[$k]'; echo ${#m[@]}", "0 1 12 12\n0\n"),
        ("m[a]=1; k=; echo \"[${m[$k]}]\"", "[]\n"),
    ]);
}

#[test]
fn assoc_key_nounset_and_limits() {
    check_run("set -u; declare -A m; m[$nope]=1; echo no", &[], 1, "", "bash: nope: unbound variable\n");
    // Text that names itself stops at the nesting cap instead of using the Rust stack.
    check_run("declare -A m; r='m[${!r}]'; echo ${!r}; echo after", &[], 0, "after\n", "bash: maximum variable indirection depth exceeded\n");
    let script = "declare -A m; k=abcdefgh; m[$k$k$k$k]=1; echo no";
    check_run(script, &[("maxStringLength", 24)], 126, "", "bash: word expansion: string length limit exceeded (24 bytes)\n");
}

/// Indexed subscripts stay arithmetic.
#[test]
fn indexed_subscripts_unchanged() {
    let script = "a=(1 2 3); i=1; a[$i]=x; a[i+1]=y; a[$((i-1))]=z; echo ${a[@]} ${a[$i]} ${a[$i+1]} ${a[\"1\"]} ${a[-1]}; \
                  ((a[$i]=5)); ((a[i]++)); echo ${a[1]} $((a[$i]+a[${i}])); unset 'a[$i]'; echo ${!a[@]}; [[ -v a[$i] ]]; echo $?; k=1+1; echo ${a[$k]}";
    check_run(script, &[], 0, "z x y x y x y\n6 12\n0 2\n1\ny\n", "");
}
