// Browser agent entry (`@sentropic/bash/agent` under the `browser` condition, or
// `@sentropic/bash/agent/browser`): the same pilot bound to the browser entry's classes.
import { Bash, InMemoryFs } from "./browser.js";
import { agentApi, analyze } from "./core/agent-api.js";

export const forAgent = agentApi(Bash, InMemoryFs).forAgent;
export { analyze };
