use super::{CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec};

// The fiber already records unalias -a. History -c keeps V45.
pub const SPEC: &[CommandSpec] = &[
    CommandSpec { name: "alias", kind: CommandKind::Standard, flags: &[], start: alias },
    CommandSpec { name: "history", kind: CommandKind::Standard, flags: &[], start: history },
    CommandSpec { name: "unalias", kind: CommandKind::Standard, flags: &[], start: unalias },
];

pub(crate) enum Action {
    Alias,
    History,
    Unalias,
}

impl Action {
    pub(crate) fn help(&self) -> &'static [u8] {
        match self {
            Self::Alias => b"alias - define or display aliases\n\nUsage: alias [name[=value] ...]\n\nOptions:\n      --help display this help and exit\n",
            Self::History => b"history - display command history\n\nUsage: history [n]\n\nOptions:\n  -c      clear the history list\n      --help display this help and exit\n",
            Self::Unalias => b"unalias - remove alias definitions\n\nUsage: unalias name [name ...]\n\nOptions:\n  -a      remove all aliases\n      --help display this help and exit\n",
        }
    }
}

fn alias(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.fiber.run_stateful(Action::Alias, &args).map(CmdPoll::Done)
}

fn history(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.fiber.run_stateful(Action::History, &args).map(CmdPoll::Done)
}

fn unalias(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.fiber.run_stateful(Action::Unalias, &args).map(CmdPoll::Done)
}
