// Shared test helpers for @sentropic/bash-companion.
import { Bash, InMemoryFs, MountableFs } from "../../../dist/js/index.js";
import { companionCommands } from "../src/index.js";

/**
 * Builds a Bash whose custom-command context sees a real filesystem: an `InMemoryFs`
 * volume mounted at `cwd` (default `/home/user`) inside a `MountableFs` host adapter.
 * `files` maps volume-relative paths to string/bytes/`{ content, mode }` entries.
 */
export function makeBash(options = {}, companionOptions = {}) {
  const { files, cwd = "/home/user", ...rest } = options;
  const extra = rest.customCommands ?? [];
  const relFiles = Object.fromEntries(Object.entries(files ?? {})
    .map(([k, v]) => [k.startsWith(cwd + "/") ? k.slice(cwd.length + 1) : k, v]));
  const volume = new InMemoryFs(relFiles);
  const fs = new MountableFs({ mounts: [{ mountPoint: cwd, filesystem: volume }] });
  return new Bash({
    ...rest,
    cwd,
    fs,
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
