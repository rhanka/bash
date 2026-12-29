// Lazy extension and host-filesystem serving (custom commands, sleep, host fs-batch).
import { FS_METHODS } from "./membrane.js";
import { raceExec } from "./race.js";
import { serveExtension, serveCustom } from "./serve-custom.js";
import { serveFsBatch } from "./fs-batch.js";
import { compact, journal } from "./journal.js";
import { memfs, router, serveLazyFile } from "./vfs-ext.js";

// The driver forwards `lazy-file` (a token) and `custom-command` (a call record) here.
const serveCall = (x, epoch, val) => (val instanceof Uint8Array ? serveLazyFile : serveCustom)(x, epoch, val);

function resolveHostCwd(x, cwd, candidate) {
  return serveExtension(x, async (scope) => {
    const fs = scope.wrap(x.B.userFs, FS_METHODS);
    if (fs.realpath) return fs.realpath(cwd);
    if (fs.stat && candidate !== cwd && await fs.stat(candidate)) return candidate;
  }, undefined);
}

export const ext = { resolveHostCwd, raceExec, serveExtension, serveCustom: serveCall, serveFsBatch, memfs, router, journal, compact };
