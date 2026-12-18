use super::{CommandKind, CommandSpec};
#[cfg(test)]
use super::jq_core;
#[cfg(not(test))]
#[path = "jq_core/mod.rs"]
pub(crate) mod jq_core;
#[path = "jq_core/cli.rs"]
mod cli;
use cli::start;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "jq", kind: CommandKind::Standard,
    flags: &["-R", "-r", "-c", "-e", "-s", "-n", "-j", "-S", "--tab"], start,
}];
