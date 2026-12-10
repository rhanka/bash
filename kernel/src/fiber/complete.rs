//! `complete` and `compopt` builtins (L6b-1 S6, spec section 5.7): the
//! completion-spec registry only stores specs; nothing here ever runs one.
use super::*;
use crate::mem::{Budget, KBytes, KVec, MemResult, TryClone};

/// One stored completion spec (§4.2): the last `-W`/`-F`/`-C`/`-A` values and
/// every `-o` in registration order. `-G`/`-X`/`-P`/`-S` are never stored.
pub(super) struct CompSpec {
    pub(super) wordlist: Option<KBytes>,
    pub(super) function: Option<KBytes>,
    pub(super) command: Option<KBytes>,
    pub(super) action: Option<KBytes>,
    pub(super) options: KVec<KBytes>,
}

impl CompSpec {
    pub(super) fn new_in(live: &Budget) -> Self {
        CompSpec { wordlist: None, function: None, command: None, action: None, options: KVec::new_in(live) }
    }
}

impl TryClone for CompSpec {
    fn try_clone(&self) -> MemResult<Self> {
        let field = |f: &Option<KBytes>| -> MemResult<Option<KBytes>> {
            f.as_ref().map(|b| b.try_clone()).transpose()
        };
        let mut options = KVec::new_in(self.options.budget());
        for o in self.options.iter() {
            options.try_push(o.try_clone()?)?;
        }
        Ok(CompSpec {
            wordlist: field(&self.wordlist)?,
            function: field(&self.function)?,
            command: field(&self.command)?,
            action: field(&self.action)?,
            options,
        })
    }
}
