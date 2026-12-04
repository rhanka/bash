// The agent entry `@sentropic/bash/agent` (owner decision 04/12): the LA1 pilot factory and the
// command-site analysis, kept out of the default entry.
import type { AgentBash, AgentBashOptions, Bash, CommandAnalysis } from "./core.js";

export type {
  AgentBash, AgentBashOptions, AgentExecOptions, AgentExecResult, CommandAnalysis, CommandSite, ExecMetrics,
} from "./core.js";

/** Creates the sealed pilot shell over `/input` and `/scratch` (spec LA1 5.1). */
export declare function forAgent(options: AgentBashOptions): AgentBash;

/** Reports the command sites of a script without running it, for any shell of the same entry (spec LA1 5.4). */
export declare function analyze(bash: Bash | AgentBash, script: string): Promise<CommandAnalysis>;
