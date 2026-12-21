// RFC 8878 sequence tables, repeat-offset resolution, and match execution.
import { ReverseBitReader } from "./zstd-bits.js";
import {
  PREDEF_LL_LOG, PREDEF_LL_NORM, PREDEF_ML_LOG, PREDEF_ML_NORM, PREDEF_OF_LOG, PREDEF_OF_NORM,
  buildFseTable, readNCount,
} from "./zstd-fse.js";

const buildBase = (start, bits) => {
  const base = new Uint32Array(bits.length);
  for (let i = 0, cur = start; i < bits.length; i++) { base[i] = cur; cur += 1 << bits[i]; }
  return base;
};
const LL_BITS = Uint8Array.of(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0, 1,1,1,1,2,2,3,3,4,6,7,8,9,10,11,12,13,14,15,16);
const ML_BITS = Uint8Array.of(0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0,0, 1,1,1,1,2,2,3,3,4,4,5,7,8,9,10,11,12,13,14,15,16);
const LL_BASE = buildBase(0, LL_BITS);
const ML_BASE = buildBase(3, ML_BITS);
const fail = (msg, kind = "corrupt") => { const e = new Error(msg); e.kind = kind; throw e; };

let predefCache = null;
const getPredef = () => predefCache ?? (predefCache = {
  ll: buildFseTable(PREDEF_LL_NORM, PREDEF_LL_NORM.length - 1, PREDEF_LL_LOG),
  of: buildFseTable(PREDEF_OF_NORM, PREDEF_OF_NORM.length - 1, PREDEF_OF_LOG),
  ml: buildFseTable(PREDEF_ML_NORM, PREDEF_ML_NORM.length - 1, PREDEF_ML_LOG),
});

function readSeqTable(src, pos, end, mode, predef, prev, maxSym, maxAccLog) {
  if (mode === 0) return { table: predef, pos };
  if (mode === 1) {
    if (pos >= end) fail("truncated RLE sequence table");
    const sym = src[pos++];
    if (sym > maxSym) fail("RLE sequence symbol out of range");
    return {
      table: { accLog: 0, tableSize: 1, symbol: Uint8Array.of(sym), numBits: Uint8Array.of(0), baseline: Uint16Array.of(0) },
      pos,
    };
  }
  if (mode === 2) {
    const nc = readNCount(src, pos, end, maxSym, maxAccLog);
    return { table: buildFseTable(nc.norm, nc.maxSym, nc.accLog), pos: nc.nextPos };
  }
  if (!prev) fail("repeat FSE table without previous table");
  return { table: prev, pos };
}

const readNBits = (br, n) => n <= 24 ? br.readBits(n) : ((br.readBits(n - 16) << 16) | br.readBits(16)) >>> 0;

function resolveOffset(ofVal, llVal, rep) {
  if (ofVal > 3) {
    const offset = ofVal - 3;
    rep[2] = rep[1]; rep[1] = rep[0]; rep[0] = offset;
    return offset;
  }
  const idx = llVal === 0 ? ofVal : ofVal - 1;
  if (idx === 0) return rep[0];
  let offset;
  if (idx === 1) { offset = rep[1]; rep[1] = rep[0]; rep[0] = offset; return offset; }
  if (idx === 2) { offset = rep[2]; rep[2] = rep[1]; rep[1] = rep[0]; rep[0] = offset; return offset; }
  offset = rep[0] - 1;
  if (offset <= 0) fail("invalid repeat offset");
  rep[2] = rep[1]; rep[1] = rep[0]; rep[0] = offset;
  return offset;
}

/** Decodes and executes the sequences section of a compressed block (RFC 8878 §3.1.1.3.2). */
export function decodeSequences(src, start, end, state, lits, frame, windowSize, blockCap, limitKind) {
  let pos = start;
  if (pos >= end) fail("truncated sequence count");
  const b0 = src[pos++];
  let numSeq;
  if (b0 === 0) numSeq = 0;
  else if (b0 < 128) numSeq = b0;
  else if (b0 < 255) {
    if (pos >= end) fail("truncated sequence count");
    numSeq = ((b0 - 128) << 8) + src[pos++];
  } else {
    if (pos + 2 > end) fail("truncated sequence count");
    numSeq = src[pos] + (src[pos + 1] << 8) + 0x7f00;
    pos += 2;
  }

  let outPos = frame.len;
  if (numSeq === 0) {
    if (pos !== end) fail("trailing bytes after zero sequences");
    if (outPos + lits.length > blockCap) fail("decoded block exceeds limit", limitKind);
    frame.ensureCap(outPos + lits.length).set(lits, outPos);
    frame.len = outPos + lits.length;
    return;
  }

  if (pos >= end) fail("truncated sequence compression modes");
  const mode = src[pos++];
  if ((mode & 3) !== 0) fail("reserved sequence compression mode bits");
  const predef = getPredef();
  const llR = readSeqTable(src, pos, end, (mode >>> 6) & 3, predef.ll, state.llTable, 35, 9);
  const ofR = readSeqTable(src, llR.pos, end, (mode >>> 4) & 3, predef.of, state.ofTable, 31, 8);
  const mlR = readSeqTable(src, ofR.pos, end, (mode >>> 2) & 3, predef.ml, state.mlTable, 52, 9);
  const llT = (state.llTable = llR.table);
  const ofT = (state.ofTable = ofR.table);
  const mlT = (state.mlTable = mlR.table);

  const br = new ReverseBitReader(src, mlR.pos, end);
  let llS = br.readBits(llT.accLog), ofS = br.readBits(ofT.accLog), mlS = br.readBits(mlT.accLog);
  if (br.overread > 0) fail("truncated sequence bitstream");

  let litPos = 0;
  for (let i = 0; i < numSeq; i++) {
    const llC = llT.symbol[llS], ofC = ofT.symbol[ofS], mlC = mlT.symbol[mlS];
    if (llC > 35 || ofC > 31 || mlC > 52) fail("sequence symbol out of range");
    const ofVal = ((1 << ofC) >>> 0) + readNBits(br, ofC);
    const mlVal = ML_BASE[mlC] + br.readBits(ML_BITS[mlC]);
    const llVal = LL_BASE[llC] + br.readBits(LL_BITS[llC]);
    if (br.overread > 0) fail("sequence bitstream overread");
    const offset = resolveOffset(ofVal, llVal, state.rep);

    if (litPos + llVal > lits.length) fail("literal length exceeds literals section");
    if (outPos + llVal > blockCap) fail("decoded block exceeds limit", limitKind);
    let buf = frame.ensureCap(outPos + llVal, outPos);
    buf.set(lits.subarray(litPos, litPos + llVal), outPos);
    litPos += llVal; outPos += llVal;

    if (offset === 0 || offset > outPos || offset > windowSize) fail("match offset out of window");
    if (outPos + mlVal > blockCap) fail("decoded block exceeds limit", limitKind);
    buf = frame.ensureCap(outPos + mlVal, outPos);
    const srcPos = outPos - offset;
    if (offset >= mlVal) buf.copyWithin(outPos, srcPos, srcPos + mlVal);
    else for (let k = 0; k < mlVal; k++) buf[outPos + k] = buf[srcPos + k];
    outPos += mlVal;

    if (i < numSeq - 1) {
      llS = llT.baseline[llS] + br.readBits(llT.numBits[llS]);
      mlS = mlT.baseline[mlS] + br.readBits(mlT.numBits[mlS]);
      ofS = ofT.baseline[ofS] + br.readBits(ofT.numBits[ofS]);
      if (br.overread > 0) fail("sequence bitstream overread");
    }
  }
  if (br.bitsLeft() !== 0) fail("trailing bits in sequence bitstream");

  const rem = lits.length - litPos;
  if (rem > 0) {
    if (outPos + rem > blockCap) fail("decoded block exceeds limit", limitKind);
    frame.ensureCap(outPos + rem, outPos).set(lits.subarray(litPos), outPos);
    outPos += rem;
  }
  frame.len = outPos;
}