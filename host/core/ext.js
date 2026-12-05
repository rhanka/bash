// Lazy extension and host-filesystem serving (custom commands, sleep, host fs-batch).
import { FS_METHODS } from "./membrane.js";
import { raceExec, serveExtension, serveCustom } from "./serve-custom.js";
import { serveFsBatch } from "./fs-batch.js";
import { compact, journal } from "./journal.js";
import { memfs, router, serveLazyFile } from "./vfs-ext.js";

// The driver forwards `lazy-file` (a token) and `custom-command` (a call record) here.
const serveCall = (x, epoch, val) => (val instanceof Uint8Array ? serveLazyFile : serveCustom)(x, epoch, val);

export const ext = { FS_METHODS, raceExec, serveExtension, serveCustom: serveCall, serveFsBatch, memfs, router, journal, compact };
