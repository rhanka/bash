import { test } from "node:test";
import assert from "node:assert/strict";
import { decodeUtf8 } from "../host/core/bytes.js";

test("decodeUtf8 keeps WTF-8 lone surrogate halves from the kernel", () => {
  assert.equal(decodeUtf8(new Uint8Array([0xed, 0xb8, 0x81, 0x0a, 0x78, 0x0a])), "\ude01\nx\n");
  assert.equal(decodeUtf8(new Uint8Array([0xed, 0xa0, 0xbd, 0x0a, 0x62, 0x0a])), "\ud83d\nb\n");
  assert.equal(decodeUtf8(new Uint8Array([0x61, 0xed, 0xb8, 0x81, 0x62])), "a\ude01b");
});

test("decodeUtf8 still falls back per byte for other invalid sequences", () => {
  assert.equal(decodeUtf8(new Uint8Array([0xed, 0x41])), "\u00edA");
  assert.equal(decodeUtf8(new Uint8Array([0xe0, 0x80, 0x80])), "\u00e0\u0080\u0080");
  assert.equal(decodeUtf8(new Uint8Array([0xc3, 0x28])), "\u00c3(");
});
