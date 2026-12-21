// Entry point for @sentropic/bash-companion (provisional, private).
import { PREFIX_COMMAND_NAMES, prefixCommands } from "./prefixes.js";
import { SYS_COMMAND_NAMES, sysCommands } from "./sys.js";
import { UTIL_COMMAND_NAMES, utilCommands } from "./utils/index.js";

const COMPANION_COMMAND_NAMES = Object.freeze([
  ...PREFIX_COMMAND_NAMES,
  ...UTIL_COMMAND_NAMES,
  ...SYS_COMMAND_NAMES,
]);

export function getCompanionCommandNames() {
  return [...COMPANION_COMMAND_NAMES];
}

export function companionCommands(options = {}) {
  return [...prefixCommands(options), ...utilCommands(options), ...sysCommands(options)];
}

export { prefixCommands, sysCommands, utilCommands };
