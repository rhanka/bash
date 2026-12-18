// SZ-BC2 §4.2 uses the L12 §5.1 input and §6 oracle hashes.
export function fixture10k() {
  let state = 0x5eed1234;
  const next = () => (state = (Math.imul(1664525, state) + 1013904223) >>> 0);
  const LEVELS = ["INFO", "WARN", "ERROR", "DEBUG"];
  const SVCS = ["api", "auth", "db", "cache", "worker"];
  const WORDS = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet", "kilo", "lima", "mike", "november", "oscar", "papa"];
  let out = "";
  for (let i = 0; i < 10000; i++) {
    const [s1, s2, s3, s4] = [next(), next(), next(), next()];
    out += `${String(i).padStart(5, "0")}\t${LEVELS[s1 >>> 30]}\t${SVCS[s2 % 5]}\t${1 + (s3 % 999)}\tmsg=${WORDS[s4 & 15]}_${String(s4 % 97).padStart(2, "0")}\n`;
  }
  return out;
}

// Check all bytes once without redirection before timing the L12 §5.2 scripts.
export const M4 = Object.freeze({
  M4_grep: { script: "grep -c ERROR /data/in.txt", stdout: "2424\n",
    hash: "a5582fde62d1f78a08317ea070e6d389d035a0df4dfda8d1f71bc50be5a24e8a", ratioCap: 0.18, absolute: 2 },
  M4_sed: { script: "sed 's/ERROR/WARN/g' /data/in.txt", redirect: true,
    hash: "ed3fbb7f8e6b33d2621672e9e8f4cc3d86510c8481b06a73f728ebde59072529", ratioCap: 0.11, absolute: 8 },
  M4_awk: { script: "awk '{ sum += $4 } END { print sum }' /data/in.txt", stdout: "4930326\n",
    hash: "9696e722bbc403222af57317a31dca287825d60b6d67595c232238c3db40414d", ratioCap: 0.13, absolute: 8 },
  M4_sort: { script: "sort -k3,3 -k4,4n /data/in.txt", redirect: true,
    hash: "8d37b7e9c23358bb3e47e53dae31b8d584779113c6ca84192b41b11f187bf347", ratioCap: 0.43, absolute: 4 },
});

export async function prepareM4(Bash, id) {
  const { createHash } = await import("node:crypto");
  const { script, hash, redirect, stdout } = M4[id];
  const bash = new Bash({ executionLimitProfile: "normal", files: { "/data/in.txt": fixture10k() } });
  const result = await bash.exec(script);
  if (result?.exitCode !== 0 || result.stderr !== "" ||
      createHash("sha256").update(result.stdout).digest("hex") !== hash) {
    throw new Error(id + " oracle mismatch before timing");
  }
  return { bash, script: script + (redirect ? " > /dev/null" : ""), stdout: stdout ?? "" };
}
