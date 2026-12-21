// Utility commands: cmp, realpath, unlink, install, dd, xxd, shuf (trusted: false).
import { execCmp } from "./cmp.js";
import { execRealpath } from "./realpath.js";
import { execUnlink } from "./unlink.js";
import { execInstall } from "./install.js";
import { execDd } from "./dd.js";
import { execXxd } from "./xxd.js";
import { execShuf } from "./shuf.js";

const EXECUTORS = Object.freeze({
  cmp: execCmp,
  realpath: execRealpath,
  unlink: execUnlink,
  install: execInstall,
  dd: execDd,
  xxd: execXxd,
  shuf: execShuf,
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
