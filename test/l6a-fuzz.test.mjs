import assert from "node:assert/strict";
import { test } from "node:test";
import { Bash } from "@sentropic/bash";

test("bounded L6a builtin combinations preserve shell reuse", { timeout: 60_000 }, async () => {
  let state = 0x5345_4e54_4c36_4146n;
  const next = (range) => {
    state = BigInt.asUintN(64, state ^ (state << 13n));
    state ^= state >> 7n;
    state = BigInt.asUintN(64, state ^ (state << 17n));
    return Number(state % BigInt(range));
  };
  const parts = [
    "declare -n link=value; read -r link", "typeset -a a=([4]=keep); read -N 1 a",
    "f(){ local value=x; unset value; read -r value; }; f", "readonly fixed=x; (mapfile fixed)",
    "export value=x; eval 'read -n 2 value'", "source /script", ". /script", "/script",
    "exec 4<&0; mapfile -O 4000000000 -t -u 4 a", "command builtin readarray -t a",
    "trap ':' EXIT; trap ':' ERR; (command builtin command exec false)", "IFS=: read -a a",
  ];
  const bash = new Bash({
    files: { "/script": { content: "#!/virtual\nread -r v; echo \"$v\"\n", mode: 493 } },
    executionLimitProfile: "normal",
    executionLimits: { maxWorkUnits: 200_000, maxCommandCount: 2_000, maxCallDepth: 40,
      maxSourceDepth: 20, maxLoopIterations: 1_000, maxArrayElements: 256, maxStringLength: 16_384 },
  });
  for (let i = 0; i < 2_500; i++) {
    const data = Array.from({ length: 1 + next(16) }, () => next(256).toString(16).padStart(2, "0"));
    const literal = data.map(byte => "\\x" + byte).join("");
    const script = `{ ${parts[next(parts.length)]}; ${parts[next(parts.length)]}; } <<< $'${literal}'`;
    const r = await bash.exec(script);
    assert.equal(Object.getPrototypeOf(r.env), null, script);
    assert.equal((await bash.exec("echo ok")).stdout, "ok\n");
  }
});
