//! `complete` and `compopt` builtins (L6b-1 S6, spec section 5.7): the
//! completion-spec registry only stores specs; nothing here ever runs one.
use super::completion::COMPLETE_OPTS;
use super::xform::quote_shell_word;
use super::*;
use crate::mem::{Budget, KBox, KBytes, KVec, MemResult, TryClone};
use crate::util::bytes_in;

/// The registry pair a subshell saves aside: named specs in registration
/// order and the `-D` spec.
pub(super) type CompRegistry = (KVec<(KBytes, CompSpec)>, Option<KBox<CompSpec>>);

fn opt_valid(name: &[u8]) -> bool {
    let mut rest = COMPLETE_OPTS;
    while !rest.is_empty() {
        match rest.iter().position(|&b| b == 0) {
            Some(i) => {
                if rest.get(..i) == Some(name) {
                    return true;
                }
                rest = rest.get(i + 1..).unwrap_or(b"");
            }
            None => return rest == name,
        }
    }
    false
}

/// One `-p` line: `complete` fields in `-o`/`-A`/`-W`/`-F`/`-C` order (Case 44),
/// then the quoted name, or ` -D` for the default spec.
#[inline(never)]
fn spec_line(name: Option<&[u8]>, spec: &CompSpec, budget: &Budget) -> Result<KBytes, Fail> {
    let mut line = KBytes::new_in(budget);
    line.try_extend_from_slice(b"complete")?;
    for o in spec.options.iter() {
        line.try_extend_from_slice(b" -o ")?;
        quote_shell_word(o, &mut line)?;
    }
    let field = |line: &mut KBytes, flag: &[u8], v: &Option<KBytes>| -> Result<(), Fail> {
        if let Some(v) = v {
            line.try_extend_from_slice(flag)?;
            quote_shell_word(v, line)?;
        }
        Ok(())
    };
    field(&mut line, b" -A ", &spec.action)?;
    field(&mut line, b" -W ", &spec.wordlist)?;
    field(&mut line, b" -F ", &spec.function)?;
    field(&mut line, b" -C ", &spec.command)?;
    match name {
        Some(n) => {
            line.try_push(b' ')?;
            quote_shell_word(n, &mut line)?;
        }
        None => line.try_extend_from_slice(b" -D")?,
    }
    line.try_push(b'\n')?;
    Ok(line)
}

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
    #[inline(never)]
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

impl CompSpec {
    /// Work units of cloning this spec (subshell save, §4.3).
    #[inline(never)]
    fn cost(&self) -> u64 {
        let bytes = |b: &KBytes| 1 + (b.len() / BYTE_CHUNK) as u64;
        let field = |f: &Option<KBytes>| f.as_ref().map_or(0, bytes);
        1 + field(&self.wordlist) + field(&self.function) + field(&self.command) + field(&self.action)
            + self.options.iter().map(bytes).sum::<u64>()
    }
}
