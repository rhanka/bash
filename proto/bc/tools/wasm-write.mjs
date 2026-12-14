// The section writer that the BC tools share: the LEB128 encoders, the section walk of a module, the
// payload of one section, and the rebuild of a module whose sections were replaced in place.
// `instrument.mjs` (5.2 step 1) and `reduce.mjs` (5.2 steps 3 to 7) both rewrite a module section by
// section, so the encoding is written once here. Node built-ins only.

/** A ULEB128 encoding of `n`. */
export const u = (n) => {
  const out = [];
  do out.push((n > 127 ? 0x80 : 0) | (n % 128)), (n = Math.floor(n / 128));
  while (n);
  return out;
};

/**
 * An SLEB128 encoding of `n`: the immediate of `i32.const` and `i64.const` is signed, so a positive
 * value whose last group has bit 6 set needs a trailing zero group (128 is `80 01`, not `80`).
 */
export const s = (n) => {
  const out = [];
  for (;;) {
    const byte = n & 0x7f;
    n = Math.floor(n / 128);
    const last = (n === 0 && !(byte & 0x40)) || (n === -1 && byte & 0x40);
    out.push(last ? byte : byte | 0x80);
    if (last) return out;
  }
};

/** The ULEB at `p`: its value and the offset after it. */
export const ulebAt = (b, p) => {
  let r = 0;
  for (let sh = 0; ; sh += 7) {
    const x = b[p++];
    r += (x & 0x7f) * 2 ** sh;
    if (!(x & 0x80)) return { value: r, next: p };
  }
};

export const bytes = (arr) => Uint8Array.from(arr);

export const concat = (parts) => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
};

/** The bytes of a wasm string: its length in front of its UTF-8. */
export const name = (s) => [...u(Buffer.byteLength(s, "utf8")), ...Buffer.from(s, "utf8")];

/** The sections of a module, in file order, with their payload range. */
export function sections(buf) {
  const out = [];
  for (let p = 8; p < buf.length; ) {
    const id = buf[p++];
    const size = ulebAt(buf, p);
    out.push({ id, body: size.next, end: size.next + size.value });
    p = size.next + size.value;
  }
  return out;
}

/** The payload of one section, its entries, without its id and length. */
export const payload = (buf, sec) => buf.subarray(sec.body, sec.end);

/** The module without its custom sections, as 5.2 step 6 strips them before the optimizer runs. */
export const stripCustom = (buf) =>
  concat([buf.subarray(0, 8), ...sections(buf).filter((s) => s.id !== 0)
    .map((s) => concat([bytes([s.id]), bytes(u(s.end - s.body)), buf.subarray(s.body, s.end)]))]);

/** A vec payload with `entries` appended to those of `orig`, which may be absent. */
export function appended(orig, entries) {
  const count = orig ? ulebAt(orig, 0) : { value: 0, next: 0 };
  return concat([bytes(u(count.value + entries.length)), orig ? orig.subarray(count.next) : new Uint8Array(0), ...entries]);
}

/**
 * The module with its sections rebuilt in file order: `replacement` gives the payload of a section id,
 * a section it does not name keeps its own, and an id the module lacks is created at its place. The
 * custom sections are kept behind the known ones, as the format allows.
 */
export function rebuild(buf, replacement) {
  const secs = sections(buf);
  const ids = [...new Set([...secs.map((s) => s.id), ...replacement.keys()])].filter((id) => id !== 0).sort((a, b) => a - b);
  const parts = [buf.subarray(0, 8)];
  for (const id of ids) {
    const body = replacement.get(id) ?? payload(buf, secs.find((s) => s.id === id));
    parts.push(bytes([id]), bytes(u(body.length)), body);
  }
  for (const s of secs) if (s.id === 0) parts.push(bytes([0]), bytes(u(s.end - s.body)), buf.subarray(s.body, s.end));
  return concat(parts);
}
