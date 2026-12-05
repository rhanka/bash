// Lazy extension and host-filesystem serving (custom commands, sleep, host fs-batch).
import { FS_METHODS } from "./membrane.js";
import { raceExec, serveExtension, serveCustom } from "./serve-custom.js";
import { serveFsBatch } from "./fs-batch.js";
import { memfs, router } from "./vfs-ext.js";

export const ext = { FS_METHODS, raceExec, serveExtension, serveCustom, serveFsBatch, memfs, router };
