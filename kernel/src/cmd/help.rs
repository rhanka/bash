// L6b-3 S2. The executable stub delegates to a command. The shell builtin
// has a separate POST dispatch even when the stub is filtered out.
use core::mem::ManuallyDrop;
use super::{finish_frame, parts::topics::TOPICS, support, CmdCtx, CmdFrame, CmdPoll, CommandKind,
    CommandSpec, Fail, KBytes, KChunks, KVec, NestedStdin, Outcome, BYTE_CHUNK};
use crate::glob::{CompiledGlob, GlobError};

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "help", kind: CommandKind::Standard, flags: &[], start,
}];

const USAGE: &str = "help - display available commands\n\nUsage: help [command]\n\nOptions:\n  -h, --help    Show this help message\n\nIf a command name is provided, shows help for that command.\nOtherwise, lists all available commands.\n";

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    launch(ctx, args, true)
}

// Descriptions in B6 TOPICS order, without the shared synopsis lines.
const SOURCE: &[u8] = b"Execute commands from a file in the current shell.\n    Read and execute commands from FILENAME in the current shell.\n    The entries in $PATH are used to find the directory containing FILENAME.\n    Exit Status:\n    Returns the status of the last command executed in FILENAME.\n";
const BODIES: [&[u8]; 59] = [
    SOURCE, // .
    b"Null command.\n    No effect; the command does nothing.\n    Exit Status:\n    Always succeeds.\n", // :
    b"Evaluate conditional expression.\n    This is a synonym for the \"test\" builtin, but the last argument must\n    be a literal `]', to match the opening `['.\n", // [
    b"Define or display aliases.\n    Without arguments, `alias' prints the list of aliases in the reusable\n    form `alias NAME=VALUE' on standard output.\n    Exit Status:\n    alias returns true unless a NAME is supplied for which no alias has been\n    defined.\n", // alias
    b"Move jobs to the background.\n    Place the jobs identified by each JOB_SPEC in the background, as if they\n    had been started with `&'.\n", // bg
    b"Exit for, while, or until loops.\n    Exit a FOR, WHILE or UNTIL loop.  If N is specified, break N enclosing\n    loops.\n    Exit Status:\n    The exit status is 0 unless N is not greater than or equal to 1.\n", // break
    b"Execute shell builtins.\n    Execute SHELL-BUILTIN with arguments ARGs without performing command\n    lookup.  This is useful when you wish to reimplement a shell builtin\n    as a shell function, but need to execute the builtin within the function.\n    Exit Status:\n    Returns the exit status of SHELL-BUILTIN, or false if SHELL-BUILTIN is\n    not a shell builtin.\n", // builtin
    b"Return the context of the current subroutine call.\n    Without EXPR, returns \"$line $filename\".  With EXPR, returns\n    \"$line $subroutine $filename\"; this extra information can be used to\n    provide a stack trace.\n    Exit Status:\n    Returns 0 unless the shell is not executing a subroutine call or\n    EXPR is invalid.\n", // caller
    b"Change the shell working directory.\n    Change the current directory to DIR.  The default DIR is the value of the\n    HOME shell variable.\n\n    The variable CDPATH defines the search path for the directory containing\n    DIR.  Alternative directory names in CDPATH are separated by a colon (:).\n    A null directory name is the same as the current directory.  If DIR begins\n    with a slash (/), then CDPATH is not used.\n\n    If the directory is not found, and the shell option `cdable_vars' is set,\n    the word is assumed to be a variable name.  If that variable has a value,\n    its value is used for DIR.\n\n    Options:\n      -L\tforce symbolic links to be followed\n      -P\tuse the physical directory structure without following symbolic\n    \tlinks\n\n    The default is to follow symbolic links, as if `-L' were specified.\n\n    Exit Status:\n    Returns 0 if the directory is changed; non-zero otherwise.\n", // cd
    b"Execute a simple command or display information about commands.\n    Runs COMMAND with ARGS suppressing shell function lookup, or display\n    information about the specified COMMANDs.\n\n    Options:\n      -p\tuse a default value for PATH that is guaranteed to find all of\n    \tthe standard utilities\n      -v\tprint a description of COMMAND similar to the `type' builtin\n      -V\tprint a more verbose description of each COMMAND\n\n    Exit Status:\n    Returns exit status of COMMAND, or failure if COMMAND is not found.\n", // command
    b"Display possible completions depending on the options.\n    Intended to be used from within a shell function generating possible\n    completions.  If the optional WORD argument is supplied, matches against\n    WORD are generated.\n    Exit Status:\n    Returns success unless an invalid option is supplied or an error occurs.\n", // compgen
    b"Specify how arguments are to be completed.\n    For each NAME, specify how arguments are to be completed.\n    Exit Status:\n    Returns success unless an invalid option is supplied or an error occurs.\n", // complete
    b"Resume for, while, or until loops.\n    Resumes the next iteration of the enclosing FOR, WHILE or UNTIL loop.\n    If N is specified, resumes the Nth enclosing loop.\n    Exit Status:\n    The exit status is 0 unless N is not greater than or equal to 1.\n", // continue
    b"Set variable values and attributes.\n    Declare variables and give them attributes.  If no NAMEs are given,\n    display the attributes and values of all variables.\n\n    Options:\n      -a\tto make NAMEs indexed arrays (if supported)\n      -A\tto make NAMEs associative arrays (if supported)\n      -i\tto make NAMEs have the `integer' attribute\n      -l\tto convert the value of each NAME to lower case on assignment\n      -n\tmake NAME a reference to the variable named by its value\n      -r\tto make NAMEs readonly\n      -t\tto make NAMEs have the `trace' attribute\n      -u\tto convert the value of each NAME to upper case on assignment\n      -x\tto make NAMEs export\n\n    Exit Status:\n    Returns success unless an invalid option is supplied or a variable\n    assignment error occurs.\n", // declare
    b"Display directory stack.\n    Display the list of currently remembered directories.  Directories\n    find their way onto the list with the `pushd' command; you can get\n    back up through the list with the `popd' command.\n    Exit Status:\n    Returns success unless an invalid option is supplied or an error occurs.\n", // dirs
    b"Remove jobs from current shell.\n    Without any JOBSPECs, remove the current job.\n", // disown
    b"Write arguments to the standard output.\n    Display the ARGs, separated by a single space character and followed by a\n    newline, on the standard output.\n\n    Options:\n      -n\tdo not append a newline\n      -e\tenable interpretation of the following backslash escapes\n      -E\texplicitly suppress interpretation of backslash escapes\n\n    Exit Status:\n    Returns success unless a write error occurs.\n", // echo
    b"Enable and disable shell builtins.\n    Enables and disables builtin shell commands.\n    Exit Status:\n    Returns success unless NAME is not a shell builtin or an error occurs.\n", // enable
    b"Execute arguments as a shell command.\n    Combine ARGs into a single string, use the result as input to the shell,\n    and execute the resulting commands.\n    Exit Status:\n    Returns exit status of command or success if command is null.\n", // eval
    b"Replace the shell with the given command.\n    Execute COMMAND, replacing this shell with the specified program.\n    ARGUMENTS become the arguments to COMMAND.  If COMMAND is not specified,\n    any redirections take effect in the current shell.\n    Exit Status:\n    Returns success unless COMMAND is not found or a redirection error occurs.\n", // exec
    b"Exit the shell.\n    Exits the shell with a status of N.  If N is omitted, the exit status\n    is that of the last command executed.\n", // exit
    b"Set export attribute for shell variables.\n    Marks each NAME for automatic export to the environment of subsequently\n    executed commands.  If VALUE is supplied, assign VALUE before exporting.\n\n    Options:\n      -f\trefer to shell functions\n      -n\tremove the export property from each NAME\n      -p\tdisplay a list of all exported variables and functions\n\n    Exit Status:\n    Returns success unless an invalid option is given or NAME is invalid.\n", // export
    b"Return an unsuccessful result.\n    Exit Status:\n    Always fails.\n", // false
    b"Display or execute commands from the history list.\n    Exit Status:\n    Returns success or status of executed command.\n", // fc
    b"Move job to the foreground.\n    Place the job identified by JOB_SPEC in the foreground, making it the\n    current job.\n", // fg
    b"Parse option arguments.\n    Getopts is used by shell procedures to parse positional parameters\n    as options.\n\n    OPTSTRING contains the option letters to be recognized; if a letter\n    is followed by a colon, the option is expected to have an argument,\n    which should be separated from it by white space.\n    Exit Status:\n    Returns success if an option is found; fails if the end of options is\n    encountered or an error occurs.\n", // getopts
    b"Remember or display program locations.\n    Determine and remember the full pathname of each command NAME.\n    Exit Status:\n    Returns success unless NAME is not found or an invalid option is given.\n", // hash
    b"Display information about builtin commands.\n    Displays brief summaries of builtin commands.  If PATTERN is\n    specified, gives detailed help on all commands matching PATTERN,\n    otherwise the list of help topics is printed.\n\n    Options:\n      -s\toutput only a short usage synopsis for each topic matching\n    \tPATTERN\n\n    Exit Status:\n    Returns success unless PATTERN is not found.\n", // help
    b"Display or manipulate the history list.\n    Display the history list with line numbers, prefixing each modified\n    entry with a `*'.\n    Exit Status:\n    Returns success unless an invalid option is given or an error occurs.\n", // history
    b"Display status of jobs.\n    Lists the active jobs.\n    Exit Status:\n    Returns success unless an invalid option is given or an error occurs.\n", // jobs
    b"Send a signal to a job.\n    Send the processes identified by PID or JOBSPEC the signal named by\n    SIGSPEC or SIGNUM.\n    Exit Status:\n    Returns success unless an invalid option is given or an error occurs.\n", // kill
    b"Evaluate arithmetic expressions.\n    Evaluate each ARG as an arithmetic expression.  Evaluation is done in\n    fixed-width integers with no check for overflow, though division by 0\n    is trapped and flagged as an error.\n    Exit Status:\n    If the last ARG evaluates to 0, let returns 1; 0 is returned otherwise.\n", // let
    b"Define local variables.\n    Create a local variable called NAME, and give it VALUE.  OPTION can\n    be any option accepted by `declare'.\n\n    Local can only be used within a function; it makes the variable NAME\n    have a visible scope restricted to that function and its children.\n    Exit Status:\n    Returns success unless an invalid option is supplied, a variable\n    assignment error occurs, or the shell is not executing a function.\n", // local
    b"Exit a login shell.\n    Exits a login shell with exit status N.  Returns an error if not executed\n    in a login shell.\n", // logout
    b"Read lines from the standard input into an indexed array variable.\n    Read lines from the standard input into the indexed array variable ARRAY,\n    or from file descriptor FD if the -u option is supplied.\n\n    Options:\n      -d delim\tUse DELIM to terminate lines, instead of newline\n      -n count\tCopy at most COUNT lines\n      -O origin\tBegin assigning to ARRAY at index ORIGIN\n      -s count\tDiscard the first COUNT lines read\n      -t\tRemove a trailing DELIM from each line read (default newline)\n      -u fd\tRead lines from file descriptor FD instead of standard input\n\n    Exit Status:\n    Returns success unless an invalid option is given or ARRAY is readonly.\n", // mapfile
    b"Remove directories from stack.\n    Removes entries from the directory stack.\n    Exit Status:\n    Returns success unless an invalid argument is supplied or the directory\n    change fails.\n", // popd
    b"Formats and prints ARGUMENTS under control of the FORMAT.\n\n    Options:\n      -v var\tassign the output to shell variable VAR rather than\n    \t\tdisplay it on the standard output\n\n    FORMAT is a character string which contains three types of objects: plain\n    characters, which are simply copied to standard output; character escape\n    sequences, which are converted and copied to the standard output; and\n    format specifications, each of which causes printing of the next successive\n    argument.\n    Exit Status:\n    Returns success unless an invalid option is given or a write or assignment\n    error occurs.\n", // printf
    b"Add directories to stack.\n    Adds a directory to the top of the directory stack, or rotates\n    the stack, making the new top of the stack the current working\n    directory.\n    Exit Status:\n    Returns success unless an invalid argument is supplied or the directory\n    change fails.\n", // pushd
    b"Print the name of the current working directory.\n\n    Options:\n      -L\tprint the value of $PWD if it names the current working\n    \tdirectory\n      -P\tprint the physical directory, without any symbolic links\n\n    By default, `pwd' behaves as if `-L' were specified.\n    Exit Status:\n    Returns 0 unless an invalid option is given or the current directory\n    cannot be read.\n", // pwd
    b"Read a line from the standard input and split it into fields.\n    Reads a single line from the standard input, or from file descriptor FD\n    if the -u option is supplied.  The line is split into fields as with word\n    splitting, and the first word is assigned to the first NAME, the second\n    word to the second NAME, and so on, with any leftover words assigned to\n    the last NAME.\n    Exit Status:\n    The return code is zero, unless end-of-file is encountered, read times out,\n    or an invalid file descriptor is supplied as the argument to -u.\n", // read
    b"Read lines from a file into an array variable.\n    A synonym for `mapfile'.\n", // readarray
    b"Mark shell variables as unchangeable.\n    Mark each NAME as read-only; the values of these NAMEs may not be\n    changed by subsequent assignment.\n    Exit Status:\n    Returns success unless an invalid option is given or NAME is invalid.\n", // readonly
    b"Return from a shell function.\n    Causes a function or sourced script to exit with the return value\n    specified by N.  If N is omitted, the return status is that of the\n    last command executed within the function or script.\n    Exit Status:\n    Returns N, or failure if the shell is not executing a function or script.\n", // return
    b"Set or unset values of shell options and positional parameters.\n    Change the value of shell attributes and positional parameters, or\n    display the names and values of shell variables.\n\n    Options:\n      -e  Exit immediately if a command exits with a non-zero status.\n      -u  Treat unset variables as an error when substituting.\n      -x  Print commands and their arguments as they are executed.\n      -o option-name\n          Set the variable corresponding to option-name\n\n    Exit Status:\n    Returns success unless an invalid option is given.\n", // set
    b"Shift positional parameters.\n    Rename the positional parameters $N+1,$N+2 ... to $1,$2 ...  If N is\n    not given, it is assumed to be 1.\n    Exit Status:\n    Returns success unless N is negative or greater than $#.\n", // shift
    b"Set and unset shell options.\n    Change the setting of each shell option OPTNAME.  Without any option\n    arguments, list each supplied OPTNAME, or all shell options if no\n    OPTNAMEs are given, with an indication of whether or not each is set.\n\n    Options:\n      -o\trestrict OPTNAMEs to those defined for use with `set -o'\n      -p\tprint each shell option with an indication of its status\n      -q\tsuppress output\n      -s\tenable (set) each OPTNAME\n      -u\tdisable (unset) each OPTNAME\n\n    Exit Status:\n    Returns success if OPTNAME is enabled; fails if an invalid option is\n    given or OPTNAME is disabled.\n", // shopt
    SOURCE, // source
    b"Suspend shell execution.\n    Suspend the execution of this shell until it receives a SIGCONT signal.\n", // suspend
    b"Evaluate conditional expression.\n    Exits with a status of 0 (true) or 1 (false) depending on\n    the evaluation of EXPR.  Expressions may be unary or binary.\n    Exit Status:\n    Returns success if EXPR evaluates to true; fails if EXPR evaluates to\n    false or an invalid argument is given.\n", // test
    b"Display process times.\n    Prints the accumulated user and system times for the shell and all of its\n    child processes.\n    Exit Status:\n    Always succeeds.\n", // times
    b"Trap signals and other events.\n    Defines and activates handlers to be run when the shell receives signals\n    or other conditions.\n    Exit Status:\n    Returns success unless a SIGSPEC is invalid or an invalid option is given.\n", // trap
    b"Return a successful result.\n    Exit Status:\n    Always succeeds.\n", // true
    b"Display information about command type.\n    For each NAME, indicate how it would be interpreted if used as a\n    command name.\n\n    Options:\n      -a\tdisplay all locations containing an executable named NAME\n      -f\tsuppress shell function lookup\n      -P\tforce a PATH search for each NAME, even if it is an alias,\n    \tbuiltin, or function, and returns the name of the disk file\n    \tthat would be executed\n      -p\treturns either the name of the disk file that would be executed,\n    \tor nothing if `type -t NAME' would not return `file'\n      -t\toutput a single word which is one of `alias', `keyword',\n    \t`function', `builtin', `file' or `', if NAME is an alias,\n    \tshell reserved word, shell function, shell builtin, disk file,\n    \tor not found, respectively\n\n    Exit Status:\n    Returns success if all of the NAMEs are found; fails if any are not found.\n", // type
    b"Set variable values and attributes.\n    A synonym for `declare'.\n", // typeset
    b"Modify shell resource limits.\n    Provides control over the resources available to the shell and processes\n    it creates, on systems that allow such control.\n    Exit Status:\n    Returns success unless an invalid option is supplied or an error occurs.\n", // ulimit
    b"Display or set file mode mask.\n    Sets the user file-creation mask to MODE.  If MODE is omitted, prints\n    the current value of the mask.\n    Exit Status:\n    Returns success unless MODE is invalid or an invalid option is given.\n", // umask
    b"Remove each NAME from the list of defined aliases.\n    Exit Status:\n    Returns success unless a NAME is not an existing alias.\n", // unalias
    b"Unset values and attributes of shell variables and functions.\n    For each NAME, remove the corresponding variable or function.\n\n    Options:\n      -f\ttreat each NAME as a shell function\n      -v\ttreat each NAME as a shell variable\n      -n\ttreat each NAME as a name reference and unset the variable itself\n    \trather than the variable it references\n\n    Without options, unset first tries to unset a variable, and if that fails,\n    tries to unset a function.\n    Exit Status:\n    Returns success unless an invalid option is given or a NAME is read-only.\n", // unset
    b"Wait for job completion and return exit status.\n    Waits for each process identified by an ID, which may be a process ID or a\n    job specification, and reports its termination status.\n    Exit Status:\n    Returns the status of the last ID; fails if ID is invalid or an invalid\n    option is given.\n", // wait
];

// Join B6's syntax lines to their descriptions at compile time. A row
// needs only an offset and the lengths of its name and first line.
// The source slices and their pointer tables stay out of the core.
const COUNT: usize = TOPICS.len();
const TOTAL: usize = {
    let (mut i, mut len) = (0, 0);
    while i < COUNT {
        len += TOPICS[i].1.len() + 1 + BODIES[i].len();
        i += 1;
    }
    len
};
struct Pages {
    index: [(u16, u8, u8); COUNT + 1],
    text: [u8; TOTAL],
}
static PAGES: Pages = {
    let mut pages = Pages { index: [(0, 0, 0); COUNT + 1], text: [0; TOTAL] };
    let (mut i, mut pos) = (0, 0);
    while i < COUNT {
        let (name, syntax) = TOPICS[i];
        pages.index[i] = (pos as u16, name.len() as u8, (syntax.len() + 1) as u8);
        let line = syntax.as_bytes();
        pages.text.split_at_mut(pos).1.split_at_mut(line.len()).0.copy_from_slice(line);
        pos += line.len();
        pages.text[pos] = b'\n';
        pos += 1;
        let body = BODIES[i];
        pages.text.split_at_mut(pos).1.split_at_mut(body.len()).0.copy_from_slice(body);
        pos += body.len();
        i += 1;
    }
    pages.index[COUNT].0 = pos as u16;
    pages
};

fn name(i: usize) -> Option<&'static [u8]> {
    let &(at, len, _) = PAGES.index.get(i)?;
    if len == 0 { return None; }
    PAGES.text.get(at as usize..at as usize + len as usize)
}

// The unfiltered executable documents the reference command set, including
// v1 omissions. A restricted shell lists only its enabled entries.
fn listing(ctx: &CmdCtx<'_>, out: &mut KChunks) -> Result<(), Fail> {
    const GROUPS: &[(&[u8], &[u8])] = &[
        (b"File operations", b"ls cat head tail wc touch mkdir mktemp rm cp mv ln chmod stat readlink"),
        (b"Text processing", b"grep sed awk sort uniq cut tr tee diff"),
        (b"Search", b"find"),
        (b"Navigation & paths", b"pwd basename dirname tree du"),
        (b"Environment & shell", b"echo printf env printenv alias unalias history clear true false yes bash sh"),
        (b"Data processing", b"xargs jq base64 date"),
        (b"Network", b"html-to-markdown"),
        (b"Other", b"column comm egrep expand expr fgrep file fold gunzip gzip help hostname join md5sum nl od paste rev rg rmdir seq sha1sum sha256sum sleep split sqlite3 strings tac tar time timeout unexpand which whoami xan yq zcat"),
    ];
    let shell = &ctx.fiber.shell;
    let all = shell.commands.len() == super::ALL_COMMANDS.len();
    out.try_append(b"Available commands:")?;
    for &(title, names) in GROUPS {
        let mut first = true;
        for name in names.split(|&b| b == b' ') {
            if !all && shell.command(name).is_none() { continue; }
            if first {
                out.try_append(b"\n\n  ")?;
                out.try_append(title)?;
                out.try_append(b":\n    ")?;
                first = false;
            } else {
                out.try_append(b", ")?;
            }
            out.try_append(name)?;
        }
    }
    out.try_append(b"\n\nUse '<command> --help' for details on a specific command.\n")?;
    Ok(())
}

fn overview(out: &mut KChunks) -> Result<(), Fail> {
    out.try_append(b"just-bash shell builtins\nThese shell commands are defined internally. Type `help' to see this list.\nType `help name' to find out more about the function `name'.\n\n")?;
    let rows = COUNT.div_ceil(2);
    for i in 0..rows {
        let left = name(i).unwrap_or_default();
        out.try_append(left)?;
        if let Some(right) = name(i + rows) {
            out.try_append(b"                                    ".get(left.len()..).unwrap_or_default())?;
            out.try_append(right)?;
        }
        out.try_append(b"\n")?;
    }
    Ok(())
}

fn select(ctx: &CmdCtx<'_>, pat: &[u8], short: bool, out: &mut KChunks) -> Result<(), Fail> {
    ctx.fiber.charge_work(COUNT as u64)?;
    // Only * and ? are special here. No topic contains a closing bracket
    // or backslash, so a character class cannot be a match.
    if pat.contains(&b']') || pat.contains(&b'\\') { return Ok(()); }
    let budget = ctx.live_budget();
    let glob = match CompiledGlob::compile(pat, Default::default(), budget) {
        Ok(g) => g,
        Err(GlobError::Mem(e)) => return Err(e.into()),
        Err(_) => return Ok(()),
    };
    for (i, &(start, _, line)) in PAGES.index.iter().take(COUNT).enumerate() {
        let Some(topic) = name(i) else { continue };
        match glob.is_match(topic, budget, &mut |n| ctx.fiber.charge_work(n).map_err(|_| ())) {
            Ok(true) => {
                let Some(&(end, ..)) = PAGES.index.get(i + 1) else { break };
                let end = if short { start + line as u16 } else { end };
                if let Some(page) = PAGES.text.get(start as usize..end as usize) { out.try_append(page)?; }
            }
            Err(GlobError::Mem(e)) => return Err(e.into()),
            Err(GlobError::FuelExhausted) => return Err(Fail::Work),
            _ => {}
        }
    }
    Ok(())
}

fn diagnostic(word: &[u8]) -> [&[u8]; 7] {
    [b"bash: help: no help topics match `", word, b"'.  Try `help help' or `man -k ",
     word, b"' or `info ", word, b"'.\n"]
}

pub(crate) static BUILTIN: CommandSpec = CommandSpec {
    name: "help", kind: CommandKind::Standard, flags: &[], start: builtin,
};

fn builtin(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    launch(ctx, args, false)
}

fn launch(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, path: bool) -> Result<CmdPoll, Fail> {
    finish_frame(ctx, ManuallyDrop::new(Help {
        args, path, out: KChunks::new_in(ctx.live_budget()), short: false, options: true,
        scanned: 0, operands: 0, at: 0, offset: 0, pattern: [0; 24], used: 0,
        missed: 0, err_len: 0, written: 0, err_at: 0, part: 0,
    }))
}

struct Help {
    args: KVec<KBytes>, path: bool, out: KChunks, short: bool, options: bool,
    scanned: usize, operands: usize, at: usize, offset: usize, pattern: [u8; 24], used: usize,
    missed: usize, err_len: u64, written: u64, err_at: usize, part: usize,
}

impl CmdFrame for ManuallyDrop<Help> {
    fn release(&mut self) { self.args.release(); self.out.release(); }

    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = match outcome {
            Some(Outcome::CommandExit(code)) => Ok(CmdPoll::Done(code)),
            _ if self.path && !self.args.is_empty() => self.delegate(ctx),
            _ => self.run(ctx),
        };
        // A parked request needs only its return status, including on cancellation.
        if !matches!(result, Ok(CmdPoll::Yield)) { self.release(); }
        result
    }
}

impl Help {
    // The executable forwards only the first word and --help. Check the
    // discarded arguments for usage flags in bounded, resumable steps.
    fn delegate(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        while let Some(arg) = self.args.last() {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            if matches!(arg.as_slice(), b"-h" | b"--help") { self.short = true; }
            if self.args.len() == 1 { break; }
            self.args.pop();
        }
        if self.short {
            ctx.charge_work(1)?;
            if !ctx.fiber.out_len_ok(USAGE.len() as u64) { return Err(Fail::Output); }
            ctx.stdout(USAGE.as_bytes())?;
            return Ok(CmdPoll::Done(0));
        }
        self.args.try_push(super::bytes_in(b"--help", ctx.live_budget())?)?;
        let argv = core::mem::replace(&mut self.args, KVec::new_in(ctx.live_budget()));
        Ok(CmdPoll::Request { argv, stdin: NestedStdin::Forward })
    }

    fn run(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        // Options can follow operands. Keep the operands in their original order.
        while let Some(arg) = self.args.get(self.scanned) {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            if self.options && arg.len() > 1 && arg.first() == Some(&b'-') {
                if arg.as_slice() == b"--" {
                    self.options = false;
                } else {
                    self.short = true;
                    while let Some(&flag) = arg.get(1 + self.offset) {
                        if flag != b's' {
                            let tail = arg.get(1 + self.offset..).unwrap_or_default();
                            let head = tail.get(..4).unwrap_or(tail);
                            let ch = head.get(..support::utf8::next_char_len(head)).unwrap_or_default();
                            support::write_stderr_parts(ctx, &[b"bash: help: -", ch, b": invalid option\n"])?;
                            return Ok(CmdPoll::Done(2));
                        }
                        self.offset += 1;
                        if self.offset % BYTE_CHUNK == 0 {
                            ctx.charge_work(1)?;
                            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                        }
                    }
                    self.offset = 0;
                }
            } else {
                self.keep(self.operands, self.scanned);
                self.operands += 1;
            }
            self.scanned += 1;
        }
        if self.operands == 0 && self.out.is_empty() {
            if self.path { listing(ctx, &mut self.out)?; } else { overview(&mut self.out)?; }
            self.check(ctx)?;
            ctx.charge_work(self.out.len().div_ceil(BYTE_CHUNK as u64))?;
        }
        while self.at < self.operands {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            let Some(word) = self.args.get(self.at) else { break };
            // Collapse adjacent stars. With the longest topic only nine bytes,
            // a pattern wider than this fixed buffer cannot match any topic.
            while let Some(&b) = word.get(self.offset) {
                self.offset += 1;
                if b != b'*' || self.pattern.get(..self.used).and_then(|p| p.last()) != Some(&b'*') {
                    let slot = self.pattern.get_mut(self.used);
                    self.used += 1;
                    let Some(slot) = slot else { break };
                    *slot = b;
                }
                if self.offset % BYTE_CHUNK == 0 {
                    ctx.charge_work(1)?;
                    if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                }
            }
            let before = self.out.len();
            if let Some(pat) = self.pattern.get(..self.used) {
                select(ctx, pat, self.short, &mut self.out)?;
            }
            let mut bytes = self.out.len() - before;
            if bytes == 0 {
                bytes = diagnostic(word).iter().map(|s| s.len() as u64).sum();
                self.err_len = self.err_len.checked_add(bytes).ok_or(Fail::Output)?;
                self.keep(self.missed, self.at);
                self.missed += 1;
            }
            ctx.charge_work(bytes.div_ceil(BYTE_CHUNK as u64))?;
            self.offset = 0;
            self.used = 0;
            self.at += 1;
            self.check(ctx)?;
        }
        if let CmdPoll::Yield = support::flush_chunks(ctx, &self.out, &mut self.written)? {
            return Ok(CmdPoll::Yield);
        }
        while self.err_at < self.missed {
            let Some(word) = self.args.get(self.err_at) else { break };
            while let Some(&part) = diagnostic(word).get(self.part) {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                let end = part.len().min(self.offset + BYTE_CHUNK);
                if let Some(chunk) = part.get(self.offset..end) { ctx.stderr(chunk)?; }
                if end < part.len() { self.offset = end; continue; }
                self.offset = 0;
                self.part += 1;
            }
            self.part = 0;
            self.err_at += 1;
        }
        Ok(CmdPoll::Done(i32::from(self.missed != 0)))
    }

    fn check(&self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        if !ctx.fiber.out_len_ok(self.out.len().saturating_add(self.err_len)) { return Err(Fail::Output); }
        Ok(())
    }

    fn keep(&mut self, dst: usize, src: usize) {
        if let Some([first, .., last]) = self.args.get_mut(dst..=src) { core::mem::swap(first, last); }
    }
}
