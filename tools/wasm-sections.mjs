#!/usr/bin/env node
// Wasm section and function-name parser for the size gate. Adapted from the 07/12
// size audit (`tmp/wasm-size.mjs`): section sizes, code function body sizes, and
// demangled function names. Node built-ins only.
import { gzipSync } from "node:zlib";

const SECTION = ["custom", "type", "import", "function", "table", "memory",
  "global", "export", "start", "element", "code", "data", "data_count", "tag"];

class Reader {
  constructor(b, s = 0, e = b.length) { this.b = b; this.p = s; this.e = e; }
  eof() { return this.p >= this.e; }
  u8() { return this.b[this.p++]; }
  uleb() {
    let r = 0, s = 0, x;
    do { x = this.b[this.p++]; r |= (x & 0x7f) << s; s += 7; } while (x & 0x80);
    return r >>> 0;
  }
  str() {
    const n = this.uleb();
    const s = Buffer.from(this.b.subarray(this.p, this.p + n)).toString("utf8");
    this.p += n;
    return s;
  }
}

// Legacy `_ZN...E` demangle: length-prefixed segments, trailing hash dropped.
function demangleLegacy(s) {
  let t = s.startsWith("__ZN") ? s.slice(1) : s;
  if (!t.startsWith("_ZN") || !t.endsWith("E")) return null;
  let i = 3;
  const end = t.length - 1;
  const parts = [];
  while (i < end) {
    let len = 0, digits = 0;
    while (i < end && t[i] >= "0" && t[i] <= "9") { len = len * 10 + (t.charCodeAt(i++) - 48); digits++; }
    if (!digits || i + len > end) return null;
    let rawPart = t.slice(i, i + len);
    if (rawPart.startsWith("_$")) rawPart = rawPart.slice(1);
    parts.push(rawPart
      .replaceAll("$SP$", "@").replaceAll("$BP$", "*").replaceAll("$RF$", "&")
      .replaceAll("$LT$", "<").replaceAll("$GT$", ">").replaceAll("$LP$", "(")
      .replaceAll("$RP$", ")").replaceAll("$C$", ",").replaceAll("..", "::")
      .replace(/\$u([0-9a-fA-F]+)\$/g, (_, hex) => String.fromCodePoint(parseInt(hex, 16))));
    i += len;
  }
  if (!parts.length) return null;
  if (/^h[0-9a-f]{16}$/.test(parts[parts.length - 1])) parts.pop();
  return parts.join("::");
}

// Rust v0 (`_R...`) demangle: extracts the path for classification and grouping.
function demangleV0(s) {
  if (!s.startsWith("_R")) return null;
  let i = 2;
  const n = s.length;
  const base62 = () => {
    if (s[i] === "_") { i++; return 0; }
    let v = 0;
    while (i < n && s[i] !== "_") {
      const c = s.charCodeAt(i++);
      v = v * 62 + (c <= 57 ? c - 48 : c <= 122 ? c - 97 + 10 : c - 65 + 36);
    }
    if (s[i] === "_") i++;
    return v + 1;
  };
  const ident = () => {
    if (s[i] === "s") { i++; base62(); }
    if (s[i] === "u") i++;
    let len = 0;
    while (i < n && s[i] >= "0" && s[i] <= "9") len = len * 10 + (s.charCodeAt(i++) - 48);
    if (s[i] === "_") i++;
    const raw = s.slice(i, i + len);
    i += len;
    return raw;
  };
  const BASIC = { a: "i8", b: "bool", c: "char", d: "f64", e: "str", f: "f32", h: "u8", i: "isize", j: "usize", l: "i32", m: "u32", n: "i128", o: "u128", s: "i16", t: "u16", u: "()", v: "...", x: "i64", y: "u64", z: "!", p: "_" };
  const backref = (fn) => { const off = base62(); const saved = i; i = 2 + off; const r = fn(); i = saved; return r; };
  function path(depth = 0) {
    if (depth > 40 || i >= n) return "?";
    const tag = s[i++];
    if (tag === "C") { if (s[i] === "s") { i++; base62(); } return ident(); }
    if (tag === "M") { if (s[i] === "s") { i++; base62(); } const a = path(depth + 1); const t = type(depth + 1); return `${a}::<impl ${t}>`; }
    if (tag === "X") { if (s[i] === "s") { i++; base62(); } path(depth + 1); const t = type(depth + 1); const tr = path(depth + 1); return `<${t} as ${tr}>`; }
    if (tag === "Y") { const t = type(depth + 1); const tr = path(depth + 1); return `<${t} as ${tr}>`; }
    if (tag === "N") {
      const ns = s[i++];
      const parent = path(depth + 1);
      const name = ident();
      if (ns === "C") return `${parent}::{closure}`;
      if (ns === "S") return `${parent}::{shim}`;
      return name ? `${parent}::${name}` : parent;
    }
    if (tag === "I") {
      const base = path(depth + 1);
      const args = [];
      while (i < n && s[i] !== "E") {
        if (s[i] === "K") { i++; cnst(depth + 1); args.push("_"); }
        else if (s[i] === "L") { i++; base62(); }
        else args.push(type(depth + 1));
      }
      if (s[i] === "E") i++;
      return `${base}<${args.join(", ")}>`;
    }
    if (tag === "B") return backref(() => path(depth + 1));
    return `?(${tag})`;
  }
  function cnst(depth = 0) {
    if (depth > 40 || i >= n) return "_";
    const tag = s[i++];
    if (tag === "B") return backref(() => cnst(depth + 1));
    if (tag === "p" || BASIC[tag]) { while (i < n && s[i] !== "_") i++; if (s[i] === "_") i++; return "_"; }
    return "_";
  }
  function type(depth = 0) {
    if (depth > 40 || i >= n) return "?";
    const tag = s[i];
    if (BASIC[tag]) { i++; return BASIC[tag]; }
    if ("CMXYNIB".includes(tag)) return path(depth + 1);
    i++;
    if (tag === "A") { const t = type(depth + 1); cnst(depth + 1); return `[${t}; _]`; }
    if (tag === "S") return `[${type(depth + 1)}]`;
    if (tag === "T") {
      const els = [];
      while (i < n && s[i] !== "E") els.push(type(depth + 1));
      if (s[i] === "E") i++;
      return `(${els.join(", ")})`;
    }
    if (tag === "R" || tag === "Q") {
      if (s[i] === "L") { i++; base62(); }
      return (tag === "Q" ? "&mut " : "&") + type(depth + 1);
    }
    if (tag === "P" || tag === "O") return (tag === "O" ? "*mut " : "*const ") + type(depth + 1);
    if (tag === "F") {
      if (s[i] === "G") { i++; base62(); }
      if (s[i] === "U") i++;
      if (s[i] === "K") { i++; if (s[i] === "C") i++; }
      while (i < n && s[i] !== "E") type(depth + 1);
      if (s[i] === "E") i++;
      return `fn(_) -> ${type(depth + 1)}`;
