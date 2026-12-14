// The reducer of spec 5.2 steps 3 to 7: the areas of the branch file, the cut of one area at the leaders
// that never ran, the retention set of a measured module, the stub, and the bounds of the closure rule
// with its pin list. A cut replaces everything from the first leader of a sequence that the map does not
// mark, up to the `end` or `else` that closes it, by one `unreachable`; that is type-correct because
// `unreachable` is stack-polymorphic, and it is sound within a sequence because no instruction of a
// sequence can be reached without the ones before it in that sequence. Functions outside the area are
// never touched. Node built-ins only.
import { parseWasm } from "../../../tools/wasm-sections.mjs";
import { exprStart, scanExpr } from "./wasm-body.mjs";
import { appended, bytes, concat, name, rebuild, s, sections, u, ulebAt } from "./wasm-write.mjs";

/** The demangled name of the kernel crate: an area prefix is relative to it. */
export const CRATE = "sentropic_bash_kernel::";
/** The exported table of the retention construct: one construct, identical in every measured module. */
export const RETENTION = "bc_retain";
/** The bounds of the closure rule (5.2 step 5): beyond either, the module is invalid. */
export const MAX_REPETITIONS = 3;
export const MAX_PINS = 16;

/**
 * The areas of 5.2, frozen in the branch file. The first matching row wins, so `A_prog` is read before
 * `A_new` and `A_new` before `A_old`: `fiber::sh2` is not part of the current interpreter.
 */
export const AREAS = [
  { name: "A_prog", prefixes: ["fiber::sh2::prog"] },
  { name: "A_new", prefixes: ["fiber::sh2"] },
  { name: "A_old", prefixes: ["fiber::"] },
  { name: "A_cmd", prefixes: ["cmd::"] },
  { name: "A_eng", prefixes: ["regex::", "glob::", "fs::", "format::", "num::"] },
  { name: "A_abi", prefixes: ["glue::", "bindings::", "wit_bindgen"] },
];

/**
 * The crate-relative path of a demangled name; a qualified method keeps the path of its type. A name
 * outside the crate (the allocator shims, `core::` and `alloc::`) has no relative path, so it belongs to
 * no area and stays in the retention set.
 */
export const relative = (name) => (name.includes(CRATE) ? name.slice(name.indexOf(CRATE) + CRATE.length) : "");

/** The area of a function, or `null` when it belongs to none (the functions of `core::`, `alloc::`). */
export const areaOf = (name) => {
  const path = relative(name);
  return AREAS.find((a) => a.prefixes.some((p) => path.startsWith(p)))?.name ?? null;
};

/** The retention set `R` of 5.2 step 4: the functions of `K0` outside `A_old` and `A_new`, sorted. */
export const retention = (functions) =>
  functions.filter((f) => !["A_old", "A_new"].includes(areaOf(f.name))).map((f) => f.index).sort((a, b) => a - b);

/**
 * The sequences of one body, outer first: `{ leaders, close, depth }`. A sequence holds the leaders at
 * its own level, so a nested construct never contributes one, and `close` is the offset of the `end` or
 * `else` that ends it. A leader that sits on the closing token belongs to the arm it empties: an empty
 * body gives an empty range, never a cut.
 */
function sequences(from, tokens, leaders) {
  const events = [
    ...leaders.map((l) => ({ offset: l.offset, ordinal: l.ordinal })),
    ...tokens.map((t) => ({ offset: t.offset, kind: t.kind })),
  ].sort((a, b) => a.offset - b.offset || (a.kind === undefined ? 0 : 1) - (b.kind === undefined ? 0 : 1));
  const root = { leaders: [], close: from, depth: 0 };
  const out = [root];
  const stack = [root];
  for (const e of events) {
    const top = stack[stack.length - 1];
    if (e.kind === undefined) top.leaders.push(e.ordinal);
    else if (e.kind === "else") {
      top.close = e.offset;
      stack[stack.length - 1] = { leaders: [], close: from, depth: top.depth };
      out.push(stack[stack.length - 1]);
    } else if (e.kind === "end") {
      top.close = e.offset;
      if (stack.length > 1) stack.pop();
    } else {
      stack.push({ leaders: [], close: from, depth: stack.length });
      out.push(stack[stack.length - 1]);
    }
  }
  return out.sort((a, b) => a.depth - b.depth);
}

/**
 * The cuts of one body: in each sequence, the first leader that never ran, up to its closing `end` or
 * `else`. A cut that another one already holds is dropped, so the cuts stay disjoint and every cut
 * removes whole instructions only.
 */
function cutsOf(tokens, leaders, ran) {
  const out = [];
  for (const seq of sequences(leaders[0].offset, tokens, leaders)) {
    const leader = seq.leaders.map((o) => leaders[o]).find((l) => l.offset < seq.close && !ran.has(l.ordinal));
    if (!leader || out.some((c) => leader.offset >= c.from && leader.offset < c.close)) continue;
    out.push({ from: leader.offset, close: seq.close, ordinal: leader.ordinal });
  }
  return out.sort((a, b) => a.from - b.from);
}

/** The store of the diagnostic twin: the identifier of the cut at address 0 of the coverage memory. */
const storeAt = (memory, id) => bytes([0x41, 0x00, 0x41, ...s(id), 0x3a, 0x40, ...u(memory), 0x00]);

/** The retention construct: one exported `funcref` table whose element segment names every function. */
function retentionSections(buf, keep) {
  const secs = sections(buf);
  const byId = new Map(secs.map((s) => [s.id, s]));
  const at = (id) => (byId.has(id) ? buf.subarray(byId.get(id).body, byId.get(id).end) : undefined);
  const table = byId.has(4) ? ulebAt(at(4), 0).value : 0;
  return new Map([
    [4, appended(at(4), [bytes([0x70, 0x00, ...u(keep.length)])])],
    [9, appended(at(9), [bytes([0x02, ...u(table), 0x41, 0x00, 0x0b, 0x00, ...u(keep.length), ...keep.flatMap((i) => u(i))])])],
    [7, appended(at(7), [bytes([...name(RETENTION), 0x01, ...u(table)])])],
  ]);
}

/**
 * Reduces `buf` inside `area` with the coverage map `ran` (`{ function: [ordinal, ...] }`) and the pin
 * list (`[{ function, ordinal, cause }]`), then adds the retention construct of `retain` (function
 * indices) when it is given. With `diagnostic` (`{ memory }`) the twin stores the identifier of the cut
 * it reaches. Returns the module, its cuts and the counts of the area.
 */
export function reduce(buf, options = {}) {
  const { area = "A_old", ran = {}, pins = [], retain = [], diagnostic = null } = options;
  const info = parseWasm(buf);
  const pinned = new Map();
  for (const p of pins) pinned.set(p.function, [...(pinned.get(p.function) ?? []), p.ordinal]);
  const bodies = new Map();
  const cuts = [];
  let functions = 0;
  let leaders = 0;
  for (const f of info.functions) {
    if (areaOf(f.name) !== area) continue;
    functions++;
    const from = exprStart(buf, f.bodyStart, f.bodyEnd);
    const scan = scanExpr(buf, from, f.bodyEnd);
    leaders += scan.leaders.length;
    const reached = new Set([...(ran[f.name] ?? []), ...(pinned.get(f.name) ?? [])]);
    const found = cutsOf(scan.tokens, scan.leaders, reached);
    if (!found.length) continue;
    const parts = [];
    let p = f.bodyStart;
    for (const c of found) {
      const id = cuts.length + 1;
      parts.push(buf.subarray(p, c.from));
      if (diagnostic) parts.push(storeAt(diagnostic.memory, id));
      parts.push(bytes([0x00]));
      p = c.close;
      cuts.push({ function: f.name, index: f.index, ordinal: c.ordinal, id });
    }
    parts.push(buf.subarray(p, f.bodyEnd));
    bodies.set(f.index, concat(parts));
  }
  const replacement = new Map();
  if (bodies.size) {
    const code = info.functions.map((f) => {
      const body = bodies.get(f.index) ?? buf.subarray(f.bodyStart, f.bodyEnd);
      return concat([bytes(u(body.length)), body]);
    });
    replacement.set(10, concat([bytes(u(info.functions.length)), ...code]));
  }
  if (retain.length) for (const [id, payload] of retentionSections(buf, [...retain].sort((a, b) => a - b))) replacement.set(id, payload);
  return {
    bytes: replacement.size ? rebuild(buf, replacement) : buf,
    cuts,
    meta: { area, functions, leaders, cut: cuts.length, retention: retain.length, ran: Object.keys(ran).length },
  };
}

/** `stub(X)`: the reduction of area X with an empty map, with the retention set (5.2 step 7). */
export const stub = (buf, options = {}) => reduce(buf, { ...options, ran: {}, pins: [] });

/**
 * The closure rule of 5.2 step 5: a module is valid after at most three repetitions and with at most 16
 * pinned leaders; beyond either bound it is `invalid` and no quantity that uses it exists.
 */
export function closure({ pins = [], repetitions = 1 }) {
  if (repetitions > MAX_REPETITIONS) return { valid: false, reason: `${repetitions} repetitions, at most ${MAX_REPETITIONS}` };
  if (pins.length > MAX_PINS) return { valid: false, reason: `${pins.length} pinned leaders, at most ${MAX_PINS}` };
  return { valid: true, reason: `${repetitions} repetition(s), ${pins.length} pinned leader(s)` };
}
