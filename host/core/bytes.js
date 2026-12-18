// Byte helpers of EVOL Annex D.5. A byte string is a string in which every character is one byte (0-255).

const MAX_CONVERSION = 512 * 1024 * 1024;
const encoder = new TextEncoder();
const strictDecoder = new TextDecoder("utf-8", { fatal: true });
// A leading U+FEFF in valid kernel text is part of the emitted value.
const kernelDecoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const CHUNK = 8192;

/** An empty byte string. */
export const EMPTY_BYTES = "";

function checkSize(n) {
  if (n > MAX_CONVERSION) throw new RangeError("conversion above 512 MiB");
}

/** Text to a byte string holding its UTF-8 form. */
export function encodeUtf8ToBytes(text) {
  checkSize(text.length);
  return latin1FromBytes(encoder.encode(text));
}

/** Byte string to text: valid UTF-8 sequences are decoded, other bytes are kept one character each. */
export function decodeBytesToUtf8(bytes) {
  checkSize(bytes.length);
  return decodeUtf8(unsafeBytesFromLatin1(bytes));
}

/** `Uint8Array` to a byte string, without interpretation. */
export function latin1FromBytes(bytes) {
  checkSize(bytes.length);
  const parts = [];
  for (let i = 0; i < bytes.length; i += CHUNK) parts.push(String.fromCharCode(...bytes.slice(i, i + CHUNK)));
  return parts.join("");
}

/** Byte string to `Uint8Array`, without interpretation (characters above 255 keep their low byte). */
export function unsafeBytesFromLatin1(text) {
  checkSize(text.length);
  const out = new Uint8Array(text.length);
  for (let i = 0; i < text.length; i++) out[i] = text.charCodeAt(i);
  return out;
}

/** A command result holding bytes. */
export function bytesOutput(bytes, stderr = "", exitCode = 0) {
  return { stdout: typeof bytes === "string" ? bytes : latin1FromBytes(bytes), stderr, exitCode, stdoutKind: "bytes" };
}

/** A command result holding text. */
export function textOutput(text, stderr = "", exitCode = 0) {
  return { stdout: text, stderr, exitCode, stdoutKind: "text" };
}

/** `"bytes"` or `"text"` for a command result. */
export function stdoutKind(result) {
  return result.stdoutKind === "bytes" ? "bytes" : "text";
}

/** The stdout of a result as a byte string. */
export function stdoutAsBytes(result) {
  return stdoutKind(result) === "bytes" ? result.stdout : encodeUtf8ToBytes(result.stdout);
}

/** Decodes bytes by the rule of Annex D.2: valid UTF-8 sequences, else one character per byte. */
export function decodeUtf8(bytes, countBytes) {
  return decodeWith(bytes, countBytes, false);
}

/** Decodes kernel-emitted text: Annex D.2, plus the kernel sentinel form (lead 0xF5) of a lone surrogate half. */
export function decodeKernelText(bytes, countBytes) {
  return decodeWith(bytes, countBytes, true);
}

function decodeWith(bytes, countBytes, sentinel) {
  if (!bytes.length) {
    countBytes?.(0);
    return "";
  }
  let text;
  try {
    text = (sentinel ? kernelDecoder : strictDecoder).decode(bytes);
  } catch {
    return decodeLenient(bytes, countBytes, sentinel);
  }
  if (countBytes) countBytes(bytes.length - (!sentinel && hasBom(bytes, 0) ? 3 : 0));
  return text;
}

const hasBom = (b, i) => b[i] === 0xef && b[i + 1] === 0xbb && b[i + 2] === 0xbf;

function decodeLenient(b, countBytes, sentinel) {
  const out = [];
  let i = 0, size = 0, run = "";
  while (i < b.length) {
    const c = b[i];
    const len = c < 0x80 ? 1 : c >= 0xc2 && c <= 0xdf ? 2 : c >= 0xe0 && c <= 0xef ? 3 : c >= 0xf0 && c <= 0xf4 ? 4 : sentinel && c === 0xf5 ? 3 : 0;
    let ok = len > 0 && i + len <= b.length;
    for (let j = 1; ok && j < len; j++) if ((b[i + j] & 0xc0) !== 0x80) ok = false;
    if (ok && ((len === 3 && c === 0xe0 && b[i + 1] < 0xa0) || (len === 3 && c === 0xed && b[i + 1] >= 0xa0) || (len === 3 && c === 0xf5 && b[i + 1] > 0x9f) ||
        (len === 4 && ((c === 0xf0 && b[i + 1] < 0x90) || (c === 0xf4 && b[i + 1] >= 0x90))))) ok = false;
    if (ok) {
      // Sentinel form of a lone surrogate half, as the kernel emits for UTF-16 code-unit tokenising.
      run += c === 0xf5
        ? String.fromCharCode(0xd800 + (((b[i + 1] & 0x1f) << 6) | (b[i + 2] & 0x3f)))
        : strictDecoder.decode(b.subarray(i, i + len));
      if (countBytes && !hasBom(b, i)) size += len;
      i += len;
    } else {
      run += String.fromCharCode(c);
      if (countBytes) size += 2;
      i++;
    }
    if (run.length > 4096) { out.push(run); run = ""; }
  }
  if (run) out.push(run);
  countBytes?.(size);
  return out.join("");
}

/** UTF-8 form of a string. */
export function utf8(text) {
  return encoder.encode(text);
}

/** Length of the UTF-8 form of a string, without encoding it. */
export function utf8Length(text, start = 0, end = text.length) {
  let n = 0;
  for (let i = start; i < end; i++) {
    const c = text.charCodeAt(i);
    if (c < 0x80) n += 1;
    else if (c < 0x800) n += 2;
    else if (c >= 0xd800 && c <= 0xdbff && i + 1 < end && (text.charCodeAt(i + 1) & 0xfc00) === 0xdc00) {
      n += 4;
      i++;
    } else n += 3;
  }
  return n;
}

/** Concatenates chunks. */
export function concat(chunks) {
  let n = 0;
  for (const c of chunks) n += c.length;
  const out = new Uint8Array(n);
  let o = 0;
  for (const c of chunks) {
    out.set(c, o);
    o += c.length;
  }
  return out;
}
