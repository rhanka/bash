// The calibration cases of spec 4.5, which give `lambda`, the largest native work per tick: each command
// on 64 KiB of standard input as one line and as one-byte lines, plus three 64 KiB operands. BC-2a times them.
export const KIB64 = 64 * 1024;

/** The commands of the corpus that read standard input (2.6). */
export const COMMANDS = ["basename", "cat", "cut", "echo", "egrep", "env", "fgrep", "grep", "head", "ls", "printf", "pwd", "tail", "wc"];

/** `[{id, script, stdin, stdinKind}]`: the 4.5 shapes, deterministic, no file on disk. */
export function calibration(size = KIB64) {
  const oneLine = "a".repeat(size - 1) + "\n";
  const oneByteLines = "a\n".repeat(size >> 1);
  const out = [];
  for (const command of COMMANDS) {
    out.push({ id: `cal/one-line/${command}`, script: command, stdin: oneLine, stdinKind: "text" });
    out.push({ id: `cal/one-byte-lines/${command}`, script: command, stdin: oneByteLines, stdinKind: "bytes" });
  }
  const word = "a".repeat(size);
  out.push({ id: "cal/operand-echo", script: `echo ${word}` });
  out.push({ id: "cal/operand-assign", script: `x=${word}; echo \${#x}` });
  out.push({ id: "cal/operand-printf", script: `printf '%s' ${word}` });
  return out;
}
