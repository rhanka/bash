export interface ExecResult {
  stdout: string;
  stderr: string;
  exitCode: number;
  stdoutKind?: "text" | "bytes";
}

export interface CommandContext {
  fs: {
    readFile(path: string): Promise<string>;
  };
  cwd: string;
  env: Map<string, string>;
  exportedEnv?: Record<string, string>;
  stdin: string;
  limits: Record<string, number>;
  signal?: AbortSignal;
  exec?(
    command: string,
    options: {
      cwd: string;
      env?: Record<string, string>;
      replaceEnv?: boolean;
      stdin?: string;
      stdinKind?: "text" | "bytes";
      args?: string[];
      signal?: AbortSignal;
    },
  ): Promise<ExecResult>;
}

export interface Command {
  name: string;
  trusted: false;
  execute(args: string[], ctx: CommandContext): Promise<ExecResult>;
}

export interface LazyCommand {
  name: string;
  trusted: false;
  load: () => Promise<Command>;
}

export type CustomCommand = Command | LazyCommand;

export interface VirtualSystemOptions {
  nproc?: number;
  memTotalBytes?: number;
  uptimeSec?: number;
  user?: string;
  group?: string;
  hostname?: string;
}

export interface CompanionOptions {
  include?: string[];
  exclude?: string[];
  eager?: boolean;
  virtualSystem?: VirtualSystemOptions;
}

export function prefixCommands(options?: CompanionOptions): CustomCommand[];
export function sysCommands(options?: CompanionOptions): CustomCommand[];
export function utilCommands(options?: CompanionOptions): CustomCommand[];
export function companionCommands(options?: CompanionOptions): CustomCommand[];
export function getCompanionCommandNames(): string[];
