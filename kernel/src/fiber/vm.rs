//! Non-recursive explicit-stack VM for L3: pipelines, lists, control flow (`If`, `For`,
//! `While`, `Until`, `Subshell`, `Group`, `FunctionDef`), `time [-p]`, fd-0 heredocs/herestrings,
//! and deferred statement syntax errors.
use super::array::{ArrayStore, ShellArray, ShellOpts, ShoptOpts, VarAttrs, I_LOOP_ITER, I_SUBST_DEPTH};
use super::param::{split_sub, Src, WordEval};
use super::brace::word_has_brace;
use super::expand::{
    word_has_colon_tilde, Argument, Delimiters, Expander, Fields, Scalar,
    BYTE_CHUNK,
};
use super::syntax::{ KeyWord,
    identifier, ArithId, CmdId, Command, ListOp, Redir, RedirOp, RedirTarget, SimpleCmd, Span,
    StmtId, WordId, WordPart,
};
use super::predicate::parse_int;
use super::*;
use crate::cmd::cmd_stateful::Action as Stateful;
use crate::cmd::{CmdFrame, CommandSpec, NestedStdin};
use crate::fs::{BatchOp, Code, HostKind, HostStat, Kind, Stat};
use crate::mem::KMap;
use crate::util::OrderedNames;

#[path = "subst.rs"]
mod subst;
#[path = "compgen.rs"]
mod compgen;
#[path = "host_read.rs"]
mod host_read;
#[path = "redir.rs"]
mod redir;
#[path = "redir_3b.rs"]
mod redir_3b;
#[path = "redir_ops.rs"]
mod redir_ops;
#[path = "fd_sched.rs"]
mod fd_sched;
#[path = "scope.rs"]
mod scope;
#[path = "decl.rs"]
mod decl;
#[path = "unset.rs"]
mod unset;
#[path = "pattern.rs"]
mod pattern;
#[path = "case.rs"]
mod case;
#[path = "cond.rs"]
mod cond;
#[path = "cond_ops.rs"]
mod cond_ops;
#[path = "opts.rs"] mod opts;
#[path = "builtins.rs"] mod builtins;
#[path = "dispatch_builtins.rs"] mod dispatch_builtins;
use dispatch_builtins::DispatchMode;
#[path = "read_builtin.rs"] mod read_builtin;
#[cfg(test)] #[path = "read_tests.rs"] mod read_tests;
#[path = "program.rs"] mod program;
#[path = "source_io.rs"] mod source_io;
#[path = "trap_cmd.rs"] mod trap_cmd;
#[path = "trap_exec.rs"] mod trap_exec;
#[path = "simple.rs"] mod simple;
#[path = "dirstack.rs"] mod dirstack;
#[path = "type_builtin.rs"] mod type_builtin;
use super::fdio::FdIo;
use super::fdtab::{FdTable, FdUndo};
use fd_sched::is_redir_exec;
use host_read::{HostRead, HostReadKind, HostReadStep, ReadReply};
use redir::{RedirPolicy, RedirSetup};
pub(super) use scope::is_call_var;
use scope::{is_special_builtin, Credit};
#[cfg(test)]
#[path = "scope_tests.rs"]
mod scope_tests;
#[cfg(test)]
#[path = "decl_tests.rs"]
mod decl_tests;
#[cfg(test)]
#[path = "unset_tests.rs"]
mod unset_tests;
#[cfg(test)]
#[path = "bracket_tests.rs"]
mod bracket_tests;
#[cfg(test)]
#[path = "case_tests.rs"]
mod case_tests;
#[cfg(test)]
#[path = "cond_tests.rs"]
mod cond_tests;
#[cfg(test)]
#[path = "pred_tests.rs"]
mod pred_tests;
#[cfg(test)]
#[path = "test_tests.rs"]
mod test_tests;
#[cfg(test)]
#[path = "redir_tests.rs"]
mod redir_tests;
#[cfg(test)]
#[path = "redir_extra_tests.rs"]
mod redir_extra_tests;
#[cfg(test)]
#[path = "redir_3b_tests.rs"]
mod redir_3b_tests;
#[cfg(test)]
#[path = "host_read_tests.rs"]
mod host_read_tests;
#[cfg(test)]
#[path = "program_tests.rs"]
mod program_tests;
#[cfg(test)]
#[path = "dispatch_tests.rs"]
mod dispatch_tests;
#[cfg(all(test, any(feature = "test-commands", feature = "split-loader")))]
#[path = "nested_tests.rs"]
mod nested_tests;
#[cfg(test)]
#[path = "let_tests.rs"]
mod let_tests;
#[cfg(test)]
#[path = "getopts_tests.rs"]
mod getopts_tests;
#[cfg(test)]
#[path = "assoc_key_tests.rs"]
mod assoc_key_tests;
#[cfg(test)]
#[path = "trap_tests.rs"]
mod trap_tests;
#[cfg(test)]
#[path = "trap_extra_tests.rs"]
mod trap_extra_tests;
#[cfg(test)]
#[path = "alias_tests.rs"]
mod alias_tests;
#[cfg(test)]
#[path = "complete_tests.rs"]
mod complete_tests;
#[cfg(test)]
#[path = "simple_tests.rs"]
mod simple_tests;

/// A defined function: its body and definition redirections, read against `prog` (§4.3).
#[derive(Clone)]
pub(super) struct FuncBody {
    prog: KRc<Program>,
    body: CmdId,
    redirs: Span,
}

/// One alias expansion's coverage reorder record (B2/B7/B8): outer argument hits
/// at `args_at..entered_at` rotate to just before `dispatch_at` (the target
/// simple's dispatch) at `AliasPop` or at drain finalization. `prog`/`target_key`
/// bind suppression and dispatch marking to the spliced program's target simple;
/// `finalized` marks records whose rotation is already applied (dummy records
/// with `target_key == u32::MAX` start finalized).
#[derive(Clone, Copy)]
pub(super) struct AliasCovRec {
    pub(super) args_at: usize,
    pub(super) entered_at: usize,
    pub(super) dispatch_at: usize,
    pub(super) prog: usize,
    pub(super) target_key: u32,
    pub(super) wg_from: usize,
    pub(super) single: bool,
    pub(super) consumed: bool,
    /// The target simple alias-expanded into a nested spliced program, so the
    /// nested dispatch is this record's rotation endpoint too (alias chains).
    pub(super) chained: bool,
    pub(super) finalized: bool,
}

#[cfg(feature = "split-loader")]
pub(super) struct ParkedLaunch {
    pub(super) spec: &'static CommandSpec,
    pub(super) args: KVec<KBytes>,
    pub(super) required: u32,
    simple: bool,
}

pub(super) struct Vm {
    #[cfg(feature = "bc2")]
    pub(super) bc: bc2::Machine,
    pub(super) frames: KVec<Frame>,
    pub(super) cur: Option<KRc<Program>>,
    /// A frame switched `cur`, so the frame loop must re-enter.
    switched: bool,
    pub(super) stream_limit: bool,
    pub(super) simple: Option<Simple>,
    #[cfg(feature = "split-loader")]
    pub(super) launch: Option<ParkedLaunch>,
    pub(super) functions: KMap<KBytes, FuncBody>,
    /// Completion names and suffixes alternate in registration order (see `complete.rs`).
    pub(super) comps: KVec<KBytes>,
    /// The rendered `complete -D` default suffix; empty bytes means none.
    pub(super) comp_default: KBytes,
    pub(super) call_depth: u64,
    pub(super) source_depth: u64,
    pub(super) source_frames: u32,
    pub(super) cur_source: Option<KRc<KBytes>>,
    pub(super) source_tail: KVec<KBytes>,
    /// Names whose alias expansion is currently running (§4.4 active set).
    pub(super) alias_active: KVec<KBytes>,
    /// Scope each coverage record to its spliced program and target simple (B2/B8).
    pub(super) alias_cov_stack: KVec<AliasCovRec>,
    pub(super) saved_source_tails: KVec<(u64, KVec<KBytes>)>,
    /// Line of the simple command being dispatched (`BASH_LINENO`).
    call_line: u32,
    pub pipes: KVec<KChunks>,
    pub(super) redirect_reply: Option<Result<(), Code>>,
    pub(super) io: FdIo,
    pub(super) exit_script: bool,
    pub(super) early_exit: bool,
    pub(super) report_initial_env: bool,
    pub(super) initial_env_from_shell: bool,
    /// The substitution a suspended word waits on, and its captured output once it ran.
    pub(super) subst_req: Option<WordPart>,
    /// Nested `text_key` calls.
    pub(super) key_depth: u8,
    pub(super) subst_out: Option<KBytes>,
    subst_depth: u64,
    last_subst_exit: Option<i32>,
    pub(super) glob_ops: u64,
    /// `/dev/fd/<n>` slots (bits `10..=63`) held by process substitutions.
    pub(super) proc_fds: u64,
    /// A host call a redirection waits on, and the redirections of a simple command to apply.
    pub(super) host_req: Option<HostReq>,
    /// Host-mount directory listings read by glob walks during this run, and the one awaited.
    pub(super) glob_cache: KVec<(KBytes, Option<KVec<(KBytes, Kind)>>)>,
    pub(super) glob_miss: Option<KBytes>,
    read_reply: Option<ReadReply>,
    host_read: Option<HostRead>,
    pub(super) stat_reply: Option<Option<Stat>>,
    pub(super) pred_reply: Option<bool>,
    redir_req: Option<(Span, RedirPolicy)>,
    pub(super) opt: opts::OptState,
    /// The parent scopes of the nested commands in flight, restored innermost first (§3.2).
    pub(super) nested_state: KVec<ShellState>,
    /// Pending nested resolution and the reply for its parked search (§3.1).
    pub(super) nested_resolve: bool,
    pub(super) nested_cache: Option<(KBytes, ResolveOutcome)>,
    /// Outermost expired `timeout` owner frame index awaiting unwind.
    pub(super) timeout_owner: Option<usize>,
}

impl Vm {
    pub fn new(live: &Budget) -> Self {
        Self {
            #[cfg(feature = "bc2")]
            bc: bc2::Machine::new(live),
            frames: KVec::new_in(live),
            cur: None,
            switched: false,
            stream_limit: false,
            simple: None,
            #[cfg(feature = "split-loader")]
            launch: None,
            functions: KMap::new_in(live),
            comps: KVec::new_in(live),
            comp_default: KBytes::new_in(live),
            call_depth: 0,
            source_depth: 0,
            source_frames: 0,
            cur_source: None,
            source_tail: KVec::new_in(live),
            alias_active: KVec::new_in(live),
            alias_cov_stack: KVec::new_in(live),
            saved_source_tails: KVec::new_in(live),
            call_line: 0,
            pipes: KVec::new_in(live),
            redirect_reply: None,
            io: FdIo::new_in(live),
            exit_script: false,
            early_exit: false,
            report_initial_env: false,
            initial_env_from_shell: false,
            subst_req: None,
            key_depth: 0,
            subst_out: None,
            subst_depth: 0,
            last_subst_exit: None,
            glob_ops: 0,
            proc_fds: 0,
            host_req: None,
            glob_cache: KVec::new_in(live),
            glob_miss: None,
            read_reply: None,
            host_read: None,
            stat_reply: None,
            pred_reply: None,
            redir_req: None,
            opt: opts::OptState::new(live),
            nested_state: KVec::new_in(live),
            nested_resolve: false,
            nested_cache: None,
            timeout_owner: None,
        }
    }
}

/// Frames drop one at a time, so no drop recurses with shell nesting (§4.3).
impl Drop for Vm {
    fn drop(&mut self) {
        self.simple = None;
        while self.frames.pop().is_some() {}
    }
}

// The nested continuation stays inline (§SZ r10: no new drop glue), but only the small
// wrapper fields ride on the frame; its env, stdin and command-word search live in the saved
// `ShellState` on `Vm::nested_state`, so `Frame` keeps its pre-nested size and the budgeted
// frame stack is charged as before (§3.1).
#[allow(clippy::large_enum_variant)]
pub(super) enum Frame {
    StmtList {
        list: Span,
        index: usize,
        top: bool,
        in_cond: bool,
    },
    AndOr {
        stmt_id: StmtId,
        index: usize,
        top: bool,
        in_cond: bool,
    },
    PipelineEnd {
        stmt_id: StmtId,
        index: usize,
        top: bool,
        in_cond: bool,
        negated: bool,
        pipe_kind: u8,
        timed: bool,
        time_posix: bool,
        start_ms: u64,
    },
    PipelineStage {
        pipeline_idx: usize,
        stage_idx: usize,
        input: Option<KChunks>,
        /// The stage's env copy while it is built; `None` before it starts.
        snapshot: Option<Env>,
        /// The pay estimate still owed for the env entry being copied.
        snapshot_left: Option<usize>,
        in_cond: bool,
    },
    StageEnd(KBox<StageEnd>),
    /// A same-fiber nested command (L9a-2 §3.1): the parked wrapper, its expanded argv and the
    /// child scope's bookkeeping. The continuation hands the wrapper exactly one status. The
    /// wrapper's env, stdin and command-word search ride on the saved `ShellState` at the top
    /// of `Vm::nested_state` once the child scope is entered (phase past `N_INIT`).
    Nested {
        /// The requesting frame, resumed with `Outcome::CommandExit`.
        frame: Option<KBox<dyn CmdFrame>>,
        /// Owned expanded argv (or the script positional args when `script` is set).
        argv: KVec<KBytes>,
        /// The command word (or the script `$0`), kept for its diagnostics.
        name: KBytes,
        /// The wrapper's command I/O bookkeeping, restored on return.
        io: fdio::ParkedIo,
        /// The nested scope reads an empty stream (`xargs`, `find -exec`), not the wrapper's.
        empty: bool,
        /// `true` once this scope charged `maxExecDepth`.
        depth: bool,
        /// `true` when `env` asked for `bash:builtin:command` before the nested target hits.
        cmd_hit: bool,
        /// `0` for nested commands, `1` for `bash`, `2` for `sh` script entry.
        script: u8,
        phase: u8,
        timeout: NestedTimeout,
    },
    ExecCmd {
        cmd: CmdId,
        in_cond: bool,
    },
    RedirSetup(KBox<RedirSetup>),
    FdRestore(KBox<FdUndo>),
    BareFdEnd(KBox<RedirSetup>), Xtrace(KBox<opts::XtraceState>), BodyCatch,
    ProcCleanup { fd: u8, path: KBytes, body: Option<Span> },
    /// `$(<file)` on a host mount, waiting on `vm.host_read`.
    ShorthandRead,
    /// `read`/`mapfile` streaming a host descriptor, waiting on a `Pending::FdRead`. The job is
    /// boxed so the 400-byte stream state never widens the budgeted frame stack (§3.1).
    FdStream(KBox<read_builtin::FdStream>),
    Define {
        def: CmdId,
        remaining: usize,
    },
    SimpleCmd(CmdId),
    /// A simple command suspended on a substitution, resumed once its output is captured.
    SimpleResume(CmdId, KBox<Simple>),
    SubstEnd(KBox<SubstEnd>),
    /// `(( ... ))` whose text holds `${...}` or a substitution, expanded resumably first.
    ArithText { word: WordId, ev: Option<KBox<WordEval>> },
    Case(KBox<case::CaseState>),
    Conditional(KBox<cond::CondState>),
    If {
        clauses: Span,
        else_body: Option<Span>,
        index: usize,
        checking_cond: bool,
        in_cond: bool,
    },
    ForInit(KBox<ForInit>),
    ForLoop(KBox<ForLoop>),
    CStyleFor(KBox<CStyleForState>),
    Loop {
        until: bool,
        cond: Span,
        body: Span,
        phase: LoopPhase,
        iter: u64,
        last_body_exit: i32,
        in_cond: bool,
    },
    SubshellEnd(KBox<SubshellEnd>),
    ScriptEnd(KBox<ScriptEnd>),
    ExecEnd,
    Restore {
        undo: OrderedNames<Option<EnvValue>>,
        remaining: Option<usize>,
        credit: Credit,
    },
    SetLastArg(Option<KRc<KBytes>>),
    Func(KBox<scope::FuncFrame>),
    ProgEnd(KBox<program::ProgEnd>),
    SourceLoad(KBox<source_io::SourceLoad>),
    CompgenCollect(KBox<compgen::CompgenCollect>),
    /// Pushed below an alias expansion's program; pops its name from the active set.
    AliasPop,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LoopPhase {
    CondStart,
    AfterCond,
    AfterBody,
}

struct ForInit {
    var: Span,
    words: Option<Span>,
    body: Span,
    word_idx: usize,
    arg: Option<Argument>,
    pos_fields: Option<Fields>,
    items: KVec<KBytes>,
    delims: Delimiters,
    in_cond: bool,
    ev: Option<KBox<WordEval>>,
    brace: Option<(KVec<KBytes>, KVec<KBytes>)>,
}

struct ForLoop {
    var: Span,
    body: Span,
    items: KVec<KBytes>,
    index: usize,
    iter: u64,
    last_body_exit: i32,
    ran_body: bool,
    in_cond: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CForPhase {
    Init,
    Cond,
    AfterBody,
}

struct CStyleForState {
    init: Option<ArithId>,
    cond: Option<ArithId>,
    update: Option<ArithId>,
    body: Span,
    line: u32,
    phase: CForPhase,
    iter: u64,
    last_body_exit: i32,
    in_cond: bool,
}

impl Frame {
    fn is_scope_end(&self) -> bool {
        matches!(self, Self::SubshellEnd(_) | Self::ScriptEnd(_) | Self::StageEnd(_) | Self::SubstEnd(_) | Self::Nested { .. })
    }
}

struct ScriptEnd {
    parent: SubshellEnd,
    source: Option<KRc<KBytes>>,
    call_depth: u64,
    source_frames: u32,
    source_tail: KVec<KBytes>,
}

struct SubshellEnd {
    env: Env,
    state: ShellState,
    /// Registry saved at the subshell boundary (Case 48: only `(...)` isolates).
    comps: KVec<KBytes>,
    comp_default: KBytes,
    parent_in_loop: bool,
}

/// Shell state a subshell or pipeline stage changes without affecting its parent.
pub(super) struct ShellState {
    arrays: ArrayStore,
    opts: ShellOpts,
    shopt: ShoptOpts,
    bash_pid: u32,
    params: KVec<KBytes>,
    cwd: KBytes,
    dirs: KVec<KBytes>,
    pub(super) functions: KMap<KBytes, FuncBody>,
    alias_active: KVec<KBytes>,
    fds: FdTable,
    traps: Traps,
    last_arg: Option<KRc<KBytes>>,
    /// Locals of the innermost function frame at entry (§4.2).
    cells: usize,
    /// A nested command's wrapper env, held while the child scope runs (§3.1); `None` for
    /// subshell, stage and substitution saves.
    nested_env: Option<Env>,
    /// The wrapper's stdin buffer, held when the nested scope gets an empty stream (§3.1).
    nested_stdin: Option<KChunks>,
    /// A capture isolates both the mounted buffer and its eventual position update.
    nested_lease: Option<fdio::StdinLease>,
    saved_cursor: Option<u64>,
    /// The nested command-word search, resumed across slices (§3.1).
    nested_search: PathSearch,
    /// Script-level VM fields saved by `bash`/`sh` entry (`script_reset == true`).
    script_reset: bool,
    call_depth: u64,
    source_depth: u64,
    source_frames: u32,
    cur_source: Option<KRc<KBytes>>,
    source_tail: KVec<KBytes>,
    call_line: u32,
    last_subst_exit: Option<i32>,
    errexit_safe: bool,
}

struct SubstEnd {
    env: Env,
    state: ShellState,
    kind: subst::SubstKind,
}


/// Setup: charge, enter the child scope and split the command word off the argv.
const N_INIT: u8 = 0;
/// Builtins bash runs before functions and the `PATH` search.
const N_PRE: u8 = 1;
/// The command-word search (explicit path, then `PATH`).
const N_LOOK: u8 = 2;
/// Builtins bash runs after the failed `PATH` search.
const N_POST: u8 = 3;
/// The nested target is running and will hand back one status.
const N_DISPATCH: u8 = 4;
/// Flush timeout output after restoring the wrapper's scope.
const N_FLUSH: u8 = 5;
/// Restore the wrapper's state and resume it.
const N_END: u8 = 6;
/// Terminal phase for a marker that never entered a child scope (a script file that could not
/// be opened): restore nothing and take nothing from `nested_state`, whose top belongs to the
/// enclosing shell.
pub(super) const N_UNENTERED: u8 = 7;
/// The timeout owner still has a saved scope but must return 124 without firing traps.
const N_EXPIRED: u8 = 8;

/// Timeout state shares its storage across dispatch and the final output flush.
#[derive(Clone, Copy)]
pub(super) enum NestedTimeout {
    None,
    // Byte alignment keeps the wrapping deadline from widening the frame stack.
    Active([u8; 8]),
    Flush(i32),
    Capture,
}

impl NestedTimeout {
    fn captures(self, phase: u8) -> bool {
        matches!(self, Self::Flush(_)) || (matches!(self, Self::Active(_) | Self::Capture) && nested_has_scope(phase))
    }
}

fn nested_has_scope(phase: u8) -> bool {
    !matches!(phase, N_INIT | N_UNENTERED | N_FLUSH)
}

struct StageEnd {
    env: Env,
    pipeline_idx: usize,
    next_stage: Option<usize>,
    previous_exit: i32,
    state: ShellState,
    remaining: Option<usize>,
    in_cond: bool,
    /// `return`, `break` or `continue` left the pipeline: later stages never run.
    abort: bool,
}

struct AssignmentState {
    name: Span,
    append: bool,
    value_word: Option<WordId>,
    remaining: usize,
    position: Option<usize>,
}

pub(super) struct Simple {
    entered: bool,
    assign_idx: usize,
    name_done: bool,
    arg_idx: usize,
    assignment: Option<AssignmentState>,
    scalar: Option<Scalar>,
    arg: Option<Argument>,
    name: Option<KBytes>,
    args: KVec<KBytes>,
    undo: OrderedNames<Option<EnvValue>>,
    undo_credit: Credit,
    delims: Delimiters,
    last_arg: KBytes,
    dispatch_ready: bool,
    /// A `declare`-family operand failed: the status stays across later substitutions.
    decl_exit: i32,
    /// Start index in `args` of the listing word being expanded (`usize::MAX`: none in flight).
    print_base: usize,
    /// Cumulative `args` offsets of the xtrace-pre-expanded assign operands,
    /// relative to `print_base` (one per operand word; empty outside `set -x`).
    op_offsets: KVec<usize>,

    /// Fields of the array-literal elements expanded so far (`Some`: holds a substitution).
    arr_vals: KVec<Option<KVec<KBytes>>>,
    pub(super) path: PathSearch,
    ev: Option<KBox<WordEval>>,
    /// A brace word waiting on a host-mount listing (`brace_job`).
    brace: Option<(KVec<KBytes>, KVec<KBytes>)>,
    pub(super) trace: opts::TraceBuf,
    /// Alias expansion may apply: argument field boundaries and the coverage length
    /// at entry (outer hits are truncated when the expansion enters, §4.4).
    alias_pending: bool,
    /// The expansion prepared once before redirections; `None` until prepared
    /// or when the command is not an alias call (§4.4).
    alias_prep: super::alias::AliasPrep,
    alias_bounds: KVec<usize>,
    cov_mark: usize,
    /// Coverage length at each argument word start (parallel to `alias_bounds`).
    alias_cov_bounds: KVec<usize>,
    /// Suppress duplicate `word_glob` hits for arg words from this index (spliced simple).
    cov_wg_from: usize,
    /// Spliced program and target-simple word key this simple matched at entry
    /// (`0`/`u32::MAX` when it owns no alias coverage record).
    cov_prog: usize,
    cov_key: u32,
}

#[derive(Default)]
pub(super) struct PathSearch {
    prepared: bool,
    mode: DispatchMode,
    query_index: usize,
    started: bool,
    explicit_left: Option<usize>,
    start: usize,
    end: usize,
    candidate: Option<(core::ops::Range<usize>, usize)>,
    pub(super) resolve_cache: Option<(KBytes, ResolveOutcome)>,
    local_only: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum ResolveOutcome {
    File(u32),
    Dir,
    Missing,
    Denied,
}

impl ResolveOutcome {
    pub(crate) fn of_stat(stat: HostStat) -> Self {
        match stat.kind {
            HostKind::File => Self::File(stat.mode),
            HostKind::Directory | HostKind::Symlink => Self::Dir,
        }
    }
}

enum Lookup {
    Ready(ResolveOutcome),
    Suspend(KBytes),
}

enum Find {
    Ready(Option<Dispatch>),
    Suspend(KBytes),
}

impl Fiber {
    /// Pushes a fresh statement-list frame (index 0, not top-level).
    #[inline(never)]
    pub(super) fn push_stmt_list(&mut self, list: Span, in_cond: bool) -> Result<(), Fail> {
        self.vm.frames.try_push(Frame::StmtList { list, index: 0, top: false, in_cond })?;
        Ok(())
    }

    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn push_loop_frame(&mut self, until: bool, cond: Span, body: Span, phase: LoopPhase, iter: u64, last_body_exit: i32, in_cond: bool) -> Result<(), Fail> {
        self.vm.frames.try_push(Frame::Loop { until, cond, body, phase, iter, last_body_exit, in_cond })?;
        Ok(())
    }
    #[cfg(not(feature = "bc2"))]
    pub(super) fn start_vm(&mut self, root: Span) -> Result<(), Fail> {
        if !root.is_empty() {
            self.vm.frames.try_push(Frame::StmtList {
                list: root,
                index: 0,
                top: true,
                in_cond: false,
            })?;
        }
        Ok(())
    }

    /// Re-enter on program switches so no borrow crosses a frame boundary (§4.3).
    #[cfg(not(feature = "bc2"))]
    pub(super) fn run_vm(&mut self) -> Result<Option<Step>, Fail> {
        loop {
            let program = self.vm.cur.clone().expect("ready fiber has a program");
            match self.run_frames(&program).or_else(|f| self.handle_vm_fail(f).map(|()| None))? {
                None if core::mem::take(&mut self.vm.switched) && !self.vm.exit_script => {}
                None if self.traps.can_fire_exit() => self.fire_top_exit()?,
                done => return Ok(done),
            }
        }
    }

    fn exit_fire_for(&self, frame: &Frame) -> bool {
        if !self.traps.can_fire_exit() {
            return false;
        }
        match frame {
            Frame::SubshellEnd(_) | Frame::SubstEnd(_) | Frame::ScriptEnd(_) => true,
            Frame::StageEnd(e) => !e.abort,
            Frame::FdRestore(_) => match self.vm.frames.last() {
                Some(Frame::StageEnd(e)) => !e.abort,
                Some(Frame::SubshellEnd(_) | Frame::BodyCatch) => true,
                _ => false,
            },
            _ => false,
        }
    }

    fn run_frames(&mut self, program: &Program) -> Result<Option<Step>, Fail> {
        #[cfg(feature = "split-loader")]
        if let Some(launch) = self.vm.launch.take() {
            let step = if launch.simple {
                let mut simple = self.vm.simple.take().ok_or(Fail::Protocol)?;
                let flow = match self.start_loaded_cmd(launch.spec, launch.args) {
                    Ok(flow) => flow,
                    Err(fail) => self.step_simple_err(&mut simple, fail)?,
                };
                match flow {
                    Flow::Next => None,
                    Flow::Yield => Some(Step::OutOfFuel),
                    Flow::Host(pending, req) => Some(self.host(pending, req)),
                    Flow::Spin | Flow::Exit | Flow::Fail(_) => return Err(Fail::Protocol),
                }
            } else {
                let flow = self.start_loaded_cmd(launch.spec, launch.args)?;
                self.nested_result_after(flow)?
            };
            if let Some(step) = step {
                return Ok(Some(step));
            }
        }
        let ast = &program.ast;
        loop {
            if self.vm.io.has_pending_writes() {
                if let Some(step) = self.flush_host_writes()? { return Ok(Some(step)); }
            }
            let Some(frame) = self.vm.frames.pop() else { break };
            if self.vm.exit_script {
                break;
            }
            if self.vm.switched {
                self.vm.frames.try_push(frame)?;
                break;
            }
            if self.exit_fire_for(&frame) {
                self.vm.frames.try_push(frame)?;
                self.fire_trap(false, false)?;
                continue;
            }
            match frame {
                Frame::StmtList {
                    list,
                    index,
                    top,
                    in_cond,
                } => {
                    let stmts = &ast.stmt_lists[list.range()];
                    if index >= stmts.len() {
                        continue;
                    }
                    let stmt_id = stmts[index];
                    let stmt = ast.stmts[stmt_id.0 as usize];
                    self.current_line = stmt.line;
                    if let Some(msg) = stmt.deferred_error {
                        return Err(Fail::DeferredSyntax(bytes_in(
                            ast.bytes(msg),
                            &self.live,
                        )?));
                    }
                    if index + 1 < stmts.len() {
                        self.vm.frames.try_push(Frame::StmtList {
                            list,
                            index: index + 1,
                            top,
                            in_cond,
                        })?;
                    }
                    if (self.opts.noexec || self.opts.verbose) && self.stmt_prelude(program, stmt.source_span, top)? { continue; }
                    if !stmt.pipelines.is_empty() {
                        self.vm.frames.try_push(Frame::AndOr {
                            stmt_id,
                            index: 0,
                            top,
                            in_cond,
                        })?;
                    }
                }
                Frame::AndOr {
                    stmt_id,
                    index,
                    top,
                    in_cond,
                } => {
                    let stmt = ast.stmts[stmt_id.0 as usize];
                    let count = stmt.pipelines.len();
                    if index >= count {
                        if top {
                            self.update_status()?;
                        }
                        continue;
                    }
                    let run = if index == 0 {
                        true
                    } else {
                        match ast.list_ops[stmt.ops.start as usize + index - 1] {
                            ListOp::And => self.last_exit == 0,
                            ListOp::Or => self.last_exit != 0,
                        }
                    };
                    if run {
                        let pipeline_idx = stmt.pipelines.start as usize + index;
                        let pipe = ast.pipelines[pipeline_idx];
                        let pipe_kind = self.start_pipe(ast, pipe)?;
                        self.vm.frames.try_push(Frame::PipelineEnd {
                            stmt_id,
                            index,
                            top,
                            in_cond,
                            negated: pipe.negated,
                            pipe_kind,
                            timed: pipe.timed,
                            time_posix: pipe.time_posix,
                            start_ms: self.elapsed_ms,
                        })?;
                        if !pipe.commands.is_empty() {
                            self.vm.frames.try_push(Frame::PipelineStage {
                                pipeline_idx,
                                stage_idx: 0,
                                input: None,
                                snapshot: None,
                                snapshot_left: None,
                                in_cond: in_cond || pipe.negated,
                            })?;
                        } else {
                            self.last_exit = 0;
                        }
                    } else {
                        if !self.tick() {
                            self.vm.frames.try_push(Frame::AndOr {
                                stmt_id,
                                index,
                                top,
                                in_cond,
                            })?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        if index + 1 >= count { self.vm.opt.errexit_safe = true; }
                        if index + 1 < count {
                            self.vm.frames.try_push(Frame::AndOr {
                                stmt_id,
                                index: index + 1,
                                top,
                                in_cond,
                            })?;
                        } else if top {
                            self.update_status()?;
                        }
                    }
                }
                Frame::PipelineEnd {
                    stmt_id,
                    index,
                    top,
                    in_cond,
                    negated,
                    pipe_kind,
                    timed,
                    time_posix,
                    start_ms,
                } => {
                    if timed {
                        self.emit_pipeline_time(time_posix, start_ms)?;
                    }
                    let stmt = ast.stmts[stmt_id.0 as usize];
                    if self.finish_pipeline_end(pipe_kind, negated, in_cond, index + 1 >= stmt.pipelines.len())? { continue; }
                    if index + 1 < stmt.pipelines.len() {
                        self.vm.frames.try_push(Frame::AndOr {
                            stmt_id,
                            index: index + 1,
                            top,
                            in_cond,
                        })?;
                    } else if top {
                        self.update_status()?;
                    }
                }
                Frame::PipelineStage {
                    pipeline_idx,
                    stage_idx,
                    input,
                    mut snapshot,
                    mut snapshot_left,
                    in_cond,
                } => {
                    let pipe = ast.pipelines[pipeline_idx];
                    let stage_count = pipe.commands.len();
                    let has_next = stage_idx + 1 < stage_count;
                    let pipe_both = has_next
                        && ast.pipe_stderr[pipe.pipe_stderr.start as usize + stage_idx];

                    if snapshot.is_none() {
                        if !self.take_fuel() {
                            self.vm.frames.try_push(Frame::PipelineStage {
                                pipeline_idx,
                                stage_idx,
                                input,
                                snapshot,
                                snapshot_left,
                                in_cond,
                            })?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        let cmds = self.work.cmds.get();
                        if cmds >= self.shell.lim.vals[I_COMMAND_COUNT] {
                            return Err(Fail::CommandCount);
                        }
                        self.work.cmds.set(cmds.saturating_add(1));
                        if input.is_some() || has_next {
                            let mut env = Env::new_in(&self.live);
                            env.reserve_entries(self.env.len())?;
                            snapshot = Some(env);
                            snapshot_left = None;
                        }
                    }
                    if let Some(mut env) = snapshot {
                        let mut remaining = snapshot_left;
                        while let Some((name, entry)) = self.env.entry(env.len()) {
                            let left = remaining.get_or_insert_with(|| {
                                Self::name_work(name.bytes().len(), env.len(), 2)
                            });
                            if !self.pay_bytes(left) {
                                self.vm.frames.try_push(Frame::PipelineStage {
                                    pipeline_idx,
                                    stage_idx,
                                    input,
                                    snapshot: Some(env),
                                    snapshot_left: remaining,
                                    in_cond,
                                })?;
                                return Ok(Some(Step::OutOfFuel));
                            }
                            env.insert_shared(name, entry.clone())?;
                            remaining = None;
                        }
                        self.begin_stage(
                            pipeline_idx,
                            has_next.then_some(stage_idx + 1),
                            pipe_both,
                            input,
                            env,
                            in_cond,
                        )?;
                    }
                    let cmd = ast.cmd_lists[pipe.commands.start as usize + stage_idx];
                    if matches!(ast.commands[cmd.0 as usize], Command::Simple(_)) { self.vm.frames.try_push(Frame::SimpleCmd(cmd))?; }
                    else { self.schedule_cmd(program, cmd, in_cond)?; }
                }
                Frame::ExecCmd { cmd, in_cond } => {
                    self.exec_command(program, cmd, in_cond)?;
                }
                Frame::SimpleCmd(cmd_id) => {
                    if let Some(step) = self.step_simple_cmd(program, cmd_id)? {
                        return Ok(Some(step));
                    }
                }
                frame @ Frame::Nested { .. } => {
                    if let Some(step) = self.step_nested(frame)? {
                        return Ok(Some(step));
                    }
                }
                Frame::SetLastArg(arg) => self.last_arg = arg,
                Frame::AliasPop => {
                    self.alias_cov_finish();
                    drop(self.vm.alias_active.pop());
                }
                frame @ (Frame::StageEnd(_) | Frame::RedirSetup(_) | Frame::FdRestore(_) | Frame::ProcCleanup { .. }
                | Frame::ShorthandRead | Frame::Define { .. }) => {
                    if let Some(step) = self.step_cold_io(program, frame)? { return Ok(Some(step)); }
                }
                frame => {
                    if let Some(step) = self.step_cold_ctrl(program, frame)? { return Ok(Some(step)); }
                }
            }
        }
        Ok(None)
    }

    #[inline(never)]
    fn step_cold_io(&mut self, program: &Program, frame: Frame) -> Result<Option<Step>, Fail> {
        let ast = &program.ast;
        match frame {
                Frame::StageEnd(mut end) => {
                    while let Some(pos) = self.env.len().checked_sub(1) {
                        let (name, _) = self.env.entry(pos).expect("nonempty environment");
                        let left = end.remaining.get_or_insert_with(|| {
                            Self::name_work(name.bytes().len(), self.env.len(), 1)
                        });
                        if !self.pay_bytes(left) {
                            self.vm.frames.try_push(Frame::StageEnd(end))?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        drop(self.env.pop());
                        end.remaining = None;
                    }
                    let stage_exit = self.last_exit;
                    let StageEnd {
                        env,
                        pipeline_idx,
                        next_stage,
                        previous_exit,
                        state,
                        remaining: _,
                        in_cond,
                        abort,
                    } = KBox::into_inner(end);
                    self.env = env;
                    self.restore_state(state);
                    self.record_stage_exit(stage_exit, abort)?;
                    if let Some(stage_idx) = next_stage {
                        let input = self.vm.pipes.pop().expect("pipeline has an output buffer");
                        if abort {
                            return Ok(None);
                        }
                        self.last_exit = previous_exit;
                        self.vm.frames.try_push(Frame::PipelineStage {
                            pipeline_idx,
                            stage_idx,
                            input: Some(input),
                            snapshot: None,
                            snapshot_left: None,
                            in_cond,
                        })?;
                    }
                }
                Frame::RedirSetup(setup) => return self.step_redirs(ast, setup),
                Frame::FdRestore(undo) => self.fds.restore(KBox::into_inner(undo)),
                Frame::ProcCleanup { fd, path, body } => self.proc_cleanup(fd, path, body)?,
                Frame::ShorthandRead => return self.step_shorthand(),
                Frame::Define { def, mut remaining } => {
                    if !self.pay_bytes(&mut remaining) {
                        self.vm.frames.try_push(Frame::Define { def, remaining })?;
                        return Ok(Some(Step::OutOfFuel));
                    }
                    self.hit("bash:cmd:FunctionDef")?;
                    let Command::FunctionDef { name, body, redirs } = ast.commands[def.0 as usize] else {
                        return Err(Fail::Unsupported("internal: function definition frame"));
                    };
                    if self.opts.posix && is_special_builtin(ast.bytes(name)) {
                        return self.special_name_def(ast, name);
                    }
                    let prog = self.vm.cur.clone().expect("running program");
                    let key = bytes_in(ast.bytes(name), &self.live)?;
                    self.vm.functions.try_insert(key, FuncBody { prog, body, redirs })?;
                    self.last_exit = 0;
                }
                _ => return Err(Fail::Unsupported("internal: io frame")),
        }
        Ok(None)
    }

    fn step_simple_cmd(&mut self, program: &Program, cmd_id: CmdId) -> Result<Option<Step>, Fail> {
        let ast = &program.ast;
        {
                    let Command::Simple(scmd) = ast.commands[cmd_id.0 as usize] else {
                        unreachable!();
                    };
                    self.vm.call_line = scmd.line;
                    self.current_line = scmd.line;
                    let mut simple = self.vm.simple.take().unwrap_or_else(|| Simple {
                        entered: false,
                        assign_idx: 0,
                        name_done: false,
                        arg_idx: 0,
                        assignment: None,
                        scalar: None,
                        arg: None,
                        name: None,
                        args: KVec::new_in(&self.live),
                        undo: OrderedNames::new_in(&self.live),
                        undo_credit: Credit::new(&self.live),
                        delims: Delimiters::new(),
                        last_arg: KBytes::new_in(&self.live),
                        dispatch_ready: false,
                        decl_exit: 0,
                        print_base: usize::MAX,
                        op_offsets: KVec::new_in(&self.live),
                        arr_vals: KVec::new_in(&self.live),
                        path: PathSearch::default(),
                        ev: None,
                        brace: None,
                        trace: opts::TraceBuf::new(&self.live),
                        alias_pending: false,
                        alias_prep: super::alias::AliasPrep::Idle,
                        alias_bounds: KVec::new_in(&self.live),
                        cov_mark: 0,
                        alias_cov_bounds: KVec::new_in(&self.live),
                        cov_wg_from: usize::MAX,
                        cov_prog: 0,
                        cov_key: u32::MAX,
                    });
                    let flow = match self.simple(program, scmd, &mut simple) {
                        Ok(Some(flow)) => flow,
                        Ok(None) => return self.step_simple_suspend(ast, cmd_id, simple),
                        Err(fail) => self.step_simple_err(&mut simple, fail)?,
                    };
                    match flow {
                        Flow::Next => {}
                        Flow::Yield => return Ok(Some(Step::OutOfFuel)),
                        Flow::Spin => {
                            self.state = State::Spin;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        Flow::Exit => {
                            if !self.vm.early_exit {
                                self.update_status()?;
                            }
                            self.vm.exit_script = true;
                            return Ok(None);
                        }
                        Flow::Host(pending, req) => {
                            #[cfg(feature = "split-loader")]
                            if matches!(pending, Pending::Module) {
                                self.vm.launch.as_mut().ok_or(Fail::Protocol)?.simple = true;
                                self.vm.simple = Some(simple);
                                return Ok(Some(self.host(pending, req)));
                            }
                            if matches!(pending, Pending::ResolveStat) {
                                self.vm.simple = Some(simple);
                                self.vm.frames.try_push(Frame::SimpleCmd(cmd_id))?;
                            }
                            return Ok(Some(self.host(pending, req)));
                        }
                        Flow::Fail(fail) => return Err(fail),
                    }
        }
        Ok(None)
    }

    #[inline(never)]
    fn step_simple_suspend(&mut self, ast: &Ast, cmd_id: CmdId, simple: Simple) -> Result<Option<Step>, Fail> {
        if let Some(st) = self.vm.opt.xtrace_req.take() { self.vm.frames.try_push(Frame::SimpleResume(cmd_id, KBox::try_new_in(simple, &self.live).map_err(|(_, e)| e)?))?; self.vm.frames.try_push(Frame::Xtrace(st))?; return Ok(None); }
        let (r, s, h) = (self.vm.redir_req.take(), self.vm.subst_req.take(), self.vm.host_req.take());
        if r.is_none() && s.is_none() && h.is_none() { self.vm.simple = Some(simple); self.vm.frames.try_push(Frame::SimpleCmd(cmd_id))?; return Ok(Some(Step::OutOfFuel)); }
        self.vm.frames.try_push(Frame::SimpleResume(cmd_id, KBox::try_new_in(simple, &self.live).map_err(|(_, e)| e)?))?;
        if let Some((redirs, policy)) = r {
            self.push_redir_setup(redirs, policy, false)?; return Ok(None);
        }
        if let Some(part) = s { self.start_subst(ast, part, 1)?; return Ok(None); }
        Ok(Some(self.host(Pending::Glob, h.expect("host request"))))
    }

    #[inline(never)]
    fn step_simple_err(&mut self, simple: &mut Simple, fail: Fail) -> Result<Flow, Fail> {
        if !matches!(fail, Fail::Unsupported(_) | Fail::BadSubstitution(_) | Fail::Arith(_) | Fail::Failglob(_) | Fail::BraceSeq(_) | Fail::Nounset(_) | Fail::PosixFatal { .. } | Fail::Readonly(_) | Fail::ParamExit(_)) { return Err(fail); }
        self.restore_after_command(simple)?;
        match fail {
            Fail::Unsupported(m) => { let (w, r) = m.split_once(": ").unwrap_or(("bash", m)); self.write_error(w.as_bytes(), r.as_bytes())?; self.last_exit = 1; }
            Fail::BadSubstitution(i) => self.command_error(&i, b"bad substitution", 1)?,
            Fail::Arith(m) => self.write_arith_error(&m, false)?,
            Fail::Failglob(p) => { self.write_error(b"no match", &p)?; self.last_exit = 1; }
            Fail::BraceSeq(r) => self.command_error(&r, b"invalid sequence", 1)?,
            f => return Err(f),
        }
        Ok(Flow::Next)
    }

    #[inline(never)]
    fn step_cold_ctrl(&mut self, program: &Program, frame: Frame) -> Result<Option<Step>, Fail> {
        let ast = &program.ast;
        match frame {
                Frame::If {
                    clauses,
                    else_body,
                    index,
                    checking_cond,
                    in_cond,
                } => {
                    let slice = &ast.if_clauses[clauses.range()];
                    if checking_cond {
                        if index < slice.len() {
                            self.vm.frames.try_push(Frame::If {
                                clauses,
                                else_body,
                                index,
                                checking_cond: false,
                                in_cond,
                            })?;
                            self.push_stmt_list(slice[index].cond, true)?;
                        } else if let Some(eb) = else_body {
                            self.vm.frames.try_push(Frame::BodyCatch)?;
                            self.push_stmt_list(eb, in_cond)?;
                        } else {
                            self.last_exit = 0;
                        }
                    } else if self.last_exit == 0 {
                        self.vm.frames.try_push(Frame::BodyCatch)?;
                        self.push_stmt_list(slice[index].body, in_cond)?;
                    } else {
                        self.vm.frames.try_push(Frame::If {
                            clauses,
                            else_body,
                            index: index + 1,
                            checking_cond: true,
                            in_cond,
                        })?;
                    }
                }
                Frame::ForInit(mut fi) => {
                    if let Some(words_span) = fi.words {
                        let list = &ast.word_lists[words_span.range()];
                        let mut yielded = false;
                        while fi.word_idx < list.len() {
                            let w = list[fi.word_idx];
                            let brace = word_has_brace(ast, w);
                            if brace || self.needs_mut(ast, w) {
                                let fi_ref = &mut *fi;
                                let done = if brace {
                                    if fi_ref.brace.is_none() {
                                        self.hit("bash:expansion:word_glob")?;
                                    }
                                    self.brace_job(ast, w, &mut fi_ref.brace, &mut fi_ref.items)?
                                } else {
                                    self.fields_job(ast, w, &mut fi_ref.ev, &mut fi_ref.items)?
                                };
                                if !done {
                                    let part = self.vm.subst_req.take();
                                    self.vm.frames.try_push(Frame::ForInit(fi))?;
                                    let Some(part) = part else {
                                        let Some(req) = self.vm.host_req.take() else { return Ok(Some(Step::OutOfFuel)) };
                                        return Ok(Some(self.host(Pending::Glob, req)));
                                    };
                                    self.start_subst(ast, part, 1)?;
                                    return Ok(None);
                                }
                                fi.word_idx += 1;
                                continue;
                            }
                            if fi.arg.is_none() {
                                self.hit("bash:expansion:word_glob")?;
                                let (split, pos) = self.expander(program).splitting(w); if split && !pos { self.hit("bash:expansion:word_split")?; }
                                fi.arg = Some(Argument::new(&self.expander(program), w, split));
                            }
                            let fi_ref = &mut *fi;
                            let arg = fi_ref.arg.as_mut().unwrap();
                            if !arg.run(
                                &self.expander(program),
                                w,
                                &mut fi_ref.delims,
                                &mut fi_ref.items,
                            )? {
                                yielded = true;
                                break;
                            }
                            fi.arg = None;
                            fi.word_idx += 1;
                        }
                        if yielded {
                            self.vm.frames.try_push(Frame::ForInit(fi))?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                    } else {
                        // Bare `for var; do ...` expands positional params with IFS splitting.
                        let ex = self.expander(program);
                        let fi_ref = &mut *fi;
                        let pf = fi_ref
                            .pos_fields
                            .get_or_insert_with(|| Fields::new(&ex, true));
                        if !pf.expand_positional(&ex, &mut fi_ref.delims, &mut fi_ref.items)? {
                            self.vm.frames.try_push(Frame::ForInit(fi))?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                    }
                    let ForInit {
                        var,
                        body,
                        items,
                        in_cond,
                        ..
                    } = KBox::into_inner(fi);
                    let fl = KBox::try_new_in(
                        ForLoop {
                            var,
                            body,
                            items,
                            index: 0,
                            iter: 0,
                            last_body_exit: 0,
                            ran_body: false,
                            in_cond,
                        },
                        &self.live,
                    )
                    .map_err(|(_, e)| e)?;
                    self.vm.frames.try_push(Frame::ForLoop(fl))?;
                }
                Frame::ForLoop(mut fl) => {
                    if fl.ran_body {
                        fl.last_body_exit = self.last_exit;
                        fl.ran_body = false;
                    }
                    if fl.index >= fl.items.len() {
                        self.last_exit = fl.last_body_exit;
                        return Ok(None);
                    }
                    if !self.tick() {
                        self.vm.frames.try_push(Frame::ForLoop(fl))?;
                        return Ok(Some(Step::OutOfFuel));
                    }
                    fl.iter += 1;
                    let max_iter = limits::index_of("maxLoopIterations")
                        .map_or(u64::MAX, |i| self.shell.lim.vals[i]);
                    if fl.iter > max_iter {
                        return Err(Fail::LoopLimit("for"));
                    }
                    let var_name = ast.bytes(fl.var);
                    if self.is_readonly(var_name) {
                        return Err(Fail::Readonly(bytes_in(var_name, &self.live)?));
                    }
                    let item = &fl.items[fl.index];
                    let exported = self.opts.allexport || self.arrays.has_attr(var_name, VarAttrs::EXPORTED) || self.env.get(var_name).is_some_and(|e| e.exported);
                    self.env.set(var_name, item, exported)?;
                    fl.index += 1;
                    fl.ran_body = true;
                    let body = fl.body;
                    let in_cond = fl.in_cond;
                    self.vm.frames.try_push(Frame::ForLoop(fl))?;
                    self.push_stmt_list(body, in_cond)?;
                }
                Frame::CStyleFor(mut cf) => {
                    self.current_line = cf.line;
                    match cf.phase {
                        CForPhase::Init => {
                            if let Some(init) = cf.init {
                                if let Err(err) = self.eval_arith_cmd(ast, init) {
                                    match err {
                                        Fail::Arith(m) => {
                                            self.write_arith_error(&m, true)?;
                                            return Ok(None);
                                        }
                                        other => return Err(other),
                                    }
                                }
                            }
                            cf.phase = CForPhase::Cond;
                            self.vm.frames.try_push(Frame::CStyleFor(cf))?;
                        }
                        CForPhase::Cond => {
                            if !self.tick() {
                                self.vm.frames.try_push(Frame::CStyleFor(cf))?;
                                return Ok(Some(Step::OutOfFuel));
                            }
                            cf.iter += 1;
                            let max_iter = self.shell.lim.vals[I_LOOP_ITER];
                            if cf.iter > max_iter {
                                return Err(Fail::LoopLimit("for"));
                            }
                            if let Some(cond) = cf.cond {
                                match self.eval_arith_cmd(ast, cond) {
                                    Ok(v) if v == 0.0 || v.is_nan() => {
                                        self.last_exit = cf.last_body_exit;
                                        return Ok(None);
                                    }
                                    Ok(_) => {}
                                    Err(Fail::Arith(m)) => {
                                        self.write_arith_error(&m, true)?;
                                        return Ok(None);
                                    }
                                    Err(other) => return Err(other),
                                }
                            }
                            let body = cf.body;
                            let in_cond = cf.in_cond;
                            cf.phase = CForPhase::AfterBody;
                            self.vm.frames.try_push(Frame::CStyleFor(cf))?;
                            self.push_stmt_list(body, in_cond)?;
                        }
                        CForPhase::AfterBody => {
                            cf.last_body_exit = self.last_exit;
                            if let Some(upd) = cf.update {
                                if let Err(err) = self.eval_arith_cmd(ast, upd) {
                                    match err {
                                        Fail::Arith(m) => {
                                            self.write_arith_error(&m, true)?;
                                            return Ok(None);
                                        }
                                        other => return Err(other),
                                    }
                                }
                            }
                            cf.phase = CForPhase::Cond;
                            self.vm.frames.try_push(Frame::CStyleFor(cf))?;
                        }
                    }
                }
                Frame::Loop {
                    until,
                    cond,
                    body,
                    phase,
                    mut iter,
                    mut last_body_exit,
                    in_cond,
                } => match phase {
                    LoopPhase::CondStart => {
                        if !self.tick() {
                            self.push_loop_frame(until, cond, body, phase, iter, last_body_exit, in_cond)?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        iter += 1;
                        let max_iter = limits::index_of("maxLoopIterations")
                            .map_or(u64::MAX, |i| self.shell.lim.vals[i]);
                        if iter > max_iter {
                            return Err(Fail::LoopLimit(if until { "until" } else { "while" }));
                        }
                        self.push_loop_frame(until, cond, body, LoopPhase::AfterCond, iter, last_body_exit, in_cond)?;
                        self.push_stmt_list(cond, true)?;
                    }
                    LoopPhase::AfterCond => {
                        let done = if until {
                            self.last_exit == 0
                        } else {
                            self.last_exit != 0
                        };
                        if done {
                            self.last_exit = last_body_exit;
                        } else {
                            self.push_loop_frame(until, cond, body, LoopPhase::AfterBody, iter, last_body_exit, in_cond)?;
                            self.push_stmt_list(body, in_cond)?;
                        }
                    }
                    LoopPhase::AfterBody => {
                        last_body_exit = self.last_exit;
                        self.push_loop_frame(until, cond, body, LoopPhase::CondStart, iter, last_body_exit, in_cond)?;
                    }
                },
                Frame::SimpleResume(cmd_id, simple) => {
                    self.vm.simple = Some(KBox::into_inner(simple));
                    return self.step_simple_cmd(program, cmd_id);
                }
                Frame::SubstEnd(end) => self.end_subst(end)?,
                Frame::ArithText { word, mut ev } => {
                    let Some(text) = self.scalar_word_job(ast, &mut ev, word, false)? else {
                        let req = self.vm.subst_req.take();
                        self.vm.frames.try_push(Frame::ArithText { word, ev })?;
                        let Some(part) = req else { return Ok(Some(Step::OutOfFuel)) };
                        self.start_subst(ast, part, 1)?;
                        return Ok(None);
                    };
                    match self.eval_arith_cmd_text(&text) {
                        Ok(v) => self.last_exit = if v != 0.0 && !v.is_nan() { 0 } else { 1 },
                        Err(Fail::Arith(m)) => self.write_arith_error(&m, true)?,
                        Err(other) => return Err(other),
                    }
                }
                Frame::Case(st) => return self.step_case(program, st),
                Frame::Conditional(st) => return self.step_conditional(program, st),
                Frame::ScriptEnd(saved) => self.restore_script(saved),
                Frame::ExecEnd => {
                    self.traps = Traps::new_in(&self.live);
                    if matches!(self.unwind_scope_exit()?, Flow::Exit) { self.vm.exit_script = true; }
                    return Ok(None);
                }
                Frame::SubshellEnd(saved) => {
                    let SubshellEnd { env, state, comps, comp_default, .. } = KBox::into_inner(saved);
                    self.env = env;
                    self.restore_state(state);
                    self.vm.comps = comps;
                    self.vm.comp_default = comp_default;
                }
                Frame::Restore { mut undo, mut remaining, mut credit } => {
                    while let Some(pos) = undo.len().checked_sub(1) {
                        let (name, previous) = undo.entry(pos).expect("nonempty undo stack");
                        let len = name.bytes().len();
                        let left = remaining.get_or_insert_with(|| {
                            let shift = if previous.is_none() {
                                self.env.removal_bytes(name)
                            } else {
                                0
                            };
                            Self::name_work(len, undo.len(), 1)
                                + Self::name_work(len, self.env.len(), 3)
                                + shift
                        });
                        if !self.pay_bytes(left) {
                            self.vm
                                .frames
                                .try_push(Frame::Restore { undo, remaining, credit })?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        let (name, previous) = undo.pop().expect("nonempty undo stack");
                        match (self.env.position(name.bytes()), previous) {
                            (Some(pos), Some(value)) => {
                                self.env.replace_at(pos, value);
                            }
                            (Some(pos), None) => {
                                self.env.remove_at(pos);
                            }
                            (None, Some(value)) => {
                                credit.release_all();
                                self.env.insert_shared(&name, value)?;
                            }
                            (None, None) => {}
                        }
                        remaining = None;
                    }
                    credit.release_all();
                }
                Frame::Func(frame) => self.return_function(frame)?,
                Frame::ProgEnd(pe) => self.end_program(pe, true)?,
                Frame::CompgenCollect(c) => return self.compgen_continue(c),
                Frame::SourceLoad(st) => return self.step_source_load(st),
                Frame::BareFdEnd(st) => self.finish_bare_fd(st), Frame::Xtrace(st) => return self.step_xtrace(program, st), Frame::BodyCatch => {}
                _ => unreachable!(),
        }
        Ok(None)
    }

    fn command_redirs(ast: &Ast, cmd: CmdId) -> Span {
        match ast.commands[cmd.0 as usize] {
            Command::Simple(s) => s.redirs,
            Command::If { redirs, .. }
            | Command::For { redirs, .. }
            | Command::CStyleFor { redirs, .. }
            | Command::While { redirs, .. }
            | Command::Until { redirs, .. }
            | Command::Case { redirs, .. }
            | Command::Subshell { redirs, .. }
            | Command::Group { redirs, .. }
            | Command::FunctionDef { redirs, .. }
            | Command::Arithmetic { redirs, .. }
            | Command::Conditional { redirs, .. } => redirs,
            Command::AnalysisCoprocess { .. } => unreachable!("analysis-only command"),
        }
    }

    #[inline(never)]
    pub(super) fn redirect_error(&mut self, operand: &[u8], code: Code) -> Result<(), Fail> {
        let message: &[u8] = match code {
            Code::IsDirectory => b": Is a directory\n",
            Code::NotDirectory => b": Not a directory\n",
            Code::NotFound => b": No such file or directory\n",
            Code::ReadOnly => b": Read-only file system\n",
            _ => b": cannot write file\n",
        };
        for bytes in [b"bash: ".as_slice(), operand, message] {
            self.write_out(Chan::Stderr, bytes)?;
        }
        self.last_exit = 1;
        Ok(())
    }

    fn exec_command(
        &mut self,
        program: &Program,
        cmd: CmdId,
        in_cond: bool,
    ) -> Result<(), Fail> {
        let ast = &program.ast;
        if matches!(ast.commands[cmd.0 as usize], Command::Simple(_)) {
            self.vm.frames.try_push(Frame::SimpleCmd(cmd))?;
            return Ok(());
        }
        self.exec_compound_command(program, cmd, in_cond)
    }

    #[inline(never)]
    fn exec_compound_command(
        &mut self,
        program: &Program,
        cmd: CmdId,
        in_cond: bool,
    ) -> Result<(), Fail> {
        let ast = &program.ast;
        match ast.commands[cmd.0 as usize] {
            Command::Simple(_) => unreachable!(),
            Command::If {
                clauses, else_body, ..
            } => {
                self.hit("bash:cmd:If")?;
                self.vm.frames.try_push(Frame::If {
                    clauses,
                    else_body,
                    index: 0,
                    checking_cond: true,
                    in_cond,
                })?;
            }
            Command::For {
                var, words, body, ..
            } => {
                self.hit("bash:cmd:For")?;
                let var_bytes = ast.bytes(var);
                if !identifier(var_bytes) {
                    let var_str = core::str::from_utf8(var_bytes).unwrap_or("?");
                    let msg = fmt_in(&self.live, |s| {
                        write!(s, "bash: `{var_str}': not a valid identifier\n")
                    })?;
                    self.write_out(Chan::Stderr, msg.as_str().as_bytes())?;
                    self.last_exit = 1;
                    return Ok(());
                }
                let fi = KBox::try_new_in(
                    ForInit {
                        var,
                        words,
                        body,
                        word_idx: 0,
                        arg: None,
                        pos_fields: None,
                        items: KVec::new_in(&self.live),
                        delims: Delimiters::new(),
                        in_cond,
                        ev: None,
                        brace: None,
                    },
                    &self.live,
                )
                .map_err(|(_, e)| e)?;
                self.vm.frames.try_push(Frame::ForInit(fi))?;
            }
            Command::While { cond, body, .. } => {
                self.hit("bash:cmd:While")?;
                self.push_loop_frame(false, cond, body, LoopPhase::CondStart, 0, 0, in_cond)?;
            }
            Command::Until { cond, body, .. } => {
                self.hit("bash:cmd:Until")?;
                self.push_loop_frame(true, cond, body, LoopPhase::CondStart, 0, 0, in_cond)?;
            }
            Command::Subshell { body, .. } => {
                self.hit("bash:cmd:Subshell")?;
                if body.is_empty() {
                    self.last_exit = 0;
                    return Ok(());
                }
                let parent_in_loop = self.vm.frames.iter().rev()
                    .take_while(|f| !f.is_scope_end())
                    .any(|f| matches!(f, Frame::CStyleFor(_) | Frame::ForLoop(_) | Frame::Loop { .. }));
                self.push_subshell_end(parent_in_loop)?;
                self.vm.frames.try_push(Frame::BodyCatch)?;
                self.push_stmt_list(body, in_cond)?;
            }
            Command::Group { body, .. } => {
                self.hit("bash:cmd:Group")?;
                if body.is_empty() {
                    self.last_exit = 0;
                } else {
                    self.vm.frames.try_push(Frame::BodyCatch)?;
                    self.push_stmt_list(body, in_cond)?;
                }
            }
            Command::FunctionDef { name, .. } => {
                let remaining =
                    Self::name_work(ast.bytes(name).len(), self.vm.functions.len(), 2);
                self.vm.frames.try_push(Frame::Define { def: cmd, remaining })?;
            }
            Command::CStyleFor {
                init,
                cond,
                update,
                body,
                line,
                ..
            } => {
                self.hit("bash:cmd:CStyleFor")?;
                let cf = KBox::try_new_in(
                    CStyleForState {
                        init,
                        cond,
                        update,
                        body,
                        line,
                        phase: CForPhase::Init,
                        iter: 0,
                        last_body_exit: 0,
                        in_cond,
                    },
                    &self.live,
                )
                .map_err(|(_, e)| e)?;
                self.vm.frames.try_push(Frame::CStyleFor(cf))?;
            }
            Command::Case { word, items, .. } => {
                self.hit("bash:cmd:Case")?;
                self.start_case(word, items, in_cond)?;
            }
            Command::Arithmetic { expr, line, .. } => {
                self.hit("bash:cmd:ArithmeticCommand")?;
                self.current_line = line;
                if let super::syntax::ArithExpr::TextWord { word, .. } = ast.arith_nodes[expr.0 as usize] {
                    return Ok(self.vm.frames.try_push(Frame::ArithText { word, ev: None })?);
                }
                match self.eval_arith_cmd(ast, expr) {
                    Ok(v) => self.last_exit = if v != 0.0 && !v.is_nan() { 0 } else { 1 },
                    Err(Fail::Arith(m)) => self.write_arith_error(&m, true)?,
                    Err(other) => return Err(other),
                }
            }
            Command::Conditional { expr, line, .. } => {
                self.hit("bash:cmd:ConditionalCommand")?;
                self.current_line = line;
                self.start_conditional(expr)?;
            }
            Command::AnalysisCoprocess { .. } => unreachable!("analysis-only command"),
        }
        Ok(())
    }

    pub(super) fn update_status(&mut self) -> Result<(), Fail> {
        if self.last_exit == 0 { return Ok(self.env.set(b"?", b"0", false)?); }
        self.update_status_nonzero()
    }
    #[inline(never)]
    fn update_status_nonzero(&mut self) -> Result<(), Fail> {
        let mut status = Diagnostic::new();
        let _ = write!(status, "{}", self.last_exit);
        self.env.set(b"?", status.bytes(), false)?;
        Ok(())
    }

    #[inline(never)]
    fn begin_stage(
        &mut self,
        pipeline_idx: usize,
        next_stage: Option<usize>,
        pipe_both: bool,
        input: Option<KChunks>,
        env: Env,
        in_cond: bool,
    ) -> Result<(), Fail> {
        let prior_env = core::mem::replace(&mut self.env, env);
        let end = StageEnd {
            env: prior_env,
            pipeline_idx,
            next_stage,
            previous_exit: self.last_exit,
            state: self.save_state()?,
            remaining: None,
            in_cond,
            abort: false,
        };
        self.setup_stage_fds(input, next_stage.is_some(), pipe_both)?;
        let end = KBox::try_new_in(end, &self.live).map_err(|(_, e)| e)?;
        self.vm.frames.try_push(Frame::StageEnd(end))?;
        Ok(())
    }

    /// Saves env, shell state and the completion registry, then pushes the
    /// `SubshellEnd` frame (shared by both subshell scheduling sites).
    fn push_subshell_end(&mut self, parent_in_loop: bool) -> Result<(), Fail> {
        let env = self.env.try_clone()?;
        let mut state = self.save_state()?;
        // Parentheses isolate the group cursor but share the descriptor position.
        state.saved_cursor = self.fds.group_cursor().map(|p| p.get());
        self.charge_work(self.comp_cost())?;
        let mut comps = KVec::new_in(&self.live);
        let mut comp_default = KBytes::new_in(&self.live);
        self.save_comps(&mut comps, &mut comp_default)?;
        let saved = KBox::try_new_in(SubshellEnd { env, state, comps, comp_default, parent_in_loop }, &self.live).map_err(|(_, e)| e)?;
        self.vm.frames.try_push(Frame::SubshellEnd(saved))?;
        Ok(())
    }

    fn clone_bytes(&self, src: &[KBytes]) -> Result<KVec<KBytes>, Fail> {
        let mut out = KVec::with_capacity_in(src.len(), &self.live)?;
        for b in src.iter() {
            out.try_push(bytes_in(b, &self.live)?)?;
        }
        Ok(out)
    }

    /// Copies the state a subshell or pipeline stage may change, and gives the child its own
    /// `BASHPID`.
    pub(super) fn save_state(&mut self) -> Result<ShellState, Fail> {
        #[cfg(not(feature = "bc2"))] self.charge_work(self.state_cost())?;
        let params = self.clone_bytes(&self.params)?;
        let mut functions = KMap::new_in(&self.live);
        for (k, v) in self.vm.functions.iter() {
            functions.try_insert(bytes_in(k, &self.live)?, v.clone())?;
        }
        let mut alias_active = KVec::with_capacity_in(self.vm.alias_active.len(), &self.live)?;
        for n in self.vm.alias_active.iter() {
            alias_active.try_push(bytes_in(n, &self.live)?)?;
        }
        let dirs = self.clone_bytes(&self.dirs)?;
        let state = ShellState {
            arrays: self.arrays.try_clone_in(&self.live)?,
            opts: self.opts,
            shopt: self.shopt,
            bash_pid: self.bash_pid,
            params,
            cwd: bytes_in(&self.cwd, &self.live)?,
            dirs,
            functions,
            alias_active,
            fds: self.fds.try_clone_in(&self.live)?,
            traps: self.traps.enter_subshell(&self.live)?,
            last_arg: self.last_arg.clone(),
            cells: self.frame_cells(),
            nested_env: None,
            nested_stdin: None,
            nested_lease: None,
            saved_cursor: None,
            nested_search: PathSearch::default(),
            script_reset: false,
            call_depth: 0,
            source_depth: 0,
            source_frames: 0,
            cur_source: None,
            source_tail: KVec::new_in(&self.live),
            call_line: 0,
            last_subst_exit: None,
            errexit_safe: false,
        };
        self.bash_pid = self.next_virtual_pid;
        self.next_virtual_pid = self.next_virtual_pid.saturating_add(1);
        Ok(state)
    }

    /// Work units of copying the saved state: one per element, key, name or variable, plus one per
    /// `BYTE_CHUNK` bytes, so a large array cannot make every stage or subshell free to copy.
    pub(super) fn state_cost(&self) -> u64 {
        let bytes = |b: &[u8]| 1 + (b.len() / BYTE_CHUNK) as u64;
        let mut cost = 1 + bytes(&self.cwd);
        for b in self.dirs.iter().chain(self.params.iter()) {
            cost = cost.wrapping_add(bytes(b));
        }
        cost = cost.wrapping_add((self.vm.functions.len() + self.arrays.attrs.len() + self.fds.user.len() + self.vm.alias_active.len()) as u64);
        cost = cost.wrapping_add(self.traps.state_cost());
        for (n, e) in self.env.iter() {
            cost = cost.wrapping_add(bytes(n.bytes()).wrapping_add((e.value.len() / BYTE_CHUNK) as u64));
        }
        for (name, arr) in self.arrays.arrays.iter() {
            cost = cost.wrapping_add(bytes(name));
            match arr {
                ShellArray::Indexed(v) => {
                    for (_, x) in v.iter() {
                        cost = cost.wrapping_add(bytes(x));
                    }
                }
                ShellArray::Assoc(v) => {
                    for (k, x) in v.iter() {
                        cost = cost.wrapping_add(bytes(k).wrapping_add(bytes(x)));
                    }
                }
            }
        }
        cost
    }

    pub(super) fn restore_state(&mut self, s: ShellState) {
        self.arrays = s.arrays;
        self.opts = s.opts;
        self.shopt = s.shopt;
        self.bash_pid = s.bash_pid;
        self.params = s.params;
        self.cwd = s.cwd;
        self.dirs = s.dirs;
        self.vm.functions = s.functions;
        self.vm.alias_active = s.alias_active;
        self.fds = s.fds;
        self.fds.restore_cursor(s.saved_cursor);
        self.traps = s.traps;
        self.last_arg = s.last_arg;
        self.truncate_cells(s.cells);
        if s.script_reset {
            if s.nested_lease.is_some() {
                self.vm.io.stdin_lease = s.nested_lease;
            }
            self.vm.call_depth = s.call_depth;
            self.vm.source_depth = s.source_depth;
            self.vm.source_frames = s.source_frames;
            self.vm.cur_source = s.cur_source;
            self.vm.source_tail = s.source_tail;
            self.vm.call_line = s.call_line;
            self.vm.last_subst_exit = s.last_subst_exit;
            self.vm.opt.errexit_safe = s.errexit_safe;
        } else {
            self.vm.opt.errexit_safe = false;
        }
    }

    fn hit(&mut self, feature: &str) -> Result<(), Fail> {
        if self.vm.io.skip_cmd_hit && feature.starts_with("bash:cmd:") {
            self.vm.io.skip_cmd_hit = false;
            return Ok(());
        }
        self.hit_coverage(feature)
    }

    fn expander<'a>(&'a self, program: &'a Program) -> Expander<'a> {
        Expander {
            fiber: self,
            ast: &program.ast,
        }
    }

    fn precharge_undo(&self, credit: &mut Credit) -> Result<(), Fail> {
        credit.charge(self.restore_credit_bytes(true, false))?;
        Ok(())
    }

    fn restore_after_command(&mut self, simple: &mut Simple) -> Result<(), Fail> {
        if !simple.undo.is_empty() {
            let credit = simple.undo_credit.take();
            let undo = core::mem::replace(&mut simple.undo, OrderedNames::new_in(&self.live));
            self.vm.frames.try_push(Frame::Restore {
                undo,
                remaining: None,
                credit,
            })?;
        }
        Ok(())
    }

    #[inline(never)]
    fn run_assigns(
        &mut self,
        program: &Program,
        assigns: &[super::syntax::Assign],
        has_command: bool,
        s: &mut Simple,
    ) -> Result<bool, Fail> {
        let ast = &program.ast;
        while s.assign_idx < assigns.len() {
            let assign = assigns[s.assign_idx];
            let a = s.assignment.get_or_insert_with(|| {
                let len = ast.bytes(assign.name).len();
                let mut remaining = Self::name_work(len, self.env.len(), 3);
                if has_command {
                    remaining += Self::name_work(len, s.undo.len(), 3);
                }
                AssignmentState {
                    name: assign.name,
                    append: assign.append,
                    value_word: assign.value,
                    remaining,
                    position: None,
                }
            });
            let name = ast.bytes(a.name);
            if !self.pay_bytes(&mut a.remaining) {
                return Ok(false);
            }
            if self.is_readonly(name) {
                if !has_command {
                    return Err(Fail::Readonly(bytes_in(name, &self.live)?));
                }
                self.write_error(name, b"readonly variable")?;
                s.assignment = None;
                s.assign_idx += 1;
                continue;
            }
            if let (Some(sub), Some(val_word)) = (assign.subscript, a.value_word) {
                if !self.exec_subscript_assign(ast, &assign, ast.bytes(sub), val_word, &mut s.args, &mut s.ev)? {
                    return Ok(false);
                }
                s.assignment = None;
                s.assign_idx += 1;
                continue;
            }
            if let Some(elems) = assign.array {
                // Elements holding a substitution expand first, resumably (bash expands them all
                // before the assignment).
                let words = &ast.word_lists[elems.range()];
                let plain = has_command || self.arrays.is_assoc(name);
                while let Some(&w) = words.get(s.arr_vals.len()).filter(|_| !plain) {
                    let mut vals = None;
                    let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
                    if self.elem_needs_job(ast, parts) || (word_has_brace(ast, w) && !keyed(ast, parts)) {
                        let mut out = KVec::new_in(&self.live);
                        let done = if word_has_brace(ast, w) {
                            self.brace_job(ast, w, &mut s.brace, &mut out)?
                        } else {
                            self.fields_job(ast, w, &mut s.ev, &mut out)?
                        };
                        if !done {
                            return Ok(false);
                        }
                        vals = Some(out);
                    }
                    s.arr_vals.try_push(vals)?;
                }
                let mut pre = core::mem::replace(&mut s.arr_vals, KVec::new_in(&self.live));
                self.exec_array_literal_assign(ast, name, elems, assign.append, has_command, &mut s.undo, &mut s.undo_credit, &mut pre)?;
                s.assignment = None;
                s.assign_idx += 1;
                continue;
            }
            let Some(val_word) = a.value_word else {
                s.assignment = None;
                s.assign_idx += 1;
                continue;
            };
            let is_ref = !has_command && self.arrays.has_attr(name, VarAttrs::NAMEREF);
            let value = if self.needs_mut(ast, val_word)
                || word_has_colon_tilde(ast, val_word)
            {
                // Expansion may add or remove variables (`$((a[1]=5))` promotes `a` to an
                // array), so the slot is resolved by name only afterwards.
                let Some(mut v) = self.scalar_word_job(ast, &mut s.ev, val_word, true)? else { return Ok(false) };
                a.position = self.env.position(name);
                if let Some((_, prev)) = a.position.filter(|_| a.append && !is_ref).and_then(|p| self.env.entry(p)) {
                    let mut joined = bytes_in(&prev.value, &self.live)?;
                    joined.try_extend_from_slice(&v)?;
                    v = joined;
                }
                v
            } else {
                let ex = self.expander(program);
                let scalar = s.scalar.get_or_insert_with(|| {
                    a.position = self.env.position(name);
                    Scalar::new(&ex)
                });
                let previous = a
                    .position
                    .and_then(|pos| self.env.entry(pos))
                    .map(|(_, value)| value);
                let Some(value) = scalar.run(
                    &ex,
                    val_word,
                    if a.append && !is_ref {
                        previous.map_or(b"".as_slice(), |e| &e.value)
                    } else {
                        b""
                    },
                )?
                else {
                    return Ok(false);
                };
                s.scalar = None;
                value
            };
            if is_ref {
                self.assign_ref(name, value, a.append)?;
                s.assignment = None;
                s.assign_idx += 1;
                continue;
            }
            let previous_exp = a
                .position
                .and_then(|pos| self.env.entry(pos))
                .is_some_and(|(_, e)| e.exported);
            let value = self.apply_var_attrs(name, value)?;
            if self.opts.xtrace || name == b"PIPESTATUS" { self.after_scalar_assign(&mut s.trace, name, &value)?; }
            let exported = has_command
                || self.opts.allexport
                || self.arrays.has_attr(name, VarAttrs::EXPORTED)
                || previous_exp;
            if !has_command {
                if let Some(arr) = self.arrays.arrays.get_mut(name) {
                    let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
                    match arr {
                        ShellArray::Indexed(_) => arr.set_indexed(0, &value, false, cap, &self.live)?,
                        ShellArray::Assoc(_) => arr.set_assoc(b"0", &value, false, cap, &self.live)?,
                    }
                    s.assignment = None;
                    s.assign_idx += 1;
                    continue;
                }
            }
            if has_command && a.position.is_some() && s.undo.position(name).is_none() {
                self.precharge_undo(&mut s.undo_credit)?;
            }
            let value = self.env.own_value(value, exported)?;
            // §4.1: a plain assignment materialises the binding; a prefix assignment of this
            // command is the unmaterialised temp-env value `local` may find beneath it.
            value.materialized.set(!has_command);
            let (key, previous) = if let Some(pos) = a.position {
                let previous = self.env.replace_at(pos, value);
                (self.env.entry(pos).expect("just replaced").0, Some(previous))
            } else {
                (self.env.insert(name, value)?, None)
            };
            if has_command && s.undo.position(name).is_none() {
                s.undo.insert_shared(key, previous)?;
            }
            s.assignment = None;
            s.assign_idx += 1;
        }
        Ok(true)
    }

    fn simple(
        &mut self,
        program: &Program,
        scmd: SimpleCmd,
        s: &mut Simple,
    ) -> Result<Option<Flow>, Fail> {
        let ast = &program.ast;
        let has_command = scmd.name.is_some();
        if !s.entered {
            s.cov_mark = self.coverage.len();
            s.cov_wg_from = usize::MAX;
            s.cov_prog = 0;
            s.cov_key = u32::MAX;
            let mut skip_hit = false;
            if let Some(key) = scmd.name.map(|w| w.0) {
                let prog = program as *const Program as usize;
                for rec in self.vm.alias_cov_stack.as_mut_slice().iter_mut().rev() {
                    if rec.prog == prog && rec.target_key == key && !rec.consumed {
                        rec.consumed = true;
                        s.cov_wg_from = rec.wg_from;
                        s.cov_prog = prog;
                        s.cov_key = key;
                        skip_hit = rec.single;
                        break;
                    }
                }
            }
            if !skip_hit {
                self.hit("bash:cmd:SimpleCommand")?;
            }
            s.entered = true;
            self.vm.last_subst_exit = None;
        }
        let assigns = &ast.assigns[scmd.assigns.range()];
        if s.assign_idx < assigns.len() && !self.run_assigns(program, assigns, has_command, s)? {
            return Ok(None);
        }
        let Some(cmd_word) = scmd.name else {
            if self.opts.xtrace && !s.trace.lines.is_empty() { return self.finish_bare_simple(scmd.redirs, s); }
            self.last_arg = None;
            self.push_bare_redirs(scmd.redirs)?;
            return Ok(Some(Flow::Next));
        };

        if !s.name_done {
            s.alias_pending = self.alias_pending(ast, cmd_word)?;
        }
        if !s.alias_pending {
            if let Some(builtin) = literal_assign_builtin(ast, cmd_word) {
                return self.simple_literal_assign(ast, program, builtin, scmd, s);
            }
        }

        if !s.name_done {
            let name = if self.needs_mut(ast, cmd_word) {
                let Some(n) = self.scalar_word_job(ast, &mut s.ev, cmd_word, false)? else { return Ok(None) };
                n
            } else {
                let ex = self.expander(program);
                let scalar = s.scalar.get_or_insert_with(|| Scalar::new(&ex));
                let Some(name) = scalar.run(&ex, cmd_word, b"")? else {
                    return Ok(None);
                };
                s.scalar = None;
                name
            };
            s.name = Some(name);
            s.name_done = true;
        }

        let arg_words = &ast.word_lists[scmd.args.range()];
        while s.arg_idx < arg_words.len() {
            if s.alias_pending && s.alias_bounds.len() == s.arg_idx {
                let at = s.args.len();
                s.alias_bounds.try_push(at)?;
                let cov_at = self.coverage.len();
                s.alias_cov_bounds.try_push(cov_at)?;
            }
            let word = arg_words[s.arg_idx];
            if word_has_brace(ast, word) {
                if s.brace.is_none() && s.arg_idx < s.cov_wg_from {
                    self.hit("bash:expansion:word_glob")?;
                }
                if !self.brace_job(ast, word, &mut s.brace, &mut s.args)? {
                    return Ok(None);
                }
                s.arg_idx += 1;
                continue;
            }
            if self.needs_mut(ast, word) {
                if !self.fields_job(ast, word, &mut s.ev, &mut s.args)? {
                    return Ok(None);
                }
                s.arg_idx += 1;
                continue;
            }
            if s.arg.is_none() && s.arg_idx < s.cov_wg_from {
                self.hit("bash:expansion:word_glob")?;
            }
            if s.arg.is_none() {
                let (split, positional) = self.expander(program).splitting(word);
                if split && !positional {
                    self.hit("bash:expansion:word_split")?;
                }
                s.arg = Some(Argument::new(&self.expander(program), word, split));
            }
            let arg = s.arg.as_mut().expect("argument expansion started");
            if !arg.run(&self.expander(program), word, &mut s.delims, &mut s.args)? {
                return Ok(None);
            }
            s.arg = None;
            s.arg_idx += 1;
        }
        if s.alias_pending && s.alias_bounds.len() == arg_words.len() {
            let at = s.args.len();
            s.alias_bounds.try_push(at)?;
            let cov_at = self.coverage.len();
            s.alias_cov_bounds.try_push(cov_at)?;
        }

        if !s.dispatch_ready {
            let name = s.name.as_mut().expect("command word expanded");
            let elide = name.is_empty() && self.expander(program).is_all_unquoted_param(cmd_word);
            if s.args.len() as u64 + self.args.len() as u64
                > self.shell.lim.vals[I_ARRAY_ELEMENTS]
            {
                return Err(Fail::Arguments);
            }
            if !self.args.is_empty() {
                let mut appended = core::mem::replace(&mut self.args, KVec::new_in(&self.live));
                s.args.try_reserve_exact(appended.len())?;
                for value in appended.as_mut_slice() {
                    s.args
                        .try_push(core::mem::replace(value, KBytes::new_in(&self.live)))?;
                }
            }
            self.restore_after_command(s)?;
            if elide {
                if s.args.is_empty() {
                    if self.opts.xtrace && !s.trace.lines.is_empty() { return self.finish_bare_simple(scmd.redirs, s); }
                    self.last_arg = None;
                    self.push_bare_redirs(scmd.redirs)?;
                    return Ok(Some(Flow::Next));
                }
                s.name = Some(s.args.remove(0));
            }
            s.dispatch_ready = true;
            if s.alias_pending {
                // Expand the alias once, before redirections and the fast path: the stored
                // outcome drives the policy, Step 6 and dispatch, so the alias table is
                // never re-read after redirection setup (§4.4).
                let name = s.name.as_deref().unwrap_or_default();
                match self.prepare_alias(ast, cmd_word, name, &s.args, &s.alias_bounds, arg_words)? {
                    super::alias::AliasPrepOutcome::Aborted => return Ok(Some(Flow::Next)),
                    super::alias::AliasPrepOutcome::NotAlias => {}
                    super::alias::AliasPrepOutcome::Prep(prep) => s.alias_prep = prep,
                }
            }
            if !scmd.redirs.is_empty() {
                // An entered `exec` alias wins dispatch over the builtin (§4.4): the redirection wraps
                // the aliased command and stays scoped instead of persisting on the shell. A rejected
                // expansion still runs the builtin, whose redirections are persistent.
                let entered = matches!(s.alias_prep, super::alias::AliasPrep::Entered(_));
                let exec_builtin = self.unshadowed_exec(s.name.as_deref()) || is_redir_exec(s.name.as_deref(), &s.args);
                let persistent = exec_builtin && !entered;
                let policy = if persistent { RedirPolicy::Persistent } else { RedirPolicy::Scoped };
                self.vm.redir_req = Some((scmd.redirs, policy));
                return Ok(None);
            }
        }
        // Step 6: redirection-only `exec` is the POSIX special builtin, ahead of any `exec` function.
        // An entered alias of that name wins dispatch and runs in its place (§4.4); a rejected
        // alias leaves the fast path to the builtin.
        if !matches!(s.alias_prep, super::alias::AliasPrep::Entered(_)) && is_redir_exec(s.name.as_deref(), &s.args) {
            self.last_exit = 0;
            return Ok(Some(Flow::Next));
        }
        if self.opts.xtrace && !s.trace.done && !self.trace_simple_cmd(s)? { return Ok(None); }

        let name = s.name.as_ref().expect("command word expanded");
        let last_arg = s.args.last().unwrap_or(name);
        s.last_arg
            .try_reserve_exact(last_arg.len().saturating_sub(s.last_arg.len()))?;
        while s.last_arg.len() < last_arg.len() {
            if !self.tick() {
                return Ok(None);
            }
            let start = s.last_arg.len();
            s.last_arg.try_extend_from_slice(
                &last_arg[start..(start + BYTE_CHUNK).min(last_arg.len())],
            )?;
        }
        self.vm.call_line = scmd.line;
        if let super::alias::AliasPrep::Entered(entered) = core::mem::replace(&mut s.alias_prep, super::alias::AliasPrep::Idle) {
            self.enter_alias(entered, cmd_word.0, s.cov_mark, &s.alias_bounds, &s.alias_cov_bounds, &s.args, arg_words.len())?;
            return Ok(Some(Flow::Next));
        }
        if s.cov_wg_from != usize::MAX {
            self.alias_mark_dispatch(s);
        }
        let name = s.name.as_mut().expect("command word expanded");
        self.dispatch(name, &mut s.args, &mut s.last_arg, &mut s.path)
    }

    #[inline(never)]
    fn simple_literal_assign(&mut self, ast: &Ast, program: &Program, builtin: &[u8], scmd: SimpleCmd, s: &mut Simple) -> Result<Option<Flow>, Fail> {
        if !s.name_done {
            self.restore_after_command(s)?; s.name_done = true;
            if !scmd.redirs.is_empty() { self.vm.redir_req = Some((scmd.redirs, RedirPolicy::Scoped)); return Ok(None); }
        }
        if self.opts.xtrace && !s.trace.done && !self.trace_assign_cmd(ast, program, builtin, &ast.word_lists[scmd.args.range()], s)? { return Ok(None); }
        if self.opts.posix && matches!(builtin, b"export" | b"readonly") { self.cancel_prefix_restore(); }
        self.start_builtin_io(builtin)?;
        let done = self.exec_assign_builtin(ast, program, builtin, &ast.word_lists[scmd.args.range()], s).inspect_err(|_| { self.finish_cmd_io(1); })?;
        if !done { if self.finish_cmd_io(0) != 0 && s.decl_exit == 0 { s.decl_exit = 1; } return Ok(None); }
        self.last_exit = self.finish_cmd_io(self.last_exit); Ok(Some(Flow::Next))
    }

    /// `exec` reaching the wrapper dispatcher: POSIX mode, or no `exec` function shadows the builtin.
    fn unshadowed_exec(&self, name: Option<&[u8]>) -> bool {
        name == Some(b"exec") && (self.opts.posix || !self.vm.functions.contains_key(b"exec".as_slice()))
    }

    #[inline(never)]
    fn dispatch(
        &mut self,
        name: &mut KBytes,
        args: &mut KVec<KBytes>,
        last_arg: &mut KBytes,
        search: &mut PathSearch,
    ) -> Result<Option<Flow>, Fail> {
        if !search.prepared {
            self.peel_wrappers(name, args, &mut search.mode)?;
            search.prepared = true;
        }
        if search.mode.query != 0 {
            let flow = self.query_command(args, search)?;
            if matches!(flow, Some(Flow::Next)) {
                self.finish_dispatch(args, last_arg)?;
                if search.mode.exec_replace { self.vm.frames.try_push(Frame::ExecEnd)?; }
            }
            return Ok(flow);
        }
        let replace = search.mode.exec_replace;
        let only = search.mode.builtin_only;
        let skip = search.mode.skip_functions;
        if search.mode.no_operand {
            self.finish_dispatch(args, last_arg)?;
            self.last_exit = 0;
            if replace { self.vm.frames.try_push(Frame::ExecEnd)?; }
            return Ok(Some(Flow::Next));
        }
        search.local_only = name.rsplit(|&c| c == b'/').next().is_some_and(|base| base.starts_with(b"__"));
        if !search.started {
            if !only && (search.explicit_left.is_some() || name.contains(&b'/')) {
                let left = search.explicit_left.get_or_insert_with(|| {
                    name.len() + if name.starts_with(b"/") { 0 } else { self.cwd.len() }
                });
                if !self.pay_bytes(left) { return Ok(None); }
                let path = self.resolve_path(&self.cwd, name)?;
                return self.explicit_path(name, path, search, args, last_arg);
            }
            let bid = builtins::lookup(name);
            if let Some(id) = bid {
                if self.shell.coverage { self.hit_coverage_id(builtins::cov_id(id))?; }
                if builtins::is_pre(id, self.opts.posix) {
                    if let Some(flow) = self.dispatch_wrapped_builtin(replace, id, name, args, last_arg)? {
                        return Ok(Some(flow));
                    }
                }
            }
            if !skip && !self.vm.functions.is_empty() {
                if let Some(flow) = self.try_call_function(name, args, last_arg)? { return Ok(Some(flow)); }
            }
            if let Some(id) = bid.filter(|&id| builtins::is_post(id, self.opts.posix)) {
                if let Some(flow) = self.dispatch_wrapped_builtin(replace, id, name, args, last_arg)? {
                    return Ok(Some(flow));
                }
            }
            if only || (replace && bid.is_some()) {
                let args = self.finish_dispatch(args, last_arg)?;
                if matches!(name.as_slice(), b"echo" | b"printf" | b"pwd") {
                    if let Some(spec) = self.shell.command(name) {
                        return self.invoke_resolved(replace, Dispatch::Kernel(spec), name, args, None).map(Some);
                    }
                }
                if only && bid.is_none() {
                    self.diag(&[b"builtin: ", name, b": not a shell builtin"], 1)?;
                } else {
                    self.command_error(name, b"command not found", 127)?;
                }
                // `builtin` resolved and ran: its status replaces the scope (§5.8.1 Case A/C), so
                // the failure is not an `exec` resolution failure and the traps do not fire.
                if replace && only {
                    self.vm.frames.try_push(Frame::ExecEnd)?;
                    return Ok(Some(Flow::Next));
                }
                return self.exec_resolution_failure(replace).map(Some);
            }
        }
        let command = match self.find_command(name, search)? {
            None => return Ok(None),
            Some(Find::Suspend(path)) => return self.emit_resolve(path),
            Some(Find::Ready(command)) => command,
        };
        let args = self.finish_dispatch(args, last_arg)?;
        if let Some(command) = command {
            return self.invoke_resolved(replace, command, name, args, search.resolve_cache.take().map(|(path, _)| path)).map(Some);
        }
        #[cfg(feature = "test-commands")]
        if !replace && name.starts_with(b"__") {
            let mut borrowed = KVec::new_in(&self.live);
            for arg in args.iter() { borrowed.try_push(arg.as_slice())?; }
            if let Some(flow) = self.exec_test(name, &borrowed) { return Ok(Some(flow)); }
        }
        self.command_error(name, b"command not found", 127)?;
        self.exec_resolution_failure(replace).map(Some)
    }

    #[inline(never)]
    fn dispatch_wrapped_builtin(
        &mut self, replace: bool, id: u8, name: &[u8], args: &mut KVec<KBytes>, last_arg: &mut KBytes,
    ) -> Result<Option<Flow>, Fail> {
        if replace { self.vm.frames.try_push(Frame::ExecEnd)?; }
        if name == b"help" {
            let args = self.finish_dispatch(args, last_arg)?;
            return self.invoke_kernel_cmd(&crate::cmd::cmd_help::BUILTIN, args).map(Some);
        }
        let flow = if matches!(name, b"read" | b"mapfile" | b"readarray") {
            let args = self.finish_dispatch(args, last_arg)?;
            self.run_builtin_io(name, &args)?
        } else {
            self.dispatch_builtin(id, name, args, last_arg)?
        };
        if replace && flow.is_none() { self.vm.frames.pop(); }
        Ok(flow)
    }

    /// Expands one argument word through the mutating L4 path: brace words branch first,
    /// other words (tilde, arithmetic, subscripts) expand and split in place.
    fn expand_mut_arg(&mut self, ast: &Ast, word: WordId, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        if word_has_brace(ast, word) {
            // Not resumable here: a host-mount listing stays an error, as for other words.
            match self.brace_job(ast, word, &mut None, out)? {
                true => Ok(()),
                false => Err(Fail::GlobHost),
            }
        } else {
            self.expand_arg_l4(ast, word, out)
        }
    }

    /// Rejects `name[key]+=val` when the joined element would exceed `maxStringLength`.
    pub(super) fn append_fits(&self, name: &[u8], key: Result<u64, &[u8]>, val: &[u8], append: bool) -> Result<(), Fail> {
        let arr = self.arrays.arrays.get(name).filter(|_| append);
        let cur = arr.and_then(|a| match key {
            Ok(idx) => a.get_indexed(idx),
            Err(k) => a.get_assoc(k),
        });
        let joined = cur.map_or(0, super::syntax::utf16_len) + super::syntax::utf16_len(val);
        if append && joined > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        Ok(())
    }

    /// Evaluates an indexed-array subscript, counting negative values back from the end.
    pub(super) fn array_index(&mut self, name: &[u8], raw: &[u8]) -> Result<u64, Fail> {
        let i = crate::num::f64_trunc(self.eval_arith_str(raw)?) as i64;
        if i >= 0 {
            return Ok(i as u64);
        }
        let max = self.arrays.arrays.get(name).and_then(ShellArray::max_index);
        if let Some(idx) = super::array::index_from_end(max.or_else(|| self.env.get(name).map(|_| 0)), i) {
            return Ok(idx);
        }
        let (ns, ss) = (core::str::from_utf8(name).unwrap_or("?"), core::str::from_utf8(raw).unwrap_or("?"));
        let msg = fmt_in(&self.live, |w| write!(w, "{ns}[{ss}]: bad array subscript"))?;
        Err(Fail::Arith(msg.into_bytes()))
    }

    /// Executes `name[sub]=value` / `name[sub]+=value`, promoting a scalar to element 0. The value
    /// expands before an associative key; `false` means one of them waits on a substitution, the value
    /// in `parked` (the argument list, still empty).
    fn exec_subscript_assign(
        &mut self,
        ast: &Ast,
        assign: &super::syntax::Assign,
        sub_raw: &[u8],
        val_word: WordId,
        parked: &mut KVec<KBytes>,
        ev: &mut Option<KBox<WordEval>>,
    ) -> Result<bool, Fail> {
        let name = ast.bytes(assign.name);
        if sub_raw.is_empty() {
            let ns = core::str::from_utf8(name).unwrap_or("?");
            let msg = fmt_in(&self.live, |w| write!(w, "{ns}[]: bad array subscript"))?;
            return Err(Fail::Arith(msg.into_bytes()));
        }
        let val = match parked.pop() {
            Some(val) => val,
            None => {
                let Some(val) = self.scalar_word_job(ast, ev, val_word, true)? else { return Ok(false) };
                val
            }
        };
        let mut key = None;
        if let Some(word) = assign.key.map(KeyWord::get).filter(|_| self.arrays.is_assoc(name)) {
            let Some(k) = self.scalar_word_job(ast, ev, word, false)? else {
                parked.try_push(val)?;
                return Ok(false);
            };
            key = Some(self.joined(&[b"'", &k, b"'"])?);
        }
        let val = self.apply_var_attrs(name, val)?;
        self.assign_subscript(name, key.as_deref().unwrap_or(sub_raw), &val, assign.append)?;
        Ok(true)
    }

    /// Stores `name[sub_raw]=val` (or `+=`), promoting a scalar `name` to an indexed array.
    pub(super) fn assign_subscript(&mut self, name: &[u8], sub_raw: &[u8], val: &[u8], append: bool) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        if self.arrays.is_assoc(name) {
            let key = self.text_key(sub_raw)?;
            self.append_fits(name, Err(&key), val, append)?;
            let arr = self.arrays.ensure_assoc(name, &self.live)?;
            return arr.set_assoc(&key, val, append, cap, &self.live);
        }
        let idx = self.array_index(name, sub_raw)?;
        self.append_fits(name, Ok(idx), val, append)?;
        if let Some(pos) = self.env.position(name).filter(|_| !self.arrays.arrays.contains_key(name)) {
            let (_, prev) = self.env.remove_at(pos);
            let arr = self.arrays.ensure_indexed(name, &self.live)?;
            arr.set_indexed(0, &prev.value, false, cap, &self.live)?;
        }
        let arr = self.arrays.ensure_indexed(name, &self.live)?;
        arr.set_indexed(idx, val, append, cap, &self.live)
    }

    /// Assigns `name=(...)` / `name+=(...)`. A prefix assignment before a command exports the
    /// joined text; otherwise the array is rebuilt and rolled back if an element fails.
    #[allow(clippy::too_many_arguments)]
    fn exec_array_literal_assign(
        &mut self,
        ast: &Ast,
        name: &[u8],
        elems: Span,
        append: bool,
        has_command: bool,
        undo: &mut OrderedNames<Option<EnvValue>>,
        undo_credit: &mut Credit,
        pre: &mut [Option<KVec<KBytes>>],
    ) -> Result<(), Fail> {
        let words = &ast.word_lists[elems.range()];
        if has_command {
            if self.env.position(name).is_some() && undo.position(name).is_none() {
                self.precharge_undo(undo_credit)?;
            }
            let mut text = bytes_in(b"(", &self.live)?;
            for (i, &w) in words.iter().enumerate() {
                if i > 0 {
                    text.try_push(b' ')?;
                }
                text.try_extend_from_slice(&self.expand_word_l4(ast, w, false, false)?)?;
            }
            text.try_push(b')')?;
            let val = self.env.own_value(text, true)?;
            let (key, prev) = if let Some(pos) = self.env.position(name) {
                let prev = self.env.replace_at(pos, val);
                (self.env.entry(pos).expect("just replaced").0, Some(prev))
            } else {
                (self.env.insert(name, val)?, None)
            };
            if undo.position(name).is_none() {
                undo.insert_shared(key, prev)?;
            }
            return Ok(());
        }
        let is_assoc = self.arrays.is_assoc(name);
        let prev_arr = self.arrays.arrays.get(name).map(|a| a.try_clone_in(&self.live)).transpose()?;
        let prev_scalar = self.env.position(name).map(|p| self.env.remove_at(p).1);
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let mut groups = KVec::with_capacity_in(words.len(), &self.scratch)?;
        for w in words {
            groups.try_push(&ast.parts[ast.words[w.0 as usize].parts.range()])?;
        }
        let res = self.prepare_array(name, is_assoc, !append, prev_scalar.as_ref().map(|e| e.value.as_slice()), cap);
        let res = res.and_then(|()| self.fill_array(ast, name, is_assoc, &groups, Some(words), pre, false));
        if let Err(e) = res {
            match prev_arr {
                Some(old) => drop(self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, old)),
                None => drop(self.arrays.arrays.remove(name)),
            }
            if let Some(ps) = prev_scalar {
                let _ = self.env.replace_shared(name, ps);
            }
            return Err(e);
        }
        Ok(())
    }

    /// Creates (or, with `fresh`, resets) the array `name`, seeding element 0 from a prior scalar.
    fn prepare_array(&mut self, name: &[u8], assoc: bool, fresh: bool, scalar: Option<&[u8]>, cap: u64) -> Result<(), Fail> {
        if fresh {
            let arr = if assoc { ShellArray::Assoc(KVec::new_in(&self.live)) } else { ShellArray::Indexed(KVec::new_in(&self.live)) };
            self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, arr)?;
            return Ok(());
        }
        let exists = self.arrays.arrays.contains_key(name);
        let arr = if assoc { self.arrays.ensure_assoc(name, &self.live)? } else { self.arrays.ensure_indexed(name, &self.live)? };
        match (exists, scalar, &*arr) {
            (false, Some(v), ShellArray::Indexed(_)) => arr.set_indexed(0, v, false, cap, &self.live),
            (false, Some(v), ShellArray::Assoc(_)) => arr.set_assoc(b"0", v, false, cap, &self.live),
            _ => Ok(()),
        }
    }

    /// Stores array elements: `[key]=value` groups, alternating key/value groups for an
    /// associative array, and positional values that continue after the highest index. With
    /// `words`, positional elements of an indexed array get full brace/split expansion.
    fn fill_array(
        &mut self,
        ast: &Ast,
        name: &[u8],
        assoc: bool,
        groups: &[&[WordPart]],
        words: Option<&[WordId]>,
        pre: &mut [Option<KVec<KBytes>>],
        raw: bool,
    ) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let max = self.arrays.arrays.get(name).and_then(ShellArray::max_index);
        let mut next = if assoc { 0 } else { max.map_or(0, |m| m.saturating_add(1)) };
        let mut gi = 0;
        while gi < groups.len() {
            let mut vals = KVec::new_in(&self.live);
            if !raw {
                if let Some((key, parts, elem_append)) = split_keyed_array_parts(ast, groups[gi], &self.scratch)? {
                let val = self.expand_part_slice_l4(ast, &parts, true, true)?;
                let val = self.apply_var_attrs(name, val)?;
                if assoc {
                    let key = self.text_key(&key)?;
                    self.append_fits(name, Err(&key), &val, elem_append)?;
                    let arr = self.arrays.ensure_assoc(name, &self.live)?;
                    arr.set_assoc(&key, &val, elem_append, cap, &self.live)?;
                } else {
                    let idx = self.array_index(name, &key)?;
                    self.append_fits(name, Ok(idx), &val, elem_append)?;
                    let arr = self.arrays.ensure_indexed(name, &self.live)?;
                    arr.set_indexed(idx, &val, elem_append, cap, &self.live)?;
                    next = idx.saturating_add(1);
                }
                gi += 1;
                continue;
                }
            }
            if assoc {
                let key = self.expand_part_slice_l4(ast, groups[gi], false, false)?;
                let val = match groups.get(gi + 1) {
                    Some(parts) => self.expand_part_slice_l4(ast, parts, true, false)?,
                    None => KBytes::new_in(&self.live),
                };
                let val = self.apply_var_attrs(name, val)?;
                let arr = self.arrays.ensure_assoc(name, &self.live)?;
                arr.set_assoc(&key, &val, false, cap, &self.live)?;
                gi += 2;
                continue;
            }
            if words.is_some() {
                self.hit("bash:expansion:word_glob")?;
            }
            match (pre.get_mut(gi).and_then(Option::take), words) {
                (Some(done), _) => vals = done,
                (None, Some(words)) => self.expand_mut_arg(ast, words[gi], &mut vals)?,
                (None, None) => self.expand_fields(ast, super::param::Src::Parts(groups[gi]), &mut vals)?,
            }
            for val in vals.as_mut_slice() {
                let val = core::mem::replace(val, KBytes::new_in(&self.live));
                let val = self.apply_var_attrs(name, val)?;
                let arr = self.arrays.ensure_indexed(name, &self.live)?;
                arr.set_indexed(next, &val, false, cap, &self.live)?;
                next = next.saturating_add(1);
            }
            gi += 1;
        }
        Ok(())
    }

    #[inline(never)]
    fn write_arith_error(&mut self, msg: &[u8], is_cmd: bool) -> Result<(), Fail> {
        let prefix: &[u8] = if is_cmd { b"bash: arithmetic expression: " } else { b"bash: " };
        let len = prefix.len() + msg.len() + 1;
        if !self.out_len_ok(len as u64) {
            return Err(Fail::Output);
        }
        self.write_out(Chan::Stderr, prefix)?;
        self.write_out(Chan::Stderr, msg)?;
        self.write_out(Chan::Stderr, b"\n")?;
        self.last_exit = 1;
        Ok(())
    }

    /// POST dispatch and explicit command stubs share the current fiber and its I/O.
    pub(crate) fn run_stateful(&mut self, action: Stateful, args: &[KBytes]) -> Result<i32, Fail> {
        self.charge_work(args.len() as u64)?;
        // Flag hits precede help, even for -a following --help or --.
        if matches!(action, Stateful::Unalias) {
            for arg in args {
                if arg.as_slice() == b"-a" {
                    self.hit_coverage("cmd:flag:unalias:-a")?;
                }
            }
        }
        if crate::cmd::support::wants_help(args) {
            // Each reply fits in one BYTE_CHUNK, including on the synchronous POST path.
            let text = action.help();
            self.charge_work(1)?;
            if !self.out_len_ok(text.len() as u64) {
                return Err(Fail::Output);
            }
            self.write_out(Chan::Stdout, text)?;
            return Ok(0);
        }
        match action {
            Stateful::Alias => self.exec_alias(args),
            Stateful::History => self.exec_history_builtin(args),
            Stateful::Unalias => self.exec_unalias(args),
        }?;
        Ok(self.last_exit)
    }

    #[inline(never)]
    fn try_shell_builtin(&mut self, name: &[u8], args: &[KBytes]) -> Result<Option<Flow>, Fail> {
        self.last_exit = match name {
            b"true" | b":" => 0,
            b"false" => 1,
            b"[" => {
                if args.last().map(KBytes::as_slice) != Some(b"]") {
                    self.write_out(Chan::Stderr, b"[: missing `]'\n")?;
                    2
                } else {
                    return self.exec_test_builtin(&args[..args.len() - 1], true).map(Some);
                }
            }
            b"test" => return self.exec_test_builtin(args, false).map(Some),
            b"compgen" => return self.exec_compgen(args).map(Some),
            b"alias" if self.shell.command(name).is_some() => self.run_stateful(Stateful::Alias, args)?,
            b"unalias" if self.shell.command(name).is_some() => self.run_stateful(Stateful::Unalias, args)?,
            b"let" => return self.exec_let_builtin(args).map(Some),
            b"getopts" => return self.exec_getopts_builtin(args).map(Some),
            b"history" if self.shell.command(name).is_some() => self.run_stateful(Stateful::History, args)?,
            b"complete" | b"compopt" => return self.exec_complete_builtin(args, name == b"compopt").map(|()| Some(Flow::Next)),
            b"set" => return self.exec_set_builtin(args).map(|()| Some(Flow::Next)),
            b"shopt" => return self.exec_shopt_builtin(args).map(|()| Some(Flow::Next)),
            b"cd" => return self.exec_cd_builtin(args).map(Some),
            b"shift" => return self.exec_shift(args).map(|()| Some(Flow::Next)),
            b"wait" => 0,
            b"dirs" | b"pushd" | b"popd" => return self.exec_dir_stack(name, args).map(Some),
            b"type" => return self.exec_type(args).map(|()| Some(Flow::Next)),
            b"export" | b"readonly" => {
                let mut flags = DeclareFlags::new(name, self.vm.call_depth > 0);
                let start = args.iter().take_while(|a| flags.parse(a)).count();
                let start = start + usize::from(args.get(start).is_some_and(|a| a.as_slice() == b"--"));
                if !self.local_prelude(&flags, start < args.len())? {
                    return Ok(Some(Flow::Next));
                }
                if start >= args.len() {
                    if flags.unexport {
                        self.last_exit = 0;
                    } else {
                        self.print_legacy_listing(name == b"readonly")?;
                    }
                    return Ok(Some(Flow::Next));
                }
                let mut failed = false;
                for arg in &args[start..] {
                    self.last_exit = 0;
                    self.apply_declare_item(arg, &flags)?;
                    failed |= self.last_exit != 0;
                    if flags.unexport && self.last_exit != 0 {
                        break;
                    }
                }
                i32::from(failed)
            }
            b"declare" | b"typeset" | b"local" => {
                return self.exec_decl_cmd(name, args).map(|()| Some(Flow::Next));
            }
            b"unset" => return self.exec_unset(args).map(|()| Some(Flow::Next)),
            b"read" | b"mapfile" | b"readarray" => {
                let result = self.exec_stream_input(name, args);
                self.vm.stream_limit = result.as_ref().is_err_and(|fail| fail.is_limit());
                return result.map(Some);
            }
            b"break" | b"continue" => return self.exec_loop_jump(args, name == b"continue").map(Some),
            b"exit" => return self.exec_exit(args).map(Some),
            b"return" => return self.exec_return(args).map(Some),
            b"trap" => return self.exec_trap(args).map(|()| Some(Flow::Next)),
            _ => return Ok(None),
        };
        Ok(Some(Flow::Next))
    }

    fn hit_builtin(&mut self, name: &[u8]) -> Result<(), Fail> {
        if self.shell.coverage {
            if let Some(id) = builtins::lookup(name) {
                self.hit_coverage_id(builtins::cov_id(id))?;
            }
        }
        Ok(())
    }

    /// Runs a literal assignment builtin: `name=(...)` operands assign arrays, other operands
    /// expand as single unsplit words.
    /// `declare`-family operands, expanded one at a time; `false` means an operand waits on a
    /// substitution (resumed at `s.arg_idx`).
    #[inline(never)]
    fn exec_assign_builtin(&mut self, ast: &Ast, program: &Program, builtin: &[u8], words: &[WordId], s: &mut Simple) -> Result<bool, Fail> {
        if !s.dispatch_ready {
            s.dispatch_ready = true;
            if self.shell.coverage {
                for (wi, &w) in words.iter().enumerate() {
                    let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
                    let is_assign = matches!(
                        parts.first(),
                        Some(WordPart::Literal(l)) if ast.bytes(*l).iter().position(|&b| b == b'=')
                            .is_some_and(|eq| {
                                let lhs = &ast.bytes(*l)[..eq];
                                identifier(lhs.strip_suffix(b"+").unwrap_or(lhs))
                            })
                    );
                    if !is_assign && wi < s.cov_wg_from {
                        self.hit("bash:expansion:word_glob")?;
                    }
                }
                if s.cov_wg_from != usize::MAX {
                    self.alias_mark_dispatch(s);
                }
                self.hit_builtin(builtin)?;
            }
        }
        if matches!(builtin, b"export" | b"readonly") {
            let mut flags = DeclareFlags::new(builtin, self.vm.call_depth > 0);
            let mut i = 0;
            while let Some(&[WordPart::Literal(lit)]) = words.get(i).map(|w| &ast.parts[ast.words[w.0 as usize].parts.range()]) {
                if !flags.parse(ast.bytes(lit)) {
                    i += usize::from(ast.bytes(lit) == b"--");
                    break;
                }
                i += 1;
            }
            if !self.local_prelude(&flags, i < words.len())? {
                return Ok(true);
            }
            if i >= words.len() {
                if flags.unexport {
                    self.last_exit = 0;
                } else {
                    self.print_legacy_listing(builtin == b"readonly")?;
                }
                return Ok(true);
            }
            s.arg_idx = s.arg_idx.max(i);
            return self.assign_operands(ast, program, words, s, AssignMode::Legacy(&flags));
        }
        let kind = decl::DeclKind::from_name(builtin).unwrap_or(decl::DeclKind::Declare);
        let mut flag_words: KVec<&[u8]> = KVec::new_in(&self.scratch);
        for w in words {
            let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
            match parts {
                [WordPart::Literal(lit)] => flag_words.try_push(ast.bytes(*lit))?,
                _ => break,
            }
        }
        let (flags, consumed) = decl::parse_flag_words(kind, flag_words.as_slice());
        if flags.err.is_some() && self.opts.xtrace && !s.trace.done && !self.trace_simple_cmd(s)? {
            return Ok(false);
        }
        if self.decl_precheck(kind, &flags, &mut s.decl_exit)? {
            return Ok(true);
        }
        s.arg_idx = s.arg_idx.max(consumed);
        if consumed >= words.len() {
            self.listing_no_operands(kind, &flags)?;
            if self.last_exit != 0 {
                s.decl_exit = self.last_exit;
            }
            return Ok(true);
        }
        if flags.print_mode() != 0 {
            return self.print_assign_operands(ast, program, words, s, &flags);
        }
        self.assign_operands(ast, program, words, s, AssignMode::Decl(kind, &flags))
    }

    /// Expands one word as ordinary fields into `s.args`; `false` waits on a substitution.
    #[inline(never)]
    pub(super) fn word_fields_job(&mut self, ast: &Ast, program: &Program, w: WordId, s: &mut Simple) -> Result<bool, Fail> {
        if word_has_brace(ast, w) {
            return self.brace_job(ast, w, &mut s.brace, &mut s.args);
        }
        if self.needs_mut(ast, w) {
            return self.fields_src_job(ast, Src::Word(w), &mut s.ev, &mut s.args);
        }
        if s.arg.is_none() {
            let (split, positional) = self.expander(program).splitting(w);
            if split && !positional {
                self.hit("bash:expansion:word_split")?;
            }
            s.arg = Some(Argument::new(&self.expander(program), w, split));
        }
        let arg_done = {
            let arg = s.arg.as_mut().expect("argument expansion started");
            arg.run(&self.expander(program), w, &mut s.delims, &mut s.args)?
        };
        if arg_done {
            s.arg = None;
        }
        Ok(arg_done)
    }

    /// Runs the operand loop of a `-p`/`-f`/`-F` listing: operands expand like ordinary
    /// argument words (brace expansion, field splitting, globbing) into `s.args`, then
    /// print together; `false` means an operand waits on a substitution (resumed by the
    /// caller at `s.arg_idx`). An all-empty expansion (`declare -p $e`) prints the full listing.
    #[inline(never)]
    fn print_assign_operands(&mut self, ast: &Ast, program: &Program, words: &[WordId], s: &mut Simple, flags: &decl::DeclFlags) -> Result<bool, Fail> {
        if s.print_base == usize::MAX {
            s.print_base = s.args.len();
        }
        while let Some(&w) = words.get(s.arg_idx) {
            if !self.word_fields_job(ast, program, w, s)? {
                return Ok(false);
            }
            s.arg_idx += 1;
        }
        let base = s.print_base;
        if self.opts.xtrace && !s.trace.done && !self.trace_simple_cmd(s)? {
            return Ok(false);
        }
        s.print_base = usize::MAX;
        self.exec_print(flags, &s.args[base..])?;
        s.args.truncate(base);
        Ok(true)
    }

    /// Applies the already-expanded items in `s.args[lo..hi]` one by one (each
    /// replaced with an empty buffer); `true` stops the operand loop.
    #[inline(never)]
    fn apply_arg_items(&mut self, s: &mut Simple, lo: usize, hi: usize, mode: AssignMode) -> Result<bool, Fail> {
        let mut stop = false;
        for idx in lo..hi {
            let item = core::mem::replace(&mut s.args[idx], KBytes::new_in(&self.live));
            self.last_exit = 0;
            match mode {
                AssignMode::Legacy(flags) => {
                    self.apply_declare_item(&item, flags)?;
                    if self.last_exit != 0 && s.decl_exit == 0 {
                        s.decl_exit = 1;
                    }
                    if flags.unexport && self.last_exit != 0 {
                        stop = true;
                        break;
                    }
                }
                AssignMode::Decl(kind, flags) => {
                    if kind.is_declare() && item.as_slice() == b"--" {
                        continue;
                    }
                    if self.apply_operand(kind, flags, item.as_slice())? {
                        s.decl_exit = 1;
                        stop = true;
                        break;
                    }
                    if self.last_exit != 0 {
                        s.decl_exit = self.last_exit;
                    }
                }
            }
        }
        Ok(stop)
    }

    /// Runs the operand loop of an assignment builtin for either dispatch flavour
    /// (legacy `export`/`readonly` or the declaration kinds); `false` means an operand
    /// waits on a substitution (resumed by the caller at `s.arg_idx`).
    #[inline(never)]
    fn assign_operands(&mut self, ast: &Ast, program: &Program, words: &[WordId], s: &mut Simple, mode: AssignMode) -> Result<bool, Fail> {
        while let Some(&w) = words.get(s.arg_idx) {
            let parts = &ast.parts[ast.words[w.0 as usize].parts.range()];
            let suppress = matches!(mode, AssignMode::Decl(_, f) if f.suppress_array);
            let split = if suppress { None } else { split_builtin_array_arg(ast, parts, &self.scratch)? };
            let Some((name, append, groups)) = split else {
                // An operand with no assignment shape expands as ordinary fields
                // (`export $e` vanishes, `$v` splits, `{x,y}=1` braces), each field
                // then applied on its own. Assignment-shaped words stay scalar, so
                // `export a=$v` never splits its right-hand side. Under `set -x`,
                // `trace_assign_cmd` already expanded every operand once in that
                // form and printed the trace line; apply from `s.args` by offset.
                if !s.op_offsets.is_empty() {
                    let ord = s.arg_idx - s.print_base;
                    let lo = s.print_base + s.op_offsets[ord];
                    let hi = s.op_offsets.get(ord + 1).map_or(s.args.len(), |o| s.print_base + o);
                    let stop = self.apply_arg_items(s, lo, hi, mode)?;
                    s.arg_idx += 1;
                    if stop {
                        break;
                    }
                    continue;
                }
                if !s.trace.done && !assign_shaped_word(ast, parts) {
                    if s.print_base == usize::MAX {
                        s.print_base = s.args.len();
                    }
                    if !self.word_fields_job(ast, program, w, s)? {
                        return Ok(false);
                    }
                    let base = s.print_base;
                    s.print_base = usize::MAX;
                    let stop = self.apply_arg_items(s, base, s.args.len(), mode)?;
                    s.args.truncate(base);
                    s.arg_idx += 1;
                    if stop {
                        break;
                    }
                    continue;
                }
                let Some(item) = self.take_assign_arg(ast, w, s)? else { return Ok(false) };
                s.arg_idx += 1;
                match mode {
                    AssignMode::Legacy(flags) => {
                        self.last_exit = 0;
                        self.apply_declare_item(&item, flags)?;
                        if self.last_exit != 0 && s.decl_exit == 0 {
                            s.decl_exit = 1;
                        }
                        if flags.unexport && self.last_exit != 0 {
                            break;
                        }
                    }
                    AssignMode::Decl(kind, flags) => {
                        if kind.is_declare() && item.as_slice() == b"--" {
                            continue;
                        }
                        self.last_exit = 0;
                        if self.apply_operand(kind, flags, item.as_slice())? {
                            s.decl_exit = 1;
                            break;
                        }
                        if self.last_exit != 0 {
                            s.decl_exit = self.last_exit;
                        }
                    }
                }
                continue;
            };
            let assoc = (match mode {
                AssignMode::Legacy(f) => f.assoc,
                AssignMode::Decl(_, f) => f.assoc,
            }) || self.arrays.is_assoc(&name);
            if !self.prefill_literal(ast, assoc, &groups, &mut s.arr_vals, &mut s.ev)? {
                return Ok(false);
            }
            let mut pre = core::mem::replace(&mut s.arr_vals, KVec::new_in(&self.live));
            s.arg_idx += 1;
            self.last_exit = 0;
            match mode {
                AssignMode::Legacy(flags) => {
                    if self.is_readonly(&name) {
                        if flags.is_local {
                            return Err(Fail::Readonly(name));
                        }
                        return self.command_error(&name, b"readonly variable", 1).map(|()| true);
                    }
                    if flags.local {
                        self.declare_local(&name)?;
                    }
                    if flags.set != 0 {
                        self.arrays.set_attr(&name, flags.set, &self.live)?;
                    }
                    self.arrays.clear_attr(&name, flags.clear);
                    self.fill_literal(ast, &name, assoc, append, &groups, &mut pre, false)?;
                    if self.last_exit != 0 && s.decl_exit == 0 {
                        s.decl_exit = 1;
                    }
                }
                AssignMode::Decl(kind, flags) => {
                    self.apply_literal_operand(kind, flags, ast, name.as_slice(), append, &groups, &mut pre)?;
                    if self.last_exit != 0 {
                        s.decl_exit = self.last_exit;
                    }
                }
            }
        }
        self.last_exit = s.decl_exit;
        Ok(true)
    }

    /// Expands unkeyed literal elements that need a substitution job into `arr_vals`;
    /// `false` means an element waits on a substitution (resumed by the caller).
    #[inline(never)]
    fn prefill_literal(&mut self, ast: &Ast, assoc: bool, groups: &[KVec<WordPart>], arr_vals: &mut KVec<Option<KVec<KBytes>>>, ev: &mut Option<KBox<WordEval>>) -> Result<bool, Fail> {
        while let Some(g) = groups.get(arr_vals.len()).filter(|_| !assoc) {
            let mut vals = None;
            if self.elem_needs_job(ast, g) {
                let mut out = KVec::new_in(&self.live);
                if !self.fields_src_job(ast, Src::Parts(g), ev, &mut out)? {
                    return Ok(false);
                }
                vals = Some(out);
            }
            arr_vals.try_push(vals)?;
        }
        Ok(true)
    }

    /// Prepares the literal array `name` and fills it from `groups` (both assign-builtin paths).
    #[inline(never)]
    fn fill_literal(&mut self, ast: &Ast, name: &[u8], assoc: bool, append: bool, groups: &[KVec<WordPart>], pre: &mut [Option<KVec<KBytes>>], raw: bool) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        self.prepare_array(name, assoc, !append, None, cap)?;
        if let Some(pos) = self.env.position(name) {
            drop(self.env.remove_at(pos));
        }
        let mut slices: KVec<&[WordPart]> = KVec::with_capacity_in(groups.len(), &self.scratch)?;
        for g in groups {
            slices.try_push(g.as_slice())?;
        }
        self.fill_array(ast, name, assoc, &slices, None, pre, raw)
    }

    /// An unkeyed, brace-free array-literal element that may substitute or glob: it expands
    /// before the assignment, resumably (substitutions, host-mount listings).
    fn elem_needs_job(&self, ast: &Ast, parts: &[WordPart]) -> bool {
        !keyed(ast, parts) && !parts.iter().any(|p| matches!(p, WordPart::BraceExpand(_))) && self.parts_need_mut(ast, parts)
    }

    /// Applies one `name`, `name=value` or `name+=value` operand of the legacy
    /// `export`/`readonly` path (pre-L6a-1 scaffolding, retained until L6a-1b).
    fn apply_declare_item(&mut self, item: &[u8], flags: &DeclareFlags) -> Result<(), Fail> {
        let (lhs, rhs, append) = match item.iter().position(|&b| b == b'=') {
            Some(p) if p > 0 && item[p - 1] == b'+' => (&item[..p - 1], Some(&item[p + 1..]), true),
            Some(p) => (&item[..p], Some(&item[p + 1..]), false),
            None => (item, None, false),
        };
        if !identifier(lhs) {
            if flags.is_local {
                return self.diag(&[b"local: `", item, b"': not a valid identifier"], 1);
            }
            if flags.is_export {
                return self.diag(&[b"export: `", item, b"': not a valid identifier"], 1);
            }
            return Ok(());
        }
        if let Some(t) = rhs.filter(|t| flags.set & VarAttrs::NAMEREF != 0 && !t.is_empty()) {
            if !split_sub(t).map_or(identifier(t), |(base, _)| identifier(base)) {
                return self.diag(&[flags.builtin(), b": `", t, b"': invalid variable name for name reference"], 1);
            }
        }
        if rhs.is_some() && self.is_readonly(lhs) {
            if flags.is_local {
                return Err(Fail::Readonly(bytes_in(lhs, &self.live)?));
            }
            return self.command_error(lhs, b"readonly variable", 1);
        }
        if flags.local {
            self.declare_local(lhs)?;
        }
        if flags.set != 0 {
            self.arrays.set_attr(lhs, flags.set, &self.live)?;
        }
        self.arrays.clear_attr(lhs, flags.clear);
        if flags.assoc {
            if let Some(pos) = self.env.position(lhs) {
                self.env.remove_at(pos);
            }
            self.arrays.ensure_assoc(lhs, &self.live)?;
        } else if flags.indexed {
            self.arrays.ensure_indexed(lhs, &self.live)?;
        }
        let previous = self.env.get(lhs).map(|e| (bytes_in(&e.value, &self.live), e.exported));
        let exported = (self.opts.allexport && !flags.unexport)
            || self.arrays.has_attr(lhs, VarAttrs::EXPORTED)
            || (previous.as_ref().is_some_and(|p| p.1) && flags.clear & VarAttrs::EXPORTED == 0);
        let value = match (rhs, previous) {
            (Some(val), Some((prev, _))) if append => {
                let mut buf = prev?;
                buf.try_extend_from_slice(val)?;
                buf
            }
            (Some(val), _) => bytes_in(val, &self.live)?,
            (None, Some((prev, _))) if flags.set & VarAttrs::EXPORTED != 0 => prev?,
            (None, Some((prev, _))) if flags.unexport => prev?,
            (None, None) if flags.set & VarAttrs::EXPORTED != 0 && !self.arrays.arrays.contains_key(lhs) => {
                KBytes::new_in(&self.live)
            }
            (None, _) => return Ok(()),
        };
        let value = if rhs.is_some() { self.apply_var_attrs(lhs, value)? } else { value };
        Ok(self.env.set(lhs, &value, exported)?)
    }

    /// Mirrors `set --` into the `1..N`, `#`, `*` (when `include_star`) and `@` env variables.
    pub(super) fn sync_positional_env(&mut self, old: usize, include_star: bool) -> Result<(), Fail> {
        let n = self.params.len();
        for i in n + 1..=old {
            if let Some(pos) = self.env.position(super::expand::number(i as i64).bytes()) {
                drop(self.env.remove_at(pos));
            }
        }
        let mut all = KBytes::new_in(&self.live);
        for (i, p) in self.params.iter().enumerate() {
            self.charge_work(1 + p.len() as u64 / BYTE_CHUNK as u64)?;
            self.env.set(super::expand::number(i as i64 + 1).bytes(), p, false)?;
            if i > 0 {
                all.try_push(b' ')?;
            }
            all.try_extend_from_slice(p)?;
        }
        self.env.set(b"#", super::expand::number(n as i64).bytes(), false)?;
        if include_star {
            self.env.set(b"*", &all, false)?;
        }
        Ok(self.env.set(b"@", &all, false)?)
    }

    fn exec_cd_builtin(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        let (idx, _, last) = opts::scan_flags(args, b"PL");
        let physical = last == Some(b'P');
        let arg = args.get(idx).map(KBytes::as_slice);
        if arg == Some(b"") {
            self.last_exit = 0;
            return Ok(Flow::Next);
        }
        let mut print = false;
        let target: &[u8] = match arg {
            None => match self.env.get(b"HOME") {
                Some(e) if !e.value.is_empty() => e.value.as_slice(),
                _ => b"/",
            },
            Some(b"-") => {
                print = true;
                match self.env.get(b"OLDPWD") {
                    Some(e) => e.value.as_slice(),
                    None => self.cwd.as_slice(),
                }
            }
            Some(p) => p,
        };
        let explicit = matches!(arg, Some(p) if p != b"-");
        let skip_cdpath = target.starts_with(b"/")
            || target == b".".as_slice()
            || target == b"..".as_slice()
            || target.starts_with(b"./")
            || target.starts_with(b"../");
        let mut cands = KVec::new_in(&self.live);
        if explicit && !skip_cdpath {
            if let Some(cp) = self.env.get(b"CDPATH").map(|e| e.value.as_slice()) {
                for entry in cp.split(|&b| b == b':') {
                    let cand = if entry.is_empty() {
                        self.resolve_path(&self.cwd, target)?
                    } else {
                        let base = self.resolve_path(&self.cwd, entry)?;
                        self.resolve_path(&base, target)?
                    };
                    simple::push_cd_cand(&self.live, &mut cands, &cand, !entry.is_empty())?;
                }
            }
        }
        let cand = self.resolve_path(&self.cwd, target)?;
        simple::push_cd_cand(&self.live, &mut cands, &cand, false)?;
        let target = bytes_in(target, &self.scratch)?;
        self.cd_check(b"cd", &target, cands, print, physical, false)
    }

    /// Unwinds frames up to the `n`th enclosing loop for `break n` / `continue n` (§5.4).
    fn exec_loop_jump(&mut self, args: &[KBytes], is_continue: bool) -> Result<Flow, Fail> {
        let mut depth = 0usize;
        let mut in_func = false;
        let mut parent_in_loop = false;
        for f in self.vm.frames.iter().rev() {
            match f {
                Frame::CStyleFor(_) | Frame::ForLoop(_) | Frame::Loop { .. } => depth += 1,
                Frame::Func(_) => in_func = true,
                Frame::SubshellEnd(s) => {
                    parent_in_loop = s.parent_in_loop;
                    break;
                }
                Frame::SubstEnd(_) | Frame::ScriptEnd(_) | Frame::Nested { .. } => break,
                Frame::ProgEnd(pe) if matches!(pe.kind, program::ProgKind::Trap { .. }) => break,
                _ => {}
            }
        }
        if depth == 0 {
            self.last_exit = 0;
            if parent_in_loop {
                if in_func {
                    self.write_out(Chan::Stderr, b"subshell exit\n")?;
                }
                let mut undo = KVec::new_in(&self.live);
                while let Some(f) = self.vm.frames.pop() {
                    if (in_func && matches!(f, Frame::Func(_))) || (!in_func && matches!(f, Frame::SubshellEnd(_))) {
                        self.vm.frames.try_push(f)?;
                        break;
                    }
                    Self::keep_undo(f, &mut undo)?;
                }
                while let Some(frame) = undo.pop() { self.vm.frames.try_push(frame)?; }
            }
            return Ok(Flow::Next);
        }
        let name: &[u8] = if is_continue { b"continue: " } else { b"break: " };
        let Some(n) = (match args { [] => Some(1), [a] => scope::parse_loop_count(a), _ => None }) else {
            let code = if is_continue || args.len() > 1 { 1 } else { 128 };
            if args.len() == 1 { self.diag(&[name, &args[0], b": numeric argument required"], code)?; }
            else { self.diag(&[name, b"too many arguments"], code)?; }
            if self.vm.frames.iter().any(Frame::is_scope_end) {
                return self.unwind_scope_exit();
            }
            self.vm.early_exit = true;
            self.vm.exit_script = true;
            return Ok(Flow::Exit);
        };
        self.last_exit = 0;
        let mut n = n.min(depth);
        let mut undo = KVec::new_in(&self.live);
        while let Some(frame) = self.vm.frames.pop() {
            let resume = match frame {
                Frame::CStyleFor(mut cf) => {
                    cf.phase = CForPhase::AfterBody;
                    Frame::CStyleFor(cf)
                }
                Frame::ForLoop(mut fl) => {
                    fl.ran_body = false;
                    Frame::ForLoop(fl)
                }
                Frame::Loop { until, cond, body, iter, last_body_exit, in_cond, .. } => {
                    let phase = LoopPhase::CondStart;
                    Frame::Loop { until, cond, body, phase, iter, last_body_exit, in_cond }
                }
                frame => {
                    Self::keep_undo(frame, &mut undo)?;
                    continue;
                }
            };
            n -= 1;
            if n == 0 {
                if is_continue {
                    self.vm.frames.try_push(resume)?;
                }
                break;
            }
        }
        while let Some(frame) = undo.pop() {
            self.vm.frames.try_push(frame)?;
        }
        Ok(Flow::Next)
    }

    /// Keeps a frame that undoes state while `return`, `break` or `continue` unwinds; a crossed
    /// pipeline stage still restores its state but runs no later stage.
    fn keep_undo(mut frame: Frame, undo: &mut KVec<Frame>) -> Result<(), Fail> {
        match frame {
            Frame::StageEnd(mut end) => {
                end.abort = true;
                undo.try_push(Frame::StageEnd(end))?;
            }
            Frame::Restore { .. } | Frame::FdRestore(_) | Frame::BareFdEnd(_)
            | Frame::ProcCleanup { .. } | Frame::SetLastArg(_) | Frame::Func(_) | Frame::ProgEnd(_)
            | Frame::CompgenCollect(_) | Frame::AliasPop => {
                trap_exec::mark_trap_unwind(&mut frame);
                undo.try_push(frame)?;
            }
            _ => {}
        }
        Ok(())
    }

    /// `return [n]` (§5.3): unwinds to the innermost function frame, or ends the subshell or
    /// substitution the function runs; a non-numeric argument stays in the function.
    fn exec_return(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        if self.vm.call_depth == 0 && self.vm.source_frames == 0 {
            self.diag(&[b"return: can only `return' from a function or sourced script"], 1)?;
            return Ok(Flow::Next);
        }
        if let Some(a) = args.first() {
            let digits = a.strip_prefix(b"-").unwrap_or(a);
            if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
                self.diag(&[b"return: ", a, b": numeric argument required"], 2)?;
                return Ok(Flow::Next);
            }
            self.last_exit = parse_int(a) as i32 & 0xff;
        }
        self.vm.opt.errexit_safe = false;
        let mut undo = KVec::new_in(&self.live);
        while let Some(frame) = self.vm.frames.pop() {
            let stop = match &frame {
                Frame::Func(_) | Frame::Nested { .. } | Frame::SubshellEnd(_) | Frame::SubstEnd(_) | Frame::ScriptEnd(_) => true,
                Frame::ProgEnd(pe) => matches!(pe.kind, program::ProgKind::Source { .. }),
                _ => false,
            };
            if stop {
                self.vm.frames.try_push(frame)?;
                break;
            }
            Self::keep_undo(frame, &mut undo)?;
        }
        while let Some(frame) = undo.pop() {
            self.vm.frames.try_push(frame)?;
        }
        Ok(Flow::Next)
    }

    /// `exit [n]`: ends the enclosing subshell or pipeline stage, else the script. Undo frames
    /// (prefix assignments, stdin, redirected output, `$_`, function scopes) still run, innermost first.
    fn exec_exit(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        self.last_exit = match args.first() {
            None => self.last_exit,
            Some(a) if is_decimal(a) => parse_int(a) as i32 & 0xff,
            Some(a) => {
                let mut msg = bytes_in(a, &self.scratch)?;
                msg.try_extend_from_slice(b": numeric argument required")?;
                self.write_error(b"exit", &msg)?;
                2
            }
        };
        if self.vm.frames.iter().any(|frame| matches!(frame, Frame::CompgenCollect(c) if c.is_command()))
            && !self.vm.frames.iter().any(|frame| matches!(frame, Frame::SubshellEnd(_) | Frame::StageEnd(_) | Frame::SubstEnd(_)))
        {
            // An explicit exit from a completion command terminates the whole exec.
            self.vm.report_initial_env = true;
        }
        self.unwind_scope_exit()
    }

    /// Unwinds to the enclosing subshell, pipeline stage, or substitution (else the script ends),
    /// keeping undo frames: `exit`, fatal `break`/`continue` bad-arg errors, and fatal `set -u`.
    #[inline(never)]
    fn unwind_scope_exit(&mut self) -> Result<Flow, Fail> {
        self.unwind_scope_exit_to(false)
    }

    #[inline(never)]
    fn unwind_scope_exit_to(&mut self, stop_prog: bool) -> Result<Flow, Fail> {
        let mut undo = KVec::new_in(&self.live);
        let mut flow = Flow::Exit;
        while let Some(mut frame) = self.vm.frames.pop() {
            match frame {
                Frame::ProgEnd(_) if stop_prog => {
                    self.vm.frames.try_push(frame)?;
                    flow = Flow::Next;
                    break;
                }
                Frame::Restore { .. } | Frame::FdRestore(_) | Frame::SetLastArg(_) | Frame::ProcCleanup { .. }
                | Frame::Func(_) | Frame::ProgEnd(_) | Frame::AliasPop => {
                    trap_exec::mark_trap_unwind(&mut frame);
                    undo.try_push(frame)?;
                }
                Frame::CompgenCollect(mut c) => {
                    c.discard = true;
                    let mut frame = Frame::CompgenCollect(c);
                    trap_exec::mark_trap_unwind(&mut frame);
                    undo.try_push(frame)?;
                }
                Frame::ExecEnd => self.traps = Traps::new_in(&self.live),
                _ if frame.is_scope_end() => {
                    self.vm.frames.try_push(frame)?;
                    flow = Flow::Next;
                    break;
                }
                _ => {}
            }
        }
        // At script level the stack now holds only undo frames: update `$?` and let them run.
        if matches!(flow, Flow::Exit) {
            self.update_status()?;
            if !undo.is_empty() {
                flow = Flow::Next;
            }
        }
        while let Some(frame) = undo.pop() {
            self.vm.frames.try_push(frame)?;
        }
        Ok(flow)
    }

    fn alias_is_body(frame: &Frame) -> bool {
        matches!(frame, Frame::BodyCatch | Frame::Loop { phase: LoopPhase::AfterBody, .. })
            || matches!(frame, Frame::ForLoop(fl) if fl.ran_body)
            || matches!(frame, Frame::CStyleFor(cf) if cf.phase == CForPhase::AfterBody)
    }

    /// Malformed alias expansion (B3): scans past substitution/stage frames for a
    /// containing site (compound body, subshell, function, eval/source program).
    /// Contained sites write the diagnostic (bare, `bash: eval:`, or the source
    /// name prefix) and unwind to that same site with status 1; otherwise
    /// returns the fatal `SyntaxFatal` for the caller to raise.
    #[inline(never)]
    pub(super) fn alias_syntax_abort(&mut self, bare: &[u8]) -> Result<Option<Fail>, Fail> {
        let mut mode = 0u8; // 0 fatal, 1 bare, 2 eval, 3 source
        let mut target = 0u8; // 1 body, 2 program, 3 subshell, 4 function
        for frame in self.vm.frames.iter().rev() {
            match frame {
                f if Self::alias_is_body(f) => {
                    mode = 1;
                    target = 1;
                    break;
                }
                Frame::SubshellEnd(_) => {
                    mode = 1;
                    target = 3;
                    break;
                }
                Frame::Func(_) => {
                    mode = 1;
                    target = 4;
                    break;
                }
                Frame::ProgEnd(pe) => {
                    mode = match &pe.kind {
                        program::ProgKind::Eval | program::ProgKind::Script => 2,
                        program::ProgKind::Source { .. } => 3,
                        program::ProgKind::Trap { .. } => 1,
                    };
                    target = 2;
                    break;
                }
                _ => {}
            }
        }
        if mode == 0 {
            return Ok(Some(Fail::SyntaxFatal(crate::util::bytes_in(bare, &self.live)?)));
        }
        let mut msg = KBytes::with_capacity_in(bare.len() + 40, &self.live)?;
        match mode {
            2 => msg.try_extend_from_slice(b"bash: eval: ")?,
            3 => {
                if let Some(src) = self.vm.cur_source.as_deref() {
                    msg.try_extend_from_slice(b"bash: ")?;
                    msg.try_extend_from_slice(src)?;
                    msg.try_extend_from_slice(b": ")?;
                }
            }
            _ => {}
        }
        msg.try_extend_from_slice(bare)?;
        msg.try_push(b'\n')?;
        self.write_out(Chan::Stderr, &msg)?;
        self.last_exit = 1;
        // Unwind to the one containment target selected above, crossing any
        // substitution or subshell frames in between: their saved shell state
        // is restored inline (as `unwind_scopes` does) so the outer shell
        // resumes at the target with its own variables and status 1.
        let mut undo = KVec::new_in(&self.live);
        while let Some(frame) = self.vm.frames.pop() {
            match frame {
                f if target == 1 && Self::alias_is_body(&f) => break,
                Frame::ProgEnd(_) if target == 2 => {
                    self.vm.frames.try_push(frame)?;
                    break;
                }
                Frame::SubshellEnd(_) if target == 3 => {
                    self.vm.frames.try_push(frame)?;
                    break;
                }
                Frame::Func(_) if target == 4 => {
                    self.vm.frames.try_push(frame)?;
                    break;
                }
                Frame::SubstEnd(end) => {
                    let SubstEnd { env, state, kind } = KBox::into_inner(end);
                    self.env = env;
                    self.restore_state(state);
                    if !matches!(kind, subst::SubstKind::Consumer(_)) {
                        drop(self.vm.pipes.pop());
                        self.vm.subst_depth = self.vm.subst_depth.saturating_sub(1);
                    }
                }
                Frame::SubshellEnd(saved) => {
                    let SubshellEnd { env, state, .. } = KBox::into_inner(saved);
                    self.env = env;
                    self.restore_state(state);
                }
                frame => Self::keep_undo(frame, &mut undo)?,
            }
        }
        while let Some(frame) = undo.pop() {
            self.vm.frames.try_push(frame)?;
        }
        self.vm.switched = true;
        Ok(None)
    }

    /// Records the target simple's dispatch point on its own expansion record (B8).
    /// Consumed ancestors whose target simple alias-expanded into this dispatch
    /// share the endpoint: their spliced chain dispatches here (alias chains).
    /// Propagation stops at the first ancestor that is not chained to the
    /// dispatching expansion (a mixed single/multi-statement chain reaches its
    /// own target later, so an intermediate dispatch must not set its endpoint).
    fn alias_mark_dispatch(&mut self, s: &Simple) {
        if s.cov_key == u32::MAX {
            return;
        }
        let at = self.coverage.len();
        let stack = self.vm.alias_cov_stack.as_mut_slice();
        let mut idx = stack.len();
        while idx > 0 {
            idx -= 1;
            if stack[idx].prog == s.cov_prog && stack[idx].target_key == s.cov_key {
                stack[idx].dispatch_at = at;
                while idx > 0 {
                    idx -= 1;
                    if !stack[idx].chained {
                        break;
                    }
                    if stack[idx].dispatch_at == 0 {
                        stack[idx].dispatch_at = at;
                    }
                }
                return;
            }
        }
    }

    /// Rotates `[args_at, disp)` left by the outer argument block so the spliced
    /// hits precede it (shared by `AliasPop` finish and drain finalization).
    pub(super) fn rotate_coverage(&mut self, args_at: usize, entered_at: usize, disp: usize) {
        if entered_at <= args_at || disp <= entered_at {
            return;
        }
        if let Some(seg) = self.coverage.as_mut_slice().get_mut(args_at..disp) {
            let mid = entered_at - args_at;
            seg[..mid].reverse();
            seg[mid..].reverse();
            seg.reverse();
        }
    }

    /// Finalizes every pending record whose target already dispatched, innermost
    /// first, so a drain never publishes a segment before its final order (B7)
    /// and an early finish discarding the VM keeps that same order.
    pub(super) fn finish_coverage_reorders(&mut self) {
        let len = self.coverage.len();
        let mut idx = self.vm.alias_cov_stack.len();
        while idx > 0 {
            idx -= 1;
            let rec = self.vm.alias_cov_stack.as_slice()[idx];
            if !rec.finalized && rec.dispatch_at > rec.entered_at && rec.dispatch_at <= len {
                self.rotate_coverage(rec.args_at, rec.entered_at, rec.dispatch_at);
                self.vm.alias_cov_stack.as_mut_slice()[idx].finalized = true;
            }
        }
    }

    /// First coverage index that may be published now: pending (unfinalized)
    /// reorder segments and suspended alias-candidate simples hold back every
    /// hit from their segment start until their ordering is final (B7).
    /// Bounded by the memory budget like the coverage buffer itself.
    pub(crate) fn coverage_barrier(&self) -> usize {
        let mut barrier = self.coverage.len();
        for rec in self.vm.alias_cov_stack.as_slice() {
            if !rec.finalized {
                barrier = barrier.min(rec.args_at);
            }
        }
        if let Some(s) = self.vm.simple.as_ref() {
            if s.alias_pending || !s.name_done {
                barrier = barrier.min(s.cov_mark);
            }
        }
        for frame in self.vm.frames.as_slice() {
            if let Frame::SimpleResume(_, s) = frame {
                if s.alias_pending || !s.name_done {
                    barrier = barrier.min(s.cov_mark);
                }
            }
        }
        barrier
    }

    /// Keeps every coverage index consistent after the host drains the first
    /// `n` hits (B7): completed alias reorders rotate into final order before
    /// any prefix is published, then pending indices and suspended simples
    /// (`vm.simple`, `SimpleResume` frames) shift by `n`. The host only drains
    /// up to `coverage_barrier`, so pending segment indices shift exactly.
    pub(crate) fn shift_coverage_indices(&mut self, n: usize) {
        self.finish_coverage_reorders();
        if n == 0 {
            return;
        }
        for rec in self.vm.alias_cov_stack.as_mut_slice() {
            rec.args_at = rec.args_at.saturating_sub(n);
            rec.entered_at = rec.entered_at.saturating_sub(n);
            rec.dispatch_at = rec.dispatch_at.saturating_sub(n);
        }
        if let Some(s) = self.vm.simple.as_mut() {
            s.cov_mark = s.cov_mark.saturating_sub(n);
            for b in s.alias_cov_bounds.as_mut_slice() {
                *b = b.saturating_sub(n);
            }
        }
        for frame in self.vm.frames.as_mut_slice() {
            if let Frame::SimpleResume(_, s) = frame {
                s.cov_mark = s.cov_mark.saturating_sub(n);
                for b in s.alias_cov_bounds.as_mut_slice() {
                    *b = b.saturating_sub(n);
                }
            }
        }
    }

    pub(super) fn apply_var_attrs(&mut self, name: &[u8], val: KBytes) -> Result<KBytes, Fail> {
        let flags = self.arrays.attrs.get(name).map_or(0, |a| a.0);
        if flags & VarAttrs::INTEGER != 0 {
            // Arithmetic, work and memory failures propagate (the caller reports `Fail::Arith`).
            let n = self.eval_arith_str(&val)?;
            return Ok(crate::num::f64_to_js_text(n, &self.live)?.into_bytes());
        }
        if flags & VarAttrs::LOWER != 0 {
            let mut out = KBytes::with_capacity_in(val.len(), &self.live)?;
            for c in val.utf8_chunks() {
                for ch in c.valid().chars() {
                    for lc in ch.to_lowercase() {
                        let mut b = [0u8; 4];
                        out.try_extend_from_slice(lc.encode_utf8(&mut b).as_bytes())?;
                    }
                }
                out.try_extend_from_slice(c.invalid())?;
            }
            return Ok(out);
        }
        if flags & VarAttrs::UPPER != 0 {
            let mut out = KBytes::with_capacity_in(val.len(), &self.live)?;
            for c in val.utf8_chunks() {
                for ch in c.valid().chars() {
                    for uc in ch.to_uppercase() {
                        let mut b = [0u8; 4];
                        out.try_extend_from_slice(uc.encode_utf8(&mut b).as_bytes())?;
                    }
                }
                out.try_extend_from_slice(c.invalid())?;
            }
            return Ok(out);
        }
        Ok(val)
    }

    pub(super) fn finish_dispatch(
        &mut self,
        args: &mut KVec<KBytes>,
        last_arg: &mut KBytes,
    ) -> Result<KVec<KBytes>, Fail> {
        let last_arg = if last_arg.is_empty() {
            None
        } else {
            let bytes = core::mem::replace(last_arg, KBytes::new_in(&self.live));
            Some(KRc::try_new_in(bytes, &self.live).map_err(|(_, e)| e)?)
        };
        self.vm.frames.try_push(Frame::SetLastArg(last_arg))?;
        Ok(core::mem::replace(args, KVec::new_in(&self.live)))
    }

    #[inline(never)]
    fn invoke_resolved(&mut self, replace: bool, command: Dispatch, name: &[u8], args: KVec<KBytes>, path: Option<KBytes>) -> Result<Flow, Fail> {
        if replace {
            if matches!(command, Dispatch::Custom) && !self.shell.granted(G_CUSTOM) {
                self.last_exit = 126;
                self.write_out(Chan::Stderr, b"bash: permission denied\n")?;
                return self.exec_resolution_failure(true);
            }
            self.vm.frames.try_push(Frame::ExecEnd)?;
        }
        match command {
            Dispatch::Custom => self.custom_call(name, args),
            Dispatch::Kernel(spec) => {
                if self.shell.coverage {
                    for arg in args.iter() {
                        for flag in spec.flags {
                            if arg.as_slice() == flag.as_bytes() {
                                let feature = fmt_in(&self.live, |s| {
                                    write!(s, "cmd:flag:{}:{flag}", spec.name)
                                })?;
                                self.hit(feature.as_str())?;
                            }
                        }
                    }
                }
                self.invoke_kernel_cmd(spec, args)
            }
            Dispatch::Script => {
                let path = path.ok_or(Fail::Mem(MemError::Ceiling))?;
                let display = if name.contains(&b'/') { name } else { &path };
                self.exec_script(bytes_in(display, &self.live)?, path, args)
            }
        }
    }

    fn active_command(&self, name: &[u8]) -> Option<Dispatch> {
        if self.shell.is_custom(name)
            && self
                .bypass
                .as_ref()
                .is_none_or(|s| s.as_str().as_bytes() != name)
        {
            Some(Dispatch::Custom)
        } else {
            self.shell.command(name).map(Dispatch::Kernel)
        }
    }

    fn file_dispatch(&self, path: &[u8], name: &[u8], mode: u32) -> Option<Dispatch> {
        let base = path
            .strip_prefix(b"/bin/")
            .or_else(|| path.strip_prefix(b"/usr/bin/"));
        if base == Some(name) {
            if let Some(command) = self.active_command(name) {
                return Some(command);
            }
        }
        (mode & 0o111 != 0).then_some(Dispatch::Script)
    }

    fn stat_lookup(&self, search: &mut PathSearch, path: &[u8]) -> Result<Lookup, Fail> {
        if let Some((cached, outcome)) = &search.resolve_cache {
            if cached.as_slice() == path {
                return Ok(Lookup::Ready(*outcome));
            }
        }
        if !search.local_only && self.shell.root.resolve_host_mount(path).is_some() {
            if !self.shell.granted(G_HOST_FS) {
                return Ok(Lookup::Ready(ResolveOutcome::Missing));
            }
            return Ok(Lookup::Suspend(bytes_in(path, &self.scratch)?));
        }
        match self.shell.root.stat_normalized(path) {
            Ok(s) if s.kind == Kind::File => Ok(Lookup::Ready(ResolveOutcome::File(s.mode))),
            Ok(_) => Ok(Lookup::Ready(ResolveOutcome::Dir)),
            Err(Code::NotFound | Code::NotDirectory) => Ok(Lookup::Ready(ResolveOutcome::Missing)),
            Err(Code::NoSpace) => Err(Fail::Mem(MemError::Ceiling)),
            Err(_) => Ok(Lookup::Ready(ResolveOutcome::Denied)),
        }
    }

    fn resolve_req(&self, path: &[u8]) -> Result<HostReq, Fail> {
        let (id, rest) = self
            .shell
            .root
            .resolve_host_mount(path)
            .ok_or(Fail::Mem(MemError::Ceiling))?;
        let mut ops = KVec::new_in(&self.scratch);
        ops.try_push(BatchOp::Stat(bytes_in(rest, &self.scratch)?))?;
        self.host_fs_batch(id, ops)
            .map_err(|_| Fail::Mem(MemError::Ceiling))
    }

    #[inline(never)]
    fn emit_resolve(&mut self, path: KBytes) -> Result<Option<Flow>, Fail> {
        if !self.tick() {
            return Ok(None);
        }
        let req = self.resolve_req(&path)?;
        self.resolve_want = Some(path);
        Ok(Some(Flow::Host(Pending::ResolveStat, req)))
    }

    fn lookup_outcome(&self, path: &[u8], name: &[u8], outcome: ResolveOutcome) -> Option<Dispatch> {
        match outcome {
            ResolveOutcome::File(mode) => self.file_dispatch(path, name, mode),
            _ => None,
        }
    }

    #[inline(never)]
    fn explicit_path(
        &mut self,
        original: &[u8],
        path: KBytes,
        search: &mut PathSearch,
        args: &mut KVec<KBytes>,
        last_arg: &mut KBytes,
    ) -> Result<Option<Flow>, Fail> {
        let outcome = match self.stat_lookup(search, &path)? {
            Lookup::Ready(outcome) => outcome,
            Lookup::Suspend(path) => return self.emit_resolve(path),
        };
        let args = self.finish_dispatch(args, last_arg)?;
        match outcome {
            ResolveOutcome::File(mode) => {
                let base = path.rsplit(|&c| c == b'/').next().unwrap_or_default();
                if let Some(command) = self.file_dispatch(&path, base, mode) {
                    let replace = search.mode.exec_replace;
                    return if matches!(command, Dispatch::Script) {
                        self.invoke_resolved(replace, command, original, args, Some(path))
                    } else {
                        self.invoke_resolved(replace, command, base, args, None)
                    }.map(Some);
                }
                self.command_error(original, b"Permission denied", 126)?;
            }
            ResolveOutcome::Missing => {
                self.command_error(original, b"No such file or directory", 127)?
            }
            ResolveOutcome::Dir | ResolveOutcome::Denied => {
                self.command_error(original, b"Permission denied", 126)?
            }
        }
        self.exec_resolution_failure(search.mode.exec_replace).map(Some)
    }

    fn resolve_path(&self, cwd: &[u8], name: &[u8]) -> Result<KBytes, Fail> {
        self.shell
            .root
            .resolve(cwd, name)
            .map_err(|_| Fail::Mem(MemError::Ceiling))
    }

    fn find_command(
        &mut self,
        name: &[u8],
        search: &mut PathSearch,
    ) -> Result<Option<Find>, Fail> {
        if name.is_empty() {
            return Ok(Some(Find::Ready(None)));
        }
        if !search.started && !search.mode.default_path && search.mode.query == 0 {
            let recorded: Option<KBytes> = self
                .shell
                .paths
                .borrow()
                .get(name)
                .map(|p| bytes_in(p, &self.scratch))
                .transpose()
                .map_err(|_| Fail::Mem(MemError::Ceiling))?;
            match recorded {
                Some(path) => match self.stat_lookup(search, &path)? {
                    Lookup::Ready(outcome) => {
                        search.started = true;
                        if let Some(command) = self.lookup_outcome(&path, name, outcome) {
                            search.resolve_cache = Some((path, outcome));
                            return Ok(Some(Find::Ready(Some(command))));
                        }
                        self.shell.paths.borrow_mut().remove(name);
                    }
                    Lookup::Suspend(path) => return Ok(Some(Find::Suspend(path))),
                },
                None => search.started = true,
            }
        }
        search.started = true;
        let path = if search.mode.default_path { b"/usr/bin:/bin" } else {
            self.env.get(b"PATH").map_or(b"/usr/bin:/bin".as_slice(), |e| &e.value)
        };
        loop {
            if let Some((dir, left)) = &mut search.candidate {
                if !self.pay_bytes(left) {
                    return Ok(None);
                }
                let dir = self.resolve_path(&self.cwd, &path[dir.clone()])?;
                let resolved = self.resolve_path(&dir, name)?;
                match self.stat_lookup(search, &resolved)? {
                    Lookup::Ready(outcome) => {
                        search.candidate = None;
                        if let Some(command) = self.lookup_outcome(&resolved, name, outcome) {
                            if !search.mode.default_path && search.mode.query == 0 {
                                self.shell.paths.borrow_mut().try_insert(bytes_in(name, &self.shell.meta)?, bytes_in(&resolved, &self.shell.meta)?)?;
                            }
                            search.resolve_cache = Some((resolved, outcome));
                            return Ok(Some(Find::Ready(Some(command))));
                        }
                    }
                    Lookup::Suspend(path) => return Ok(Some(Find::Suspend(path))),
                }
            }
            if search.end == path.len() {
                break;
            }
            if !self.tick() {
                return Ok(None);
            }
            let from = search.end;
            let chunk = &path[from..(from + BYTE_CHUNK).min(path.len())];
            let colon = chunk.iter().position(|&b| b == b':');
            search.end += colon.unwrap_or(chunk.len());
            if colon.is_none() && search.end != path.len() {
                continue;
            }
            let dir = search.start..search.end;
            if colon.is_some() {
                search.end += 1;
            }
            search.start = search.end;
            if !dir.is_empty() {
                let cwd_len = if path[dir.start] == b'/' {
                    0
                } else {
                    self.cwd.len()
                };
                let extra = name
                    .len()
                    .saturating_add(cwd_len)
                    .saturating_sub(BYTE_CHUNK);
                search.candidate = Some((dir, extra));
            }
        }
        match self.stat_lookup(search, b"/usr/bin")? {
            Lookup::Ready(ResolveOutcome::Missing) => {
                search.resolve_cache = None;
                Ok(Some(Find::Ready(self.active_command(name))))
            }
            Lookup::Ready(_) => Ok(Some(Find::Ready(None))),
            Lookup::Suspend(path) => Ok(Some(Find::Suspend(path))),
        }
    }

    #[inline(never)]
    pub(super) fn write_error(&mut self, name: &[u8], message: &[u8]) -> Result<(), Fail> {
        let len = name.len() + message.len() + b"bash: : \n".len();
        if !self.out_len_ok(len as u64) {
            return Err(Fail::Output);
        }
        for part in [b"bash: ".as_slice(), name, b": ", message, b"\n"] {
            self.write_out(Chan::Stderr, part)?;
        }
        Ok(())
    }

    #[inline(never)]
    fn command_error(&mut self, name: &[u8], message: &[u8], code: i32) -> Result<(), Fail> {
        self.last_exit = code;
        self.write_error(name, message)
    }
}


/// Returns the builtin name when a command word is a literal assignment builtin.
pub(super) fn literal_assign_builtin(ast: &Ast, word: WordId) -> Option<&[u8]> {
    match ast.parts[ast.words[word.0 as usize].parts.range()] {
        [WordPart::Literal(s)] => Some(ast.bytes(s))
            .filter(|b| matches!(*b, b"declare" | b"typeset" | b"export" | b"readonly" | b"local")),
        _ => None,
    }
}

/// True when any top-level unquoted literal part carries an assignment head
/// (`name=`, `name+=`, `name[sub]=`): its right-hand side expands as one scalar,
/// never split. Scanning every literal part keeps an expanded prefix scalar
/// (`${p}_CMD=$v`); a lone `=` (`$n=$v`, `"a"=$v`) or a digit head (`${n}2=$v`)
/// does not count.
pub(super) fn assign_shaped_word(ast: &Ast, parts: &[WordPart]) -> bool {
    parts
        .iter()
        .filter_map(|p| match p {
            WordPart::Literal(s) => Some(ast.bytes(*s)),
            _ => None,
        })
        .any(|fb| {
            fb.iter().enumerate().any(|(eq, &c)| {
                if c != b'=' {
                    return false;
                }
                let lhs = fb[..eq].strip_suffix(b"+").unwrap_or(&fb[..eq]);
                identifier(split_sub(lhs).map_or(lhs, |(base, _)| base))
            })
        })
}

/// Splits a builtin operand `name=(...)` / `name+=(...)` into its name, the append flag, and
/// the element part groups (literal text splits on blanks).
#[allow(clippy::type_complexity)]
pub(super) fn split_builtin_array_arg(
    ast: &Ast,
    parts: &[WordPart],
    budget: &Budget,
) -> Result<Option<(KBytes, bool, KVec<KVec<WordPart>>)>, Fail> {
    let (Some(&WordPart::Literal(first)), Some(&WordPart::Literal(last))) = (parts.first(), parts.last()) else {
        return Ok(None);
    };
    let fb = ast.bytes(first);
    let Some(eq) = fb.iter().position(|&c| c == b'=').filter(|&p| fb.get(p + 1) == Some(&b'(')) else {
        return Ok(None);
    };
    let append = eq > 0 && fb[eq - 1] == b'+';
    let name = &fb[..eq - usize::from(append)];
    if !identifier(name) || !ast.bytes(last).ends_with(b")") || (parts.len() == 1 && fb.len() < eq + 3) {
        return Ok(None);
    }
    let blank = |c: u8| matches!(c, b' ' | b'\t' | b'\r' | b'\n');
    let mut groups: KVec<KVec<WordPart>> = KVec::new_in(budget);
    let mut cur: KVec<WordPart> = KVec::new_in(budget);
    for (idx, &p) in parts.iter().enumerate() {
        let WordPart::Literal(sp) = p else {
            cur.try_push(p)?;
            continue;
        };
        let start = sp.start as usize + if idx == 0 { eq + 2 } else { 0 };
        let end = sp.end as usize - usize::from(idx + 1 == parts.len());
        let bytes = ast.bytes(Span::new(start, end.max(start)));
        let mut i = 0;
        while i < bytes.len() {
            let run = bytes[i..].iter().take_while(|&&c| blank(c) == blank(bytes[i])).count();
            if blank(bytes[i]) {
                if !cur.is_empty() {
                    groups.try_push(core::mem::replace(&mut cur, KVec::new_in(budget)))?;
                }
            } else {
                cur.try_push(WordPart::Literal(Span::new(start + i, start + i + run)))?;
            }
            i += run;
        }
    }
    if !cur.is_empty() {
        groups.try_push(cur)?;
    }
    Ok(Some((bytes_in(name, budget)?, append, groups)))
}

/// Operand flavour of `assign_operands`: the legacy `export`/`readonly` flags or a declaration kind.
#[derive(Clone, Copy)]
enum AssignMode<'a> {
    Legacy(&'a DeclareFlags),
    Decl(decl::DeclKind, &'a decl::DeclFlags),
}

/// Attribute options of the legacy `export`/`readonly` path (until L6a-1b).
struct DeclareFlags {
    set: u8,
    clear: u8,
    indexed: bool,
    assoc: bool,
    /// Operands declare locals of the innermost function frame (§5.2 item 5).
    local: bool,
    /// `local`: only `-n` and `-a` act; `-A` gives an indexed array, other flags are ignored.
    is_local: bool,
    /// `export` (invalid operands are diagnosed; `readonly` rejects them silently).
    is_export: bool,
    /// `export -n`: un-export operands in place instead of marking them exported.
    unexport: bool,
}

impl DeclareFlags {
    fn new(builtin: &[u8], in_function: bool) -> Self {
        let set = match builtin {
            b"export" => VarAttrs::EXPORTED,
            b"readonly" => VarAttrs::READONLY,
            _ => 0,
        };
        let local = in_function && matches!(builtin, b"local" | b"declare" | b"typeset");
        Self { set, clear: 0, indexed: false, assoc: false, local, is_local: builtin == b"local", is_export: builtin == b"export", unexport: false }
    }

    fn builtin(&self) -> &'static [u8] {
        if self.is_local { b"local" } else { b"declare" }
    }

    /// Records an option word such as `-aix` or `+x`; false for operands and `--`.
    fn parse(&mut self, arg: &[u8]) -> bool {
        if arg.len() < 2 || !matches!(arg[0], b'-' | b'+') || arg.contains(&b'=') || arg == b"--" {
            return false;
        }
        let add = arg[0] == b'-';
        for &f in &arg[1..] {
            if self.is_export && f == b'n' {
                if add {
                    self.set &= !VarAttrs::EXPORTED;
                    self.clear |= VarAttrs::EXPORTED;
                    self.unexport = true;
                }
                continue;
            }
            let bit = match f {
                b'a' | b'A' if self.is_local => {
                    self.indexed |= add;
                    continue;
                }
                b'n' => VarAttrs::NAMEREF,
                _ if self.is_local => continue,
                b'g' => {
                    self.local = false;
                    continue;
                }
                b'a' => {
                    self.indexed |= add;
                    continue;
                }
                b'A' => {
                    self.assoc |= add;
                    continue;
                }
                b'i' => VarAttrs::INTEGER,
                b'l' => VarAttrs::LOWER,
                b'u' => VarAttrs::UPPER,
                b'r' if add => VarAttrs::READONLY,
                b'x' => VarAttrs::EXPORTED,
                _ => continue,
            };
            if add {
                self.set |= bit;
            } else {
                self.clear |= bit;
            }
        }
        true
    }
}

/// Splits an array element `[key]=value` / `[key]+=value` into its key bytes, the value parts,
/// and the append flag; `None` when the element is not keyed.
fn split_keyed_array_parts(
    ast: &Ast,
    parts: &[WordPart],
    budget: &Budget,
) -> Result<Option<(KBytes, KVec<WordPart>, bool)>, Fail> {
    let (key, tail) = match parts.first() {
        Some(&WordPart::Glob { pattern }) => {
            let b = ast.bytes(pattern);
            if b.len() < 2 || b[0] != b'[' || b[b.len() - 1] != b']' {
                return Ok(None);
            }
            (&b[1..b.len() - 1], Span::empty())
        }
        Some(&WordPart::Literal(s)) => {
            let b = ast.bytes(s);
            let Some(close) = b.iter().position(|&c| c == b']').filter(|_| b[0] == b'[') else {
                return Ok(None);
            };
            (&b[1..close], Span::new(s.start as usize + close + 1, s.end as usize))
        }
        _ => return Ok(None),
    };
    // The operator follows the key inside the same literal, or opens the next literal part.
    let mut rest = 1;
    let op = if tail.is_empty() {
        let Some(&WordPart::Literal(s)) = parts.get(1) else {
            return Ok(None);
        };
        rest = 2;
        s
    } else {
        tail
    };
    let ob = ast.bytes(op);
    let (append, skip) = match ob {
        [b'+', b'=', ..] => (true, 2),
        [b'=', ..] => (false, 1),
        _ => return Ok(None),
    };
    let mut vals = KVec::with_capacity_in(parts.len() - rest + 1, budget)?;
    if ob.len() > skip {
        vals.try_push(WordPart::Literal(Span::new(op.start as usize + skip, op.end as usize)))?;
    }
    for &p in &parts[rest..] {
        vals.try_push(p)?;
    }
    Ok(Some((bytes_in(key, budget)?, vals, append)))
}

/// True for an optionally signed run of ASCII digits (the operand form `exit` accepts).
/// An array-literal element starting `[key]=`.
fn keyed(ast: &Ast, parts: &[WordPart]) -> bool {
    matches!(parts.first(), Some(WordPart::Literal(l)) if ast.bytes(*l).starts_with(b"["))
}

fn is_decimal(bytes: &[u8]) -> bool {
    let digits = bytes.strip_prefix(b"-").or_else(|| bytes.strip_prefix(b"+")).unwrap_or(bytes);
    !digits.is_empty() && digits.iter().all(u8::is_ascii_digit)
}

// ----------------------------------------------- nested commands on the same fiber (L9a-2 §3.1)

/// One nested command-word lookup (§3.1): the command to run, a host resolve to wait on, nothing
/// found yet, or a diagnostic already written for this word.
enum NLook {
    Run(Dispatch),
    Suspend(KBytes),
    OutOfFuel,
    Missing,
    Failed,
}

impl Fiber {
    #[inline(never)]
    fn emit_pipeline_time(&mut self, time_posix: bool, start_ms: u64) -> Result<(), Fail> {
        let elapsed = self.elapsed_ms.wrapping_sub(start_ms);
        let mut summary = KBytes::new_in(&self.live);
        crate::cmd::cmd_time::push_pipeline_report(elapsed, time_posix, &mut summary)?;
        self.write_out(Chan::Stderr, &summary)
    }

    /// Parks a requesting frame on a nested continuation: the wrapper's state, environment and
    /// command I/O bookkeeping move with it, and only the VM runs the argv (§3.1).
    pub(super) fn park_nested(
        &mut self,
        frame: KBox<dyn CmdFrame>,
        argv: KVec<KBytes>,
        stdin: NestedStdin,
    ) -> Result<(), Fail> {
        self.park_nested_inner(Some(frame), argv, KBytes::new_in(&self.live), stdin, 0, false, NestedTimeout::None)
    }

    /// Parks either a `CmdFrame` or a `bash`/`sh` script continuation (§3.1, §4.1).
    #[inline(never)]
    pub(in crate::fiber) fn park_request(
        &mut self,
        frame: Option<KBox<dyn CmdFrame>>,
        mut argv: KVec<KBytes>,
        stdin: NestedStdin,
    ) -> Result<(), Fail> {
        let script = core::mem::take(&mut self.script_mode);
        let cmd_hit = core::mem::take(&mut self.nested_cmd_hit);
        let deadline = self.nested_deadline.take();
        // The `env COMMAND` replacement `Env` stays on its transient until `N_INIT` enters the
        // child scope below: no saved scope exists yet to carry it on `nested_state`.
        if script != 0 { #[cfg(feature = "bc2")] if script == 1 && stdin == NestedStdin::Empty { if let Some(src) = self.script.take() { return self.bc_capture_enter(frame, argv, src); } }
            let name = if argv.is_empty() { KBytes::new_in(&self.live) } else { argv.remove(0) };
            let (frame, mode) = if stdin == NestedStdin::Empty {
                (frame.or_else(|| self.active.take()), NestedTimeout::Capture)
            } else {
                (None, NestedTimeout::None)
            };
            self.park_nested_inner(frame, argv, name, stdin, script, false, mode)?;
            if self.script.is_some() { self.script_mode = script; }
            Ok(())
        } else {
            let frame = match frame {
                Some(frame) => Some(frame),
                None if cmd_hit || deadline.is_some() => None,
                None => Some(self.active.take().ok_or(Fail::Unsupported("nested: no frame"))?),
            };
            let timeout = deadline.map_or(NestedTimeout::None, |ms| NestedTimeout::Active(ms.to_ne_bytes()));
            self.park_nested_inner(frame, argv, KBytes::new_in(&self.live), stdin, 0, cmd_hit, timeout)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn park_nested_inner(
        &mut self,
        frame: Option<KBox<dyn CmdFrame>>,
        argv: KVec<KBytes>,
        name: KBytes,
        stdin: NestedStdin,
        script: u8,
        cmd_hit: bool,
        timeout: NestedTimeout,
    ) -> Result<(), Fail> {
        // A forwarding child continues at the wrapper's offset. A capture gets
        // empty stdin, so park the intact lease with the caller's script state.
        let timed_input = matches!(timeout, NestedTimeout::Active(_)) && self.fds.stdin_descriptor();
        if !timed_input && !matches!(timeout, NestedTimeout::Capture) && self.vm.io.stdin_lease.is_some() {
            self.unmount_stdin();
        }
        let io = self.vm.io.park();
        self.vm.frames.try_push(Frame::Nested {
            frame,
            argv,
            name,
            io,
            empty: matches!(stdin, NestedStdin::Empty),
            depth: false,
            cmd_hit,
            script,
            phase: N_INIT,
            timeout,
        })?;
        Ok(())
    }

    /// Points the innermost nested marker at its terminal phase (`§3.1`): a script that cannot be
    /// opened hands its status back without ever entering a child scope.
    pub(super) fn retarget_marker(&mut self, phase: u8) -> Result<(), Fail> {
        for frame in self.vm.frames.as_mut_slice().iter_mut().rev() {
            if let Frame::Nested { phase: p, .. } = frame {
                *p = phase;
                return Ok(());
            }
        }
        Err(Fail::Unsupported("nested: boundary lost"))
    }

    /// Cancellation and early limits discard the VM without unwinding scopes.
    /// Return the active input, then each parked caller's input, innermost first.
    pub(super) fn release_parked_stdin(&mut self) {
        self.unmount_stdin();
        for saved in self.vm.nested_state.iter_mut().rev() {
            if let Some(held) = saved.nested_stdin.take() { self.stdin = held; }
            if let Some(lease) = saved.nested_lease.take() {
                self.stdin = lease.release(self.stdin.len());
            }
        }
    }

    /// Restores the wrapper on normal return or fatal unwind.
    #[inline(never)]
    pub(super) fn restore_nested(&mut self, depth: bool, env: Option<Env>, stdin: Option<KChunks>, io: fdio::ParkedIo) {
        if depth {
            self.exec_depth = self.exec_depth.saturating_sub(1);
        }
        if let Some(vars) = env {
            self.env = vars;
            if let Some(saved) = self.vm.nested_state.pop() {
                self.restore_state(saved);
            }
        }
        if let Some(held) = stdin {
            self.stdin = held;
        }
        self.vm.io.unpark(io);
    }

    /// Parks the nested continuation on its return marker for the next slice (`§3.1`). The
    /// wrapper's env, stdin and search go back on the saved scope at the top of
    /// `nested_state`, entered at `N_INIT` and restored innermost first.
    #[allow(clippy::too_many_arguments)]
    fn park_marker(
        &mut self,
        frame: Option<KBox<dyn CmdFrame>>,
        argv: KVec<KBytes>,
        name: KBytes,
        search: PathSearch,
        env: Option<Env>,
        stdin: Option<KChunks>,
        io: fdio::ParkedIo,
        empty: bool,
        depth: bool,
        cmd_hit: bool,
        script: u8,
        phase: u8,
        timeout: NestedTimeout,
    ) -> Result<(), Fail> {
        // The unentered loader and the resumed flush have no saved child scope.
        if nested_has_scope(phase) {
            if let Some(top) = self.vm.nested_state.last_mut() {
                top.nested_search = search;
                top.nested_env = env;
                top.nested_stdin = stdin;
            }
        }
        self.vm.frames.try_push(Frame::Nested { frame, argv, name, io, empty, depth, cmd_hit, script, phase, timeout })?;
        Ok(())
    }

    /// Resolves the nested command word (§3.1): an explicit path keeps its word for diagnostics,
    /// else the `PATH` search runs with the same search state across slices.
    #[inline(never)]
    fn nested_lookup(&mut self, name: &[u8], search: &mut PathSearch) -> Result<NLook, Fail> {
        search.local_only = false;
        if name.contains(&b'/') {
            let path = self.resolve_path(&self.cwd, name)?;
            let outcome = match self.stat_lookup(search, &path)? {
                Lookup::Ready(outcome) => outcome,
                Lookup::Suspend(path) => return Ok(NLook::Suspend(path)),
            };
            let base = path.rsplit(|&c| c == b'/').next().unwrap_or_default();
            let reported = match outcome {
                ResolveOutcome::File(mode) => match self.file_dispatch(&path, base, mode) {
                    Some(command) => {
                        search.resolve_cache = Some((path, outcome));
                        return Ok(NLook::Run(command));
                    }
                    None => 126,
                },
                ResolveOutcome::Missing => 127,
                ResolveOutcome::Dir | ResolveOutcome::Denied => 126,
            };
            let message: &[u8] = if reported == 127 {
                b"No such file or directory"
            } else {
                b"Permission denied"
            };
            self.command_error(name, message, reported)?;
            return Ok(NLook::Failed);
        }
        match self.find_command(name, search)? {
            Some(Find::Ready(Some(command))) => Ok(NLook::Run(command)),
            Some(Find::Ready(None)) => Ok(NLook::Missing),
            Some(Find::Suspend(path)) => Ok(NLook::Suspend(path)),
            None => Ok(NLook::OutOfFuel),
        }
    }

    /// Handles the flow a nested command dispatch returned while its continuation is parked.
    fn nested_result_after(&mut self, flow: Flow) -> Result<Option<Step>, Fail> {
        match flow {
            Flow::Host(pending, req) => Ok(Some(self.host(pending, req))),
            Flow::Yield | Flow::Spin => Ok(Some(Step::OutOfFuel)),
            Flow::Fail(fail) => Err(fail),
            Flow::Next | Flow::Exit => Ok(None),
        }
    }

    /// Replaces the shell state with a fresh script scope (§4.1): only the exported variables and
    /// the scalar `READONLY` attributes cross the boundary, `$0` is the script name and the VM's
    /// script counters start from zero. Returns the caller's env for the wrapper's restore.
    #[inline(never)]
    pub(super) fn enter_nested_script(
        &mut self,
        name: &[u8],
        argv: KVec<KBytes>,
    ) -> Result<Env, Fail> {
        let mut cost = 1 + (name.len() / BYTE_CHUNK) as u64 + (self.cwd.len() / BYTE_CHUNK) as u64;
        for (k, e) in self.env.iter() {
            if e.exported {
                cost = cost.wrapping_add(1 + ((k.bytes().len() + e.value.len()) / BYTE_CHUNK) as u64);
            }
        }
        self.charge_work(cost)?;
        let mut child = Env::new_in(&self.live);
        for (k, e) in self.env.iter() {
            if e.exported {
                child.insert_shared(k, e.clone())?;
            }
        }
        child.set(b"0", name, true)?;
        let mut fresh_arrays = ArrayStore::new_in(&self.live);
        for (k, v) in self.arrays.attrs.iter() {
            if v.0 & VarAttrs::READONLY != 0 {
                fresh_arrays.set_attr(k, VarAttrs::READONLY, &self.live)?;
            }
        }
        let cwd = bytes_in(&self.cwd, &self.live)?;
        let (s0, s1, s2) = (
            self.fds.std[0].clone(),
            self.fds.std[1].clone(),
            self.fds.std[2].clone(),
        );
        self.vm.nested_state.try_reserve(1)?;
        let mut fresh_fds = FdTable::new_in(&self.live);
        let saved_cursor = if self.fds.grouped() {
            fresh_fds.input = StdinMode::Local;
            self.fds.group_cursor().map(|p| p.get())
        } else { None };
        fresh_fds.std[0] = s0;
        fresh_fds.std[1] = s1;
        fresh_fds.std[2] = s2;
        let state = ShellState {
            arrays: core::mem::replace(&mut self.arrays, fresh_arrays),
            opts: core::mem::take(&mut self.opts),
            shopt: core::mem::take(&mut self.shopt),
            bash_pid: self.bash_pid,
            params: core::mem::replace(&mut self.params, argv),
            cwd,
            dirs: core::mem::replace(&mut self.dirs, KVec::new_in(&self.live)),
            functions: core::mem::replace(&mut self.vm.functions, KMap::new_in(&self.live)),
            alias_active: core::mem::replace(&mut self.vm.alias_active, KVec::new_in(&self.live)),
            fds: core::mem::replace(&mut self.fds, fresh_fds),
            traps: core::mem::replace(&mut self.traps, Traps::new_in(&self.live)),
            last_arg: self.last_arg.take(),
            cells: self.frame_cells(),
            nested_env: None,
            nested_stdin: None,
            nested_lease: self.vm.io.stdin_lease.take(),
            saved_cursor,
            nested_search: PathSearch::default(),
            script_reset: true,
            call_depth: core::mem::take(&mut self.vm.call_depth),
            source_depth: core::mem::take(&mut self.vm.source_depth),
            source_frames: core::mem::take(&mut self.vm.source_frames),
            cur_source: self.vm.cur_source.take(),
            source_tail: core::mem::replace(&mut self.vm.source_tail, KVec::new_in(&self.live)),
            call_line: core::mem::take(&mut self.vm.call_line),
            last_subst_exit: self.vm.last_subst_exit.take(),
            errexit_safe: core::mem::take(&mut self.vm.opt.errexit_safe),
        };
        let _ = self.vm.nested_state.try_push(state);
        self.bash_pid = self.next_virtual_pid;
        self.next_virtual_pid = self.next_virtual_pid.saturating_add(1);
        let prior = core::mem::replace(&mut self.env, child);
        self.sync_shellopts()?;
        self.sync_bashopts()?;
        self.last_exit = 0;
        Ok(prior)
    }

    #[inline(never)]
    pub(super) fn capture_nested_output(&mut self) -> Result<(), Fail> {
        let out_idx = self.vm.pipes.len();
        self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
        self.vm.pipes.try_push(KChunks::new_in(&self.out_budget))?;
        self.fds.std[1] = FdEntry::Pipe(out_idx);
        self.fds.std[2] = FdEntry::Pipe(out_idx + 1);
        Ok(())
    }

    /// One nested-command slice (§3.1): enter the child scope, look the command word up, run it and
    /// hand the wrapper exactly one status. The continuation rides on the frame itself, so a nested
    /// command needs no state table: parking it is a frame push and resuming it a frame pop.
    #[inline(never)]
    fn step_nested(&mut self, frame: Frame) -> Result<Option<Step>, Fail> {
        let Frame::Nested {
            frame,
            mut argv,
            mut name,
            io,
            empty,
            mut depth,
            cmd_hit,
            script,
            mut phase,
            timeout,
        } = frame
        else {
            return Err(Fail::Unsupported("nested: boundary lost"));
        };
        let timed = matches!(timeout, NestedTimeout::Active(_));
        // A marker owns the top saved scope only between child entry and restoration.
        let (mut env, mut stdin, mut search) = if !nested_has_scope(phase) {
            (None, None, PathSearch::default())
        } else {
            match self.vm.nested_state.last_mut() {
                Some(top) => (
                    top.nested_env.take(),
                    top.nested_stdin.take(),
                    core::mem::take(&mut top.nested_search),
                ),
                None => (None, None, PathSearch::default()),
            }
        };
        loop {
            match phase {
                N_INIT => {
                    let lim = self.shell.lim.vals;
                    if !depth {
                        // A script entry is not a command of its parent: the `bash`/`sh` command
                        // itself was charged when it was dispatched (§4.1).
                        if script == 0 {
                            let cmds = self.work.cmds.get();
                            if cmds >= lim[I_COMMAND_COUNT] {
                                return Err(Fail::CommandCount);
                            }
                            self.work.cmds.set(cmds.saturating_add(1));
                        }
                        if self.exec_depth.saturating_add(1) > lim[I_EXEC_DEPTH] {
                            return Err(Fail::ExecDepth);
                        }
                        self.exec_depth = self.exec_depth.saturating_add(1);
                        depth = true;
                        for arg in argv.iter() {
                            self.charge_work(1 + (arg.len() / BYTE_CHUNK) as u64)?;
                        }
                    }
                    if timed || matches!(timeout, NestedTimeout::Capture) { self.vm.pipes.try_reserve(2)?; }
                    if script != 0 {
                        self.script_mode = 0;
                        let Some(src) = self.script.take() else {
                            // The script body is not in hand yet: park the marker and load it.
                            let file = bytes_in(&name, &self.scratch)?;
                            self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, N_INIT, timeout)?;
                            self.push_script_load(&file, script)?;
                            return Ok(None);
                        };
                        let cap = lim[I_SOURCE_BYTES];
                        if src.len() as u64 > cap || utf16_len(&src) > cap {
                            return Err(Fail::SourceBytes(cap));
                        }
                        let args = core::mem::replace(&mut argv, KVec::new_in(&self.live));
                        env = Some(self.enter_nested_script(if empty { b"bash" } else { &name }, args)?);
                        if empty {
                            stdin = Some(core::mem::replace(&mut self.stdin, KChunks::new_in(&self.live)));
                            self.fds.std[0] = FdEntry::Stdin;
                            self.capture_nested_output()?;
                        }
                        self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, N_DISPATCH, timeout)?;
                        self.parse_and_enter_kind(src, b"syntax error", None, None, u8::MAX, 0)?;
                        return Ok(None);
                    }
                    let child = match self.nested_env.take() {
                        Some(custom) => custom,
                        None => self.env.try_clone()?,
                    };
                    if !argv.is_empty() {
                        self.hit("bash:cmd:SimpleCommand")?;
                        if cmd_hit && self.shell.coverage {
                            self.hit_coverage_id(builtins::cov_id(builtins::ID_COMMAND))?;
                        }
                    }
                    self.vm.nested_state.try_reserve(1)?;
                    let saved = self.save_state()?;
                    self.vm.nested_state.try_push(saved)?;
                    env = Some(core::mem::replace(&mut self.env, child));
                    if empty {
                        let none = KChunks::new_in(&self.live);
                        stdin = Some(core::mem::replace(&mut self.stdin, none));
                        self.fds.std[0] = FdEntry::Stdin;
                    }
                    if timed {
                        self.capture_nested_output()?;
                        // Timeout reads an explicit descriptor even if its child never
                        // reads. Lend the mounted bytes and save only the prior stdin.
                        if let Some(lease) = self.vm.io.stdin_lease.take() {
                            stdin = Some(lease.release(0));
                            self.fds.std[0] = FdEntry::Stdin;
                            self.fds.input = StdinMode::Stream;
                        }
                    }
                    if argv.is_empty() {
                        self.last_exit = 0;
                        phase = N_END;
                        continue;
                    }
                    name = argv.remove(0);
                    phase = N_PRE;
                }
                N_PRE | N_POST => {
                    let post = phase == N_POST;
                    let bid = builtins::lookup(&name);
                    if !post && self.shell.coverage {
                        if let Some(id) = bid {
                            self.hit_coverage_id(builtins::cov_id(id))?;
                        }
                    }
                    let id = bid.filter(|&id| {
                        if post {
                            builtins::is_post(id, self.opts.posix)
                        } else {
                            builtins::is_pre(id, self.opts.posix)
                        }
                    });
                    let Some(id) = id else {
                        phase = if post { N_LOOK } else { N_POST };
                        continue;
                    };
                    // Park the return below any frames the builtin pushes or unwinds.
                    let word = core::mem::replace(&mut name, KBytes::new_in(&self.live));
                    let mut args = core::mem::replace(&mut argv, KVec::new_in(&self.live));
                    self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, N_DISPATCH, timeout)?;
                    let mut last = KBytes::new_in(&self.live);
                    if word.as_slice() == b"help" {
                        let flow = self.invoke_kernel_cmd(&crate::cmd::cmd_help::BUILTIN, args)?;
                        return self.nested_result_after(flow);
                    }
                    if let Some(flow) = self.dispatch_builtin(id, &word, &mut args, &mut last)? {
                        return self.nested_result_after(flow);
                    }
                    // An unimplemented builtin leaves the stack alone. Continue lookup with its argv.
                    if let Some(Frame::Nested { name, argv, phase, .. }) = self.vm.frames.last_mut() {
                        *name = word;
                        *argv = args;
                        *phase = if post { N_LOOK } else { N_POST };
                    }
                    return Ok(None);
                }
                N_LOOK => {
                    if self.vm.nested_cache.is_some() {
                        search.resolve_cache = self.vm.nested_cache.take();
                    }
                    let looked = self.nested_lookup(&name, &mut search);
                    match looked? {
                        NLook::Run(command) => {
                            let word = core::mem::replace(&mut name, KBytes::new_in(&self.live));
                            let args = core::mem::replace(&mut argv, KVec::new_in(&self.live));
                            let path = search.resolve_cache.take().map(|(path, _)| path);
                            self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, N_DISPATCH, timeout)?;
                            let flow = if matches!(command, Dispatch::Script) {
                                if cmd_hit || (timed && word.contains(&b'/')) {
                                    let path = path.ok_or(Fail::Mem(MemError::Ceiling))?;
                                    self.exec_script(bytes_in(&path, &self.live)?, path, args)?
                                } else {
                                    self.command_error(&word, b"command not found", 127)?;
                                    Flow::Next
                                }
                            } else {
                                self.invoke_resolved(false, command, &word, args, None)?
                            };
                            return self.nested_result_after(flow);
                        }
                        NLook::Suspend(path) => {
                            self.vm.nested_resolve = true;
                            self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, phase, timeout)?;
                            return match self.emit_resolve(path)? {
                                Some(Flow::Host(pending, req)) => Ok(Some(self.host(pending, req))),
                                _ => Ok(Some(Step::OutOfFuel)),
                            };
                        }
                        NLook::OutOfFuel => {
                            self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, phase, timeout)?;
                            return Ok(Some(Step::OutOfFuel));
                        }
                        NLook::Failed => {
                            phase = N_END;
                        }
                        NLook::Missing => {
                            self.command_error(&name, b"command not found", 127)?;
                            phase = N_END;
                        }
                    }
                }
                N_DISPATCH => phase = N_END,
                _ => {
                    // A trap set inside the child scope resolves there (§3.1): run its `EXIT`
                    // action with the child's status before the wrapper's trap table comes back,
                    // and only once that scope exists (`env`): a marker that never entered one
                    // still holds the caller's table, which is not this boundary's to run.
                    if phase == N_END && env.is_some() && self.traps.can_fire_exit() {
                        self.park_marker(frame, argv, name, search, env, stdin, io, empty, depth, cmd_hit, script, phase, timeout)?;
                        self.fire_trap(false, false)?;
                        return Ok(None);
                    }
                    let code = match timeout {
                        NestedTimeout::Flush(code) => code,
                        _ if phase == N_EXPIRED => 124,
                        _ => self.last_exit,
                    };
                    self.restore_nested(depth, env, stdin, io);
                    if matches!(timeout, NestedTimeout::Capture) {
                        self.vm.pipes.pop();
                        let mut stdout = self.vm.pipes.pop().ok_or(Fail::Unsupported("nested: missing output"))?;
                        let caller = frame.ok_or(Fail::Unsupported("nested: missing caller"))?;
                        return self.step_command(caller, Some(Outcome::Captured(&mut stdout)));
                    }
                    if timeout.captures(phase) {
                        if let Some(step) = self.flush_timeout_pipes()? {
                            let io = self.vm.io.park();
                            self.vm.frames.try_push(Frame::Nested {
                                frame, argv, name, io, empty, depth: false, cmd_hit, script,
                                phase: N_FLUSH, timeout: NestedTimeout::Flush(code),
                            })?;
                            return Ok(Some(step));
                        }
                    }
                    return self.finish_nested_frame(frame, code);
                }
            }
        }
    }

    #[inline(never)]
    fn finish_nested_frame(
        &mut self,
        mut frame: Option<KBox<dyn CmdFrame>>,
        code: i32,
    ) -> Result<Option<Step>, Fail> {
        match frame.take() {
            Some(frame) => self.step_command(frame, Some(Outcome::CommandExit(code))),
            None => {
                if self.vm.io.stdin_lease.is_some() {
                    self.unmount_stdin();
                }
                self.last_exit = self.finish_cmd_io(code);
                Ok(None)
            }
        }
    }

    #[inline(never)]
    fn flush_timeout_pipes(&mut self) -> Result<Option<Step>, Fail> {
        let len = self.vm.pipes.len();
        if len < 2 {
            return Ok(None);
        }
        let (out_idx, err_idx) = (len - 2, len - 1);
        for (idx, chan) in [(out_idx, Chan::Stdout), (err_idx, Chan::Stderr)] {
            while !self.vm.pipes[idx].is_empty() {
                if self.vm.io.has_pending_writes() {
                    if let Some(step) = self.flush_host_writes()? {
                        return Ok(Some(step));
                    }
                }
                if !self.tick() {
                    return Ok(Some(Step::OutOfFuel));
                }
                let mut buf = [0u8; BYTE_CHUNK];
                let n = self.vm.pipes[idx].read_at(0, &mut buf);
                if n == 0 {
                    break;
                }
                self.vm.pipes[idx].drain_front(n, |_| {});
                if let Some(chunk) = buf.get(..n) {
                    let k = n as u64;
                    let before = self.out_total;
                    self.out_total = self.out_total.saturating_sub(k);
                    let res = self.write_out(chan, chunk);
                    if self.out_total < before && res.is_ok() {
                        self.out_total = before;
                    }
                    res?;
                }
            }
        }
        self.vm.pipes.pop();
        self.vm.pipes.pop();
        Ok(None)
    }

    /// Returns the owner and remaining milliseconds. Sleep clips every clock advance to the
    /// earliest deadline, so all active deadlines are still ahead or due even across a wrap.
    pub(crate) fn earliest_timeout(&self) -> Option<(usize, u64)> {
        let mut best: Option<(usize, u64)> = None;
        for (idx, frame) in self.vm.frames.iter().enumerate() {
            if let Frame::Nested { timeout: NestedTimeout::Active(deadline), .. } = frame {
                let remaining = u64::from_ne_bytes(*deadline).wrapping_sub(self.elapsed_ms);
                if best.is_none_or(|(_, ms)| remaining < ms) {
                    best = Some((idx, remaining));
                }
            }
        }
        best
    }

    pub(crate) fn set_timeout_owner(&mut self, owner: usize) {
        self.vm.timeout_owner = Some(owner);
    }
}

#[derive(Clone, Copy)]
enum Dispatch {
    Custom,
    Kernel(&'static CommandSpec),
    Script,
}

#[cfg(test)]
mod l3_vm_tests {
    use super::super::*;
    use crate::fs::Vfs;
    use crate::shell::Config;

    const CEIL: u64 = 1 << 30;

    fn run_script(script: &str) -> (ExecResult, std::string::String, std::string::String) {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta)
            .ok()
            .unwrap();
        let cfg = Config {
            profile: 0,
            env: &[
                (b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true),
                (b"BASHOPTS", b"globskipdots", true),
            ],
            ..Config::default()
        };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta)
            .ok()
            .unwrap();
        let mut f = Fiber::spawn(
            sh,
            None,
            &Opts {
                script: script.as_bytes(),
                ..Opts::default()
            },
        )
        .unwrap();
        let res = loop {
            match f.run(100_000) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => panic!("unexpected host call"),
            }
        };
        let mut out = std::vec::Vec::new();
        f.drain_output(false, 65536, |c| out.extend_from_slice(c));
        let mut err = std::vec::Vec::new();
        f.drain_output(true, 65536, |c| err.extend_from_slice(c));
        (
            res,
            std::string::String::from_utf8_lossy(&out).into_owned(),
            std::string::String::from_utf8_lossy(&err).into_owned(),
        )
    }

    #[test]
    fn for_loop_rejects_readonly_variables() {
        let (res, out, err) = run_script("for SHELLOPTS in a b; do echo $SHELLOPTS; done; echo after");
        assert_eq!(res.exit, 1);
        assert_eq!(out, "");
        assert_eq!(err, "bash: SHELLOPTS: readonly variable\n");
        assert_eq!(
            res.env.get(b"SHELLOPTS").unwrap().value.as_slice(),
            b"braceexpand:hashall:interactive-comments"
        );

        let (res2, out2, err2) = run_script("for BASHOPTS in x; do echo $BASHOPTS; done");
        assert_eq!(res2.exit, 1);
        assert_eq!(out2, "");
        assert_eq!(err2, "bash: BASHOPTS: readonly variable\n");
        assert_eq!(
            res2.env.get(b"BASHOPTS").unwrap().value.as_slice(),
            b"globskipdots"
        );

        // Zero-iteration `for` loop does not assign the readonly variable.
        let (res3, out3, err3) = run_script("for SHELLOPTS in; do echo $SHELLOPTS; done");
        assert_eq!(res3.exit, 0);
        assert_eq!(out3, "");
        assert_eq!(err3, "");
    }

    #[test]
    fn break_and_continue_keep_prefix_assignment_restores() {
        let (res, out, err) = run_script(
            "for i in 1; do X=1 break; done; echo \"[$X]\"; for i in 1 2; do Y=$i continue; done; echo \"[$Y]\"; \
             for i in 1; do for j in 1; do Z=1 break 2; done; done; echo \"[$Z]\"",
        );
        assert_eq!((res.exit, err.as_str()), (0, ""));
        assert_eq!(out, "[]\n[]\n[]\n");
        assert!(res.env.get(b"X").is_none());
    }

    #[test]
    fn assignment_resolves_its_slot_after_arithmetic_promotes_an_array() {
        let (res, out, err) = run_script(
            "a=1; c=3; c=$((a[1]=5)); echo \"c=$c\"; a=1; b=2; c=3; b=$((a[1]=5)); echo \"b=$b c=$c\"; \
             a=1; b=x; b+=$((a[2]=7)); echo \"b=$b ${a[0]} ${a[2]}\"",
        );
        assert_eq!((res.exit, err.as_str()), (0, ""));
        assert_eq!(out, "c=5\nb=5 c=3\nb=x7 1 7\n");
    }

    #[test]
    fn break_and_continue_outside_loops_and_past_the_outermost_loop() {
        let (res, out, err) = run_script(
            "echo a; break; echo b; for i in 1 2; do echo $i; break 5; done; echo e; \
             for i in 1 2; do for j in a b; do echo $i$j; continue 9; done; done; echo f",
        );
        assert_eq!(res.exit, 0);
        assert_eq!(out, "a\nb\n1\ne\n1a\n2a\nf\n");
        assert_eq!(err, "");
    }

    #[test]
    fn exit_ends_only_its_pipeline_stage_and_keeps_undo_frames() {
        let (res, out, err) = run_script("exit 3 | echo hi; echo after $?; (X=1 exit 4); echo sub $? \"[$X]\"");
        assert_eq!((res.exit, err.as_str()), (0, ""));
        assert_eq!(out, "hi\nafter 0\nsub 4 []\n");
        let (res, out, _) = run_script("X=1 exit 6; echo no");
        assert_eq!((res.exit, out.as_str()), (6, ""));
        assert!(res.env.get(b"X").is_none());
        let (res, out, err) = run_script("exit abc; echo no");
        assert_eq!((res.exit, out.as_str()), (2, ""));
        assert_eq!(err, "bash: exit: abc: numeric argument required\n");
    }

    #[test]
    fn exit_in_a_function_pipeline_stage_restores_the_caller_parameters() {
        let (res, out, err) = run_script(
            "set -- 1; f() { exit 2; }; f a b c | :; echo \"$# $1\"; f x y | f z; echo \"$# $1 $?\"",
        );
        assert_eq!((res.exit, err.as_str()), (0, ""));
        assert_eq!(out, "1 1\n1 1 2\n");
    }

    #[test]
    fn echo_dbrack_does_not_corrupt_following_rbrack_command() {
        let (res, out, err) = run_script("echo [[; ]]");
        assert_eq!(res.exit, 127);
        assert_eq!(out, "[[\n");
        assert_eq!(err, "bash: ]]: command not found\n");
    }
}

// The candidate parks PATH lookups on its own call. Reuse the same resolution
// cache and command services without pushing a legacy execution frame.
#[cfg(feature = "bc2")] #[derive(Clone, Copy)] pub(super) enum BcReady { Custom, Kernel(&'static CommandSpec) }
#[cfg(feature = "bc2")] pub(super) enum BcLook { Done(Option<Flow>), Prep(BcReady) }

#[cfg(feature = "bc2")]
impl Fiber {
    pub(super) fn bc_lookup(
        &mut self,
        name: &mut KBytes,
        args: &mut KVec<KBytes>,
        search: &mut PathSearch,
    ) -> Result<BcLook, Fail> {
        if let Some(cached) = self.vm.nested_cache.take() {
            search.resolve_cache = Some(cached);
        }
        if !search.prepared && bc2::is_wrapper(name) {
            self.peel_wrappers(name, args, &mut search.mode)?;
            search.prepared = true;
        }
        if search.mode.query != 0 {
            return self.query_command(args, search).map(BcLook::Done);
        }
        if search.mode.no_operand {
            self.last_exit = 0;
            return Ok(BcLook::Done(Some(Flow::Next)));
        }
        if search.mode.skip_functions && !name.is_empty() {
            self.bc_builtin_hit(name)?;
            if name.as_slice() == b"return" { self.bc_mark_return(args); }
        }
        if name.as_slice() == b"help" {
            let argv = core::mem::replace(args, KVec::new_in(&self.live));
            return self.invoke_kernel_cmd(&crate::cmd::cmd_help::BUILTIN, argv).map(|f| BcLook::Done(Some(f)));
        }
        if bc2::is_io_builtin(name) {
            let flow = self.bc_step(|f| f.run_builtin_io(name, args))?;
            if matches!(flow, Some(Flow::Exit))
                || (self.bc_in_nested() && name.as_slice() == b"exit" && matches!(flow, Some(Flow::Next)))
            {
                self.vm.exit_script = true;
                return Ok(BcLook::Done(Some(Flow::Exit)));
            }
            if flow.is_some() { return Ok(BcLook::Done(flow)); }
        }
        let target = if search.mode.builtin_only {
            if let Some(spec) = matches!(name.as_slice(), b"echo" | b"printf" | b"pwd").then(|| self.shell.command(name)).flatten() {
                Dispatch::Kernel(spec)
            } else {
                if builtins::lookup(name).is_none() {
                    self.diag(&[b"builtin: ", name, b": not a shell builtin"], 1)?;
                } else {
                    self.command_error(name, b"command not found", 127)?;
                }
                return Ok(BcLook::Done(Some(Flow::Next)));
            }
        } else {
            match self.nested_lookup(name, search)? {
                NLook::OutOfFuel => return Ok(BcLook::Done(None)),
                NLook::Suspend(path) => { let flow = self.emit_resolve(path)?; self.vm.nested_resolve = flow.is_some(); return Ok(BcLook::Done(flow)); }
                NLook::Missing => { #[cfg(feature = "test-commands")] if let Some(flow) = self.bc_try_test(name, args, search)? { return Ok(BcLook::Done(Some(flow))); } self.command_error(name, b"command not found", 127)?; return Ok(BcLook::Done(Some(Flow::Next))); }
                NLook::Failed => return Ok(BcLook::Done(Some(Flow::Next))),
                NLook::Run(Dispatch::Script) => return Ok(BcLook::Done(Some(Flow::Exit))),
                NLook::Run(command) => command,
            }
        };
        if matches!(&self.fds.std[0], super::fdtab::FdEntry::Input(f) | super::fdtab::FdEntry::ReadWrite(f) if !f.device) {
            match target {
                Dispatch::Custom if self.shell.granted(G_CUSTOM) => return Ok(BcLook::Prep(BcReady::Custom)),
                Dispatch::Kernel(spec) => return Ok(BcLook::Prep(BcReady::Kernel(spec))),
                _ => {}
            }
        }
        let argv = core::mem::replace(args, KVec::new_in(&self.live));
        self.invoke_resolved(false, target, name, argv, None).map(|f| BcLook::Done(Some(f)))
    }

    pub(super) fn bc_invoke_ready(&mut self, ready: BcReady, name: &[u8], args: KVec<KBytes>) -> Result<Flow, Fail> {
        self.invoke_resolved(false, match ready { BcReady::Custom => Dispatch::Custom, BcReady::Kernel(s) => Dispatch::Kernel(s) }, name, args, None)
    }
    pub(super) fn bc_clear_redir_io(&mut self) { (self.vm.host_read, self.vm.read_reply, self.vm.redirect_reply) = (None, None, None); }
    pub(super) fn bc_enter_subst(&mut self) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_SUBST_DEPTH];
        if self.vm.subst_depth >= cap { return Err(Fail::SubstDepth { proc: false, cap }); }
        self.vm.subst_depth += 1; Ok(())
    }
    pub(super) fn bc_leave_subst(&mut self) { self.vm.subst_depth = self.vm.subst_depth.saturating_sub(1); }
    pub(super) fn bc_save_stage_state(&mut self, subshell: bool) -> Result<ShellState, Fail> {
        let mut state = self.save_state()?;
        if subshell { state.saved_cursor = self.fds.group_cursor().map(|p| p.get()); }
        Ok(state)
    }

    pub(super) fn bc_is_builtin(name: &[u8]) -> bool { builtins::lookup(name).is_some() }

    pub(super) fn bc_is_ext_builtin(name: &[u8]) -> bool {
        builtins::lookup(name).is_some_and(|id| !builtins::is_pre(id, false) && !builtins::is_post(id, false))
    }

    pub(super) fn bc_builtin_hit(&mut self, name: &[u8]) -> Result<(), Fail> {
        if self.shell.coverage {
            if let Some(id) = builtins::lookup(name) {
                self.hit_coverage_id(builtins::cov_id(id))?;
            }
        }
        Ok(())
    }

    pub(super) fn bc_start_pipe(&mut self) -> Result<(), Fail> {
        self.vm.opt.errexit_safe = false;
        self.traps.clear_err_fired();
        Ok(self.vm.opt.pipe_starts.try_push(self.vm.opt.pipe_vals.len() as u32)?)
    }

    pub(super) fn bc_finish_pipe(&mut self, kind: u8) -> Result<(), Fail> {
        self.finish_pipeline_end(kind, false, false, false).map(|_| ())
    }

    pub(super) fn bc_setup_stage(&mut self, input: Option<KChunks>, next: bool, subst: bool) -> Result<(), Fail> {
        self.setup_stage_fds(input, next, false)?;
        if subst {
            if let super::fdtab::FdEntry::Pipeline(i) = self.fds.std[1] {
                self.fds.std[1] = super::fdtab::FdEntry::Pipe(i);
            }
        }
        Ok(())
    }

    pub(super) fn bc_record_stage(&mut self, exit: i32) -> Result<(), Fail> {
        self.record_stage_exit(exit, false)
    }
}

#[cfg(feature = "bc2")]
impl Fiber {
    pub(super) fn bc_arith_error(&mut self, msg: &[u8], cmd: bool) -> Result<(), Fail> { self.write_arith_error(msg, cmd) }
    pub(super) fn bc_strip_tabs(&self, text: &[u8]) -> Result<KBytes, Fail> { redir_ops::strip_leading_tabs(text, &self.live) }
    pub(super) fn bc_case_match(&mut self, subject: &[u8], pat: &[u8]) -> Result<bool, Fail> { self.match_glob_pattern(subject, pat, self.shopt.extglob) }

    // A binary condition by its index in the candidate's operator table.
    pub(super) fn bc_cond(&mut self, op: u32, l: &[u8], r: &[u8]) -> Result<Option<bool>, Fail> {
        use super::syntax::CondBinOp::*;
        let ops = [StrEq, StrNe, StrLt, StrGt, Eq, Ne, Lt, Le, Gt, Ge, RegexMatch];
        self.eval_cond_binary(*ops.get(op as usize).ok_or(Fail::Unsupported("invalid shell chunk"))?, l, r)
    }
}

// Declared last so that no shipped source line moves.
#[cfg(feature = "bc2")]
#[path = "bc2/redir.rs"]
pub(super) mod bc_redir;
#[cfg(feature = "bc2")]
#[path = "bc2/nested.rs"]
mod bc_nested;
#[cfg(feature = "bc2")]
pub(super) use compgen::CompgenCollect;

#[cfg(all(feature = "bc2", feature = "test-commands"))]
impl Fiber {
    fn bc_try_test(&mut self, name: &[u8], args: &[KBytes], search: &PathSearch) -> Result<Option<Flow>, Fail> {
        if search.mode.exec_replace || !name.starts_with(b"__") { return Ok(None); }
        let mut borrowed = KVec::new_in(&self.live);
        for arg in args.iter() { borrowed.try_push(arg.as_slice())?; }
        let Some(flow) = self.exec_test(name, &borrowed) else { return Ok(None); };
        if matches!(flow, Flow::Exit) {
            if !self.vm.early_exit { self.update_status()?; }
            self.vm.exit_script = true;
        }
        Ok(Some(flow))
    }
}
