// Utility commands: cmp, realpath, unlink, install, sha512sum, bc (trusted: false).
import { execBc } from "./bc.js";
import { execCmp } from "./cmp.js";
import { execInstall } from "./install.js";
import { execRealpath } from "./realpath.js";
import { execSha512sum } from "./sha512sum.js";
import { execUnlink } from "./unlink.js";

const EXECUTORS = Object.freeze({
  cmp: execCmp,
  realpath: execRealpath,
  unlink: execUnlink,
  install: execInstall,
  sha512sum: execSha512sum,
  bc: execBc,
});

export const UTIL_COMMAND_NAMES = Object.freeze(Object.keys(EXECUTORS));

export function utilCommands(options = {}) {
  const include = options.include ? new Set(options.include) : null;
  const exclude = options.exclude ? new Set(options.exclude) : null;
  const eager = options.eager === true;
  return UTIL_COMMAND_NAMES
    .filter((name) => (!include || include.has(name)) && (!exclude || !exclude.has(name)))
    .map((name) => {
      const execute = EXECUTORS[name];
      return eager
        ? { name, trusted: false, execute }
        : { name, trusted: false, load: async () => ({ name, trusted: false, execute }) };
    });
}
