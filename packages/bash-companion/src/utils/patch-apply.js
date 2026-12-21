// Unified diff hunk matching, fuzz search, and application (browser-safe, zero deps).
import { joinLines, reverseFilePatch, splitLines } from "./patch-parse.js";

function hunkSides(hunk) {
  const oldLines = [];
  const newLines = [];
  let hasChange = false;
  for (const o of hunk.ops) {
    if (o.op !== "+") oldLines.push(o);
    if (o.op !== "-") newLines.push(o);
    if (o.op !== " ") hasChange = true;
  }
  let leadCtx = 0, trailCtx = 0;
  if (hasChange) {
    while (leadCtx < hunk.ops.length && hunk.ops[leadCtx].op === " ") leadCtx++;
    while (trailCtx < hunk.ops.length && hunk.ops[hunk.ops.length - 1 - trailCtx].op === " ") trailCtx++;
  }
  return { oldLines, newLines, leadCtx, trailCtx };
}

function matchAt(lines, noEol, oldLines, pos, skipTop, skipBot) {
  const start = pos + skipTop;
  const end = pos + oldLines.length - skipBot;
  if (start < 0 || end > lines.length) return false;
  for (let i = start, j = skipTop; i < end; i++, j++) {
    if (lines[i] !== oldLines[j].text || (noEol && i === lines.length - 1) !== !!oldLines[j].noEol) return false;
  }
  return true;
}

function findHunkMatch(lines, noEol, sides, expected, searchCenter, maxFuzz) {
  const { oldLines, leadCtx, trailCtx } = sides;
  if (oldLines.length === 0) {
    const pos = Math.max(0, Math.min(expected, lines.length));
    return { pos, offset: pos - expected, fuzz: 0, skipTop: 0, skipBot: 0 };
  }
  const fuzzCap = Math.min(maxFuzz, Math.max(leadCtx, trailCtx));
  const center = Math.max(0, Math.min(searchCenter, lines.length)), maxDist = Math.max(center, lines.length - center);
  for (let fuzz = 0; fuzz <= fuzzCap; fuzz++) {
    const skipTop = Math.min(fuzz, leadCtx);
    const skipBot = Math.min(fuzz, trailCtx);
    const rem = oldLines.length - skipTop - skipBot;
    if (rem < 0) break;
    if (rem === 0) { const pos = Math.max(0, Math.min(expected, lines.length)); return { pos, offset: pos - expected, fuzz, skipTop, skipBot }; }
    for (let d = 0; d <= maxDist; d++) {
      const cands = d === 0 ? [center] : [center - d, center + d];
      for (const pos of cands) {
        if (pos < 0 || pos + oldLines.length - skipBot > lines.length) continue;
        if (matchAt(lines, noEol, oldLines, pos, skipTop, skipBot)) {
          return { pos, offset: pos - expected, fuzz, skipTop, skipBot };
        }
      }
    }
  }
  return null;
}

function formatSuccess(num, line, fuzz, offset) {
  let msg = `Hunk #${num} succeeded at ${line}`;
  if (fuzz > 0) msg += ` with fuzz ${fuzz}`;
  if (offset !== 0) msg += ` (offset ${offset} ${offset === 1 ? "line" : "lines"})`;
  return `${msg}.\n`;
}

function applyAllHunks(lines, noEol, hunks, opts, headerOut) {
  const work = lines.slice();
  let curNoEol = noEol;
  let delta = 0;
  let lastOffset = 0;
  let stdout = headerOut;
  let hadMismatch = false;
  const failed = [];
  for (let idx = 0; idx < hunks.length; idx++) {
    const hunk = hunks[idx];
    const sides = hunkSides(hunk);
    const baseStart = sides.oldLines.length === 0 ? hunk.oldStart : (hunk.oldStart > 0 ? hunk.oldStart - 1 : 0);
    const expected = Math.max(0, baseStart + delta);
    const center = Math.max(0, expected + lastOffset);
    const m = (opts.isCreate && sides.oldLines.length === 0 && hunk.oldStart === 0 && work.length > 0)
      ? null
      : findHunkMatch(work, curNoEol, sides, expected, center, opts.maxFuzz);
    if (!m) {
      const failLine = (sides.oldLines.length === 0 && hunk.oldStart === 0) ? 1 : (hunk.newStart > 0 ? hunk.newStart : 1) + lastOffset;
      if (!opts.silent) stdout += `Hunk #${idx + 1} FAILED at ${failLine}.\n`;
      failed.push(hunk);
      hadMismatch = true;
      continue;
    }
    const { pos, offset, fuzz, skipTop, skipBot } = m;
    const oldEnd = pos + sides.oldLines.length - skipBot;
    const oldStart = pos + skipTop;
    const newSlice = sides.newLines.slice(skipTop, sides.newLines.length - skipBot);
    const reachesEof = oldEnd === work.length && skipBot === 0;
    work.splice(oldStart, oldEnd - oldStart, ...newSlice.map((o) => o.text));
    if (reachesEof && newSlice.length > 0) {
      curNoEol = newSlice[newSlice.length - 1].noEol;
    }
    delta += sides.newLines.length - sides.oldLines.length;
    lastOffset = offset;
    if (fuzz > 0 || offset !== 0) {
      hadMismatch = true;
      if (!opts.silent) stdout += formatSuccess(idx + 1, pos + 1, fuzz, offset);
    }
  }
  return { content: joinLines(work, curNoEol), failed, stdout, hadMismatch, ignored: false };
}

export function applyFilePatch(content, fp, opts) {
  const { lines, noEol } = splitLines(content);
  const hunks = fp.hunks;
  const headerOut = opts.headerOut ?? "";
  if (!opts.force && hunks.length > 0) {
    const h0 = hunks[0];
    const s0 = hunkSides(h0);
    const exp0 = h0.oldStart > 0 ? h0.oldStart - 1 : 0;
    if (s0.oldLines.length > 0 && !findHunkMatch(lines, noEol, s0, exp0, exp0, opts.maxFuzz)) {
      const rev = reverseFilePatch(fp);
      const rh0 = rev.hunks[0];
      const rs0 = hunkSides(rh0);
      const rexp0 = rh0.oldStart > 0 ? rh0.oldStart - 1 : 0;
      if (findHunkMatch(lines, noEol, rs0, rexp0, rexp0, opts.maxFuzz)) {
        const label = opts.reversed ? "Unreversed" : "Reversed (or previously applied)";
        if (opts.forward) {
          return {
            content, failed: hunks, hadMismatch: false, ignored: true,
            stdout: `${headerOut}${label} patch detected!  Skipping patch.\n`,
          };
        }
        if (opts.batch) {
          const action = opts.reversed ? "Ignoring -R" : "Assuming -R";
          const res = applyAllHunks(lines, noEol, rev.hunks, opts, `${headerOut}${label} patch detected!  ${action}.\n`);
          return { ...res, hadMismatch: true };
        }
        const skipMsg = opts.silent ? "" : "Skipping patch.\n";
        const prompt = opts.reversed ? "Ignore -R?" : "Assume -R?";
        return {
          content, failed: hunks, hadMismatch: false, ignored: true,
          stdout: `${headerOut}${label} patch detected!  ${prompt} [n] \nApply anyway? [n] \n${skipMsg}`,
        };
      }
    }
  }
  return applyAllHunks(lines, noEol, hunks, opts, headerOut);
}

export function formatSummary(failedCount, totalCount, ignored, rejDisplay) {
  const noun = totalCount === 1 ? "hunk" : "hunks";
  const verb = ignored ? "ignored" : "FAILED";
  const tail = rejDisplay ? ` -- saving rejects to file ${rejDisplay}` : "";
  return `${failedCount} out of ${totalCount} ${noun} ${verb}${tail}\n`;
}
