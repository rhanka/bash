// The instruction scan of one wasm body, for the coverage instrumenter of spec 5.2 step 1: the leaders of
// an expression are its first instruction, the first instruction of every `block`, `loop`, `if` and `else`
// arm, and the instruction after every `end` inside the body. Every immediate is decoded, so no leader lands
// inside one, and an unknown opcode aborts the scan. `bulk` holds the offset of every `memory.copy` and
// `memory.fill`, whose length the counting mode charges. Node built-ins only.

/** Immediate kind of every opcode that carries one; `end` and `else` are read by the scan itself. */
const IMM = {
  0x02: "blocktype", 0x03: "blocktype", 0x04: "blocktype",
  0x0c: "index", 0x0d: "index", 0x0e: "br_table", 0x10: "index", 0x11: "two", 0x12: "index", 0x13: "two",
  0x1c: "valtypes",
  0x20: "index", 0x21: "index", 0x22: "index", 0x23: "index", 0x24: "index", 0x25: "index", 0x26: "index",
  0x3f: "index", 0x40: "index", 0x41: "i32", 0x42: "i64", 0x43: "f32", 0x44: "f64",
  0xd0: "heaptype", 0xd2: "index",
};
/** Opcodes with no immediate, outside the numeric range 0x45..0xc4. */
const NONE = new Set([0x00, 0x01, 0x05, 0x0b, 0x0f, 0x1a, 0x1b, 0xd1]);
const truncated = () => new Error("truncated wasm body");
const unknown = (op, prefix) => new Error(`unknown wasm opcode ${prefix === undefined ? "" : `0x${prefix.toString(16)} `}0x${op.toString(16)}`);

const u32 = (s) => {
  let r = 0;
  for (let sh = 0; ; sh += 7) {
    if (s.p >= s.e) throw truncated();
    const x = s.b[s.p++];
    r += (x & 0x7f) * 2 ** sh;
    if (!(x & 0x80)) return r;
  }
};
const skip = (s, n) => {
  if (s.p + n > s.e) throw truncated();
  s.p += n;
};
/** A signed LEB: only its length is read here (blocktype, ref.null heap type, i32 and i64 constants). */
const sleb = (s) => {
  for (;;) {
    if (s.p >= s.e) throw truncated();
    if (!(s.b[s.p++] & 0x80)) return;
  }
};
/** A memarg: align, the memory index only when the multi-memory flag 0x40 is set, then the offset. */
const memarg = (s) => {
  if (u32(s) & 0x40) u32(s);
  u32(s);
};

/** The trailing immediates of a 0xfc opcode, whose sub-opcode `sub` the scan already read. */
const fc = (s, sub) => {
  if (sub <= 0x07) return; // i32.trunc_sat_f32_s .. i64.trunc_sat_f64_u
  if (sub === 0x08 || sub === 0x0a || sub === 0x0c || sub === 0x0e) return void (u32(s), u32(s));
  if (sub <= 0x11) return void u32(s); // data.drop, memory.fill, elem.drop, table.grow/size/fill
  throw unknown(sub, 0xfc);
};
/** The immediates of a 0xfd (SIMD) opcode: a memarg, 16 immediate bytes, or one lane index. */
const fd = (s) => {
  const sub = u32(s);
  if (sub <= 0x0b || sub === 0x5c || sub === 0x5d) return memarg(s);
  if (sub === 0x0c || sub === 0x0d) return skip(s, 16); // v128.const, i8x16.shuffle
  if (sub >= 0x54 && sub <= 0x5b) return void (memarg(s), skip(s, 1)); // v128.load/store*_lane
  if (sub <= 0x14 || (sub >= 0x23 && sub <= 0x53) || (sub >= 0x5e && sub <= 0x113)) return; // no immediate
  if (sub <= 0x22) return void skip(s, 1); // extract_lane, replace_lane
  throw unknown(sub, 0xfd);
};
/** The immediates of a 0xfe (threads) opcode: a memarg, or the reserved byte of atomic.fence. */
const fe = (s) => {
  const sub = u32(s);
  if (sub <= 0x02 || (sub >= 0x10 && sub <= 0x4e)) return memarg(s);
  if (sub === 0x03) return void skip(s, 1);
  throw unknown(sub, 0xfe);
};

/** The immediates of one opcode, of the kind the table gave. */
const immediate = (s, kind) => {
  switch (kind) {
    case "index": case "blocktype": case "heaptype": return void u32(s);
    case "i32": case "i64": return sleb(s);
    case "f32": return skip(s, 4);
    case "f64": return skip(s, 8);
    case "two": return void (u32(s), u32(s));
    case "memarg": return memarg(s);
    case "valtypes": return skip(s, u32(s));
    case "br_table": {
      for (let n = u32(s) + 1; n > 0; n--) u32(s);
      return;
    }
    default: throw new Error(`no immediate kind "${kind}"`);
  }
};

/** The leaders of the expression that runs from `from` to `to`, with their ordinal and byte offset, and
 *  the structural tokens of the body in order: `tokens` names the `block`, `loop` and `if` that open a
 *  construct, the `else` that ends a then arm and the `end` that closes one. The reducer of 5.2 rebuilds
 *  the sequences of a body from them. */
export function scanExpr(b, from, to) {
  const s = { b, p: from, e: to };
  const leaders = [];
  const bulk = [];
  const tokens = [];
  const lead = () => leaders.push({ ordinal: leaders.length, offset: s.p });
  let depth = 1;
  lead();
  while (s.p < s.e) {
    const at = s.p;
    const op = b[s.p++];
    if (op === 0x02 || op === 0x03 || op === 0x04) {
      sleb(s);
      depth++;
      tokens.push({ kind: op === 0x02 ? "block" : op === 0x03 ? "loop" : "if", offset: at });
      lead();
    } else if (op === 0x05) {
      tokens.push({ kind: "else", offset: at });
      lead();
    } else if (op === 0x0b) {
      tokens.push({ kind: "end", offset: at });
      if (--depth === 0) return { leaders, bulk, tokens };
      lead();
    } else if (op === 0xfc) {
      const sub = u32(s);
      fc(s, sub);
      if (sub === 0x0a || sub === 0x0b) bulk.push(at);
    } else if (op === 0xfd || op === 0xfe) {
      (op === 0xfd ? fd : fe)(s);
    } else if (op >= 0x28 && op <= 0x3e) {
      memarg(s);
    } else if (IMM[op] !== undefined) {
      immediate(s, IMM[op]);
    } else if (!NONE.has(op) && !(op >= 0x45 && op <= 0xc4)) {
      throw unknown(op);
    }
  }
  throw new Error("wasm body ends without its closing end");
}

/** The offset of the first instruction of a body, past its locals declaration. */
export function exprStart(b, from, to) {
  const s = { b, p: from, e: to };
  for (let n = u32(s); n > 0; n--) {
    u32(s);
    skip(s, 1);
  }
  return s.p;
}
