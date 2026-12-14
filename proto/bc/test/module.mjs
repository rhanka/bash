// The hand-built wasm modules of the BC-2a suite: assembled from bytes here, so the exit gate of 7.2 runs
// on `node --test` alone, with no toolchain, no kernel build and no reference source. A fixture is the list
// of a module's parts, in section order.
export const u = (n) => {
  const out = [];
  do out.push((n > 127 ? 0x80 : 0) | (n % 128)), (n = Math.floor(n / 128));
  while (n);
  return out;
};
/** A vec of entries, each entry a byte array. */
export const vec = (entries) => [...u(entries.length), ...entries.flat(1)];
export const str = (s) => [...u(Buffer.byteLength(s, "utf8")), ...Buffer.from(s, "utf8")];
/** One section: id and payload, with the payload length in front. */
export const section = (id, payload) => [id, ...u(payload.length), ...payload];
/** One code entry: the locals declaration and the expression, with the body length in front. */
export const body = (locals, code) => {
  const b = [...vec(locals), ...code];
  return [...u(b.length), ...b];
};
/** The module: magic, version, then the sections in order. */
export const module = (parts) => Uint8Array.from([0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, ...parts.flat(1)]);
