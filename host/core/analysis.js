// Bounded private wire format shared by the Node and browser bindings.
export const ANALYSIS_REPORT_BYTES = 65_536;
const REASONS = [null, "syntax", "limit", "opaque"];
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export function analysisRefusal(reason) {
  return { complete: false, reason, pilotSyntax: false, sites: [] };
}

export function liftAnalysis(bytes, source) {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  let offset = 0;
  const malformed = () => { throw new Error("invalid command analysis report"); };
  const take = (size) => {
    const start = offset;
    offset += size;
    if (offset > view.byteLength) malformed();
    return start;
  };
  const u8 = () => view.getUint8(take(1));
  const u16 = () => view.getUint16(take(2), true);
  const u32 = () => view.getUint32(take(4), true);
  const field = () => {
    const len = u16();
    if (len === 0xffff) return null;
    if (len > 1024) malformed();
    const start = take(len);
    return decoder.decode(bytes.subarray(start, offset));
  };
  const isBoundary = (index) => (source[index] & 0xc0) !== 0x80;

  const reason = REASONS[u8()];
  const pilot = u8();
  const count = u16();
  if (reason === undefined || pilot > 1 || count > 128 ||
      (pilot && reason !== null) || ((reason === "syntax" || reason === "limit") && count)) malformed();
  const sites = [];
  let previous = 0;
  for (let i = 0; i < count; i++) {
    const startByte = u32(), endByte = u32(), flags = u8(), argc = u16();
    if (startByte < previous || startByte >= endByte || endByte > source.length ||
        !isBoundary(startByte) || !isBoundary(endByte) || flags > 3 || argc >= 64) malformed();
    previous = startByte;
    const name = field(), args = [];
    const dynamic = Boolean(flags & 1), indeterminate = Boolean(flags & 2);
    if ((name === null && !indeterminate) || (pilot && indeterminate)) malformed();
    for (let arg = 0; arg < argc; arg++) args.push(field());
    sites.push({ startByte, endByte, name, args, dynamic, indeterminate });
  }
  if (offset !== view.byteLength) malformed();
  return { complete: reason === null, reason, pilotSyntax: Boolean(pilot), sites };
}
