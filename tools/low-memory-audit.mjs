#!/usr/bin/env node
// Build-time audit for the `--low-memory-unused` assumption on a core module.
//
// Usage: node tools/low-memory-audit.mjs <core.wasm>
//
// Asserts that every active data segment starts at or above 1024 and reports the layout
// facts the `--low-memory-unused` assumption needs: the initial __stack_pointer, whether
// the stack is stack-first (below the data, bottom 0) or data-first (above the data,
// bottom = data end), and the largest single frame. Node built-ins only, no dependency.
import { readFileSync } from "node:fs";
import { pathToFileURL } from "node:url";
import { parseSections, sectionBodies, initialImage } from "./snapshot.mjs";

const FLOOR = 1024;

function uleb(body, r) {
  let value = 0, shift = 0, byte;
  do { byte = body[r.p++]; value |= (byte & 0x7f) << shift; shift += 7; } while (byte & 0x80);
  return value >>> 0;
}

function sleb(body, r) {
  let value = 0, shift = 0, byte;
  do { byte = body[r.p++]; value |= (byte & 0x7f) << shift; shift += 7; } while (byte & 0x80);
  if (shift < 32 && (byte & 0x40)) value |= -(1 << shift);
  return value;
}

function splitVec(body, skip) {
  const r = { p: 0 };
  const count = uleb(body, r);
  const entries = [];
  while (entries.length < count) {
    const start = r.p;
    skip(body, r);
    entries.push(body.slice(start, r.p));
  }
  if (r.p !== body.length) throw new Error("trailing bytes in section body");
  return entries;
}

// Active data segments as [offset, length]: passive segments (flags 1) carry no address.
function activeSegments(body) {
  return splitVec(body, (b, r) => {
    const flags = uleb(b, r);
    if (flags !== 1) {
      if (flags !== 0 && flags !== 2) throw new Error("unsupported data flags " + flags);
      if (flags === 2) uleb(b, r);
      if (b[r.p++] !== 0x41) throw new Error("active segment without an i32.const offset");
      sleb(b, r);
      if (b[r.p++] !== 0x0b) throw new Error("bad active segment init");
    }
    const len = uleb(b, r);
    r.p += len;
  }).map((entry) => {
    const r = { p: 0 };
    const flags = uleb(entry, r);
    if (flags === 1) return null;
    if (flags === 2) uleb(entry, r);
    r.p++; // i32.const opcode
    const offset = sleb(entry, r);
    r.p++; // end
    return [offset, uleb(entry, r)];
  }).filter((s) => s !== null);
}

function globalInits(body) {
  return splitVec(body, (b, r) => {
    r.p += 2; // valtype + mutability
    for (;;) {
      const op = b[r.p++];
      if (op === 0x0b) return;
      if (op === 0x41) { sleb(b, r); continue; }
      if (op === 0x42) { sleb(b, r); continue; } // i64.const
      throw new Error("unsupported global init opcode 0x" + op.toString(16));
    }
  }).map((entry) => {
    const r = { p: 0 };
    const type = entry[r.p++];
    const mut = entry[r.p++];
    r.p++; // init opcode (only i32/i64.const land here for our cores)
    return { type, mut, init: sleb(entry, r) };
  });
}

// Single-frame decrements `global.get $g; i32.const N; i32.sub; [local.tee $t;] global.set $g`.
// Returns the set of globals so prologued and the largest N (max frame).
function frameDecrements(code) {
  const globals = new Set();
  let maxFrame = 0;
  for (let p = 0; p + 3 < code.length; p++) {
    if (code[p] !== 0x23 || code[p + 2] !== 0x41) continue; // global.get g; i32.const
    const g = code[p + 1];
    const r = { p: p + 3 };
    const n = sleb(code, r);
    if (n <= 0 || code[r.p++] !== 0x6b) continue; // i32.sub
    if (code[r.p] === 0x22) r.p += 2; // local.tee t (keeps the new SP in a local)
    if (code[r.p++] !== 0x24 || code[r.p++] !== g) continue; // global.set g
    globals.add(g);
    if (n > maxFrame) maxFrame = n;
  }
  return { globals, maxFrame };
}

export function auditLowMemory(corePath) {
  const bytes = readFileSync(corePath);
  const sections = sectionBodies(bytes, parseSections(bytes));
  const data = sections.find((s) => s.id === 11);
  const segments = data ? activeSegments(data.body) : [];
  let minOffset = Infinity, dataEnd = 0;
  for (const [offset, len] of segments) {
    if (offset < minOffset) minOffset = offset;
    if (offset + len > dataEnd) dataEnd = offset + len;
  }
  // The flag's hard precondition: no active segment addresses the low 1 KiB.
  if (minOffset < FLOOR) throw new Error(`low-memory audit: active data segment at ${minOffset} (< ${FLOOR})`);
  const globals = sections.find((s) => s.id === 6);
  const code = sections.find((s) => s.id === 10);
  const { globals: spGlobals, maxFrame } = frameDecrements(code ? code.body : []);
  if (spGlobals.size !== 1) throw new Error(`low-memory audit: expected one stack-pointer global, found ${spGlobals.size}`);
  const spIndex = [...spGlobals][0];
  const inits = globalInits(globals.body);
  const sp = inits[spIndex];
  if (!sp || sp.type !== 0x7f || sp.mut !== 1) throw new Error(`low-memory audit: global ${spIndex} is not the mutable i32 stack pointer`);
  const { pages } = initialImage(sections);
  if (!(sp.init > 0)) throw new Error(`low-memory audit: __stack_pointer ${sp.init} not positive`);
  if (sp.init > pages * 65536) throw new Error(`low-memory audit: __stack_pointer ${sp.init} outside initial memory`);
  // stack-first places the stack below the data (bottom 0); a data-first layout bottoms at dataEnd.
  const stackFirst = sp.init < dataEnd;
  const stackBottom = stackFirst ? 0 : dataEnd;
  console.log(`low-memory audit ${corePath}: min data offset ${minOffset}, data end ${dataEnd}, ` +
    `__stack_pointer ${sp.init}, stack-first ${stackFirst}, stack bottom ${stackBottom}, max frame ${maxFrame}`);
  return { minOffset, dataEnd, stackPointer: sp.init, stackFirst, stackBottom, maxFrame };
}

if (import.meta.url === pathToFileURL(process.argv[1] ?? "").href) {
  const [corePath] = process.argv.slice(2);
  if (!corePath) throw new Error("usage: node tools/low-memory-audit.mjs <core.wasm>");
  auditLowMemory(corePath);
}
