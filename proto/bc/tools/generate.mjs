// The seeded generator of spec 3.7: 2,000 scripts per stage over the stage grammar; the generator and
// its seed are committed, the scripts are not. The fresh-seed set G' draws from these tables (3.7).
export const SEED = 20260912;

/** mulberry32: a small deterministic generator, one seed per set. */
export function rng(seed) {
  let s = seed >>> 0;
  return () => {
    s = (s + 0x6d2b79f5) >>> 0;
    let t = s;
    t = Math.imul(t ^ (t >>> 15), t | 1);
    t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

const pick = (r, a) => a[Math.floor(r() * a.length) % a.length];
const int = (r, n) => Math.floor(r() * n);
const W = ["a", "b", "c", "xy", "n1", "q-r"];
const words = (r, k) => Array.from({ length: k }, () => pick(r, W)).join(" ");
const lines = (r, k) => Array.from({ length: k }, () => pick(r, W)).join("\\n");

// Each template names a construct; `check` keeps a stage set inside its grammar (the coverage test counts them).
const A = [
  ["echo-simple", (r) => `echo ${words(r, 1 + int(r, 3))}`],
  ["assign-echo", (r) => `v=${pick(r, W)}; echo $v`],
  ["assign-brace", (r) => `v=${pick(r, W)}; echo \${v}${pick(r, W)}`],
  ["pipeline", (r) => `printf '${lines(r, 1 + int(r, 3))}\\n' | cat | wc -l`],
  ["list", (r) => `true && echo ${pick(r, W)}; false || echo ${pick(r, W)}`],
  ["not", (r) => `! ${pick(r, ["true", "false"])}; echo $?`],
  ["if", (r) => `if ${pick(r, ["true", "false"])}; then echo ${pick(r, W)}; else echo ${pick(r, W)}; fi`],
  ["while", (r) => `v=1; while [ "$v" = 1 ]; do echo ${pick(r, W)}; v=0; done`],
  ["for", (r) => `for w in ${words(r, 1 + int(r, 3))}; do echo $w; done`],
  ["positional", (r) => `set -- ${words(r, 1 + int(r, 3))}; echo $# $1`],
  ["quote-single", (r) => `echo '${pick(r, W)} $v'`],
  ["quote-double", (r) => `v=${pick(r, W)}; echo "x $v y"`],
];
const B = A.concat([
  ["cmdsub", (r) => `echo $(echo ${pick(r, W)})`],
  ["cmdsub-status", (r) => `v=$(false); echo $?`],
  ["redirect-out", (r) => `echo ${pick(r, W)} > f${int(r, 3)}; cat f${int(r, 3)}`],
  ["redirect-append", (r) => `printf '${pick(r, W)}\\n' > f; echo ${pick(r, W)} >> f; cat f`],
  ["redirect-in", (r) => `printf '${lines(r, 1 + int(r, 2))}\\n' > f; cat < f`],
  ["param-default", (r) => `v=${pick(r, W)}; echo \${v:-d} \${u:-d2}`],
  ["arith", (r) => `a=${int(r, 9)}; b=${int(r, 9)}; echo $(( a+${int(r, 9)} )) $(( b-${int(r, 5)} ))`],
  ["dbracket", (r) => `v=${pick(r, W)}; [[ "$v" == ${pick(r, W)} ]] && echo y || echo n`],
  ["echo-flags", (r) => `echo ${pick(r, ["-n", "-e", "-E", "-n -e"])} 'a\\tb'; echo`],
  ["cmdsub-pipeline", (r) => `echo $(printf 'x\\ny\\n' | wc -l)`],
]);
const C = B.concat([
  ["func", (r) => `f() { echo ${pick(r, W)}; }; f`],
  ["func-args", (r) => `f() { echo "$1-$2"; }; f ${pick(r, W)} ${pick(r, W)}`],
  ["func-local", (r) => `v=${pick(r, W)}; f() { local v=${pick(r, W)}; echo $v; }; f; echo $v`],
  ["case", (r) => `case ${pick(r, W)} in ${pick(r, W)}) echo hit;; *) echo miss;; esac`],
  ["group", (r) => `{ echo ${pick(r, W)}; echo ${pick(r, W)}; }`],
  ["subshell", (r) => `v=${pick(r, W)}; (v=${pick(r, W)}; echo $v); echo $v`],
  ["until", (r) => `v=0; until [ "$v" = 1 ]; do echo ${pick(r, W)}; v=1; done`],
  ["break", (r) => `for w in ${words(r, 3)}; do echo $w; break; done`],
  ["continue", (r) => `for w in ${words(r, 3)}; do continue; echo $w; done; echo end`],
  ["heredoc", (r) => `cat <<EOF\n${pick(r, W)}\nEOF`],
  ["heredoc-quoted", (r) => `cat <<'EOF'\n$v\nEOF`],
  ["nested-cmdsub", (r) => `echo $(echo $(echo ${pick(r, W)}))`],
  ["redirect-group", (r) => `{ echo ${pick(r, W)}; } > f${int(r, 3)}; cat f${int(r, 3)}`],
  ["redirect-stderr", (r) => `cat nope${int(r, 3)} 2> e${int(r, 3)}; cat e${int(r, 3)}`],
]);
const D = C.concat([
  ["arith-mul", (r) => `echo $(( ${int(r, 9)}*${int(r, 9)} )) $(( ${int(r, 9)}%3 ))`],
  ["arith-mixed", (r) => `echo $(( ${int(r, 5)}+${int(r, 5)}*${int(r, 3)} ))`],
  ["arith-cmp", (r) => `echo $(( ${int(r, 5)}>${int(r, 5)} )) $(( ${int(r, 5)}==${int(r, 5)} ))`],
  ["arith-bit", (r) => `echo $(( 1<<${int(r, 5)} )) $(( ${int(r, 9)}&3 )) $(( !0 ))`],
  ["arith-assign", (r) => `v=${int(r, 5)}; echo $(( v+=${int(r, 5)} )); echo $v`],
  ["double-paren", (r) => `((v=${int(r, 9)})); echo $v`],
  ["cond-int", (r) => `[[ ${int(r, 9)} -gt ${int(r, 5)} ]] && echo y || echo n`],
  ["cond-z", (r) => `v=; [[ -z $v && -n x ]] && echo ok`],
  ["cond-file", (r) => `touch f${int(r, 3)}; [[ -f f${int(r, 3)} ]] && echo file`],
  ["param-assign", (r) => `echo \${u:=${pick(r, W)}}; echo $u`],
  ["param-len", (r) => `v=${pick(r, W)}; echo \${#v}`],
  ["param-slice", (r) => `v=${pick(r, W)}${pick(r, W)}; echo \${v:1:2}`],
  ["param-prefix", (r) => `v=${pick(r, W)}${pick(r, W)}; echo \${v#${pick(r, W)}} \${v%${pick(r, W)}}`],
]);
const P = C.concat([
  ["wc-flag", (r) => `printf '${lines(r, 1 + int(r, 3))}\\n' | wc ${pick(r, ["-l", "-w", "-c", "-m", "-lwc", "--lines"])}`],
  ["wc-default", (r) => `printf '${lines(r, 1 + int(r, 3))}\\n' | wc`],
  ["wc-empty", () => "printf '' | wc"],
  ["cut-d-f", (r) => `printf '${pick(r, W)}:${pick(r, W)}\\n' | cut -d: -f${pick(r, ["1", "2", "1,2", "2-"])}`],
  ["cut-separate", (r) => `printf '${pick(r, W)}:${pick(r, W)}\\n' | cut -d : -f1`],
  ["cut-c", (r) => `printf '${pick(r, W)}${pick(r, W)}\\n' | cut -c${pick(r, ["1", "2-3", "1,3", "2-"])}`],
  ["cut-default-tab", (r) => `printf '${pick(r, W)}\\t${pick(r, W)}\\n' | cut -f2`],
  ["cut-skip", (r) => `printf '${pick(r, W)}\\n' | cut -d: -f1 -s`],
]);

export const TEMPLATES = { A, B, C, D, P };
/** The templates that touch a file: their generated cases run on the host-mount fixture of 3.7. */
export const FILE_TEMPLATES = new Set(["redirect-out", "redirect-append", "redirect-in", "redirect-group", "redirect-stderr", "cond-file"]);
/** Grammar rank: P is the stage C grammar plus the `wc`/`cut` surface, so it holds no stage D construct. */
const RANK = { A: 0, B: 1, C: 2, D: 3, P: 2 };
const NEEDS = [
  [/\$\(/, "B"],
  [/\$\(\([^)]*[*\/%<>!&|^~]/, "D"],
  [/\$\(\(/, "B"],
  [/(^|[^0-9])<</, "C"],
  [/(^|[^0-9<])>>?/, "B"],
  [/(^|[^0-9>])</, "B"],
  [/\[\[/, "B"],
  [/\[\[[^\]]*-(z|n|f|e|d|gt|ge|lt|le|eq|ne)\b/, "D"],
  [/\bcase\b/, "C"],
  [/\buntil\b/, "C"],
  [/\blocal\b/, "C"],
  [/\bbreak\b/, "C"],
  [/\bcontinue\b/, "C"],
  [/ 2> /, "C"],
  [/(^|[^$])\((echo |v=)/, "C"],
  [/^\{ /, "C"],
  [/(^|[^$])\(\(/, "D"],
  [/\$\{#/, "D"],
  [/\$\{\w+:[=+?]/, "D"],
  [/\$\{\w+:\d/, "D"],
  [/\$\{\w+%/, "D"],
  [/\$\{\w+#/, "D"],
];

/** The stages a script leaves, for a stage build: empty when the script stays inside the grammar. */
export function check(stage, script) {
  const rank = RANK[stage];
  return [...new Set(NEEDS.filter(([re, need]) => RANK[need] > rank && re.test(script)).map(([, need]) => need))];
}

/** `n` scripts of a stage, drawn from its templates: `[{t, script}]`, deterministic from `seed`. */
export function scripts(stage, n = 2000, seed = SEED) {
  const table = TEMPLATES[stage];
  const r = rng(seed + RANK[stage] * 101);
  const out = table.map(([t]) => ({ t, drawn: 0 }));
  const res = [];
  for (let i = 0; i < n; i++) {
    const k = i < table.length ? i : int(r, table.length);
    const [t, build] = table[k];
    out[k].drawn++;
    res.push({ t, script: build(r) });
  }
  return { scripts: res, templates: out };
}
