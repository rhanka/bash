// Shared test helpers for @sentropic/bash-companion.
import { Bash } from "../../../dist/js/index.js";
import { companionCommands } from "../src/index.js";

export function makeBash(options = {}, companionOptions = {}) {
  const extra = options.customCommands ?? [];
  return new Bash({
    ...options,
    customCommands: [...companionCommands(companionOptions), ...extra],
  });
}

export function latin1ToBytes(str) {
  const out = new Uint8Array(str.length);
  for (let i = 0; i < str.length; i++) out[i] = str.charCodeAt(i) & 0xff;
  return out;
}

export function bytesToLatin1(bytes) {
  let out = "";
  for (let i = 0; i < bytes.length; i++) out += String.fromCharCode(bytes[i]);
  return out;
}
