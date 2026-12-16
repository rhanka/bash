// L5-3a end-to-end tests: FdTable, numeric/dup/move/close fds, compound redirs, Step-6 exec, V17-V20.
import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash, InMemoryFs, MountableFs } from "@sentropic/bash";

const run = (script, opts) => new Bash(opts).exec(script).then((r) => [r.stdout, r.stderr, r.exitCode]);

const CASES = [
  [
    "case28-order-and-dup",
    "{ echo a; echo b; } >/a 2>&1; { echo o; echo e >&2; } 2>&1 >/b; echo x >/c >/d; cat /a; echo --; cat /b; echo --; cat /c /d; : >f$((n+=1)); echo n:$n",
    "e\na\nb\n--\no\n--\nx\nn:1\n",
    "",
  ],
  [
    "case29-append-clobber-noclobber",
    "echo 1 >f; echo 2 >>f; set -C; echo 3 >f; echo s:$?; echo 4 >|f; echo 5 >>f; echo 6 >/dev/null; echo 7 &>>f; cat f",
    "s:1\n4\n5\n7\n",
    "bash: f: cannot overwrite existing file\n",
  ],
  [
    "case30-numeric-fds-persistent",
    "exec 3>/o; echo a >&3; echo b >&3; exec 3>&-; echo c >&3; echo s:$?; cat /o; printf init >/ap; exec 3>/ap; printf mid >>/ap; printf w3 >&3; exec 3>&-; cat /ap; exec 20>/p; echo p >&20; cat /p",
    "s:1\na\nb\nw3dp\n",
    "bash: 3: Bad file descriptor\n",
  ],
  [
    "case31-input-fd-shared-offset",
    "printf 'l1\\nl2\\nl3\\n' >/in; exec 3</in; exec 4<&3; cat <&4; echo --; cat <&3; echo s:$?",
    "l1\nl2\nl3\n--\ns:0\n",
    "",
  ],
  [
    "case32-move-and-close",
    "exec 5>/m; exec 6>&5-; echo x >&5; echo s:$?; echo y >&6; cat /m; echo o 1>&2-; : 7>&-; echo closed-unopened:$?; echo bad 1>&-; echo c1:$?; echo drop >&2 2>&-; echo c2:$?",
    "s:1\ny\nclosed-unopened:0\nc1:1\nc2:0\n",
    "bash: 5: Bad file descriptor\no\nbash: echo: write error: Bad file descriptor\ndrop\n",
  ],
  [
    "case35-heredoc-herestring-fds",
    "x=$'\\tfrom_var'\ncat <<-EOF\n\tindented\n$x\n\tEOF\ncat 3<<<\"three\" <&3\necho hi 1<<EOF\nin\nEOF\necho w:$?\ncat <<< *",
    "indented\nfrom_var\nthree\nw:1\n*\n",
    "bash: echo: write error: Bad file descriptor\n",
    { rawScript: true },
  ],
  [
    "case36-compound-all-10-kinds",
    "{ echo grp; } >/k0; if true; then echo if; fi >/k1; for i in 1 2; do echo $i; done >/k2; for ((i=0;i<2;i++)); do echo cf$i; done >/k2b; i=0; while (( i < 2 )); do echo w$i; i=$((i+1)); done >/k3; until (( i == 0 )); do echo u$i; i=$((i-1)); done >/k3b; case a in a) echo c;; esac >/k4; ( echo sub ) >/k5; [[ a ]] >/k6; (( 1 )) >/k7; cat /k0 /k1 /k2 /k2b /k3 /k3b /k4 /k5 /k6 /k7",
    "grp\nif\n1\n2\ncf0\ncf1\nw0\nw1\nu2\nu1\nc\nsub\n",
    "",
  ],
  [
    "case39-failure-transactions",
    "for i in 1; do echo x; done >/o1 </nosuch; echo s:$?; for i in 1; do echo y; done </nosuch >/o2; [[ -e /o2 ]] || echo no-o2; for i in 1; do :; done 2>/e.txt </nosuch; cat /e.txt; : >/a1 </nosuch >/b1; [[ -e /a1 && ! -e /b1 ]] && echo partial",
    "s:1\nno-o2\nbash: /nosuch: No such file or directory\npartial\n",
    "bash: /nosuch: No such file or directory\n".repeat(3),
  ],
  ["case40-exec-persistent-std-step1", "exec >/all; echo one; echo two; exec >&2; cat /all", "", "one\ntwo\n"],
  ["case40-exec-persistent-std-step2", "printf 'p\\nq\\n' >/pi; exec </pi; echo mid; cat", "mid\np\nq\n", ""],
  ["case40-exec-persistent-std-step3", "exec 1>&-; echo gone; : 3>&1; echo $? >&2", "", "bash: echo: write error: Bad file descriptor\nbash: 1: Bad file descriptor\n1\n"],
  ["div-69a-shared-sink-order (V17)", "{ echo 1; nosuch; echo 2; } >/f 2>&1; cat /f", "1\nbash: nosuch: command not found\n2\n", ""],
  ["div-69b-group-inner-append (V18)", "{ echo a; echo b >>/g; } >/g; cat /g", "a\nb\n", ""],
  [
    "div-74-redir-fd-bounds (V19)",
    "exec 99999999999>/big; echo s:$?; exec 4294967295>/max; echo t:$?; exec 4294967294>/ok; echo u:$?; echo v >&4294967294; cat /ok; [[ ! -e /big && ! -e /max ]] && echo clean",
    "s:1\nt:1\nu:0\nv\nclean\n",
    "bash: 99999999999: Bad file descriptor\nbash: 4294967295: Bad file descriptor\n",
  ],
  [
    "div-78-dual-open-same-file (V20)",
    "{ printf E >&2; printf O; } >/h1 2>/h1; cat /h1; echo --; { printf OOOOO; printf E >&2; } >/h2 2>/h2; cat /h2; echo --; { printf OOOOO; } >/h3 2>/h3; cat /h3",
    "O--\nEOOOO--\nOOOOO",
    "",
  ],
];

for (const [name, script, stdout, stderr, execOpts] of CASES) {
  test(`l5-3a: ${name}`, async () => {
    const r = await new Bash({ executionLimitProfile: "normal" }).exec(script, execOpts);
    assert.deepEqual([r.stdout, r.stderr, r.exitCode], [stdout, stderr, 0]);
  });
}

test("l5-3a: case40 step 4 Step-6 redirection-only exec beats exec() and emits no builtin:exec hit", async () => {
  const hits = [];
  const bash = new Bash({ executionLimitProfile: "normal", coverage: { hit: (f) => hits.push(f) } });
  // `exec -- cmd` is the L6a replacement form (V77), asserted by the L6a dispatch tests.
  const r = await bash.exec("exec() { echo FN_EXEC; }; runner=exec; $runner >/r; echo via; exec >/dev/stderr; cat /r");
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["", "via\n", 0]);
  assert.ok(!hits.includes("bash:builtin:exec"), `unexpected builtin:exec hit: ${hits}`);
});

test("l5-3a: case41 special /dev paths and VFS redirection error strings", async () => {
  const script =
    "echo a >/dev/stdout; echo b >/dev/stderr; echo c >/dev/null; echo d >/dev/full; echo s1:$?; " +
    "echo e >/; echo s2:$?; echo e2 3>/; echo s2b:$?; cat </nosuch; echo s3:$?; cat </d; echo s3b:$?; " +
    "x='a b'; echo f >$x; echo s4:$?; echo f2 <&word; echo s4b:$?; echo g >>$empty; echo s5:$?; " +
    "echo h >$'ab\\0cd'; echo s6:$?; shopt -s failglob; echo i >/nomatch_*; echo s7:$?; " +
    "shopt -u failglob; echo j 2>&/only2; cat /only2";
  const [out, err, code] = await run(script, { files: { "/d/.keep": "" }, executionLimitProfile: "normal" });
  assert.equal(code, 0);
  assert.equal(out, "a\ns1:1\ns2:1\ns2b:1\ns3:1\ns3b:1\ns4:1\ns4b:1\ns5:1\ns6:1\ns7:1\nj\n");
  assert.equal(
    err,
    "b\nbash: /dev/full: No space left on device\nbash: /: Is a directory\nbash: /: Is a directory\n" +
      "bash: /nosuch: No such file or directory\nbash: /d: No such file or directory\n" +
      "bash: $x: ambiguous redirect\nbash: word: ambiguous redirect\nbash: : Is a directory\n" +
      "bash: abcd: No such file or directory\nbash: no match: /nomatch_*\n",
  );
});

test("l5-3a: host-mount output redirections flush V17/V18/V20 and persistent exec writes", async () => {
  const backing = new InMemoryFs();
  const hostFs = {
    readFileBuffer: (p) => backing.readFileBuffer(p),
    writeFile: (p, d) => backing.writeFile(p, d),
    appendFile: (p, d) => backing.appendFile(p, d),
    stat: (p) => backing.stat(p),
    lstat: (p) => backing.lstat(p),
    readdir: (p) => backing.readdir(p),
    exists: (p) => backing.exists(p),
  };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] });
  const r = await new Bash({ fs, executionLimitProfile: "normal" }).exec(
    "{ echo 1; nosuch; echo 2; } >/m/ord 2>&1; { printf OOOOO; printf E >&2; } >/m/dual 2>/m/dual; exec 3>/m/p; echo hi >&3; exec 3>&-; cat /m/ord; echo --; cat /m/dual; echo --; cat /m/p",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\nbash: nosuch: command not found\n2\n--\nEOOOO--\nhi\n", "", 0]);
});

test("l5-3a: literal local 1>&- reports local write error and status 1", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "f() { local a=1; local 1>&-; echo $?; }; f; echo ok",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["1\nok\n", "bash: local: write error: Bad file descriptor\n", 0]);
});

test("l5-3a: failing host-mount write to failing fd 2 stops cleanly without looping", async () => {
  const backing = new InMemoryFs();
  let nonEmptyWrites = 0;
  const failingHost = {
    readFileBuffer: (p) => backing.readFileBuffer(p),
    writeFile: async (p, d) => {
      const len = typeof d === "string" ? d.length : d.byteLength;
      if (len === 0) return backing.writeFile(p, d);
      nonEmptyWrites += 1;
      throw Object.assign(new Error("EIO: write failed"), { code: "EIO" });
    },
    appendFile: async () => {
      nonEmptyWrites += 1;
      throw Object.assign(new Error("EIO: write failed"), { code: "EIO" });
    },
    stat: (p) => backing.stat(p),
    lstat: (p) => backing.lstat(p),
    readdir: (p) => backing.readdir(p),
    exists: (p) => backing.exists(p),
  };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: failingHost }] });
  const r1 = await new Bash({ fs, executionLimitProfile: "normal" }).exec("echo x >/m/f 2>&1; echo s:$?; echo after >&2");
  assert.deepEqual([r1.stdout, r1.stderr, r1.exitCode], ["s:1\n", "after\n", 0]);
  assert.equal(nonEmptyWrites, 2);

  nonEmptyWrites = 0;
  const r2 = await new Bash({ fs, executionLimitProfile: "normal" }).exec("echo x >/m/a 2>/m/b; echo s:$?; echo after >&2");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["s:1\n", "after\n", 0]);
  assert.equal(nonEmptyWrites, 2);
});

test("l5-3a: break and exit inside a redirected subshell in a loop keep parent loop and fds intact", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r1 = await bash.exec("for i in 1 2; do (break; echo no) >/f; echo $i; done; cat /f");
  assert.deepEqual([r1.stdout, r1.stderr, r1.exitCode], ["1\n2\n", "", 0]);
  assert.equal(await bash.fs.readFile("/f"), "");

  const r2 = await bash.exec("for i in 1 2; do (echo b$i; break; echo no) >>/g; echo $i; done; cat /g");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["1\n2\nb1\nb2\n", "", 0]);

  const r3 = await bash.exec("(exit 7; echo no) >/h; echo $?; cat /h");
  assert.deepEqual([r3.stdout, r3.stderr, r3.exitCode], ["7\n", "", 0]);

  const r4 = await bash.exec("for i in 1 2; do (echo e$i; exit 7; echo no) >>/e; echo $i:$?; done; cat /e");
  assert.deepEqual([r4.stdout, r4.stderr, r4.exitCode], ["1:7\n2:7\ne1\ne2\n", "", 0]);
});

test("l5-3b: case33 ReadWrite <> overwrites in place, creates missing, and shares offset", async () => {
  const bash = new Bash({ executionLimitProfile: "normal" });
  const r = await bash.exec(
    "printf abcdef >f; { echo X; echo Y >&2; } 1<>f 2>&1; cat f; : <>new; [[ -e new ]] && echo created; exec 3<>f; cat <&3; exec 3>&-",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["X\nY\nefcreated\nX\nY\nef", "", 0]);
  const r2 = await bash.exec("printf abcdef >/rw; exec 3<>/rw; printf Z >&3; cat <&3; printf W >&3; exec 3>&-; echo; cat /rw");
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["bcdef\nZbcdefW", "", 0]);
});

test("l5-3b: case34 scoped, bare, persistent {var} fd allocation, close, and readonly fatality", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    '{v}>/fv; echo "v=$v"; echo hi >&$v; {w}>/fw; echo "w=$w"; {v}>&-; echo z >&$v; echo s:$?; {b}>/bare; printf \'[%s]\' "$b"; echo; ' +
      'exec {p}>/pfv; echo "p=$p"; echo persist >&$p; exec {p}>&-; echo gone >&$p; echo ps:$?; cat /fv /pfv; readonly ro=1; {ro}>/ro_out; echo unreachable',
  );
  assert.equal(r.exitCode, 1);
  assert.equal(r.stdout, "v=\nw=\ns:1\n[]\np=10\nps:1\npersist\n");
  assert.equal(r.stderr, "bash: : Is a directory\nbash: : Is a directory\nbash: 10: Bad file descriptor\nbash: ro: readonly variable\n");
  const r2 = await new Bash({ executionLimitProfile: "normal" }).exec(
    ": {s}>/sf; echo $s; echo hi >&$s; : {s}>&-; echo z 2>/dev/null >&$s; echo $?; cat /sf; ( readonly ro=1; {ro}>/ro; echo no ); echo sub:$?",
  );
  assert.deepEqual([r2.stdout, r2.stderr, r2.exitCode], ["10\n1\nhi\nsub:1\n", "bash: ro: readonly variable\n", 0]);
});

test("l5-3b: case38 function-definition redirections reopen per call and unwind on return", async () => {
  const r = await new Bash({ executionLimitProfile: "normal" }).exec(
    "printf 'f1\\nf2\\n' >/fin; fn() { cat; } </fin; fn; fn; g() { echo out; return 3; } >/gout; g; echo s:$?; cat /gout",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["f1\nf2\nf1\nf2\ns:3\nout\n", "", 0]);
});

test("l5-3b: case79 subshell fd isolation, shared offsets, and host-mount <> + {var}", async () => {
  const backing = new InMemoryFs({ "/init": "abcdef" });
  const hostFs = {
    readFileBuffer: (p) => backing.readFileBuffer(p),
    writeFile: (p, d) => backing.writeFile(p, d),
    appendFile: (p, d) => backing.appendFile(p, d),
    stat: (p) => backing.stat(p),
    lstat: (p) => backing.lstat(p),
    readdir: (p) => backing.readdir(p),
    exists: (p) => backing.exists(p),
  };
  const fs = new MountableFs({ mounts: [{ mountPoint: "/m", filesystem: hostFs }] });
  const bash = new Bash({ fs, executionLimitProfile: "normal" });
  const r = await bash.exec(
    "exec {v}<>/m/init; (printf X >&$v; exec {v}>&-); printf Y >&$v; cat <&$v; exec {v}>&-; echo; cat /m/init; : <>/m/new; [[ -e /m/new ]] && echo created",
  );
  assert.deepEqual([r.stdout, r.stderr, r.exitCode], ["cdef\nXYcdefcreated\n", "", 0]);
  assert.equal(await backing.readFile("/init"), "XYcdef");
  assert.equal(await backing.readFile("/new"), "");
});
