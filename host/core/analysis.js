// Bounded private wire format and core transfer of the command-site analysis. It ships only in the
// agent entry (owner decision 04/12); the default binding exposes only its guarded `_util.guest`.
import { trap } from "./abi/codec.js";
import { utf8 } from "./bytes.js";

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

/** Transfers one source through the private core slot; runs inside the binding's guarded entry. */
export function analyzeCore(core, calls, source, workLimit, liveLimit, heredocLimit, meter) {
  if (typeof core.__analysis_reserve !== "function" || typeof core.__analyze_sites !== "function" ||
      typeof core.__analysis_release !== "function") return analysisRefusal("opaque");
  if (calls) calls.push("__analysis_reserve");
  const ptr = core.__analysis_reserve(source.length) >>> 0;
  if (ptr === 0) return analysisRefusal("limit");
  try {
    new Uint8Array(core.memory.buffer, ptr, source.length).set(source);
    const output = ptr + source.length;
    if (calls) calls.push("__analyze_sites");
    const size = core.__analyze_sites(ptr, source.length, output, ANALYSIS_REPORT_BYTES,
      workLimit, liveLimit, heredocLimit);
    if (size !== -1 && (!Number.isInteger(size) || size < 4 || size > ANALYSIS_REPORT_BYTES)) {
      throw trap("invalid command analysis length");
    }
    if (meter) {
      const used = new DataView(core.memory.buffer, output + ANALYSIS_REPORT_BYTES, 4).getUint32(0, true);
      if (size === -1 && used === 0xffffffff) return;
      if (used > workLimit) throw trap("invalid command analysis work");
      meter.work = used;
    }
    if (size === -1) return analysisRefusal("limit");
    return liftAnalysis(new Uint8Array(core.memory.buffer, output, size), source);
  } finally {
    if (calls) calls.push("__analysis_release");
    core.__analysis_release();
  }
}

// A binding without the guarded entry (the jco control) returns the opaque report with no sites.
export function analyzeSites(inst, limits, script, work, meter) {
  const guest = inst.util?.guest;
  if (!guest) return analysisRefusal("opaque");
  const source = utf8(script);
  return inst.call(() => guest((core, calls) => analyzeCore(core, calls, source, work,
    Math.min(0xffffffff, limits.maxLiveBytes), Math.min(16_384, limits.maxHeredocSize), meter)));
}
