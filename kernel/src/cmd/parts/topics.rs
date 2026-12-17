//! Ordered help-topic index (lot L6b-3 S6).
//!
//! Static byte-sorted `(topic, synopsis)` pairs for the 59 shell-builtin
//! help topics, exact lookup, ordered iteration and pattern selection
//! through the L8a glob matcher. B2 keys its full help bodies by topic
//! index into `TOPICS` and reuses each synopsis line here for `help -s`.
//! Selection is bounded by construction (one pass over the fixed table);
//! the compiled pattern is the only allocation and comes from the caller
//! budget, while matcher work units go through the caller charge closure.

use crate::glob::{CompiledGlob, GlobError, GlobOptions};
use crate::mem::Budget;

/// Every help topic in byte order, paired with its one-line synopsis
/// (`name: name [usage]`, the line `help -s` prints for the topic).
pub(crate) static TOPICS: &[(&str, &str)] = &[
    (".", ".: . filename [arguments]"),
    (":", ":: : [arguments]"),
    ("[", "[: [ arg... ]"),
    ("alias", "alias: alias [-p] [name[=value] ... ]"),
    ("bg", "bg: bg [job_spec ...]"),
    ("break", "break: break [n]"),
    ("builtin", "builtin: builtin [shell-builtin [arg ...]]"),
    ("caller", "caller: caller [expr]"),
    ("cd", "cd: cd [-L|-P] [dir]"),
    ("command", "command: command [-pVv] command [arg ...]"),
    ("compgen", "compgen: compgen [-abcdefgjksuv] [-o option] [-A action] [-G globpat] [-W wordlist]  [-F function] [-C command] [-X filterpat] [-P prefix] [-S suffix] [word]"),
    ("complete", "complete: complete [-abcdefgjksuv] [-pr] [-DEI] [-o option] [-A action] [-G globpat] [-W wordlist]  [-F function] [-C command] [-X filterpat] [-P prefix] [-S suffix] [name ...]"),
    ("continue", "continue: continue [n]"),
    ("declare", "declare: declare [-aAfFgilnrtux] [-p] [name[=value] ...]"),
    ("dirs", "dirs: dirs [-clpv] [+N] [-N]"),
    ("disown", "disown: disown [-h] [-ar] [jobspec ...]"),
    ("echo", "echo: echo [-neE] [arg ...]"),
    ("enable", "enable: enable [-a] [-dnps] [-f filename] [name ...]"),
    ("eval", "eval: eval [arg ...]"),
    ("exec", "exec: exec [-cl] [-a name] [command [arguments ...]] [redirection ...]"),
    ("exit", "exit: exit [n]"),
    ("export", "export: export [-fn] [name[=value] ...] or export -p"),
    ("false", "false: false"),
    ("fc", "fc: fc [-e ename] [-lnr] [first] [last] or fc -s [pat=rep] [command]"),
    ("fg", "fg: fg [job_spec]"),
    ("getopts", "getopts: getopts optstring name [arg]"),
    ("hash", "hash: hash [-lr] [-p pathname] [-dt] [name ...]"),
    ("help", "help: help [-s] [pattern ...]"),
    ("history", "history: history [-c] [-d offset] [n] or history -anrw [filename] or history -ps arg [arg...]"),
    ("jobs", "jobs: jobs [-lnprs] [jobspec ...] or jobs -x command [args]"),
    ("kill", "kill: kill [-s sigspec | -n signum | -sigspec] pid | jobspec ... or kill -l [sigspec]"),
    ("let", "let: let arg [arg ...]"),
    ("local", "local: local [option] name[=value] ..."),
    ("logout", "logout: logout [n]"),
    ("mapfile", "mapfile: mapfile [-d delim] [-n count] [-O origin] [-s count] [-t] [-u fd] [-C callback] [-c quantum] [array]"),
    ("popd", "popd: popd [-n] [+N | -N]"),
    ("printf", "printf: printf [-v var] format [arguments]"),
    ("pushd", "pushd: pushd [-n] [+N | -N | dir]"),
    ("pwd", "pwd: pwd [-LP]"),
    ("read", "read: read [-ers] [-a array] [-d delim] [-i text] [-n nchars] [-N nchars] [-p prompt] [-t timeout] [-u fd] [name ...]"),
    ("readarray", "readarray: readarray [-d delim] [-n count] [-O origin] [-s count] [-t] [-u fd] [-C callback] [-c quantum] [array]"),
    ("readonly", "readonly: readonly [-aAf] [name[=value] ...] or readonly -p"),
    ("return", "return: return [n]"),
    ("set", "set: set [-abefhkmnptuvxBCHP] [-o option-name] [--] [arg ...]"),
    ("shift", "shift: shift [n]"),
    ("shopt", "shopt: shopt [-pqsu] [-o] [optname ...]"),
    ("source", "source: source filename [arguments]"),
    ("suspend", "suspend: suspend [-f]"),
    ("test", "test: test [expr]"),
    ("times", "times: times"),
    ("trap", "trap: trap [-lp] [[arg] signal_spec ...]"),
    ("true", "true: true"),
    ("type", "type: type [-afptP] name [name ...]"),
    ("typeset", "typeset: typeset [-aAfFgilnrtux] [-p] name[=value] ..."),
    ("ulimit", "ulimit: ulimit [-SHabcdefiklmnpqrstuvxPT] [limit]"),
    ("umask", "umask: umask [-p] [-S] [mode]"),
    ("unalias", "unalias: unalias [-a] name [name ...]"),
    ("unset", "unset: unset [-f] [-v] [-n] [name ...]"),
    ("wait", "wait: wait [-fn] [id ...]"),
];

/// Exact topic position by name bytes, for keying per-topic data by index.
/// Binary search over the sorted table; a plain prefix is not a hit.
pub(crate) fn index_of(name: &[u8]) -> Option<usize> {
    match TOPICS.binary_search_by(|(topic, _)| topic.as_bytes().cmp(name)) {
        Ok(index) => Some(index),
        Err(_) => None,
    }
}

/// Exact topic lookup: the synopsis line for `name`, or `None` when no
/// topic carries that name.
pub(crate) fn lookup(name: &[u8]) -> Option<&'static str> {
    match index_of(name) {
        Some(index) => TOPICS.get(index).map(|(_, synopsis)| *synopsis),
        None => None,
    }
}

/// Visits every `(topic, synopsis)` pair in byte order until the visitor
/// returns `false` or the table ends.
pub(crate) fn for_each<F: FnMut(&str, &str) -> bool>(mut visit: F) {
    for &(topic, synopsis) in TOPICS {
        if !visit(topic, synopsis) {
            break;
        }
    }
}

/// A pattern with no glob metacharacters (and no extglob opener) selects
/// at most the one topic of that exact name.
fn is_literal(pattern: &[u8]) -> bool {
    !pattern
        .iter()
        .any(|b| matches!(b, b'*' | b'?' | b'[' | b'\\' | b'('))
}

/// Emits each topic matching `pattern`, in byte order, and returns how
/// many matched. A literal pattern takes the binary-search path; any
/// other pattern compiles once through L8a and tests each topic name,
/// propagating matcher fuel and budget failures to the caller.
pub(crate) fn select<F: FnMut(&str, &str)>(
    pattern: &[u8],
    opts: GlobOptions,
    budget: &Budget,
    charge: &mut dyn FnMut(u64) -> Result<(), ()>,
    mut emit: F,
) -> Result<usize, GlobError> {
    if is_literal(pattern) {
        return Ok(match index_of(pattern) {
            Some(index) => match TOPICS.get(index) {
                Some(&(topic, synopsis)) => {
                    emit(topic, synopsis);
                    1
                }
                None => 0,
            },
            None => 0,
        });
    }
    let glob = CompiledGlob::compile(pattern, opts, budget)?;
    let mut matched = 0usize;
    for &(topic, synopsis) in TOPICS {
        if glob.is_match(topic.as_bytes(), budget, charge)? {
            emit(topic, synopsis);
            matched += 1;
        }
    }
    Ok(matched)
}
