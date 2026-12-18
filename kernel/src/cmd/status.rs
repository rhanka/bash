use super::{CmdPoll, CommandKind, CommandSpec};

// Bare names take the VM fast path. Registered paths ignore every argument, including --help.
pub const SPEC: &[CommandSpec] = &[
    CommandSpec {
        name: "false",
        kind: CommandKind::Standard,
        flags: &[],
        start: |_, _| Ok(CmdPoll::Done(1)),
    },
    CommandSpec {
        name: "true",
        kind: CommandKind::Standard,
        flags: &[],
        start: |_, _| Ok(CmdPoll::Done(0)),
    },
];
