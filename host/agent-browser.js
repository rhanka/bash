// Browser agent entry (`@sentropic/bash/agent` under the `browser` condition, or
// `@sentropic/bash/agent/browser`): the same pilot bound to the browser entry's classes.
import { Bash } from "./browser.js";

export const forAgent = (options) => Bash.forAgent(options);
export const analyze = (bash, script) => Bash.prototype.analyze.call(bash, script);
