import { test } from "node:test";
import assert from "node:assert/strict";
import { makeBash } from "./helpers.mjs";

test("id prints sandbox user/group IDs and names and rejects bad options", async () => {
  const b = makeBash({ processInfo: { pid: 42, ppid: 7, uid: 1001, gid: 1002 } });
  assert.equal((await b.exec("id")).stdout, "uid=1001(user) gid=1002(user) groups=1002(user)\n");
  assert.equal((await b.exec("id -u")).stdout, "1001\n");
  assert.equal((await b.exec("id -g")).stdout, "1002\n");
  assert.equal((await b.exec("id -un")).stdout, "user\n");
  assert.equal((await b.exec("id -gn")).stdout, "user\n");
  assert.equal((await b.exec("id user")).exitCode, 0);
  assert.equal((await b.exec("id 1001")).exitCode, 0);
  assert.equal((await b.exec("id nobody")).exitCode, 1);
  assert.equal((await b.exec("id -n")).exitCode, 1);
  assert.equal((await b.exec("id -ug")).exitCode, 1);
  assert.equal((await b.exec("id a b")).exitCode, 1);
  assert.equal((await b.exec("id -z")).exitCode, 1);

  const root = makeBash({ processInfo: { uid: 0, gid: 0 } });
  assert.equal((await root.exec("id -un")).stdout, "root\n");
  const custom = makeBash({}, { virtualSystem: { user: "sandbox", group: "staff" } });
  assert.equal((await custom.exec("id")).stdout, "uid=1000(sandbox) gid=1000(staff) groups=1000(staff)\n");
  assert.equal((await custom.exec("id -gn")).stdout, "staff\n");
});

test("nproc prints virtual CPU count, honors --ignore, and rejects invalid args", async () => {
  const b = makeBash({}, { virtualSystem: { nproc: 4 } });
  assert.equal((await b.exec("nproc")).stdout, "4\n");
  assert.equal((await b.exec("nproc --all")).stdout, "4\n");
  assert.equal((await b.exec("nproc --ignore=1")).stdout, "3\n");
  assert.equal((await b.exec("nproc --ignore 10")).stdout, "1\n");
  assert.equal((await b.exec("nproc --ignore=-1")).exitCode, 1);
  assert.equal((await b.exec("nproc --ignore=abc")).exitCode, 1);
  assert.equal((await b.exec("nproc extra")).exitCode, 1);
  assert.equal((await b.exec("nproc -x")).exitCode, 1);

  const dflt = makeBash();
  assert.equal((await dflt.exec("nproc")).stdout, "1\n");
});

test("uptime prints deterministic summary and -p pretty output", async () => {
  const b0 = makeBash();
  assert.equal((await b0.exec("uptime")).stdout, " 00:00:00 up 0 min,  1 user,  load average: 0.00, 0.00, 0.00\n");
  assert.equal((await b0.exec("uptime -p")).stdout, "up 0 minutes\n");
  assert.equal((await b0.exec("uptime --pretty")).stdout, "up 0 minutes\n");
  assert.equal((await b0.exec("uptime extra")).exitCode, 1);
  assert.equal((await b0.exec("uptime -z")).exitCode, 1);

  const b1 = makeBash({}, { virtualSystem: { uptimeSec: 90065 } });
  assert.equal((await b1.exec("uptime")).stdout, " 01:01:05 up 1 day, 01:01,  1 user,  load average: 0.00, 0.00, 0.00\n");
  assert.equal((await b1.exec("uptime -p")).stdout, "up 1 day, 1 hour, 1 minute\n");

  const b2 = makeBash({}, { virtualSystem: { uptimeSec: 2 * 86400 + 3 * 3600 } });
  assert.equal((await b2.exec("uptime -p")).stdout, "up 2 days, 3 hours\n");
  assert.equal((await b2.exec("uptime")).stdout, " 03:00:00 up 2 days, 03:00,  1 user,  load average: 0.00, 0.00, 0.00\n");
});

test("df reports VFS limits and usage across -k, -h, -P, and operands", async () => {
  const payload = "x".repeat(4096);
  const b = makeBash({
    files: { "/home/user/data.bin": payload },
    executionLimits: { maxFileSystemBytes: 1024 * 1024 },
  });
  const def = await b.exec("df");
  assert.equal(def.exitCode, 0);
  assert.match(def.stdout, /^Filesystem\s+1K-blocks\s+Used\s+Available\s+Use%\s+Mounted on\n/);
  assert.match(def.stdout, /sentropic-vfs\s+1024\s+[1-9]\d*\s+\d+\s+\d+%\s+\//);

  const k = await b.exec("df -k");
  assert.equal(k.stdout, def.stdout);

  const h = await b.exec("df -h");
  assert.equal(h.exitCode, 0);
  assert.match(h.stdout, /Size\s+Used\s+Avail\s+Use%\s+Mounted on/);
  assert.match(h.stdout, /sentropic-vfs\s+1\.0M\s+/);

  const p = await b.exec("df -P");
  assert.equal(p.exitCode, 0);
  assert.match(p.stdout, /1024-blocks\s+Used\s+Available\s+Capacity\s+Mounted on/);
  assert.equal(p.stdout.trim().split("\n").length, 2);

  const ok = await b.exec("df data.bin");
  assert.equal(ok.exitCode, 0);
  assert.equal(ok.stdout.trim().split("\n").length, 2);

  const miss = await b.exec("df missing.bin data.bin");
  assert.equal(miss.exitCode, 1);
  assert.match(miss.stderr, /df: missing\.bin: No such file or directory/);
  assert.equal(miss.stdout.trim().split("\n").length, 2);

  assert.equal((await b.exec("df ''")).exitCode, 1);
  assert.equal((await b.exec("df -z")).exitCode, 1);
});

test("free reports sandbox memory limit across -k, -b, -m, -h and rejects bad args", async () => {
  const b = makeBash({ executionLimits: { maxLiveBytes: 16 * 1024 * 1024 } });
  const k = await b.exec("free");
  assert.equal(k.exitCode, 0);
  assert.match(k.stdout, /Mem:\s+16384\s+0\s+16384\s+0\s+0\s+16384/);
  assert.match(k.stdout, /Swap:\s+0\s+0\s+0/);

  const bytes = await b.exec("free -b");
  assert.match(bytes.stdout, /Mem:\s+16777216\s+0\s+16777216/);

  const mb = await b.exec("free -m");
  assert.match(mb.stdout, /Mem:\s+16\s+0\s+16/);

  const h = await b.exec("free -h");
  assert.match(h.stdout, /Mem:\s+16Mi\s+0B\s+16Mi\s+0B\s+0B\s+16Mi/);

  const last = await b.exec("free -b -m");
  assert.match(last.stdout, /Mem:\s+16\s+0\s+16/);

  const ov = makeBash({}, { virtualSystem: { memTotalBytes: 2 * 1024 * 1024 } });
  assert.match((await ov.exec("free -m")).stdout, /Mem:\s+2\s+0\s+2/);

  assert.equal((await b.exec("free extra")).exitCode, 1);
  assert.equal((await b.exec("free -z")).exitCode, 1);
});

test("ps formats single sandbox process for default, -e, -f, -o, and aux", async () => {
  const b = makeBash({ processInfo: { pid: 42, ppid: 7, uid: 0, gid: 0 } });
  const def = await b.exec("ps");
  assert.equal(def.exitCode, 0);
  assert.match(def.stdout, /^\s+PID TTY\s+TIME CMD\n\s+42 \?\s+00:00:00 bash\n$/);
  assert.equal((await b.exec("ps -e")).stdout, def.stdout);

  const f = await b.exec("ps -ef");
  assert.match(f.stdout, /^UID\s+PID\s+PPID\s+C STIME TTY\s+TIME CMD\nroot\s+42\s+7\s+0 00:00 \?\s+00:00:00 bash\n$/);

  const aux = await b.exec("ps aux");
  assert.match(aux.stdout, /^USER\s+PID %CPU %MEM\s+VSZ\s+RSS TTY\s+STAT START\s+TIME COMMAND\nroot\s+42\s+0\.0\s+0\.0\s+0\s+0 \?\s+R\s+00:00\s+0:00 bash\n$/);

  const custom = await b.exec("ps -o pid,comm,args");
  assert.equal(custom.stdout, "PID COMMAND COMMAND\n 42 bash    bash\n");

  const noHdr = await b.exec("ps -o pid=");
  assert.equal(noHdr.stdout, "42\n");

  assert.equal((await b.exec("ps -o bogus")).exitCode, 1);
  assert.equal((await b.exec("ps -o ''")).exitCode, 1);
  assert.equal((await b.exec("ps bogus")).exitCode, 1);
  assert.equal((await b.exec("ps -z")).exitCode, 1);
});

test("pgrep matches virtual process with -f, -l, -x, -u and exits 1/2 properly", async () => {
  const b = makeBash({ processInfo: { pid: 42, ppid: 7, uid: 1001, gid: 1001 } });
  assert.equal((await b.exec("pgrep bash")).stdout, "42\n");
  assert.equal((await b.exec("pgrep ba")).stdout, "42\n");
  assert.equal((await b.exec("pgrep -x bash")).stdout, "42\n");
  assert.equal((await b.exec("pgrep -x ba")).exitCode, 1);
  assert.equal((await b.exec("pgrep -l bash")).stdout, "42 bash\n");
  assert.equal((await b.exec("pgrep -fl '^bash$'")).stdout, "42 bash\n");
  assert.equal((await b.exec("pgrep -u 1001 bash")).stdout, "42\n");
  assert.equal((await b.exec("pgrep -u root,user")).stdout, "42\n");
  assert.equal((await b.exec("pgrep -u nobody bash")).exitCode, 1);
  assert.equal((await b.exec("pgrep -u 9999")).exitCode, 1);

  const miss = await b.exec("pgrep nonexistent");
  assert.equal(miss.exitCode, 1);
  assert.equal(miss.stdout, "");

  assert.equal((await b.exec("pgrep")).exitCode, 2);
  assert.equal((await b.exec("pgrep a b")).exitCode, 2);
  assert.equal((await b.exec("pgrep '['")).exitCode, 2);
  assert.equal((await b.exec("pgrep -u ''")).exitCode, 2);
  assert.equal((await b.exec("pgrep -z bash")).exitCode, 2);
  assert.equal((await b.exec(`pgrep ${"a".repeat(257)}`)).exitCode, 2);
});

test("pkill matches virtual process as a no-op and shares pgrep exit codes", async () => {
  const b = makeBash({ processInfo: { pid: 42, ppid: 7, uid: 1001, gid: 1001 } });
  const hit = await b.exec("pkill -fx -u user bash");
  assert.equal(hit.exitCode, 0);
  assert.equal(hit.stdout, "");
  // Sandbox remains alive after matching pkill.
  assert.equal((await b.exec("echo alive")).stdout, "alive\n");

  assert.equal((await b.exec("pkill -x ba")).exitCode, 1);
  assert.equal((await b.exec("pkill -u 9999 bash")).exitCode, 1);
  assert.equal((await b.exec("pkill -l bash")).exitCode, 2);
  assert.equal((await b.exec("pkill")).exitCode, 2);
  assert.equal((await b.exec("pkill '['")).exitCode, 2);
  assert.equal((await b.exec("pkill a b")).exitCode, 2);
});

test("virtual system commands are deterministic across repeated runs", async () => {
  const b = makeBash({
    processInfo: { pid: 9, ppid: 1, uid: 1000, gid: 1000 },
    executionLimits: { maxFileSystemBytes: 2 * 1024 * 1024, maxLiveBytes: 8 * 1024 * 1024 },
  }, { virtualSystem: { nproc: 2, uptimeSec: 120 } });
  const script = "pgrep -l bash; ps -ef; df -k; free -m; uptime -p; id; nproc; pkill bash";
  const r1 = await b.exec(script);
  const r2 = await b.exec(script);
  assert.equal(r1.exitCode, 0);
  assert.equal(r1.stdout, r2.stdout);
  assert.equal(r1.stderr, r2.stderr);
});
