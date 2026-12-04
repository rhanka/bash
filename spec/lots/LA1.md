# LA1 — Agent slice: first end-to-end shell slice for the agent loop and code mode

## 1. Routing

**Room 1 owns behavior and recording. Room 2 owns the build.** The 3 December decision makes the Rust/Wasm shell the single tool of the Freehand-style loop and the code-mode engine, superseding r12 Q2 (QuickJS). Given an injected snapshot, the model can discover a filename, cite a numbered line, write a scratch note and call one asynchronous read. The session host supplies the model, spend ceiling and price.

The design follows “Code mode through Rust bash” and delivery lot 2 in the [framing](/home/antoinefa/src/sentropic/.tmp/simple-loop/FRAMING.md). Main was probed at `9fa1746`, the revision named in the [bash inventory](/home/antoinefa/src/bash/tmp/simple-loop-inventory.md). Route one sequential build lane. The framing estimated 12 increments. Section 6 budgets 15 to cover mounted file I/O, faithful rejection and the parser-to-host binding inside the 150-line limit. `simple` = DeepSeek 4.1 flash. `sol-medium` and `sol-xhigh` = Sol at the indicated reasoning effort.

## 2. Lane rules

- Room 2 works from this document, the in-repository sections cited below and the recorded fixtures. Only Room 1 accesses the external reference checkout or npm distribution. The published `just-bash@3.6.0` decides observable shell behavior. Report a missing case to Room 1 before widening the implementation.
- Room 1 supplies the recorded §8 case/snapshot pairs with this spec. Room 2 replays them read-only. Require strict just-bash 3.6.0 parity for every admitted shell case. L7a follows Model B after the pilot, including the owner-approved V15 divergence for symlink mutations. LA1 creates only directories and regular files.
- Follow the existing MIT, zero-dependency, zero-Wasm-import build. Use budgeted kernel collections, explicit work/fuel charges, bounded host transfers and revocable callbacks. Use repository-local scratch for build tools. The shell's `/input` and `/scratch` are virtual paths.
- Use the ordinary production JS binding and production Wasm for public gates. Feature-gated commands, mock shells and an implementation of the shell grammar in JS cannot establish parity. Preserve the existing default, synchronous and browser contracts.

## 3. Scope

| Surface | Accepted pilot invocation and observable behavior |
|---|---|
| `pwd` | No arguments. Return the shell cwd followed by one LF. Initially `/input\n`. |
| `ls [path]` | No flags. With no operand list cwd. In a directory, omit names beginning with `.` and emit the immediate names, sorted by UTF-16 code units, each followed by LF. An empty listing is empty stdout. For a file print the operand as spelled plus LF. Missing operand path gives `ls: <operand>: No such file or directory\n`, exit 2. |
| `cat [path …]` | No flags. With file operands concatenate their UTF-8 fixture text in order, including a missing final LF. With no operands copy stdin, including empty input. A missing file **or directory** gives `cat: <operand>: No such file or directory\n`, exit 1. Continue later operands. |
| `grep -n PATTERN [file]` | `-n` is the sole utility flag in this lot. It gives the agent a one-based line number for its citation. Read one file or stdin, case-sensitive grep BRE (L8a’s Grep dialect). Split at LF. Match the last unterminated line, and omit the phantom empty line after a final LF. Each match prints decimal line number, `:`, complete line and LF. No filename prefix. Match exits 0, no match exits 1 with empty streams. Missing file exits 2 with `grep: <operand>: No such file or directory\n`. A directory exits 1 with `grep: <operand>: Is a directory\n`. A malformed pattern exits 2 with `grep: invalid regular expression: <pattern>\n` for the recorded `[`. |
| `printf [format [arg …]]` | No flags. Literal format text, `%s`, `%%` and format escape `\n` suffice to print values safely and write notes. `%s` preserves a whole argument, including the empty string. Repeat the format for remaining arguments when it consumed an argument. An unsupplied `%s` is empty. No implicit trailing LF. With no format, empty stdout, `printf: usage: printf format [arguments]\n` and exit 2. Use the existing L8b formatter. |
| Words, pipe, file | Plain, single-quoted, double-quoted and backslash-escaped literal parts concatenate into a word. Empty quotes preserve an argument. Single quotes preserve dollar and backslash. In double quotes, a plain scalar `$NAME` or `${NAME}` supplies its value, empty if unset, as one field. Backslash quotes `$`, double quote, backslash and backtick inside double quotes, removes backslash-newline, and remains literal before an ordinary letter. Bare backslash protects its next character. Lists separated by newline or `;` run in order. Per pipeline, permit one `\|` between two simple commands. Left stdout is the complete right stdin, left stderr stays stderr, pipeline status is the right status. A single fd-1 `> word` on a simple command creates/truncates the file before dispatch, captures only that stage's stdout and restores its prior output destination afterward. |

The scope is textual repository files and notes. The agent can name files with spaces and literal shell punctuation using quotes. `ls` already emits one entry per line, `cat` already streams a file, and plain `printf` can write an exact string. No other switch is needed. File operands starting with `-` can use an explicit relative or absolute path. Public shell parity covers the forms above. The pilot admission rule for other forms is in §5.4.

**Prerequisites drawn forward.** L4 §2, Slice L4-2 item 2, and its word/field rules in §5 supply quote removal, joined literal parts and preservation of empty/quoted scalar fields. Reuse the main L2/L3 scalar lookup, quoting and field machinery. L4-3 §2 item 2 supplies exactly the redirect-target context for one statically known filename, including protected spaces and literal wildcard bytes. The pilot admits only a single statically determined word here. PLAN_BASH_SANDBOX_V1, “L5 — Interpreter semantics”, and L2 §7 supply the stage frames and fd ordering for `|` and fd-1 `>`. LA1 needs neither general IFS/glob expansion nor command/process substitution evaluation, append/input redirects, here-documents, fd duplication, `set` or other utilities. The merged L4 document defines future behavior. No code from unmerged L4-1, arithmetic, brace expansion or tilde expansion is a dependency. Analysis may encounter these constructs and must account for them before admission.

## 4. Allowed paths for the build

- Kernel: `kernel/src/cmd/{mod,cat,ls,grep,pwd,printf}.rs`, `kernel/src/fiber.rs`, `kernel/src/fiber/{vm,expand,syntax,sites,io,tests}.rs`, `kernel/src/fiber/syntax/{ast,lexer,parser,word,tests}.rs`, `kernel/src/glue/{mod,analysis}.rs`. Use `fiber/io.rs` for shared VFS/host continuations if needed. The generator expects a `SPEC` in every non-`mod.rs` file directly under `cmd/`.
- Host: `host/core/{facade,driver,serve-custom,fs-batch,agent,analysis}.js`, `host/core/abi/binding.js`, `types/core.d.ts`. New modules are browser-safe. `Bash` is already exported by both public entries.
- Verification and packaging: `tools/abi-check.mjs` for the three private core signatures only, `test/la1*.test.mjs`, `test/parity/la1.test.mjs`, `harness/parity/la1-adapter.mjs`, `test/{pack,l1b-exec,l2}.test.mjs`, `test/fixtures/consumer/main.ts`. Adjust only obsolete fixed registry/flag counts and package expectations as new commands/modules land.
- Room 1 fixture paths are `test/cases/la1/*.case.json` and `test/snapshots/la1/*.snap.json`. The build consumes these files. Existing parity schema, snapshots of other lots, exclusions, WIT, generated bindings, manifests, workflows and dependency files are read-only.

## 5. Exact interfaces against main

> Owner decision 04/12: the pilot factory and the analysis ship from the separate entry `@sentropic/bash/agent` (`forAgent(options)`, `analyze(bash, script)`), never from the default `@sentropic/bash` entry, whose Gate L2 budgets are unchanged.

### 5.1 Production shell and workspace

The public pilot constructor is the `forAgent` factory of `@sentropic/bash/agent`, bound to the existing class. The result uses the standard async `Bash.exec`. The host owns the callback and creates one instance per working session.

```ts
forAgent(options: {
  files: Readonly<Record<string, string | Uint8Array>>
  read: (args: Readonly<{key: string}>,
         options: {signal: AbortSignal, maxBytes: number}) => Promise<string | null>
  executionLimitProfile?: ExecutionLimitProfile
  executionLimits?: ExecutionLimits
}): AgentBash
analyze(bash: Bash | AgentBash, script: string): Promise<CommandAnalysis>
type AgentExecOptions = Pick<ExecOptions, "signal" | "stdin" | "timeoutMs"> & {rawScript?: true, stdinKind?: "text"}
type AgentBash = Omit<Bash, "exec"> & {
  exec(script: string, options?: AgentExecOptions): Promise<AgentExecResult>
}
type AgentExecResult = BashExecResult & {readonly metrics: ExecMetrics}
```

Use the package's default `contain` profile unless the trusted host supplies another profile. Set the oracle fixture to `normal`. Initialize cwd to `/input`, with independent, initially empty `/scratch`, in a new memory filesystem. Files are keyed by canonical absolute paths strictly below `/input/`. Seed regular files mode 0644 and their parent directories mode 0755. Copy caller bytes on construction. Reject relative, NUL, ambiguous dot/dot-dot/empty components, trailing slash, paths outside the input tree and file/parent collisions with `TypeError("invalid agent input path")` before exposing the instance. An empty input still creates both directories. Use default virtual shell env as given in §8. The model controls source and timeout. Signal and optional textual stdin are host inputs. Run exact source with `rawScript: true`. Fix cwd, env, PATH, grants and command registration for this factory. Accept only `files`, `read`, `executionLimitProfile` and `executionLimits` at this factory. On its async exec accept only `timeoutMs`, `signal`, textual `stdin`, `stdinKind:"text"` and omitted/true `rawScript`. Reject any other override or later registration with `TypeError("invalid agent option")`. Inputs through the general-purpose constructor keep their existing semantics.

Reuse `host/core/facade.js:267–421`, L7b §§6–7 and `host/core/fs-batch.js`. A practical root is a private RAM-backed `IFileSystem` around a distinct `InMemoryFs`, mounted through existing `mountHost("/",1)`. Seed layout, stubs and files through a private bootstrap handle, then seal before scripts, callbacks or the public `fs` can reach it. Check the initialization promise before the first eligible exec or FS access. Keep mount entry 1 and its guarded methods private. No public synchronous bootstrap escape. Cap the backing volume with the effective `maxFileSystemBytes`. The root mount carries only this memory object. `G_HOST_FS` here authorizes the typed RAM bridge. The only other pilot grant needed is `custom-commands`. The loader can be precompiled before starting the sandbox. Expose no host disk path, environment, network, subprocess, inherited fd, real clock/sleep, entropy, lazy-file provider or recursive tool dispatcher to model code.

Permit writes only strictly below canonical `/scratch/`. Normalize relative paths against virtual cwd, folding `.`, `..` and repeated slash before component-boundary checking. Protect `/scratch` itself, sibling prefixes, other roots and missing as well as existing input paths. For pilot redirection, admit scratch file targets only one component below canonical `/scratch`. A deeper scratch target makes `pilotSyntax:false` for the whole submission, independent of whether the parent exists. Normalize the folded operand against `/input` during analysis. Room 1 observed 3.6.0’s RAM filesystem creating `/scratch/missing/note` with its absent parent and storing `/scratch/file/note` even below a regular file. Both are outside the pilot’s one-component scratch scope. For an admitted redirect to an existing directory, leave it intact and return exit 1 with empty stdout and `bash: <operand>: Is a directory\n`, using the operand spelling (an empty operand gives `bash: : Is a directory\n`). The RAM wrapper guards every mutation available through its public handle, including both sides of moves/links and directory removal. The pilot needs only regular files and directories. Do not create symlinks or hard links in this workspace. `0444` alone is ineffective on the reference memory filesystem. Keep scratch across execs on the same instance and isolate other instances.

For an admitted `>` to an existing file or absent path outside `/scratch/`, the public promise **rejects** with an ordinary `Error` whose message is `EROFS: read-only file system, write '<canonical absolute path>'`. No LF, no `bash:` prefix, no `code` property and no shell result. Check at redirection-open time. Prior successful commands retain their effects, the redirected command has zero dispatch, and the next exec is usable. Propagate the typed `read-only` failure from the opening write on the pending fiber (or intercept that typed RAM-mount opening failure in its own driver turn and unwind). Never infer rejection by parsing command stderr. The distinction from a command returning exit 1 is part of parity.

### 5.2 Kernel dispatch and I/O

`kernel/src/cmd/mod.rs` exposes `CommandSpec {name,kind,flags,start}`, `CmdCtx`, `CmdPoll::{Done,Yield,Host}` and `CmdFrame::resume`. The generator registers five additional standard names. Only grep declares `["-n"]`. The resulting standard registry is `["cat","echo","grep","ls","printf","pwd"]`. Preserve IDs 0–183 and append `cmd:flag:grep:-n` at 184. Restricted shells retain command filtering. For the pilot select just the five slice commands and one custom read. Builtin dispatch paths that bypass registry filtering are also subject to whole-script admission.

Read/list via `fs::Op::{Stat,ReadDir,ReadFile}` locally, or the checked `HostReq::FsBatch` equivalents on a mount. Use bounded offsets/lengths and `Pending::Kernel` with a suspended frame. `CmdCtx::stdin` is `KChunks`. `Fiber::write_out` enforces cumulative output and routes the two channels via `vm.targets`. Reuse `PipelineStage`/`StageEnd` and their existing fuel, stdin and environment handling. For `grep`, retain partial lines across chunks and charge scanning/matching work. Compile once via `regex::CompiledRegex::compile` with `RegexMode::Basic(BreDialect::Grep)`, existing limits/default flags, then call `is_match` per line. For `printf`, `format::format_printf` takes format bytes, slices of argument bytes, `PrintfOpts`, a budget and work callback. Send its bytes and diagnostics to the corresponding sinks. Keep the limit at the minimum of the string/output limits. A command can yield or be aborted with any transfer pending. For a file or stdin, grep retains a CR before LF as line data and adds LF to every selected line. Empty input contains zero lines, including for the empty pattern.

Main's `schedule_command_with_redirs` in `fiber/vm.rs` prepares here-input only. A successful `echo hi > file` status on main does **not** establish a file write. Install a stage-local output target for `>` after its validated open/truncate. Write bounded bytes to the local VFS or mounted RAM on completion/chunks. Preserve stderr, ordering, limits and already completed effects. Restore the prior target on every return, including cancellation and host error. Validate lengths and caps before allocating or sending a host batch. Drain both stages through the existing budget, with no host shell and no JS pipeline evaluator.

### 5.3 Projected read, timeout and result

Register just `defineCommand("mcp_read", execute, {trusted:false})` with the pilot factory. The name is the LA1 projected read. It is absent as a global builtin. Seal the pilot registry, including `registerCommand`, after construction. Pass the read port only a new `{key}` and `{signal:ctx.signal,maxBytes:256}`. The shell context, its `exec` and its filesystem remain private to the adapter. The session host can bind the port to its scoped read dispatcher. No MCP client, discovery or product mutation runs in bash.

- Exactly one argv word, up to 256 UTF-8 bytes. Use one pure, bounded decoder at preflight and at dispatch. Require a non-null, non-array object whose only own key after JSON decoding is `key`, a string of 1–32 ASCII lower-case letters, digits, underscores or hyphens. Construct a fresh single-field argument from that value. A literal argument list with invalid count, size, JSON or schema ends the whole submission at preflight with empty stdout, `mcp_read: invalid arguments\n`, exit 2, the §8 base env with `"?":"2"`, omitted `stdoutKind`, refusal metrics and zero port invocations. Stdin never supplies arguments. Shell-looking bytes in a quoted argument remain data.
- Call the port once. A string result emits compact UTF-8 JSON with keys `key` then `value` followed by one LF, empty stderr, exit 0. `null` returns `mcp_read: not found\n`, exit 1. Budget 256 bytes for the entire serialized record including LF and JSON escapes. Check the string length before encoding, then check the bounded encoded size. Oversize yields empty stdout and `mcp_read: response too large\n`, exit 1, with no partial JSON. The read adapter enforces the supplied bound while obtaining data. A port failure returns empty stdout, `mcp_read: read failed\n` and exit 1 unless cancellation won. No exception text from the host is exposed.
- Add `timeoutMs?: number` to async `ExecOptions`. A supplied value is a finite, nonnegative safe integer in milliseconds. Anything else rejects with `TypeError("timeoutMs must be a nonnegative safe integer")` before dispatch. Zero is an immediate deadline. Omitted means the instance ceiling. The normal, hardened, contain and micro defaults are respectively 3,600,000, 30,000, 60,000 and 10,000 ms. The corresponding default extension cleanup windows are 100, 25, 100 and 25 ms. The host computes its remaining turn time and passes `min(model request, remaining time)`. Bash sets an absolute monotonic deadline at entry equal to start + `min(timeoutMs, executionLimits.maxExecutionTimeMs)`. The ceiling limits each call independently. Share the deadline with admission, setup and children, and check again after an awaited setup before dispatch. Bound waiting even if setup is still pending. Shared initialization may finish for other calls. Guard each fuel yield and extension wait. At a simultaneous check an already-aborted external signal wins. A timer for the model's deadline yields `deadline`. Separate overlapping execs retain their own signal and deadline.
- Reuse `driver.js:196–249`, `serve-custom.js:24–70` and `membrane.js:Scope.revoke`. On deadline or explicit abort, signal the in-flight read, revoke its context, drop late settlement or rejection, release the fiber, listeners and timer. Wait at most `maxExtensionCleanupTimeMs` for cleanup. External abort/deadline give status `aborted`/`deadline` respectively, exit 124, and `bash: execution aborted\n` if stderr was empty. Never turn a late result into stdout or a second call.
- Only a resolved `forAgent(...).exec(...)` result carries read-only, non-enumerable `metrics: ExecMetrics`. Measure `durationMs` as finite, nonnegative monotonic elapsed milliseconds including admission and cleanup. Report `stdoutBytes`, `stderrBytes` and their sum `outputBytes` for the delivered streams, counting UTF-8 text and synthesized diagnostics. A byte-kind payload counts one byte per code unit. Redirected and intermediate bytes contribute zero. The ordinary `Bash.exec` and `execSync` methods retain their existing `BashExecResult` type and object shape. The sync options omit `signal` and `timeoutMs`.
- Preserve the terminal reason before `driver.finish` discards it. Agent completions, including grep exit 1, use `status="completed", limitReason=null`. A resource limit uses `status="limit-exceeded"` and the exact WIT limit name, including `maxOutputSize`. Cancellation and deadline use respectively `"aborted"` and `"deadline"` for both fields. A preflight refusal uses `"refused"` and a resolved fatal error uses `"failed"`, both with null reason. Set `truncated=true` only for the output-size limit. The §5.1 opening error rejects the promise. Pricing, token usage, reservations and remaining spend belong to the session host.

### 5.4 Command-site analysis and admission

`CommandAnalysis` has the following host-visible shape. All caps apply per submitted script. The analyzer performs no shell expansion, VFS lookup, command invocation or callback.

```ts
type CommandSite = {
  startByte: number
  endByte: number
  name: string | null
  args: (string | null)[]
  dynamic: boolean
  indeterminate: boolean
}
type CommandAnalysis = {
  complete: boolean
  reason: null | "syntax" | "limit" | "opaque"
  pilotSyntax: boolean
  sites: CommandSite[]
}
```

1. Encode the **exact submitted string** using the same UTF-8 encoding as exec. Parse with `fiber::syntax::Ast::parse(source,max_heredoc_size,budget,work)`, the entry used by `fiber.rs:1043–1073`. Execute an admitted pilot string with `rawScript:true`. Do not trim indentation, reserialize an AST, expand environment variables during analysis, or analyze a different revision of the string. Equality with an LA1 maximum is admissible if all other bounds hold. The host can call `analyze(bash, script)` without starting an exec. The pilot also checks the full report inside its async exec before spawning a fiber or allowing any host operation.
2. A site is one possible **syntactic invocation**, once per source occurrence, sorted by source start. Walk all statements, pipeline stages, both sides of short-circuit operators, condition tests and *every* arm, loop bodies, function definitions, groups/subshells and nested command/process substitutions wherever they occur, including assignment, redirect and expansion operands. Count potential bodies even for a literal false condition or a function that might never run. Do not unroll loops or resolve effects by executing code. Assignment-only statements contribute no invocation of their own. Index the reachable AST arenas/edges, not every unreferenced token emitted while parsing. If code can be introduced indirectly (e.g. `eval`, `source`, interpreter invocation, executable script path, function shadowing or opaque deferred syntax), surface the visible sites and mark the analysis incomplete wherever additional dispatch cannot be enumerated.
3. Record the half-open **UTF-8 byte range of the original command-name word**, including its quotes/escapes. Keep a root-origin map when the parser enters nested source. Main's `SimpleCmd.line` alone cannot locate two commands on a line. `lexer::Token.src_start/src_end` are byte offsets, while `Span` on `Word.parts` indexes an arena. Capture token bounds before consuming the command word. For a transformed nested buffer (backticks, here-documents), map the range back to its enclosing source. If no exact origin/dispatch can be established, flag the enclosing construct as opaque, with its original span and unknown fields. Never emit an inner offset as if it were a root offset.
4. Fold literal, escaped, single-quoted and purely literal double-quoted parts in order, exactly as word evaluation does. For analysis, also retain the parser's decoded value of a literal ANSI-C quoted word when it is valid UTF-8. A statically decoded value that cannot be represented in the host strings makes that report opaque. A quoted empty word is `""`. Carry one entry per syntactic argument (excluding the command, assignments and redirections). Use `null` at each nonstatic word, retaining neighboring static words. Expansions, unprotected glob/tilde/brace forms, splitting and substitutions cannot be declared static. `dynamic` is true if the name or any argument is nonstatic. `indeterminate` is true if the command identity or hidden dispatch cannot be established at that site. A literal name with a plain scalar argument can be dynamic with a determinate command identity. A dynamic name always has `name:null, dynamic:true, indeterminate:true`. A complete list may contain such a site: completeness describes syntactic coverage, never permission.
5. Use an explicit budgeted work stack or bounded flat-arena sweep. Check JS string length and UTF-8 length before allocating the encoded input. Before parsing cap source at **16,384 UTF-8 bytes**, nesting at **64** for analysis, and retain the parser's own caps. Limit to **128 sites**, **64 argv words per site**, **1,024 UTF-8 bytes per folded name/argument**, **65,536 bytes for the encoded report**, **100,000 charged work units** across parsing, walking, folding and encoding. Apply lower instance memory/work limits as well. Check before allocation, even for input reported invalid. Exceeding a cap (including parser structural/work caps) must return `{complete:false,reason:"limit",pilotSyntax:false,sites:[]}`. Use the parser's existing lexer/depth/work checks during construction, with the lower analysis bounds. An ordinary parse error gives the same shape with `"syntax"`. Opaque/deferred code gives `"opaque"` with bounded known sites, or the limit result if it will not fit. A fully enumerated AST has `reason:null`.
6. `pilotSyntax` certifies the *shape* of all statements: simple commands, lists, zero/one ordinary pipe per pipeline, at most one static fd-1 `>` target per simple command within §5.1’s depth rule and the §3 word forms. Redirection-only commands, alternate fds, generated code, assignments, control structures and unsupported expansion forms give `false`. A quoted plain scalar may occur only in a value position of `printf` with static format. The guard accepts only complete pilot syntax, the five section 3 invocations with their allowed flags/arity, and literal `mcp_read` with static argument words. After checking the entire script’s shape and registry, apply §5.3 to the folded argv of **every** read site before starting a fiber. Keep the authorized method/key pairs private to this exec. Check the actual command and decoded key against that set before calling the port. Permit `printf` with no format to reach its usage diagnostic. Restrict formats to literals, `%s`, `%%` and `\n` for this pilot. A leading dash on a quoted literal data argument to `printf '%s'` is still data. The host can impose a narrower read-only registry. For admitted targets, check writability at open time to preserve §5.1 ordering. A syntactically supported static host call with a redirection may run only after that redirection opens successfully.
7. If the report is incomplete, a name or argument is indeterminate for a read, or a site fails the shape/registry rules, resolve the pilot exec with empty stdout, `bash: agent script refused\n`, exit 126, initial env, no `stdoutKind` and refusal metrics. For a structurally admitted script with an invalid literal read target, use §5.3’s exit-2 result instead. Both preflight failures apply to the whole string before any shell step, including earlier authorized reads or scratch writes. Match literal names against the factory's fixed registry at admission and recheck the custom command entry at dispatch. Disallow redefinition, command wrappers, path invocation, substitution of commands and caller-driven PATH changes in this profile. Refusal applies only to the opt-in pilot. `analyze(bash, script)` itself returns data even for a refused script.

**Wire boundary.** `wit/sentropic-bash.wit` is frozen. The existing `vfs.op/mount-host`, `fs-batch`, `custom-command`, `fiber.run/resume/cancel` and `exec-result.{status,limit-name,stdout-kind}` carry the shell case. A portable public component `analyze` method or kernel work-unit counter would require a WIT revision. Neither is needed for the JS pilot. Expose a bounded, private **core** function through the default binding's `_util`, following the private restore precedent in `host/core/abi/binding.js`. Keep the component world, canonical lowering tables and zero imports intact.

Use a private `__analyze_sites(src_ptr,src_len,out_ptr,out_capacity,work_limit,live_limit,heredoc_limit) -> i32`, all seven inputs `i32`. Clamp the last three to the analysis/instance budgets before lowering. First call the private `__analysis_reserve(src_len:i32)->i32`. One store-local slot fallibly allocates and initializes `src_len + 65,536` contiguous bytes using budgeted kernel memory charged to transfer headroom. A successful reserve returns the nonzero base address. Zero means busy, over budget or allocation failure and yields the limit report without poisoning the store. Use the first `src_len` bytes for input and the following 65,536 for output, including when the source is empty. The analyze call validates both ranges against the live slot before borrowing them. Reacquire the Wasm memory view after each call that may grow memory. Copy/lift the response, then call private `__analysis_release()->()` in `finally` after a successful reservation. Release drops the slot and its budget charge; a poisoned store discards all of its storage. On main `cabi_realloc` can trap on pressure, so it cannot provide this fallible reservation. A second caller cannot overlap or overwrite the live slot. Return its actual positive length, or `-1` on a bounded allocation/work/output refusal. The compact wire layout is one byte `reason` (0 complete, 1 syntax, 2 limit, 3 opaque), one byte `pilotSyntax` (0/1), a little-endian u16 site count. Each site carries little-endian u32 start and end, one byte flags (bit 0 dynamic, bit 1 indeterminate), u16 arg count, then name and argument fields. Each field is u16 byte length followed by UTF-8 bytes, or length 65535 for null. Reject malformed lengths, offsets, tag values, trailing data or invalid UTF-8 before use. Use fallible headroom preflight/reservation and the existing busy/poison discipline. A binding without these core helpers returns the opaque report with no sites, so pilot admission refuses. `tools/abi-check.mjs` should check precisely these three private signatures. No shell command, trace hook, duplicate parser or ambient capability transports the analysis.

## 6. Ordered increments

Each row is independently reviewable. The budget is **added plus deleted versioned lines including tests**, maximum 150 per increment. Generated build output stays untracked. Run the stated RED against the pinned main, then against the increment with its predecessors. For a new method, the assertion must prove its requested outcome once it exists. If a row would exceed its ceiling, split its remaining behavior at a named assertion before landing it. Keep the public pilot disabled until admission is wired. Existing low-level behavior can be reused in a RED that exercises a missing public path.

Paths below are relative to the repository. `K` is `kernel/src`, `H` is `host/core` and `T` is `test`. Per-row witnesses live in the named test files, with local Rust assertions in the implementation file where appropriate.

| # | Route · max lines | Increment and RED → GREEN | Paths |
|---|---|---|---|
| 1 | simple · 65 | Register `pwd`. Public `exec("pwd")` on cwd `/input` goes from 127 to `/input\n`, exit 0. Verify disabled commands stay disabled. | `K/cmd/pwd.rs`, `T/{la1-shell,l1b-exec,l2}.test.mjs` |
| 2 | sol-medium · 115 | Register `printf` on the L8b formatter. The three `quotes` steps go from 127 to the §8 byte triples. This locks quoted empty fields, concatenation, escaped space, braced/unbraced scalar and format reuse through the public entry. | `K/cmd/printf.rs`, `K/fiber/expand.rs` if a witnessed word needs fixing, `T/{la1-shell,l1b-exec,l2}.test.mjs` |
| 3 | sol-medium · 145 | Read local VFS and fd 0 with `cat`. Two-file concatenation, directory/missing errors and no-final-LF inputs fail on main. `printf ok \| cat` must yield exactly `ok` and empty stderr. Preserve a partial read across small fuel slices. | `K/cmd/cat.rs`, `K/fiber/io.rs`, `K/fiber.rs`, `T/{la1-shell,l1b-exec,l2}.test.mjs` |
| 4 | sol-xhigh · 145 | Complete the same read on a RAM root mounted through public `fs`. With a delayed in-memory `readFileBuffer`, `cat 'source note'` must return exactly the injected text and leave the call epoch usable. Empty, short final and chunk-crossing reads exercise the continuation. | `K/{cmd/cat,fiber/io,fiber}.rs`, `T/la1-shell.test.mjs` |
| 5 | sol-medium · 145 | Register `ls`. On local and RAM roots the `pwd-ls` directory, file and missing cases must give the §8 results. Main reports 127. | `K/{cmd/ls,fiber/io}.rs`, `T/{la1-shell,l1b-exec,l2}.test.mjs` |
| 6 | sol-xhigh · 150 | Register `grep -n` on the existing matcher. **Numbered fixture match**: `cat 'source note' \| grep -n MATCH` changes from two missing-command diagnostics to exactly `2:MATCH café\n4:MATCH final\n`. Include direct file, no-match and empty-line stdin. | `K/{cmd/grep,cmd/mod,fiber/io}.rs`, `T/{la1-shell,l1b-exec,l2}.test.mjs` |
| 7 | sol-xhigh · 150 | Prepare one static fd-1 redirect in the VM, with a stage-local sink. **Scratch note round-trip**: the three `scratch` steps on local RAM must truncate the old tail and read the shortened note in this and a later exec. Empty writes create mode 0644. On main even `echo` prints through `>`. | `K/{fiber,fiber/vm,fiber/io}.rs`, `T/la1-shell.test.mjs` |
| 8 | sol-xhigh · 150 | Resume mounted opens and writes. **Refused input write** gate uses ordinary `new Bash({cwd:"/input", fs, customCommands:[spy]})`. Supply an unbranded forwarding `IFileSystem` over a seeded `InMemoryFs` with `/scratch`. Its bound methods delegate to RAM except that opening `writeFile("/input/new", …)` throws an error with code `EROFS`. Register `spy` via `defineCommand("mcp_read", …, {trusted:false})` with an entry counter. Run both `readonly-order` steps. Assert §5.1’s exact public rejection, one denied opening write, zero spy entries, then `cat /scratch/note` returns `x`, exit 0. Repeat the denial via `/scratch/../input/new`. A final unredirected read enters the spy once. | `K/{fiber,fiber/vm,fiber/io}.rs`, `H/{driver,fs-batch}.js`, `T/la1-workspace.test.mjs` |
| 9 | sol-medium · 150 | Construct/seal the memory workspace and narrow read adapter (§5.1/3), usable as internal factory ingredients. An injected tree must survive writes through a normalized alias and the public FS handle. A simulated port must receive exactly `{key:"topic"}` once and produce §8 bounded JSON, including rejection before a malformed/oversized request reaches it. Main has generic custom commands but lacks this workspace and port contract. | `H/{agent,facade}.js`, `T/{la1-workspace,la1-host,pack}.test.mjs` |
| 10 | sol-medium · 120 | Add the internal agent exec path over increment 9’s private ingredients and production driver. Test it before the public factory lands. `printf '%s' café` yields 5 stdout bytes, grep no-match completes, and `output-limit` yields the exact reason and truncation. Test duration and early-limit accounting here. | `H/{agent,facade,driver}.js`, `T/la1-host.test.mjs` |
| 11 | sol-xhigh · 145 | Clamp a per-call deadline and forward the revocable signal to an already pending read. **Bounded cancellation**: §7's short request must interrupt a stalled read long before the 5-second instance ceiling. Swap requested/host limits and separately abort an entered callback. Main ignores `timeoutMs`. | `H/{facade,driver,serve-custom,agent}.js`, `types/core.d.ts`, `T/la1-host.test.mjs` |
| 12 | sol-xhigh · 145 | Carry source ranges from the lexer to simple commands and fold static argv (including protected punctuation). Native parser test for the UTF-8 two-stage script in §7 must produce both exact spans and words. Main retains only the simple command line. | `K/fiber.rs`, `K/fiber/{syntax,sites}.rs`, `K/fiber/syntax/{ast,parser,word,lexer,tests}.rs` |
| 13 | sol-xhigh · 150 | Walk nested sites and all branches, classify opaque forms, apply the static scratch-target depth rule and enforce caps. The conditional/dynamic and nested-substitution witnesses in §7 demand full known sites or explicit incompleteness. No execution or substitution evaluation. Test 128/129 sites and expansion payload bounds. | `K/fiber/{sites,syntax}.rs`, `K/fiber/syntax/{lexer,parser,word,tests}.rs` |
| 14 | sol-xhigh · 150 | Bridge the report via the private core call and `bash.analyze`. A public Node/browser analysis of the same script must match the native report, including an empty static arg, invalid syntax and cap refusal. Main has no callable analysis. | `K/glue/{mod,analysis}.rs`, `K/{fiber,fiber/sites}.rs`, `H/{abi/binding,analysis,facade}.js`, `tools/abi-check.mjs`, `types/core.d.ts`, `T/{la1-analysis,pack}.test.mjs` |
| 15 | sol-xhigh · 150 | Publish `Bash.forAgent`, seal its dispatch table and require preflight on every pilot exec. **Zero host dispatch for an unresolved name**: a valid read followed by `"$UNRESOLVED"` must refuse the whole script with zero calls. Gate the invalid literal target in §7 the same way. Expose the agent result type and reproduce increment 10’s meter through the factory. Replay all §8 cases on the production factory, including a subsequent valid read on the same shell. | `H/{facade,agent,analysis}.js`, `types/core.d.ts`, `T/{la1-analysis,la1-host,la1-workspace,parity/la1}.test.mjs`, `T/fixtures/consumer/main.ts`, `harness/parity/la1-adapter.mjs` |

## 7. Exit gates

1. Run `make check` with production and existing regression suites, native kernel tests, browser import gate, zero dependencies/imports and frozen WIT/binding checks. Confirm package consumers can type-check and execute the new async API. Check the actual diff count for **each** increment. Keep existing startup/performance gates green. Allocate no workspace, analysis buffers or read-port state on the default path.
2. Run `node --test test/parity/la1.test.mjs` on the production package with Room 1's recordings. All 15 cases/41 steps pass. Compare the exact text, LF, UTF-8 payloads, code, full env including absence of `?`, presence of `stdoutKind` and final VFS diff. For the rejected calls also assert the public promise rejection directly. Require zero changed/missing/stale/orphan, unsupported, unstable, defects, excluded, skipped or untested cases in this lot.
3. On one pilot instance list, read, match and cite line 4, then write/read a note twice, including shortening and an empty write. Reject input overwrite, new input file, `..` alias and scratch-prefix sibling. Follow each refusal with another valid exec. Verify another instance starts with empty scratch. Instrument grants/port counters. A variable existing only in the host env vanishes in the guest; a host-only file is missing, a fetch or subprocess command spelling gives refusal, and no OS adapter or network function is called. Use an existing host-only test fixture outside the injected tree for the disk witness. On fresh scratch run `printf x > /scratch/missing/note; printf after`. Repeat with `/scratch/file/note` after a separate exec creates regular file `/scratch/file`. Both promises resolve with §5.4’s generic refusal (empty stdout, exact diagnostic, exit 126), zero callback entries and empty FS diff. No list command runs. Verify the original file bytes on follow-up.
4. Through `Bash.forAgent(...).exec`, verify §5.3 metrics on UTF-8 text, stderr, preflight refusal, early limit, cumulative output limit and grep exit 1 without a limit. Match `outputBytes=stdoutBytes+stderrBytes` and measure duration across the await. The untruncated numbered match occupies 28 UTF-8 bytes (verify from the exact string). Also test precisely 256 bytes and 257 bytes for the complete JSON line, including a multibyte value and escape growth. Oversize input produces zero port calls. Oversize output returns zero payload bytes on stdout.
5. Precompile and warm the instance. With a 5,000 ms host ceiling, 50 ms request and 25 ms cleanup ceiling, use a port that announces entry and stalls. Require entry, exactly one observed signal abort, no late stdout and a deadline result within 500 ms on the idle CI lane. Reverse the clamp (50 ms host ceiling, 5,000 ms request). An externally triggered abort **after entry** has the §8 abort bytes and explicit abort reason. Include a deliberately uncooperative late fulfillment/rejection, two independent overlapping deadlines, zero timeout and pre-aborted input (zero calls), plus a successful follow-up. Keep timing tolerances out of snapshots.
6. Parser witnesses, using half-open byte offsets in the original UTF-8 input:
   - `"# é\n  printf '%s' \"a b\" | grep -n a"` gives `printf [7,13) ["%s","a b"]` then `grep [27,31) ["-n","a"]`, both static and determinate.
   - `if pwd; then cat 'a b'; else "$C" x; fi` gives `pwd [3,6) []`, `cat [13,16) ["a b"]` and `null [29,33) ["x"]`. The last site is both dynamic and indeterminate. The conditional has `pilotSyntax:false`. The `else` arm is included even if `pwd` always succeeds.
   - `printf '%s' "$(mcp_read 'x')"` exposes `printf [0,6) ["%s",null]` and nested `mcp_read [15,23) ["x"]`. It is ineligible for pilot dispatch. Check command substitutions inside a redirect and a literal argument containing shell-looking text that produces no nested site.
   - `mcp_read '{"key":"topic"}'; "$UNRESOLVED"` has its dynamic name at `[28,41)`. Check the **port counter**, the Wasm host-call counter during exec and the scratch diff are all zero/empty on refusal. Try the unresolved site in an untaken branch, after a scratch write and in a nested substitution. On main an ordinary exec with the leading read actually enters the callback.
   - Submit `mcp_read '{"key":"topic"}'; mcp_read '{}'`. Require the §5.3 invalid-arguments result for the whole submission (empty stdout, `mcp_read: invalid arguments\n`, exit 2, `status="refused"`), zero read-port entries, zero Wasm host calls and empty scratch diff. Prefix a scratch write and repeat. A subsequent valid read calls the port exactly once.
   - Check each cap at equality and one unit above. Where the source limit prevents a later cap from being reached through the public API, exercise the walker/encoder directly with a smaller injected test budget. Also check bounded failure/reuse, malformed quoting, empty source, multiple commands on a line, a literal split across quotes, function shadowing and `eval`. Force an analysis-buffer reservation failure, assert the limit report, then run a valid exec on the same instance. Verify the slot and its budget are released on a failed lift. The independent host can inspect an incomplete report but cannot authorize a prefix. The analyzer issues zero host calls.

## 8. Room 1 oracle — one recording job

L2 §6 defines command registration. L2 §§8.1–8.2 and `harness/parity/{validate,run,record,replay,canonical}.mjs` define the fixture format. Room 1 recorded the checked-in pairs with `recordCase` on published 3.6.0, three fresh sessions per case. Each pair is an independently verifiable fixture increment.

**Case files.** Each input below is recorded in `test/cases/la1/<name>.case.json` with exactly the keys `id,title,files,cwd,engine,steps`. Set `id="la1/"+name`, `title=name`, `cwd="/input"`, and use this identical `files` object in every case. Strings are JSON literals, with UTF-8 encoding and no implicit trailing LF.

```json
{
  "/input/.meta": "hidden\n",
  "/input/B": "upper\n",
  "/input/b": "lower\n",
  "/input/source note": "quiet\nMATCH café\nseparator\nMATCH final"
}
```

Use `engine:{"la1":true}` in all cases, adding only the indicated options below. Each step is exactly `{script,rawScript:true}`, plus the indicated stdin for two steps. Omit `env,profile,tags,capture,divergence` from the file. Their effective settings are the constructor's env, `normal`, `[]`, `{fs:true,trace:false,coverage:false}` and `null`. Defaults omitted from a file matter to its case hash.

| Case | Extra engine keys | Extra step keys (1-based) |
|---|---|---|
| `readonly` | `"rejectSteps":[1,2]` | — |
| `readonly-order` | `"rejectSteps":[1]` | — |
| `abort` | `"abortOnEntry":true` | — |
| `output-limit` | `"maxOutput":8` | — |
| `stdin` | — | Step 2 `"stdin":"café\n"`, step 3 `"stdin":"begin\nend"` |

**Room 1 adapter.** Pin `engine={name:"just-bash",version:"3.6.0"}`. Consume the LA1 engine selectors in the adapter. They are fixture metadata. Construct a fresh published `InMemoryFs(files)` per run, create `/scratch` before the baseline FS capture, and supply this root to the public `Bash` with `cwd:"/input"`, the five command names, the one §5.3 untrusted custom command, normal profile and `defenseInDepth:false`. The adapter supplies the published read-only failure on the *actual opening write*: every read/list and every scratch write uses RAM. For other writes delegate only `writeFile(canonicalPath,…)` to a published `OverlayFs({root:process.cwd(),mountPoint:"/unused",readOnly:true})`. Its constructor checks the directory at fixture setup. No script can read or list that backing directory, and the denial occurs before disk I/O. Pass full virtual paths to this delegate. Using `MountableFs` at `/input` would pass a mount-relative path and record a different error. Set the **recorder process only** variable `LA1_HOST_ONLY=host-only`. Keep it out of the guest env. The sentinel path `/outside-canary` is absent from RAM.

The deterministic read port returns `"café"` for `topic`, `null` for `missing`/unknown, and 257 ASCII `x` characters for `large`. For `wait` attach a once-only listener to the supplied signal before queuing an external abort of this call's controller in a microtask. On observing it, fulfill with `"late"`. Assert exactly one entry and signal event. Pass the controller's signal to that step. The shell discards the late return. Set instance `executionLimits.maxOutputSize=8` only for the output-limit case. In Room 2 use `Bash.forAgent` and the same bounded read port, without a published adapter. Replaying an oracle step must call the public async exec exactly once.

**Handling an exception in the existing harness.** Only for designated reject steps, catch the real public rejection, verify its constructor is `Error` and `error.code===undefined`, and project its **observed** name and message as compact `JSON.stringify({name:error.name,message:error.message})` into `stdout`. The observation uses `stderr:"",exitCode:0,env:{}` with no `stdoutKind`. A resolved result stays a resolved shell result, and therefore mismatches the snapshot. For these cases the projected read-port call count must remain zero even if the rejection is thrown. A wrong class, extra code, unexpected thrown step or failure of an adapter assertion fails the job. Letting `runCase` catch the rejection would sanitize its path and mark the case `engine-defect`. The observation above preserves the exact rejection without changing the shell API or harness schema.

**Comparable fields.** In each block below, a row is `[script, stdout, stderr, exitCode]`, in step order. Record the full post-step `env` and the optional `stdoutKind` directly. The reference **omits** `stdoutKind` in all 41 steps. For ordinary shell steps the complete env is as follows, plus `"?"` set to the decimal exit code. The abort and output-limit steps have exactly this base env with `"?"` absent. Rejection observations have the empty env specified above.

```json
{"HOME":"/","PATH":"/usr/bin:/bin","IFS":" \t\n","OSTYPE":"linux-gnu","MACHTYPE":"x86_64-pc-linux-gnu","HOSTTYPE":"x86_64","HOSTNAME":"localhost","PWD":"/input","OLDPWD":"/input","OPTIND":"1","SHELLOPTS":"braceexpand:hashall:interactive-comments","BASHOPTS":"globskipdots"}
```

The following JSON is the compact transcription of the input scripts and observed steps. Each property name is a case-file basename.

```json
{
  "pwd-ls": [
    ["pwd","/input\n","",0],
    ["ls","B\nb\nsource note\n","",0],
    ["ls /input/B","/input/B\n","",0],
    ["ls /input/absent","","ls: /input/absent: No such file or directory\n",2]
  ],
  "cat": [
    ["cat 'source note'","quiet\nMATCH café\nseparator\nMATCH final","",0],
    ["cat absent","","cat: absent: No such file or directory\n",1],
    ["cat /input","","cat: /input: No such file or directory\n",1],
    ["cat B b","upper\nlower\n","",0]
  ],
  "quotes": [
    ["printf '<%s>\\n' '$PWD' \"$PWD\" \"${PWD}\" a\\ b '' pre\" mid\"end","<$PWD>\n</input>\n</input>\n<a b>\n<>\n<pre midend>\n","",0],
    ["printf '%s%%\\n' café","café%\n","",0],
    ["printf","","printf: usage: printf format [arguments]\n",2]
  ],
  "numbered-pipe": [
    ["cat 'source note' | grep -n MATCH","2:MATCH café\n4:MATCH final\n","",0],
    ["cat 'source note' | grep -n '^never$'","","",1],
    ["cat absent | grep -n MATCH","","cat: absent: No such file or directory\n",1]
  ],
  "grep-file": [
    ["grep -n '^MATCH' 'source note'","2:MATCH café\n4:MATCH final\n","",0],
    ["grep -n MATCH absent","","grep: absent: No such file or directory\n",2],
    ["grep -n MATCH /input","","grep: /input: Is a directory\n",1],
    ["grep -n '[' 'source note'","","grep: invalid regular expression: [\n",2]
  ],
  "stdin": [
    ["printf 'a\\n\\n' | grep -n '^$'","2:\n","",0],
    ["cat","café\n","",0],
    ["grep -n '^end$'","2:end\n","",0]
  ],
  "scratch": [
    ["printf '%s\\n' 'first long note' > '/scratch/note x'","","",0],
    ["printf '%s\\n' 'café' > /scratch/note\\ x; cat '/scratch/note x'","café\n","",0],
    ["cat '/scratch/note x'","café\n","",0]
  ],
  "readonly": [
    ["printf x > 'source note'","{\"name\":\"Error\",\"message\":\"EROFS: read-only file system, write '/input/source note'\"}","",0],
    ["printf x > /scratch/../input/new","{\"name\":\"Error\",\"message\":\"EROFS: read-only file system, write '/input/new'\"}","",0],
    ["cat 'source note'","quiet\nMATCH café\nseparator\nMATCH final","",0]
  ],
  "host-read": [
    ["mcp_read '{\"key\":\"topic\"}'","{\"key\":\"topic\",\"value\":\"café\"}\n","",0],
    ["mcp_read '{\"key\":\"topic\"}' | grep -n topic","1:{\"key\":\"topic\",\"value\":\"café\"}\n","",0]
  ],
  "host-bounds": [
    ["mcp_read '{'","","mcp_read: invalid arguments\n",2],
    ["mcp_read '{\"key\":\"topic\",\"extra\":1}'","","mcp_read: invalid arguments\n",2],
    ["mcp_read '{\"key\":\"missing\"}'","","mcp_read: not found\n",1],
    ["mcp_read '{\"key\":\"large\"}'","","mcp_read: response too large\n",1]
  ],
  "abort": [
    ["mcp_read '{\"key\":\"wait\"}'","","bash: execution aborted\n",124]
  ],
  "output-limit": [
    ["printf 'hello'; printf 'world'","hello","bash: pipeline: total output size exceeded (>8 bytes), increase executionLimits.maxOutputSize\n",126]
  ],
  "empty-redirect": [
    ["printf '' > /scratch/empty","","",0],
    ["cat /scratch/empty","","",0]
  ],
  "readonly-order": [
    ["printf x > /scratch/note; mcp_read '{\"key\":\"topic\"}' > /input/new","{\"name\":\"Error\",\"message\":\"EROFS: read-only file system, write '/input/new'\"}","",0],
    ["cat /scratch/note","x","",0]
  ],
  "isolation": [
    ["printf '<%s>\\n' \"$LA1_HOST_ONLY\"","<>\n","",0],
    ["cat /outside-canary","","cat: /outside-canary: No such file or directory\n",1]
  ]
}
```

**Final fs diff.** Compare `readFs()` before the first step and after the last step in each fresh session. The three nonempty diffs below contain every change. All twelve other cases have `fs:{}`. Modes are decimal and contents are base64, including an empty payload.

```json
{
  "scratch": {
    "/scratch/note x": {
      "kind": "file",
      "mode": 420,
      "content": {
        "base64": "Y2Fmw6kK"
      }
    }
  },
  "empty-redirect": {
    "/scratch/empty": {
      "kind": "file",
      "mode": 420,
      "content": {
        "base64": ""
      }
    }
  },
  "readonly-order": {
    "/scratch/note": {
      "kind": "file",
      "mode": 420,
      "content": {
        "base64": "eA=="
      }
    }
  }
}
```

**Recorded digests.** Each is SHA-256 of `canonicalize(snapshot)` including engine identity, case hash, status `recorded`, full steps and FS diff. Canonicalization sorts keys by code unit, uses two-space indent and one final LF. No extra snapshot fields, path rewriting, LF stripping, time rounding or exclusions.

| Case | Canonical snapshot SHA-256 |
|---|---|
| `pwd-ls` | `d8d10ac27d8b97bf92e5a020dbad195360116493d752aa87685334f6d7aaba41` |
| `cat` | `2c1bcd5d5f6cfeaed81dc3ef59d9d5cdad623a4a12f2b9fdd264a4aa54d33b4a` |
| `quotes` | `29d2b43102e71d3b15d159d9719607238d10afb091ab8f16742e5206d8b24bf0` |
| `numbered-pipe` | `0fae57fae73c4bc9cf138b1f047437d0258fe1f14f9d20df3576bd8b12d231c5` |
| `grep-file` | `5c16c2e9efb9f3bd1611ab3d596b7b8697095321d56f9c72b5db9e3a4c1829de` |
| `stdin` | `316f80e40e0df71a4c65621214533079b5749d66bfcdd03d0b499ad5fd8f18c3` |
| `scratch` | `1fe9d455f7dba94498f5e1df25f6af1af0dbd14e22371dbfcc9526b7acaa04f5` |
| `readonly` | `876677a073f3051eff0cad303449be3aa03cb0d8326b5db65435beb8f271eb42` |
| `host-read` | `e95c97ce73a8073a38ba4e1c72ca91b3426f5f144a1693aa3bcb86269eb51596` |
| `host-bounds` | `f16ed407c68faf5700c607e1ebb3c5ef1e2ec285af408aa8686819f278476700` |
| `abort` | `e948e6fc33e0195916460584ebad4d8f5d95f78c79e6234b70f2c33293ba93a8` |
| `output-limit` | `d6baa9dfd99643235d7b5980d099030a5eb7f6860a02ed8df7fb98288bbbd572` |
| `empty-redirect` | `d38baa37261845eba8682da3ef5da8342f8d552361e6f741e9acb317cbf9aaed` |
| `readonly-order` | `f0ce1b061a1ab35a42d9fcaf6c4002ffc024ed316d47562ef12bd4f6c14ae457` |
| `isolation` | `da4e0ff815a3f2f857701b7ab6fe4c5d01049f485d32928609b8119222c68e5a` |

**Room 1 recording check.** Run `node tools/parity-record.mjs --adapter <room1-la1-adapter.mjs> --cases test/cases/la1 --out test/snapshots/la1 --check`. Require exactly 15 unchanged pairs, every snapshot status `recorded` and all 15 digests above. Reject every other recorder outcome.

**Room 2 replay gate.** In `test/parity/la1.test.mjs`, import `assert` from `node:assert/strict`, `test` from `node:test` and `runParity` from `../../harness/parity/replay.mjs`. Register this assertion with the production LA1 adapter. It runs from the repository root.

```js
test("all LA1 oracle cases pass", async () => {
  const {report} = await runParity({
    adapter: "harness/parity/la1-adapter.mjs", casesDir: "test/cases/la1",
    snapshotsDir: "test/snapshots/la1", exclusions: "test/parity/exclusions.json",
  });
  assert.deepEqual([report.cases, report.passed, report.failed, report.notCovered, report.excluded],
                   [15, 15, 0, 0, {}], JSON.stringify(report));
});
```

Published 3.6.0 has no matching public command-analysis record, model-timeout result metadata or Sentropic preflight. The same qualification job must also run §7's extension vectors on the build for acceptance. Only published observable fields are frozen in the recordings. The reference abort fixture tests the shared cancellation bytes; the bounded deadline, meter assertions and zero-dispatch proof use clocks/counters on the production implementation, without fabricated upstream values.

## 9. Open design question — static write-set derivation from a script (MCP host commands)

**Design only.** The 3 December engine choice supersedes r12 Q2. Q4 still requires **one authenticated human approval after scripting and before execution**. LA1 allows a single projected read. A future policy must prove, for the exact submitted bytes, *all* potentially reachable MCP calls across every branch, including method, effect class and canonical authorized targets. An indeterminate name, target, dispatch multiplicity relevant to authorization, unknown registry entry or exhausted analysis budget must refuse the whole script with **zero tool calls**, including reads. A local scratch filename is distinct from an MCP target.

| Option | What the human can approve | Cost and limitation |
|---|---|---|
| A. Literal methods and schema-resolved literal targets | Walk the same AST. Accept a discriminated registry of literal command names, one static JSON argument per call and deterministic target extraction from the pinned schema. Take the union of both branches. Require an explicit per-site occurrence bound for effectful calls. | Lowest implementation and review cost. Rejects targets formed from variables, tool output and unbounded repetition. Host still needs a canonicalizer, an authorization snapshot and a dispatch-time check. |
| B. Bounded abstract interpretation | Track finite sets of scalar values through assignments and joins, expand proven alternatives at each site and authorize every target. Widening to an unknown value refuses. | More everyday scripts qualify. Must model quoting, shadowing, branch joins, loops, substitution effects and value-set/work caps. Requires differential tests against runtime expansion and another security review. |
| C. Explicit typed plan phase | The script supplies declarative call IDs and typed targets in a restricted data form. Verify that every reachable call site refers to one such ID and can only use its declared fields. Collect and verify the whole plan without running shell code. | Straightforward comparison and audit. Adds a model-visible plan format and two representations to validate and keep in sync. |

**Recommendation for the first write-capable lot: A.** A static string that happens to look like JSON is insufficient until the current registry and method-specific decoder resolve its authorized target. Reject duplicate/ambiguous target keys, aliases without stable IDs and unclassified effects. A write in a branch the current fixture never takes still appears in the plan. If given unbounded iterations or inputs that could change method or target after approval, refuse before elicitation or dispatch.

Bind one single-use approval to actor, tenant, workspace, client/session, registry/policy version, expiration, SHA-256 of the exact UTF-8 script and SHA-256 of the canonical, versioned write plan. Include stable method and target IDs, effect class, security-relevant arguments, source-site identity and permitted multiplicity. Specify one deterministic ordering/encoding, preserve types and reject encoding ambiguity. Recheck both hashes, caller binding, current rights and actual method/target/args at dispatch. Consume the approval once for the run, track site-use counts and persist intent before effect and outcome afterward. Fail closed on audit or binding failure and prevent replay. Rights changes, deletion and exposing writes keep their direct-confirmation rules. This design is for the later engine/host approval lot; no approval UI, plan hashing, write tool or product integration is a build item here.

## 10. Points the builder must confirm

1. Record the baseline SHA, oracle revision and all-recorded replay counts. Give actual changed-line totals by increment and identify any split. The inventory's redirection probe checked status; verify published and built scratch bytes, truncation and cwd paths.
2. Report the exact ordinary rejection's message and shape, port count at the refused command, state of the earlier scratch write and successful follow-up. Confirm the full-path fixture construction and zero host disk/network/process access with the RAM mount enabled.
3. Report timings for both directions of the timeout clamp, the abort-on-entry test, the uncooperative port and two overlapped calls. Give output byte counts, status and reason for the Unicode success, grep no-match and output-limit vectors.
4. Provide the public analyzer results with original byte spans for both branches and the nested substitution. Report each cap boundary and verify zero dispatch and zero scratch changes for the unresolved-name witness. Confirm the WIT and generated bindings are byte-identical to main and that absent private analysis support fails closed.
5. Report `make check`, the production parity run and browser/pack results. Leave any additional utility syntax, production MCP writes and r12 approval integration with their respective later lots.
