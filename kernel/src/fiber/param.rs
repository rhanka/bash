//! Parameter expansion (L4-2): word parts and every `ParamOp` evaluate on an explicit task
//! stack, so nested operand words (`${a:-${b:-$c}}`) never recurse on the Rust stack.
use super::array::VarAttrs;
use super::syntax::{identifier, utf16_len, Ast, ParamOp, Span, WordId, WordPart};
use super::{Fail, Fiber};
use crate::limits::I_STRING_LENGTH;
use crate::mem::{KBytes, KVec};
use crate::util::bytes_in;

/// How a piece of an expanded word takes part in field splitting.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Text,
    Quoted,
    Split,
    Break,
}

pub(super) struct Seg {
    pub kind: Kind,
    pub bytes: KBytes,
}

/// A parameter value: one string, or the elements of `$@` / `${a[@]}` (`true` for `*`).
pub(super) enum PVal {
    Str(KBytes),
    List(KVec<KBytes>, bool),
}

/// The source of an expansion: a word, a part list, or one part (`true` inside `"..."`).
pub(super) enum Src<'p> {
    Word(WordId),
    Parts(&'p [WordPart]),
    One(WordPart, bool),
}

enum Task {
    Parts { span: Span, idx: u32, dq: bool },
    One { part: WordPart, dq: bool },
    Op { op: ParamOp, name: KBytes, dq: bool, stage: u8, pat: Option<KBytes>, vector: bool },
}

struct Level {
    buf: KBytes,
    quoted: bool,
    pat: bool,
    units: u64,
}

pub(super) struct WordEval {
    tasks: KVec<Task>,
    levels: KVec<Level>,
    pub segs: KVec<Seg>,
    at_tilde: bool,
    colon_tilde: bool,
    brace_literal: bool,
    standalone: Option<u32>,
}

/// `@`, `*`, `name[@]` and `name[*]` expand to element lists.
pub(super) enum Target<'n> {
    Pos(bool),
    Arr(&'n [u8], bool),
    Other,
}

pub(super) fn target(name: &[u8]) -> Target<'_> {
    match name {
        b"@" => Target::Pos(false),
        b"*" => Target::Pos(true),
        _ if name.ends_with(b"[@]") => Target::Arr(&name[..name.len() - 3], false),
        _ if name.ends_with(b"[*]") => Target::Arr(&name[..name.len() - 3], true),
        _ => Target::Other,
    }
}

/// Splits `name[sub]` into its base name and raw subscript.
pub(super) fn split_sub(name: &[u8]) -> Option<(&[u8], &[u8])> {
    let br = name.iter().position(|&b| b == b'[')?;
    name.ends_with(b"]").then(|| (&name[..br], &name[br + 1..name.len() - 1]))
}

/// The `[@]` / `[*]` operand of a standalone word (`${p}` or `"${p}"` alone).
fn standalone(ast: &Ast, parts: &[WordPart]) -> Option<u32> {
    match parts {
        [WordPart::ParamExpand(i)] => Some(*i),
        [WordPart::DoubleQuoted(inner)] => match &ast.parts[inner.range()] {
            [WordPart::ParamExpand(i)] => Some(*i),
            _ => None,
        },
        _ => None,
    }
}

impl WordEval {
    fn new(fiber: &Fiber, colon_tilde: bool, brace_literal: bool) -> Self {
        Self {
            tasks: KVec::new_in(&fiber.live),
            levels: KVec::new_in(&fiber.live),
            segs: KVec::new_in(&fiber.live),
            at_tilde: true,
            colon_tilde,
            brace_literal,
            standalone: None,
        }
    }

    fn push_src(&mut self, ast: &Ast, src: Src<'_>, dq: bool) -> Result<(), Fail> {
        match src {
            Src::Word(w) => self.tasks.try_push(Task::Parts { span: ast.words[w.0 as usize].parts, idx: 0, dq })?,
            Src::Parts(parts) => {
                for &part in parts.iter().rev() {
                    self.tasks.try_push(Task::One { part, dq })?;
                }
            }
            Src::One(part, dq) => self.tasks.try_push(Task::One { part, dq })?,
        }
        Ok(())
    }

