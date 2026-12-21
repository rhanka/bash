// Unified diff parser and path helpers for companion patch (browser-safe, zero deps).

const HUNK_RE = /^@@ -(\d+)(?:,(\d+))? \+(\d+)(?:,(\d+))? @@(?: |$)/;

export function splitLines(text) {
  if (text.length === 0) return { lines: [], noEol: false };
  const noEol = !text.endsWith("\n");
  const lines = (noEol ? text : text.slice(0, -1)).split("\n");
  return { lines, noEol };
}

export function joinLines(lines, noEol) {
  if (lines.length === 0) return "";
  return lines.join("\n") + (noEol ? "" : "\n");
}

function unquoteName(s) {
  if (s.length < 2 || s[0] !== '"' || !s.endsWith('"')) return s;
  return s.slice(1, -1).replace(/\\([\\tnr"]|[0-7]{3})/g, (_, e) => (
    { t: "\t", n: "\n", r: "\r", "\\": "\\", '"': '"' }[e] ?? String.fromCharCode(parseInt(e, 8))
  ));
}

function parseHeaderPath(line) {
  let s = line.slice(4);
  if (s.endsWith("\r")) s = s.slice(0, -1);
  const tab = s.indexOf("\t");
  if (tab >= 0) s = s.slice(0, tab);
  return unquoteName(s.trimEnd());
}

export function stripPath(raw, stripCount) {
  if (raw === "/dev/null") return null;
  if (stripCount === null) { const i = raw.lastIndexOf("/"); return i < 0 ? raw : raw.slice(i + 1); }
  if (stripCount === 0) return raw;
  let s = raw;
  for (let i = 0; i < stripCount; i++) {
    const sl = s.indexOf("/");
    if (sl < 0) return "";
    let j = sl;
    while (j < s.length && s[j] === "/") j++;
    s = s.slice(j);
  }
  return s;
}

export function isDangerousPath(p) {
  if (!p || p.startsWith("/") || p.includes("\0")) return true;
  return p.split("/").includes("..");
}

function parseHunk(rawLines, startIdx) {
  const hdrLine = rawLines[startIdx];
  if (hdrLine.includes("\0")) return { malformed: { fatal: `patch line ${startIdx + 1} contains NUL byte` } };
  const m = HUNK_RE.exec(hdrLine);
  if (!m) return { malformed: { lineNo: startIdx + 1, text: hdrLine } };
  for (const v of [m[1], m[2], m[3], m[4]]) {
    if (v && BigInt(v) > 9223372036854775807n) return { malformed: { lineNo: startIdx + 1, text: hdrLine, msg: `line number ${v} is too large` } };
  }
  const oldStart = Number(m[1]);
  const oldCount = m[2] === undefined ? 1 : Number(m[2]);
  const newStart = Number(m[3]);
  const newCount = m[4] === undefined ? 1 : Number(m[4]);
  let oldRem = oldCount, newRem = newCount, i = startIdx + 1;
  const ops = [];
  while (oldRem > 0 || newRem > 0) {
    if (i >= rawLines.length) {
      if (oldRem === newRem && oldRem <= 3 && ops.some((o) => o.op !== " ")) {
        while (oldRem-- > 0) ops.push({ op: " ", text: "", noEol: false });
        break;
      }
      return { malformed: { lineNo: i, text: " " } };
    }
    const line = rawLines[i];
    if (line.startsWith("\\ ")) {
      if (ops.length > 0) ops[ops.length - 1].noEol = true;
      i++;
      continue;
    }
    const ch = line.length === 0 ? " " : line[0];
    if (ch === " " && oldRem > 0 && newRem > 0) {
      ops.push({ op: " ", text: line.length === 0 ? "" : line.slice(1), noEol: false });
      oldRem--; newRem--;
    } else if (ch === "-" && oldRem > 0) {
      ops.push({ op: "-", text: line.slice(1), noEol: false });
      oldRem--;
    } else if (ch === "+" && newRem > 0) {
      ops.push({ op: "+", text: line.slice(1), noEol: false });
      newRem--;
    } else {
      return { malformed: { lineNo: i + 1, text: line } };
    }
    i++;
    if (i < rawLines.length && rawLines[i].startsWith("\\ ")) {
      ops[ops.length - 1].noEol = true;
      i++;
    }
  }
  while (i < rawLines.length && rawLines[i].startsWith("\\ ")) {
    if (ops.length > 0) ops[ops.length - 1].noEol = true;
    i++;
  }
  return { hunk: { oldStart, oldCount, newStart, newCount, ops, header: hdrLine }, next: i };
}

export function parsePatch(text) {
  if (text.length === 0) return { files: [], empty: true };
  const rawLines = (text.endsWith("\n") ? text.slice(0, -1) : text).split("\n");
  const files = [];
  let i = 0;
  while (i < rawLines.length) {
    if (rawLines[i].includes("\0") && (rawLines[i].startsWith("diff --git ") || (rawLines[i].startsWith("--- ") && rawLines[i + 1]?.startsWith("+++ ")))) {
      files.push({ oldName: "", newName: "", hunks: [], malformed: { fatal: `patch line ${i + 1} contains NUL byte` } }); break;
    }
    if (rawLines[i].startsWith("--- ") && i + 1 < rawLines.length && rawLines[i + 1].startsWith("+++ ")) {
      if (rawLines[i + 1].includes("\0")) {
        files.push({ oldName: "", newName: "", hunks: [], malformed: { fatal: `patch line ${i + 2} contains NUL byte` } }); break;
      }
      const oldLine = rawLines[i], newLine = rawLines[i + 1];
      const oldName = parseHeaderPath(oldLine), newName = parseHeaderPath(newLine);
      const headerLineNo = i + 3;
      i += 2;
      const hunks = [];
      let malformed = null;
      while (i < rawLines.length && rawLines[i].startsWith("@@ ")) {
        const res = parseHunk(rawLines, i);
        if (res.malformed) { malformed = res.malformed; i = rawLines.length; break; }
        hunks.push(res.hunk);
        i = res.next;
      }
      if (hunks.length > 0 || malformed) {
        files.push({ oldName, newName, oldLine, newLine, headerLineNo, hunks, malformed });
      }
    } else {
      i++;
    }
  }
  return { files, empty: false };
}

function reverseOps(ops) {
  const out = [];
  for (let i = 0; i < ops.length; ) {
    if (ops[i].op === " ") { out.push(ops[i++]); continue; }
    const add = [], del = [];
    while (i < ops.length && ops[i].op !== " ") {
      const o = ops[i++];
      if (o.op === "+") add.push({ op: "-", text: o.text, noEol: o.noEol });
      else del.push({ op: "+", text: o.text, noEol: o.noEol });
    }
    out.push(...add, ...del);
  }
  return out;
}

export function reverseFilePatch(fp) {
  const hunks = fp.hunks.map((h) => ({
    oldStart: h.newStart, oldCount: h.newCount,
    newStart: h.oldStart, newCount: h.oldCount,
    ops: reverseOps(h.ops),
    header: `@@ -${h.newStart}${h.newCount === 1 ? "" : "," + h.newCount} +${h.oldStart}${h.oldCount === 1 ? "" : "," + h.oldCount} @@`,
  }));
  return { ...fp, oldName: fp.newName, newName: fp.oldName, oldLine: fp.newLine, newLine: fp.oldLine, hunks };
}

export function formatReject(target, hunks, oldTarget = target, newTarget = target) {
  let out = `--- ${oldTarget}\n+++ ${newTarget}\n`;
  for (const h of hunks) {
    out += `${h.header}\n`;
    for (const o of h.ops) {
      out += `${o.op}${o.text}\n`;
      if (o.noEol) out += "\\ No newline at end of file\n";
    }
  }
  return out;
}
