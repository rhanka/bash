// Arbitrary-precision decimal arithmetic (BigInt) for bc (browser-safe, zero deps).
export class BcError extends Error { constructor(m, k = "rt") { super(m); this.k = k; } }
export const ZERO = { v: 0n, s: 0 }, ONE = { v: 1n, s: 0 };
export const pow10 = (n) => (n <= 0 ? 1n : 10n ** BigInt(n));
export const bcFromInt = (n) => ({ v: BigInt(Math.trunc(n)), s: 0 });
export const bcToBigInt = (x) => (x.s > 0 ? x.v / pow10(x.s) : x.v);
export const bcToInt = (x) => Number(bcToBigInt(x));
export const bcNeg = (x) => ({ v: -x.v, s: x.s });
export const bcIsZero = (x) => x.v === 0n;
const align = (a, b) => {
  const s = Math.max(a.s, b.s);
  return [s > a.s ? a.v * pow10(s - a.s) : a.v, s > b.s ? b.v * pow10(s - b.s) : b.v, s];
};
export const bcRescale = (x, s) => (s === x.s ? x : s > x.s ? { v: x.v * pow10(s - x.s), s } : { v: x.v / pow10(x.s - s), s });
export const bcCmp = (a, b) => { const [av, bv] = align(a, b); return av < bv ? -1 : av > bv ? 1 : 0; };
export const bcAdd = (a, b) => { const [av, bv, s] = align(a, b); return { v: av + bv, s }; };
export const bcSub = (a, b) => { const [av, bv, s] = align(a, b); return { v: av - bv, s }; };
export function bcMul(a, b, scale) {
  const ps = a.s + b.s, rs = Math.min(ps, Math.max(scale, a.s, b.s)), v = a.v * b.v;
  return rs < ps ? { v: v / pow10(ps - rs), s: rs } : { v, s: rs };
}
export function bcDiv(a, b, scale) {
  if (b.v === 0n) throw new BcError("Divide by zero");
  return { v: (a.v * pow10(scale + b.s)) / (b.v * pow10(a.s)), s: scale };
}
export function bcMod(a, b, scale) {
  if (b.v === 0n) throw new BcError("Modulo by zero");
  return bcSub(a, { v: bcDiv(a, b, scale).v * b.v, s: scale + b.s });
}
export function bcPow(a, b, scale, warn) {
  if (b.s > 0 && warn) warn("non-zero scale in exponent");
  let e = bcToBigInt(b);
  if (e === 0n) return ONE;
  const neg = e < 0n;
  if (neg) e = -e;
  const rs = neg ? Math.max(scale, a.s) : Math.min(a.s * Number(e), Math.max(scale, a.s));
  let res = ONE, base = a;
  while (e > 0n) {
    if (e & 1n) res = bcMul(res, base, rs);
    e >>= 1n;
    if (e > 0n) base = bcMul(base, base, rs);
  }
  if (neg && res.v === 0n) throw new BcError("divide by zero");
  return neg ? bcDiv(ONE, res, scale) : bcRescale(res, rs);
}
export function bcSqrt(a, scale) {
  if (a.v < 0n) throw new BcError("Square root of a negative number");
  const rs = Math.max(scale, a.s);
  if (a.v === 0n) return { v: 0n, s: rs };
  const target = a.s < 2 * rs ? a.v * pow10(2 * rs - a.s) : a.v / pow10(a.s - 2 * rs);
  let x = 1n << BigInt((target.toString(2).length + 1) >> 1);
  for (;;) { const nx = (x + target / x) >> 1n; if (nx >= x) return { v: x, s: rs }; x = nx; }
}
export const bcScale = (x) => bcFromInt(x.s);
export const bcLength = (x) => {
  if (x.v === 0n) return bcFromInt(x.s > 0 ? x.s : 1);
  return bcFromInt(Math.max((x.v < 0n ? -x.v : x.v).toString().length, x.s));
};
const dval = (ch) => { const c = ch.charCodeAt(0); return c <= 57 ? c - 48 : c - 55; };
export function parseBcNum(raw, ibase) {
  if (raw.length === 1 && raw !== ".") return bcFromInt(dval(raw));
  const dot = raw.indexOf(".");
  const ip = dot === -1 ? raw : raw.slice(0, dot), fp = dot === -1 ? "" : raw.slice(dot + 1);
  if (ibase === 10) return { v: BigInt((ip + fp) || "0"), s: fp.length };
  const b = BigInt(ibase);
  let iv = 0n;
  for (const ch of ip) iv = iv * b + BigInt(Math.min(dval(ch), ibase - 1));
  if (!fp.length) return { v: iv, s: 0 };
  const s = Math.max(fp.length, Math.ceil(fp.length * Math.log10(ibase)));
  let fv = 0n, den = 1n;
  for (const ch of fp) { fv = fv * b + BigInt(Math.min(dval(ch), ibase - 1)); den *= b; }
  return { v: iv * pow10(s) + (fv * pow10(s)) / den, s };
}
export function formatBcNum(x, obase) {
  const neg = x.v < 0n, av = neg ? -x.v : x.v;
  if (av === 0n) return "0";
  const sign = neg ? "-" : "";
  if (obase === 10) {
    if (x.s === 0) return sign + av.toString();
    const d = av.toString().padStart(x.s, "0");
    return `${sign}${d.slice(0, d.length - x.s)}.${d.slice(d.length - x.s)}`;
  }
  const b = BigInt(obase), p = pow10(x.s);
  let iv = av / p, fv = av % p;
  const digits = [];
  if (iv === 0n && x.s === 0) digits.push(0n);
  while (iv > 0n) { digits.push(iv % b); iv /= b; }
  digits.reverse();
  const fmtD = (d) => (obase <= 16 ? d.toString(obase).toUpperCase() : " " + d.toString().padStart(String(obase - 1).length, "0"));
  let out = sign + digits.map(fmtD).join("");
  if (x.s > 0) {
    const fd = obase > 10 ? x.s : Math.ceil(x.s / Math.log10(obase));
    out += ".";
    for (let i = 0; i < fd; i++) { fv *= b; out += fmtD(fv / p); fv %= p; }
  }
  return out;
}
export function wrapBcLine(str) {
  if (str.length <= 68) return str;
  const parts = [];
  for (let i = 0; i < str.length; i += 68) parts.push(str.slice(i, i + 68));
  return parts.join("\\\n");
}
