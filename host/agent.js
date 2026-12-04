// Node agent entry `@sentropic/bash/agent` (owner decision 04/12): the LA1 pilot factory and the
// command-site analysis.
import { Bash } from "./index.js";

export const forAgent = (options) => Bash.forAgent(options);
export const analyze = (bash, script) => Bash.prototype.analyze.call(bash, script);
