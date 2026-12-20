// Shared binary/latin1 ByteString, size, and duration helpers (browser-safe).

const CHUNK = 8192;

export function bytesToLatin1(bytes) {
  if (bytes.length === 0) return "";
  let s = "";
  for (let i = 0; i < bytes.length; i += CHUNK) {
    s += String.fromCharCode(...bytes.subarray(i, i + CHUNK));
  }
  return s;
}

export function latin1ToBytes(str) {
  const bytes = new Uint8Array(str.length);
  for (let i = 0; i < str.length; i++) bytes[i] = str.charCodeAt(i) & 0xff;
  return bytes;
}

export function bytesOutput(bytes, stderr = "", exitCode = 0) {
  return { stdout: bytesToLatin1(bytes), stderr, exitCode, stdoutKind: "bytes" };
}

const SIZE_UNITS = {
  "": 1,
  c: 1,
  w: 2,
  b: 512,
  kB: 1000,
  k: 1024,
  K: 1024,
  MB: 1000 ** 2,
  M: 1024 ** 2,
  GB: 1000 ** 3,
  G: 1024 ** 3,
};

export function parseSize(raw) {
  if (typeof raw !== "string") return null;
  const m = /^(\d+)(c|w|b|kB|k|K|MB|M|GB|G)?$/.exec(raw);
  if (!m) return null;
  const value = Number(m[1]) * SIZE_UNITS[m[2] ?? ""];
  return Number.isSafeInteger(value) ? value : null;
}

const DURATION_UNITS = { "": 1, s: 1, m: 60, h: 3600, d: 86400 };

export function parseDuration(raw) {
  if (typeof raw !== "string") return null;
  const m = /^(\d+(?:\.\d+)?)([smhd])?$/.exec(raw);
  if (!m) return null;
  const value = Number(m[1]) * DURATION_UNITS[m[2] ?? ""];
  return Number.isFinite(value) && value >= 0 ? value : null;
}
