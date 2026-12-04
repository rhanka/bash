// Node agent entry `@sentropic/bash/agent` (owner decision 04/12): the LA1 pilot factory and the
// command-site analysis, bound to the default entry's classes and kept out of its closure.
import { Bash, InMemoryFs } from "./index.js";
import { agentApi, analyze } from "./core/agent-api.js";

export const forAgent = agentApi(Bash, InMemoryFs).forAgent;
export { analyze };
