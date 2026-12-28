// Removes dead panic text from a linked core, from exact relocations only (Node built-ins only).
//
// The kernel is no_std and its panic handler ignores PanicInfo, so a panic is observable only as an
// "unreachable" trap. Messages and core::panic::Location records are dead once the diverging core/alloc
// panic helpers trap at entry. Input: a core linked with "--emit-relocs" (sections linking, reloc.CODE and
// reloc.DATA). Nothing here looks at the shape or the text of the data.
//
// Contract: a data byte is zeroed only if no use that the linked module makes visible can reach it. The visible
// uses are the relocations, the i32 constants and memory offsets, the global initializers and, in the final
// module, every 4-byte window of the data. Rules 1 to 5 run on the linked module, before Binaryen drops the
// relocations; the audit described after them runs on the final module.
// This is not a proof about every address that code can compute. It assumes what Rust and LLVM require of a
// valid pointer: a read of a data symbol uses an address derived from that symbol, not a walk out of a neighbour
// or a number that never held the address. An address computed at run time from such numbers (an integer in
// linear memory plus a constant, a host argument, an i64 constant) is seen by neither barrier. Excluding it would
// take a value analysis of every load, memory contents included. A mutable global hides an address from constant
// folding in the same way, so every one but __stack_pointer is refused; rustc keeps "static mut" in memory.
//  1. Helpers. A function is stubbed only if every symbol naming it matches HELPER_RE and its body cannot
//     return: no result, no return, no branch to the function label, last instruction unreachable.
//  2. Dead operand. A stub never reads its parameters. The expressions right before a direct call to a stub
//     are its last operands as long as each one is a postfix tree of constants, local.get, global.get and
//     i32 arithmetic that cannot trap (wasip2 code is position independent, so an address is written
//     "__memory_base + const"). A local whose every read is in such an operand is dead too, so a tree
//     stored straight into it is dead, and so is that parameter of its own function: this carries the
//     proof through #[track_caller] wrappers that only forward their Location. An address used in any
//     other way is live, loads and local.tee included. (Wasm locals and operands have no aliases.)
//  3. Roots. Exports, the start and init functions, every table entry, every address that has no
//     relocation (global initializers, so the whole GOT, and plain constants) and every data symbol that no
//     relocation targets.
//  4. Reachability. A live function keeps its callees and the whole symbol behind each of its live
//     relocations. Live bytes keep the target of every reloc.DATA entry they hold.
//  5. A symbol that shares a byte with a live symbol is live (a string that the linker or LLVM merged into
//     another one stays whole). Zeroed bytes = bytes of the symbols that are still not live.
// Binaryen then drops the dead operands. As a second barrier, any address of the zeroed set that still
// appears as an i32 constant, a memory offset, a global initializer or a data word at any byte offset in the
// final module becomes a root and the step runs again, so the shipped module holds no address of a zeroed byte
// in these forms. A hit does not mean that rules 1 to 5 were wrong: Binaryen folds "&table + 112 + index", with a
// negative index, into the address just past a live table, which is where a dead symbol can start.
// Every missing, malformed, stale or unsupported input throws: there is no fallback.
import { demangle } from "./wasm-sections.mjs";

// Anchored on the demangled path: a kernel symbol starts with its crate name or with "<", never with core::
// or alloc::. Rule 1 also requires proof that each match diverges.
export const HELPER_RE = new RegExp("^(?:core::panicking::.+|(?:" + [
  "core::str::slice_error_fail(?:_rt)?",
  "core::slice::index::slice_\\w*fail",
  "core::slice::copy_from_slice_impl::len_mismatch_fail",
  "core::slice::sort::shared::smallsort::panic_on_ord_violation",
  "core::num::imp::int_log10::panic_for_nonpositive_argument",
  "core::option::(?:expect|unwrap)_failed",
  "core::result::unwrap_failed",
  "core::cell::panic_already_(?:mutably_)?borrowed",
  "alloc::raw_vec::(?:capacity_overflow|handle_error)",
  "alloc::alloc::handle_alloc_error",
].join("|") + ")$)");

// Passes to run on the stubbed module before the usual ones: every call site loses its operands. wasm-opt applies
// its options in order, so this inlining runs before the "--no-inline=*" of tools/components.json takes effect.
// Only the size caps of 1 keep it to the stubs and away from the cold arms that must stay outlined.
export const ABORT_PASSES = ["--inlining", "-aimfs", "1", "-fimfs", "1", "-ocimfs", "1", "--vacuum", "--dce"];

const fail = (msg) => { throw new Error("strip-panic-relocs: " + msg); };
const STUB = Buffer.from([0x03, 0x00, 0x00, 0x0b]); // size 3, no local, unreachable, end
// Address symbols that lld synthesizes; they do not designate a data object. Another absolute symbol (such as
// the bounds of a section) could be a way to walk the data that no relocation shows, so it is refused.
const LAYOUT_SYMBOLS = new Set(["__heap_base", "__heap_end", "__data_end", "__stack_low", "__stack_high", "__memory_base", "__table_base"]);

class Reader {
  constructor(b, p, e) { this.b = b; this.p = p; this.e = e; if (e > b.length || p > e) fail("truncated module"); }
  u8() { if (this.p >= this.e) fail("read past the end of a section"); return this.b[this.p++]; }
  uleb() {
    let r = 0;
    for (let k = 0; ; k++) {
      const x = this.u8();
      if (k === 4 && x > 0x0f) fail("invalid u32 immediate");
      r += (x & 0x7f) * 2 ** (7 * k);
      if (x < 0x80) return r;
    }
  }
  sleb(max = 5) {
    let r = 0n;
    for (let k = 0; k < max; k++) {
      const x = this.u8();
      if (k === 4 && max === 5 && x > 7 && x < 0x78) fail("invalid i32 immediate");
      r |= BigInt(x & 0x7f) << BigInt(7 * k);
      if (x < 0x80) return Number(BigInt.asIntN(7 * (k + 1), r));
    }
    return fail("overlong integer");
  }
  skip(n) { if (this.p + n > this.e) fail("read past the end of a section"); this.p += n; }
  str() { const n = this.uleb(), at = this.p; this.skip(n); return this.b.toString("utf8", at, at + n); }
  done(what) { if (this.p !== this.e) fail(what + " has trailing or missing bytes"); }
}

const uleb = (n) => { const o = []; do { const x = n % 128; n = Math.floor(n / 128); o.push(n ? x | 0x80 : x); } while (n); return Buffer.from(o); };

const direct = (op) => op === 0x10 || op === 0x12;
const indirect = (op) => op === 0x11 || op === 0x13;

/** Indirect calls retain both immediate positions for relocation checks. */
function decode(b, start, end) {
  const r = new Reader(b, start, end);
  for (let n = r.uleb(); n > 0; n--) { r.uleb(); r.u8(); }
  const out = [];
  while (r.p < end) {
    const at = r.p, op = r.u8();
    let imm = r.p, v = 0;
    if (op === 0x02 || op === 0x03 || op === 0x04) v = r.sleb();
    else if (op === 0x0c || op === 0x0d || direct(op) || (op >= 0x20 && op <= 0x26) || op === 0xd2) v = r.uleb();
    else if (op === 0x0e) { v = []; for (let n = r.uleb(); n >= 0; n--) v.push(r.uleb()); }
    else if (indirect(op)) v = { type: r.uleb(), tableAt: r.p, table: r.uleb() };
    else if (op === 0x1c) for (let n = r.uleb(); n > 0; n--) r.u8();
    else if (op >= 0x28 && op <= 0x3e) { if (r.uleb() > 4) fail("unsupported memory argument"); imm = r.p; v = r.uleb(); }
    else if (op === 0x3f || op === 0x40 || op === 0xd0) r.u8();
    else if (op === 0x41) v = r.sleb() >>> 0;
    else if (op === 0x42) r.sleb(10);
    else if (op === 0x43) r.skip(4);
    else if (op === 0x44) r.skip(8);
    else if (op === 0xfc) {
      const sub = r.uleb();
      if (sub === 10) { r.u8(); r.u8(); } else if (sub === 11) r.u8();
      else if (sub > 7) fail("unsupported opcode 0xfc " + sub);
    } else if (!(op <= 0x01 || op === 0x05 || op === 0x0b || op === 0x0f || op === 0x1a || op === 0x1b || (op >= 0x45 && op <= 0xc4) || op === 0xd1)) {
      fail("unsupported opcode 0x" + op.toString(16));
    }
    out.push({ op, at, imm, end: r.p, v });
  }
  if (r.p !== end || out.at(-1)?.op !== 0x0b) fail("malformed function body");
  return out;
}

/** True when the body can leave only by a trap (or never). */
function diverges(code) {
  let depth = 0;
  for (const { op, v } of code) {
    // Either tail call can return to our caller, even with unreachable after it.
    if (op === 0x0f || op === 0x12 || op === 0x13) return false;
    if (op === 0x02 || op === 0x03 || op === 0x04) depth++;
    else if (op === 0x0b) depth--;
    else if ((op === 0x0c || op === 0x0d) && v >= depth) return false;
    else if (op === 0x0e && v.some((l) => l >= depth)) return false;
  }
  return depth === -1 && code.at(-2)?.op === 0x00;
}

function constExpr(r, roots) {
  const op = r.u8();
  if (op === 0x41) {
    // Evaluate wasm32 addresses without wrapping, including intermediate results.
    const stack = [r.sleb() >>> 0];
    for (;;) {
      const next = r.u8();
      if (next === 0x0b) {
        if (stack.length !== 1) fail("malformed constant expression");
        return stack[0];
      }
      if (next === 0x41) { stack.push(r.sleb() >>> 0); continue; }
      if (next < 0x6a || next > 0x6c) fail("unsupported constant expression");
      if (stack.length < 2) fail("malformed constant expression");
      const b = stack.pop(), a = stack.pop();
      const value = next === 0x6a ? a + b : next === 0x6b ? a - b : a * b;
      if (value < 0 || value > 0xffffffff) fail("constant expression address overflow");
      stack.push(value);
    }
  }
  if (op === 0x42) r.sleb(10);
  else if (op === 0x43) r.skip(4);
  else if (op === 0x44) r.skip(8);
  else if (op === 0xd2) roots.add(r.uleb());
  else if (op === 0xd0) r.u8();
  else fail("unsupported constant expression");
  if (r.u8() !== 0x0b) fail("unsupported constant expression");
  return null;
}

function parse(buf) {
  if (buf.length < 8 || buf.readUInt32LE(0) !== 0x6d736100 || buf.readUInt32LE(4) !== 1) fail("not a core module");
  const m = { buf, sections: [], params: [], results: [], imports: 0, typeOf: [], globals: [], mutable: [], roots: new Set(), bodies: [], data: [], custom: new Map() };
  const top = new Reader(buf, 8, buf.length);
  while (top.p < top.e) {
    const start = top.p, id = top.u8(), size = top.uleb(), at = top.p;
    top.skip(size);
    const r = new Reader(buf, at, at + size), s = { id, start, at, end: at + size, name: null };
    m.sections.push(s);
    const each = (f) => { for (let n = r.uleb(), i = 0; i < n; i++) f(i); r.done("section " + id); };
    if (id === 0) {
      s.name = r.str();
      s.payload = r.p;
      if (m.custom.has(s.name) && /^(linking|reloc\.)/.test(s.name)) fail("duplicate section " + s.name);
      m.custom.set(s.name, s);
    } else if (id === 1) each(() => {
      if (r.u8() !== 0x60) fail("unsupported type");
      const n = r.uleb(); r.skip(n); m.params.push(n);
      const k = r.uleb(); r.skip(k); m.results.push(k);
    });
    else if (id === 2) each(() => {
      r.str(); r.str();
      if (r.u8() !== 0) fail("only function imports are supported");
      m.typeOf.push(r.uleb()); m.imports++;
    });
    else if (id === 3) each(() => m.typeOf.push(r.uleb()));
    else if (id === 6) each((i) => { r.u8(); if (r.u8() !== 0) m.mutable.push(i); m.globals.push(constExpr(r, m.roots)); });
    else if (id === 7) each(() => { r.str(); const kind = r.u8(), i = r.uleb(); if (kind === 0) m.roots.add(i); });
    else if (id === 8) { m.roots.add(r.uleb()); r.done("start section"); }
    else if (id === 9) each(() => {
      const flags = r.uleb();
      if (flags !== 0 && flags !== 2) fail("unsupported element segment");
      if (flags === 2) r.uleb();
      if (constExpr(r, m.roots) === null) fail("element segment without a constant address");
      if (flags === 2 && r.u8() !== 0) fail("unsupported element segment");
      for (let n = r.uleb(); n > 0; n--) m.roots.add(r.uleb());
    });
    else if (id === 10) each(() => { const from = r.p, n = r.uleb(), at = r.p; r.skip(n); m.bodies.push({ from, at, end: r.p }); });
    else if (id === 11) each(() => {
      if (r.uleb() !== 0) fail("unsupported data segment");
      const va = constExpr(r, m.roots);
      if (va === null) fail("data segment without a constant address");
      const n = r.uleb(), at = r.p;
      if (va + n > 2 ** 32) fail("data segment address overflow");
      r.skip(n); m.data.push({ va, at, size: n });
    });
    else if (id !== 4 && id !== 5 && id !== 12) fail("unsupported section " + id);
  }
  if (m.bodies.length + m.imports !== m.typeOf.length) fail("function and code sections disagree");
  if (m.data.some((s, i) => i > 0 && s.va < m.data[i - 1].va + m.data[i - 1].size)) fail("overlapping data segments");
  return m;
}

function parseLinking(m) {
  const s = m.custom.get("linking") ?? fail("no linking section; link with --emit-relocs");
  const r = new Reader(m.buf, s.payload, s.end);
  if (r.uleb() !== 2) fail("unsupported linking version");
  let symbols = null;
  while (r.p < r.e) {
    const kind = r.u8(), size = r.uleb(), sub = new Reader(m.buf, r.p, r.p + size);
    r.skip(size);
    if (kind === 6) for (let n = sub.uleb(); n > 0; n--) { sub.uleb(); (m.initSymbols ??= []).push(sub.uleb()); }
    if (kind !== 8) continue;
    if (symbols) fail("duplicate symbol table");
    symbols = [];
    for (let n = sub.uleb(); n > 0; n--) {
      const y = { kind: sub.u8(), flags: sub.uleb(), name: null };
      const undef = (y.flags & 0x10) !== 0;
      if (y.kind === 1) {
        y.name = sub.str();
        if (!undef) {
          const seg = sub.uleb(), off = sub.uleb();
          y.size = sub.uleb();
          if (LAYOUT_SYMBOLS.has(y.name)) y.layout = true;
          else if (y.flags & 0x200) fail("unsupported absolute symbol " + y.name);
          else {
            const d = m.data[seg];
            if (!d || off + y.size > d.size) fail("data symbol " + y.name + " is outside its segment");
            y.va = d.va + off;
          }
        }
      } else if (y.kind === 0 || y.kind === 2 || y.kind === 4 || y.kind === 5) {
        y.index = sub.uleb();
        if (!undef || y.flags & 0x40) y.name = sub.str();
        if (y.kind === 0 && y.index >= m.typeOf.length) fail("function symbol out of range");
      } else if (y.kind === 3) y.index = sub.uleb();
      else fail("unknown symbol kind " + y.kind);
      symbols.push(y);
    }
    sub.done("symbol table");
  }
  for (const i of m.initSymbols ?? []) if (symbols?.[i]?.kind !== 0) fail("bad init function");
  return symbols ?? fail("no symbol table");
}

// Relocation types and the symbol kinds they accept (0 function, 1 data, 2 global, 5 table): 0 function
// index, 1 and 12 table index (sleb), 2 table index (i32), 3 address (leb), 4 and 11 address (sleb),
// 5 address (i32), 6 type index, 7 global index (a GOT entry for a function or data symbol), 20 table number.
const ALLOWED = {
  "reloc.CODE": { 0: [0], 1: [0], 3: [1], 4: [1], 6: [], 7: [0, 1, 2], 11: [1], 12: [0], 20: [5] },
  "reloc.DATA": { 2: [0], 5: [1] },
};
const isAddress = (type) => type === 3 || type === 4 || type === 5 || type === 11;
function parseRelocs(m, symbols, name, id) {
  const s = m.custom.get(name) ?? fail("no " + name + " section; link with --emit-relocs");
  const r = new Reader(m.buf, s.payload, s.end), target = m.sections[r.uleb()], out = [];
  if (target?.id !== id) fail(name + " does not target its section");
  for (let n = r.uleb(), last = -1; n > 0; n--) {
    const type = r.u8(), at = target.at + r.uleb(), index = r.uleb();
    if (!(type in ALLOWED[name])) fail(name + " has unsupported relocation type " + type);
    const address = isAddress(type), addend = address ? r.sleb() : 0;
    if (at <= last) fail(name + " is not sorted");
    last = at;
    if (type === 6) { out.push({ type, at, index }); continue; }
    const sym = symbols[index];
    if (!ALLOWED[name][type].includes(sym?.kind)) fail(name + " relocation type " + type + " refers to symbol kind " + sym?.kind);
    if (address) {
      const v = new Reader(m.buf, at, target.end);
      const got = type === 5 ? (v.skip(4), m.buf.readUInt32LE(at)) : type === 3 ? v.uleb() : v.sleb() >>> 0;
      if (sym.layout) {
        // A layout symbol names no data object, so nothing would keep the bytes that such an address designates.
        if (m.data.some((s) => got >= s.va && got < s.va + s.size)) fail("layout symbol " + sym.name + " is used as a data address");
        out.push({ type, at, sym });
        continue;
      }
      if (sym.va === undefined) fail("undefined data symbol " + sym.name);
      // The linked value must match: this rejects stale sections and wrong symbol addresses.
      // (A type 11 value is relative to __memory_base, which is 0 here or this check fails.)
      if (got !== (sym.va + addend) >>> 0) fail(name + " is stale: " + sym.name + " is not the linked address");
      sym.referenced = true;
    }
    if (type === 0 && new Reader(m.buf, at, target.end).uleb() !== sym.index) fail(name + " is stale: wrong function index");
    out.push({ type, at, sym });
  }
  r.done(name);
  return out;
}

/** Rule 2 for one body: the instructions whose value can only reach an unread parameter, and the parameters
 * that are themselves unread. unread(f) lists, per parameter of a callee, whether it is known unread. */
function deadOperands(code, params, unread) {
  const push = (op) => op === 0x20 || op === 0x23 || (op >= 0x41 && op <= 0x44);
  const binary = (op) => (op >= 0x46 && op <= 0x4f) || (op >= 0x6a && op <= 0x6c) || (op >= 0x71 && op <= 0x78);
  /** First instruction of the pure tree that ends at i, or -1. */
  const tree = (i) => {
    let need = 1;
    for (; i >= 0; i--) {
      const { op } = code[i];
      if (push(op)) need--; else if (binary(op)) need++; else if (op !== 0x45) return -1;
      if (need === 0) return i;
    }
    return -1;
  };
  const dead = new Set(), reads = new Map(), sets = new Map();
  /** Marks the tree that ends at i; returns the index before it, or -1 when there is no pure tree. */
  const kill = (i) => {
    const from = tree(i);
    for (let j = from; from >= 0 && j <= i; j++) {
      if (dead.has(j)) continue;
      dead.add(j);
      if (code[j].op !== 0x20) continue;
      const l = code[j].v, left = reads.get(l) - 1;
      reads.set(l, left);
      if (left === 0) for (const k of sets.get(l) ?? []) kill(k - 1);
    }
    return from - 1;
  };
  code.forEach(({ op, v }, i) => {
    if (op === 0x20) reads.set(v, (reads.get(v) ?? 0) + 1);
    if (op === 0x21 && i > 0) sets.set(v, [...(sets.get(v) ?? []), i]);
  });
  code.forEach(({ op, v }, i) => {
    if (!direct(op)) return;
    const args = unread(v);
    for (let n = args.length - 1, j = i - 1; n >= 0 && j >= 0; n--) j = args[n] ? kill(j) : tree(j) - 1;
  });
  return { dead, unread: Array.from({ length: params }, (_, l) => !reads.get(l)) };
}

/** Rule 2 for the module. Starts from "every parameter is read" except in stubs, and only adds proven facts. */
function deadUses(m, code, stubs) {
  const arity = (i) => m.params[m.typeOf[i]], none = [];
  const facts = new Map([...stubs.keys()].map((i) => [i, Array(arity(i)).fill(true)]));
  const callers = new Map();
  code.forEach((ins, k) => { for (const { op, v } of ins) if (direct(op)) callers.set(v, (callers.get(v) ?? new Set()).add(k)); });
  const out = [], queue = new Set(code.keys());
  for (const k of queue) {
    queue.delete(k);
    const i = k + m.imports, r = deadOperands(code[k], arity(i), (f) => facts.get(f) ?? none);
    out[k] = r.dead;
    if (stubs.has(i) || String(r.unread) === String(facts.get(i) ?? r.unread.map(() => false))) continue;
    facts.set(i, r.unread);
    for (const c of callers.get(i) ?? []) queue.add(c);
  }
  return out;
}

/** Proves which bytes are dead. extraRoots holds addresses to keep whatever the relocations say. */
export function analyze(buf, { extraRoots = [] } = {}) {
  const m = parse(buf), symbols = parseLinking(m);
  const codeRelocs = parseRelocs(m, symbols, "reloc.CODE", 10), dataRelocs = parseRelocs(m, symbols, "reloc.DATA", 11);
  // See the contract: an address computed from a mutable global is invisible to the rules and to the audit.
  for (const i of m.mutable) if (!symbols.some((y) => y.kind === 2 && y.index === i && y.name === "__stack_pointer")) fail("unsupported mutable global " + i);
  const names = new Map();
  for (const y of symbols) if (y.kind === 0 && y.name) names.set(y.index, [...(names.get(y.index) ?? []), demangle(y.name)]);

  // Rule 1.
  const code = m.bodies.map((f) => decode(buf, f.at, f.end));
  // Validate signatures, control stacks and indices even in unreachable bodies.
  if (!WebAssembly.validate(buf)) fail("invalid core module or index out of range");
  const stubs = new Map();
  for (const [index, all] of names) {
    if (index < m.imports || !all.every((n) => HELPER_RE.test(n))) continue;
    if (m.results[m.typeOf[index]] !== 0 || !diverges(code[index - m.imports])) fail("panic helper " + all[0] + " can return");
    stubs.set(index, all[0]);
  }
  const deadIn = deadUses(m, code, stubs);

  // Relocations of each function, split into live and dead uses (rule 2). An immediate that holds a data
  // address without a relocation is an address root (rule 3).
  const lo = m.data[0]?.va ?? 0, hi = m.data.length ? m.data.at(-1).va + m.data.at(-1).size : 0;
  const funcs = new Map();
  let next = 0;
  code.forEach((ins, k) => {
    const f = { calls: [], live: [], dead: [], bare: [] }, { at, end } = m.bodies[k];
    const dead = new Set([...deadIn[k]].map((i) => ins[i].imm)), sites = new Map();
    for (; next < codeRelocs.length && codeRelocs[next].at < end; next++) {
      if (codeRelocs[next].at < at) fail("reloc.CODE points outside a function body");
      sites.set(codeRelocs[next].at, codeRelocs[next]);
    }
    for (const { op, imm, v } of ins) {
      const rel = sites.get(imm);
      if (direct(op) || op === 0xd2) f.calls.push(v);
      if (direct(op) && rel?.type !== 0) {
        // lld emits bare calls in synthesized functions such as __wasm_call_ctors.
        // Keep this exception limited to ordinary calls, still following the linked index.
        if (rel || op !== 0x10 || !names.get(k + m.imports)?.[0]?.startsWith("__wasm_")) fail("call without a relocation");
      }
      // Every element is already a root. Neither indirect immediate names a function.
      if (indirect(op)) {
        const table = sites.get(v.tableAt);
        if (rel && rel.type !== 6) fail("wrong relocation on indirect call type");
        if (rel && rel.index !== v.type) fail("reloc.CODE is stale: wrong type index");
        if (table && (table.type !== 20 || table.sym.index !== v.table)) fail("wrong indirect call table index relocation");
        sites.delete(v.tableAt);
      } else if (rel?.type === 6 && (op < 2 || op > 4 || v !== rel.index)) {
        fail("reloc.CODE is stale: wrong block type index");
      }
      if (rel?.type === 20 && ((op !== 0x25 && op !== 0x26) || rel.sym.index !== v)) fail("wrong table index relocation");
      if (rel?.type === 0 && !direct(op) && op !== 0xd2) fail("misplaced function index relocation");
      if ((rel?.type === 1 || rel?.type === 12) && op !== 0x41) fail("misplaced table slot relocation");
      if (rel?.type === 7 && op !== 0x23 && op !== 0x24) fail("misplaced global index relocation");
      if (op === 0x41 || (op >= 0x28 && op <= 0x3e)) {
        if (rel && isAddress(rel.type)) (dead.has(imm) ? f.dead : f.live).push(rel.sym);
        else if (!rel && v >= lo && v < hi) f.bare.push(v);
      } else if (rel && isAddress(rel.type)) fail("address relocation on opcode 0x" + op.toString(16));
      if (rel?.type === 7 && rel.sym.kind === 1) f.live.push(rel.sym);
      sites.delete(imm);
    }
    if (sites.size) fail("reloc.CODE relocation is not on an immediate");
    funcs.set(k + m.imports, f);
  });
  if (next !== codeRelocs.length) fail("reloc.CODE points outside the code");

  // Byte marks over [lo, hi): reachability of rule 4, also used to classify the dead bytes.
  const objects = symbols.filter((y) => y.kind === 1 && y.va !== undefined && y.size > 0).sort((a, b) => a.va - b.va);
  const maxSize = objects.reduce((n, y) => Math.max(n, y.size), 0);
  const firstFrom = (list, key, v) => { let a = 0, b = list.length; while (a < b) { const c = (a + b) >> 1; if (list[c][key] < v) a = c + 1; else b = c; } return a; };
  const fields = dataRelocs.map((rel) => {
    const d = m.data.find((s) => rel.at >= s.at && rel.at + 4 <= s.at + s.size) ?? fail("reloc.DATA points outside a segment");
    return { va: d.va + rel.at - d.at, rel };
  });
  const flood = () => {
    const mark = new Uint8Array(hi - lo), seen = new Set(), queue = [];
    const symbol = (y) => { if (y.va !== undefined && !seen.has(y)) { seen.add(y); queue.push(y); } };
    const address = (v) => { for (let i = firstFrom(objects, "va", v - maxSize); i < objects.length && objects[i].va <= v; i++) if (v < objects[i].va + objects[i].size) symbol(objects[i]); };
    const run = () => {
      while (queue.length) {
        const y = queue.pop();
        mark.fill(1, y.va - lo, y.va + y.size - lo);
        for (let i = firstFrom(fields, "va", y.va - 3); i < fields.length && fields[i].va < y.va + y.size; i++) if (fields[i].rel.type === 5) symbol(fields[i].rel.sym);
      }
    };
    return { mark, seen, symbol, address, run };
  };

  // Rules 3 and 4.
  const live = flood(), reached = new Set(), stack = [...m.roots, ...(m.initSymbols ?? []).map((i) => symbols[i].index)];
  while (stack.length) {
    const i = stack.pop();
    if (reached.has(i)) continue;
    reached.add(i);
    if (stubs.has(i) || i < m.imports) continue;
    const f = funcs.get(i) ?? fail("function index out of range");
    stack.push(...f.calls);
    f.live.forEach(live.symbol);
    f.bare.forEach(live.address);
  }
  for (const v of m.globals) if (v !== null && v >= lo && v < hi) live.address(v);
  for (const v of extraRoots) live.address(v);
  for (const y of objects) if (!y.referenced) live.symbol(y);
  live.run();
  for (let n = -1; n !== live.seen.size;) {
    n = live.seen.size;
    for (const y of objects) if (!live.seen.has(y) && live.mark.subarray(y.va - lo, y.va + y.size - lo).includes(1)) live.symbol(y);
    live.run();
  }

  // Rule 5, with the origin of each dead byte.
  const fromCalls = flood(), fromHelpers = flood();
  for (const [i, f] of funcs) {
    if (stubs.has(i) || !reached.has(i)) [...f.live, ...f.dead].forEach(fromHelpers.symbol);
    else f.dead.forEach(fromCalls.symbol);
  }
  fromCalls.run();
  fromHelpers.run();
  const zero = new Uint8Array(hi - lo), bytes = { zeroed: 0, panicHelperOnly: 0, panicCallOnly: 0, both: 0, skippedLive: 0 };
  for (const y of objects) if (!live.seen.has(y)) zero.fill(1, y.va - lo, y.va + y.size - lo);
  for (let i = 0; i < zero.length; i++) {
    const c = fromCalls.mark[i], h = fromHelpers.mark[i];
    if (live.mark[i] && (c || h)) bytes.skippedLive++;
    if (!zero[i]) continue;
    if (live.mark[i] || (!c && !h)) fail("dead byte without a dead reference");
    bytes.zeroed++;
    bytes[c && h ? "both" : c ? "panicCallOnly" : "panicHelperOnly"]++;
  }
  const ranges = [];
  for (let i = 0; i < zero.length; i++) {
    if (!zero[i]) continue;
    const from = i;
    while (i < zero.length && zero[i]) i++;
    ranges.push([lo + from, lo + i]);
  }
  const skipped = objects.filter((y) => live.seen.has(y) && (fromCalls.seen.has(y) || fromHelpers.seen.has(y)));
  return { module: m, stubs, ranges, stats: { helpers: stubs.size, bytes, zeroedSymbols: objects.filter((y) => !live.seen.has(y)).length, skippedLiveSymbols: skipped.length } };
}

/** The module with stubbed helpers and without linker metadata; component-type sections are kept. */
export function stubHelpers({ module: m, stubs }) {
  const parts = [m.buf.subarray(0, 8)];
  for (const s of m.sections) {
    if (s.id === 0 && !s.name.startsWith("component-type:")) continue;
    if (s.id !== 10) { parts.push(m.buf.subarray(s.start, s.end)); continue; }
    const body = Buffer.concat([uleb(m.bodies.length), ...m.bodies.map((f, k) => (stubs.has(k + m.imports) ? STUB : m.buf.subarray(f.from, f.end)))]);
    parts.push(Buffer.from([10]), uleb(body.length), body);
  }
  return Buffer.concat(parts);
}

/** Addresses inside the ranges (sorted) that an i32 constant, a memory offset, a global or a data word still holds. */
export function survivingAddresses(buf, ranges) {
  const m = parse(buf), hits = new Set();
  const min = ranges[0]?.[0], max = ranges.at(-1)?.[1];
  const check = (v) => { if (v !== null && v >= min && v < max && ranges.some(([a, b]) => v >= a && v < b)) hits.add(v); };
  m.globals.forEach(check);
  // Every byte offset of the memory image: a pointer can be unaligned, and Binaryen trims the zero bytes at the
  // edges of a segment, so its first or last bytes can be missing from the segment.
  if (ranges.length && m.data.length) {
    const from = m.data[0].va - 3, image = Buffer.alloc(m.data.at(-1).va + m.data.at(-1).size + 3 - from);
    for (const s of m.data) buf.copy(image, s.va - from, s.at, s.at + s.size);
    for (let i = 0; i + 4 <= image.length; i++) check(image.readUInt32LE(i));
  }
  for (const f of m.bodies) for (const { op, v } of decode(buf, f.at, f.end)) if (op === 0x41 || (op >= 0x28 && op <= 0x3e)) check(v);
  if (!WebAssembly.validate(buf)) fail("invalid core module or index out of range");
  return [...hits].sort((a, b) => a - b);
}

export function zeroRanges(buf, ranges) {
  const m = parse(buf), out = Buffer.from(buf);
  for (const [a, b] of ranges) for (const s of m.data) {
    const from = Math.max(a, s.va), to = Math.min(b, s.va + s.size);
    if (from < to) out.fill(0, s.at + from - s.va, s.at + to - s.va);
  }
  return out;
}

/** Whole step. optimize runs Binaryen (ABORT_PASSES, then the usual passes) on a module and returns its output. */
export function stripPanicData(buf, optimize) {
  const extraRoots = [];
  for (;;) {
    const plan = analyze(buf, { extraRoots });
    const wasm = optimize(zeroRanges(stubHelpers(plan), plan.ranges));
    for (const s of parse(wasm).sections) if (s.id === 0 && !s.name.startsWith("component-type:")) fail("section " + s.name + " survived");
    const hits = survivingAddresses(wasm, plan.ranges);
    if (hits.length === 0) return { wasm, stats: { ...plan.stats, keptByAudit: extraRoots } };
    extraRoots.push(...hits);
  }
}
