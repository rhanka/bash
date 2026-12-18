import { test } from "node:test";
import assert from "node:assert/strict";
import { decodeKernelText, decodeUtf8 } from "../host/core/bytes.js";

test("decodeUtf8 keeps the Annex D.2 per-byte fallback for raw bytes", () => {
  let counted = -1;
  const count = (n) => { counted = n; };
  assert.equal(decodeUtf8(new Uint8Array([0xed, 0xb8, 0x81]), count), "\u00ed\u00b8\u0081");
  assert.equal(counted, 6);
  assert.equal(decodeUtf8(new Uint8Array([0xf5, 0x98, 0x81])), "\u00f5\u0098\u0081");
});

test("decodeUtf8 still falls back per byte for other invalid sequences", () => {
  assert.equal(decodeUtf8(new Uint8Array([0xed, 0x41])), "\u00edA");
  assert.equal(decodeUtf8(new Uint8Array([0xe0, 0x80, 0x80])), "\u00e0\u0080\u0080");
  assert.equal(decodeUtf8(new Uint8Array([0xc3, 0x28])), "\u00c3(");
});

test("decodeKernelText decodes sentinel lone surrogates and keeps raw bytes distinct", () => {
  let counted = -1;
  const count = (n) => { counted = n; };
  assert.equal(decodeKernelText(new Uint8Array([0xf5, 0x98, 0x81, 0x0a, 0x78, 0x0a]), count), "\ude01\nx\n");
  assert.equal(counted, 6);
  assert.equal(decodeKernelText(new Uint8Array([0xf5, 0x80, 0xbd, 0x0a, 0x62, 0x0a])), "\ud83d\nb\n");
  assert.equal(decodeKernelText(new Uint8Array([0x61, 0xf5, 0x98, 0x81, 0x62])), "a\ude01b");
  assert.equal(decodeKernelText(new Uint8Array([0xed, 0xb8, 0x81])), "\u00ed\u00b8\u0081");
  assert.equal(decodeKernelText(new Uint8Array([0xf5, 0xa0, 0x81])), "\u00f5\u00a0\u0081");
  assert.equal(decodeKernelText(new Uint8Array([0xed, 0x41])), "\u00edA");
});

test("valid kernel text retains the leading BOM and counts its UTF-8 bytes", () => {
  const bytes = new TextEncoder().encode("\ufeff: 1\n");
  let size;
  const count = n => { size = n; };
  assert.equal(decodeKernelText(bytes, count), "\ufeff: 1\n");
  assert.equal(size, 7);
  assert.equal(decodeUtf8(bytes, count), ": 1\n");
  assert.equal(size, 4);
});
