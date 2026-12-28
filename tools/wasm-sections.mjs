#!/usr/bin/env node
// Wasm section and function-name parser for the size gate. Adapted from the 07/12
// size audit (`tmp/wasm-size.mjs`): section sizes, code function body sizes, and
// demangled function names. Node built-ins only.
import { gzipSync } from "node:zlib";

const SECTION = ["custom", "type", "import", "function", "table", "memory",
  "global", "export", "start", "element", "code", "data", "data_count", "tag"];

class Reader {
  constructor(b, s = 0, e = b.length) { this.b = b; this.p = s; this.e = Math.min(e, b.length); }
  eof() { return this.p >= this.e; }
  u8() {
    if (this.p >= this.e) throw new Error("truncated wasm: read past end");
    return this.b[this.p++];
  }
  uleb() {
    let r = 0, s = 0, x, count = 0;
    do {
      if (this.p >= this.e) throw new Error("truncated wasm: read past end");
      if (++count > 10) throw new Error("truncated wasm: overlong uleb");
      x = this.b[this.p++]; r |= (x & 0x7f) << s; s += 7;
    } while (x & 0x80);
    return r >>> 0;
  }
  str() {
    const n = this.uleb();
    if (this.p + n > this.e) throw new Error("truncated wasm: string overruns end");
    const s = Buffer.from(this.b.subarray(this.p, this.p + n)).toString("utf8");
    this.p += n;
    return s;
  }
}

const CORE_HEADER = Buffer.from("0061736d01000000", "hex");
const UTF8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

// Keep the size report's reader unchanged. Attribution needs bounded reads and
// exact bytes, including the original section size encodings.
class StrictReader extends Reader {
  uleb() {
    const start = this.p;
    let value = 0;
    for (let shift = 0; shift < 28; shift += 7) {
      const byte = this.u8();
      value += (byte & 0x7f) * 2 ** shift;
      if (byte < 0x80) return value;
    }
    const last = this.u8();
    if (last > 0x0f) throw new Error(`invalid wasm u32 at offset ${start}`);
    return value + last * 2 ** 28;
  }

  chunk(size) {
    const start = this.p;
    if (size > this.e - start) throw new Error(`wasm field overruns end at offset ${start}`);
    this.p += size;
    return new StrictReader(this.b, start, this.p);
  }

  str() {
    const { p, e } = this.chunk(this.uleb());
    try {
      return UTF8.decode(this.b.subarray(p, e));
    } catch (error) {
      throw new Error(`invalid UTF-8 in wasm string at offset ${p}`, { cause: error });
    }
  }
}

/** Reads core section framing and custom names. Returned byte ranges refer to the input. */
export function readCoreSections(bytes) {
  if (!(bytes instanceof Uint8Array)) throw new TypeError("wasm input must be a Uint8Array");
  const buf = Buffer.from(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  const header = buf.subarray(0, 8);
  if (!header.equals(CORE_HEADER)) throw new Error("expected a version 1 wasm core header at offset 0");
  const reader = new StrictReader(buf, 8);
  const sections = [];
  while (!reader.eof()) {
    const offset = reader.p;
    const id = reader.u8();
    try {
      const body = reader.chunk(reader.uleb());
      const customName = id === 0 ? body.str() : undefined;
      sections.push({ id, offset, customName, payloadOffset: body.p, end: body.e,
        bytes: buf.subarray(offset, body.e) });
    } catch (error) {
      throw new Error(`section ID ${id} at offset ${offset}: ${error.message}`, { cause: error });
    }
  }
  return { header, sections };
}

/** Reads the function names in the twin's single name section and subsection 1. */
export function readFunctionNames(bytes, sections) {
  const names = sections.filter(({ customName }) => customName === "name");
  if (names.length !== 1) throw new Error("expected exactly one name custom section in the twin");
  const { payloadOffset, end } = names[0];
  const reader = new StrictReader(bytes, payloadOffset, end);
  const entries = new Map();
  let found = false;
  while (!reader.eof()) {
    const id = reader.u8();
    const body = reader.chunk(reader.uleb());
    if (id !== 1) continue;
    if (found) throw new Error("duplicate function name subsection 1");
    found = true;
    const count = body.uleb();
    for (let i = 0; i < count; i++) {
      const index = body.uleb();
      if (entries.has(index)) throw new Error(`duplicate function name index ${index}`);
      entries.set(index, body.str());
    }
    if (!body.eof()) throw new Error(`trailing bytes in function name subsection at offset ${body.p}`);
  }
  if (!found) throw new Error("missing function name subsection 1");
  return entries;
}

/** Reads the function vector length after the core has been validated. */
export function definedFunctionCount(bytes, sections) {
  const section = sections.find(({ id }) => id === 3);
  return section ? new StrictReader(bytes, section.payloadOffset, section.end).uleb() : 0;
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

// Rust v0 base-62 digit: 0-9 are 0-9, a-z are 10-35, A-Z are 36-61; -1 is not
// a digit. The uppercase range is the one an ASCII-fold shortcut gets wrong.
export function base62Digit(c) {
  if (c >= "0" && c <= "9") return c.charCodeAt(0) - 48;
  if (c >= "a" && c <= "z") return c.charCodeAt(0) - 97 + 10;
  if (c >= "A" && c <= "Z") return c.charCodeAt(0) - 65 + 36;
  return -1;
}

// Rust v0 (`_R...`) demangle: extracts the path for classification and grouping.
function demangleV0(s) {
  if (!s.startsWith("_R")) return null;
  let i = 2;
  const n = s.length;
  // A bare `_` is 0; otherwise the base-62 number ended by `_` is n+1, which
  // makes `0_` the shortest one-character number and keeps the offset 0 off
  // the wire. Uppercase digits carry 36-61: `BA_` is 37*62+36+1.
  const base62 = () => {
    if (s[i] === "_") { i++; return 0; }
    let v = 0, d = 0;
    while (i < n && s[i] !== "_" && (d = base62Digit(s[i])) >= 0) { v = v * 62 + d; i++; }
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
  // A plain decimal constant (a value ended by `_`) is erased, as before; one
  // carrying a letter digit is shown as an unread tag, where the descent depth
  // instead of the rustc depth check catches deep inputs.
  const constant = () => {
    const from = i;
    base62();
    const num = s.slice(from, i);
    return /^[0-9]*_$/.test(num) ? "_" : `?(${num})`;
  };
  function path(depth = 0) {
    if (depth > 40) throw new Error("demangle: path too deep");
    if (i >= n) return "?";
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
        else if (s[i] === "L") { i++; args.push(constant()); }
        else args.push(type(depth + 1));
      }
      if (s[i] === "E") i++;
      return `${base}<${args.join(", ")}>`;
    }
    if (tag === "B") return backref(() => path(depth + 1));
    return `?(${tag})`;
  }
  function cnst(depth = 0) {
    if (depth > 40) throw new Error("demangle: constant too deep");
    if (i >= n) return "_";
    const tag = s[i++];
    if (tag === "B") return backref(() => cnst(depth + 1));
    // A constant literal is read through the same range as everywhere else.
    if (tag === "L") return constant();
    if (tag === "p" || BASIC[tag]) { while (i < n && s[i] !== "_") i++; if (s[i] === "_") i++; return "_"; }
    return "_";
  }
  function type(depth = 0) {
    if (depth > 40) throw new Error("demangle: type too deep");
    if (i >= n) return "?";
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
    }
    if (tag === "D") {
      if (s[i] === "G") { i++; base62(); }
      const traits = [];
      while (i < n && s[i] !== "E") {
        traits.push(path(depth + 1));
        while (i < n && s[i] === "p") { i++; ident(); type(depth + 1); }
      }
      if (s[i] === "E") i++;
      if (s[i] === "L") { i++; base62(); }
      return `dyn ${traits.join(" + ")}`;
    }
    return "?";
  }
  try { return path(0); } catch { return s; }
}

export function demangle(name) {
  if (!name) return "";
  if (name.startsWith("_R")) return demangleV0(name) ?? name;
  return demangleLegacy(name) ?? name;
}

// Grouping key for R1: generic arguments removed (one entry per monomorphized
// instance maps to its generic). A bracket list is a generic argument list when
// it directly follows a path segment (with or without `::` written out) and is
// dropped; the `::` a turbofish wrote out goes with it, so `f::<T>` and the
// legacy `f<T>` produce one key. It is kept only as a qualified-self heading of
// a path: `<T as Trait>::` and `<Type>::` at the start of the name, where the
// bracket replaces the first segment, or right after the impl's module in the
// rustc `<a::Impl>::m` / `<a::<impl ...>>` forms. A kept bracket is stripped
// recursively, so every monomorphized impl method groups under its generic
// impl. An inherent-impl heading (`<impl ...>`) carries the module that owns
// the impl, so `a::Impl::m` and `b::Impl::m` stay distinct. Every scan here is
// linear (one depth counter and plain index checks): a generic tuple nests as
// deep as the source allows and no regex may backtrack over it.
const IMPL_HEADING = "impl ";
const stripGenerics = (s) => {
  let out = "", i = 0;
  while (i < s.length) {
    if (s[i] !== "<") { out += s[i++]; continue; }
    let depth = 0, j = i;
    for (; j < s.length; j++) {
      if (s[j] === "<") depth++;
      else if (s[j] === ">" && s[j - 1] !== "-") { depth--; if (depth === 0) break; }
    }
    const inner = s.slice(i + 1, j);
    // s[j] is the matching ">" when the list is closed; an unclosed list runs
    // to the end of the name and is treated the same way.
    const closed = j < s.length;
    // A bracket is a qualified-self heading when it opens the name; after
    // `mod::` it keeps only an inherent impl, whose `<impl ...>` carries the
    // module path; any other bracketed heading drops, as before.
    const impl = inner.startsWith(IMPL_HEADING);
    const keep = closed && s.startsWith(">::", j) && (out === "" || (impl && out.endsWith("::")));
    if (!keep) {
      // A dropped argument list takes the `::` of a turbofish with it, so
      // `crate::f::<u8>` and `crate::f<u8>` both key as `crate::f`. An impl
      // heading after its module is kept, `::` included.
      if (closed && !impl && out.endsWith("::")) out = out.slice(0, -2);
      i = closed ? j + 1 : s.length;
      continue;
    }
    // `<impl a::Impl<u8>>` groups as `<impl a::Impl>`: the heading keeps the
    // module path, only its generic arguments go.
    out += impl ? `<impl ${stripGenerics(inner.slice(IMPL_HEADING.length))}>` : `<${stripGenerics(inner)}>`;
    i = j + 1;
  }
  return out;
};
export function genericKey(name) {
  const h = name.replace(/::h[0-9a-f]{16}$/, "");
  return stripGenerics(h);
}

export function parseWasm(buf) {
  if (buf.length < 8 || buf[0] !== 0x00 || buf[1] !== 0x61 || buf[2] !== 0x73 || buf[3] !== 0x6d) {
    throw new Error("not a wasm binary");
  }
  const r = new Reader(buf, 8, buf.length);
  const sections = [];
  const funcNames = new Map();
  const exportNames = new Map();
  const functions = [];
  let numFuncImports = 0;
  while (!r.eof()) {
    const start = r.p;
    const id = r.u8();
    const size = r.uleb();
    const body = r.p;
    const end = body + size;
    if (end > buf.length) throw new Error("truncated wasm: section overruns buffer");
    if (id === 0) {
      const c = new Reader(buf, body, end);
      if (c.str() === "name") {
        while (!c.eof()) {
          const sub = c.u8();
          const subSize = c.uleb();
          const subEnd = c.p + subSize;
          if (sub === 1) {
            const count = c.uleb();
            for (let k = 0; k < count; k++) funcNames.set(c.uleb(), c.str());
          } else c.p = subEnd;
        }
      }
    } else if (id === 2) {
      const c = new Reader(buf, body, end);
      const count = c.uleb();
      for (let k = 0; k < count; k++) {
        c.str(); c.str();
        const kind = c.u8();
        if (kind === 0) { numFuncImports++; c.uleb(); }
        else if (kind === 1) { c.u8(); const f = c.uleb(); c.uleb(); if (f & 1) c.uleb(); }
        else if (kind === 2) { const f = c.uleb(); c.uleb(); if (f & 1) c.uleb(); }
        else if (kind === 3) { c.u8(); c.u8(); }
        else if (kind === 4) { c.u8(); c.uleb(); }
      }
    } else if (id === 7) {
      const c = new Reader(buf, body, end);
      const count = c.uleb();
      for (let k = 0; k < count; k++) {
        const name = c.str();
        if (c.u8() === 0) {
          const idx = c.uleb();
          exportNames.set(idx, exportNames.has(idx) ? `${exportNames.get(idx)}, ${name}` : name);
        } else c.uleb();
      }
    } else if (id === 10) {
      const d = new Reader(buf, body, end);
      const count = d.uleb();
      for (let k = 0; k < count; k++) {
        const entry = d.p;
        const entrySize = d.uleb();
        const codeStart = d.p;
        d.p = codeStart + entrySize;
        functions.push({ index: numFuncImports + k, entry, entrySize, bodyStart: codeStart, bodyEnd: codeStart + entrySize, bodySize: entrySize });
      }
    }
    sections.push({ id, name: SECTION[id] ?? `id_${id}`, size, total: end - start });
    r.p = end;
  }
  for (const f of functions) {
    const raw = funcNames.get(f.index) ?? null;
    f.rawName = raw;
    f.name = raw ? demangle(raw) : (exportNames.get(f.index) ? `[export] ${exportNames.get(f.index)}` : `func_${f.index}`);
  }
  return { fileSize: buf.length, gzip9: gzipSync(buf, { level: 9 }).length, sections, functions, hasNameSection: funcNames.size > 0 };
}
