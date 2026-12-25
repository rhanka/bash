//! Parameter expansion (L4-2): word parts and every `ParamOp` evaluate on an explicit task
//! stack, so nested operand words (`${a:-${b:-$c}}`) never recurse on the Rust stack.
use super::array::VarAttrs;
use super::syntax::{identifier, utf16_len, ArithExpr, Ast, KeyWord, ParamOp, Span, WordId, WordPart};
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
    /// Unquoted literal text of an operand: split, and its leading blanks end the word.
    Field,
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
    /// `split`: unquoted literal text of an operand word takes part in field splitting.
    Parts { span: Span, idx: u32, dq: bool, split: bool },
    One { part: WordPart, dq: bool },
    Op { op: ParamOp, name: KBytes, dq: bool, stage: u8, pat: Option<KBytes>, vector: bool },
    /// Evaluates the expanded text of a `TextWord` arithmetic expansion (its own level).
    Arith { dq: bool },
    /// Starts parameter `idx` once its associative key is expanded (its own level).
    Key { idx: u32, dq: bool },
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum LevelMode {
    Scalar,
    Pattern,
    Regex,
    RegexLit,
}

struct Level {
    buf: KBytes,
    quoted: bool,
    mode: LevelMode,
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
    /// A command or process substitution the evaluation waits on (`true` inside `"..."`).
    pub pending: Option<(WordPart, bool)>,
    /// Set by a resumable caller: the evaluation stops (`yielded`) when the fuel slice is spent.
    pub resumable: bool,
    pub yielded: bool,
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
            pending: None,
            resumable: false,
            yielded: false,
        }
    }

    fn push_src(&mut self, ast: &Ast, src: Src<'_>, dq: bool) -> Result<(), Fail> {
        match src {
            Src::Word(w) => self.tasks.try_push(Task::Parts { span: ast.words[w.0 as usize].parts, idx: 0, dq, split: false })?,
            Src::Parts(parts) => {
                for &part in parts.iter().rev() {
                    self.tasks.try_push(Task::One { part, dq })?;
                }
            }
            Src::One(part, dq) => self.tasks.try_push(Task::One { part, dq })?,
        }
        Ok(())
    }

    fn push_level(&mut self, fiber: &Fiber, mode: LevelMode) -> Result<(), Fail> {
        let buf = KBytes::new_in(&fiber.live);
        self.levels.try_push(Level { buf, quoted: false, mode, units: 0 })?;
        Ok(())
    }

    /// Appends to the innermost operand, escaping quoted text in a pattern operand; at the
    /// top level the piece becomes a field-splitting segment.
    pub(super) fn take_scalar(&mut self, fiber: &Fiber) -> KBytes {
        self.levels.pop().map_or_else(|| KBytes::new_in(&fiber.live), |l| l.buf)
    }

    /// Feeds the output of the pending substitution: command output splits when unquoted at
    /// the top of a word; a process substitution path never splits.
    pub(super) fn feed(&mut self, fiber: &Fiber, out: &[u8]) -> Result<(), Fail> {
        let Some((part, dq)) = self.pending.take() else { return Ok(()) };
        let kind = match part {
            _ if dq => Kind::Quoted,
            WordPart::CommandSubst { .. } if self.levels.is_empty() => Kind::Split,
            _ => Kind::Text,
        };
        self.emit(fiber, out, kind)
    }

    pub(super) fn emit(&mut self, fiber: &Fiber, bytes: &[u8], kind: Kind) -> Result<(), Fail> {
        self.emit_inner(fiber, bytes, kind, false)
    }

    pub(super) fn emit_inner(&mut self, fiber: &Fiber, bytes: &[u8], kind: Kind, regex_esc: bool) -> Result<(), Fail> {
        let Some(l) = self.levels.last_mut() else {
            let bytes = bytes_in(bytes, &fiber.live)?;
            return Ok(self.segs.try_push(Seg { kind, bytes })?);
        };
        if kind == Kind::Break {
            return Ok(());
        }
        l.quoted |= kind == Kind::Quoted;
        let meta: &[u8] = match l.mode {
            LevelMode::Pattern if kind == Kind::Quoted => GLOB_META,
            LevelMode::RegexLit => b"\\^$.*+?()[]{}|",
            LevelMode::Regex if regex_esc => b"\\^$.*+?()[]{}|",
            _ => b"",
        };
        push_escaped(&mut l.buf, bytes, meta)?;
        l.units += utf16_len(bytes);
        if l.units > fiber.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        Ok(())
    }
}

/// Bytes a quoted piece escapes in a glob pattern: the operators, and what is active in `[...]`.
pub(crate) const GLOB_META: &[u8] = b"*?[]\\()|!^-@+";

#[inline(never)]
pub(crate) fn push_escaped(buf: &mut KBytes, bytes: &[u8], meta: &[u8]) -> Result<(), Fail> {
    if meta.is_empty() {
        return Ok(buf.try_extend_from_slice(bytes)?);
    }
    for &c in bytes {
        if meta.contains(&c) {
            buf.try_push(b'\\')?;
        }
        buf.try_push(c)?;
    }
    Ok(())
}

impl Fiber {
    /// Expands without field splitting (assignment values, operands, single parts).
    pub(super) fn eval_scalar(&mut self, ast: &Ast, src: Src<'_>, colon_tilde: bool, brace_literal: bool) -> Result<KBytes, Fail> {
        let mut ev = self.start_scalar(ast, src, colon_tilde, brace_literal)?;
        self.run_sync(ast, &mut ev)?;
        Ok(ev.take_scalar(self))
    }

    pub(super) fn start_scalar(&mut self, ast: &Ast, src: Src<'_>, colon_tilde: bool, brace_literal: bool) -> Result<WordEval, Fail> {
        self.start_level_word(ast, src, colon_tilde, brace_literal, LevelMode::Scalar)
    }

    pub(super) fn start_level_word(
        &mut self,
        ast: &Ast,
        src: Src<'_>,
        colon_tilde: bool,
        brace_literal: bool,
        mode: LevelMode,
    ) -> Result<WordEval, Fail> {
        let mut ev = WordEval::new(self, colon_tilde, brace_literal);
        ev.push_level(self, mode)?;
        ev.push_src(ast, src, false)?;
        Ok(ev)
    }

    /// Runs an evaluation that cannot suspend: a substitution here fails closed.
    pub(super) fn run_sync(&mut self, ast: &Ast, ev: &mut WordEval) -> Result<(), Fail> {
        self.run_tasks(ast, ev)?;
        if ev.pending.is_some() {
            return Err(Fail::Unsupported("substitution: not supported in this context"));
        }
        Ok(())
    }

    /// Expands a word (or an array element's parts) into field-splitting segments.
    pub(super) fn eval_fields(&mut self, ast: &Ast, src: Src<'_>) -> Result<KVec<Seg>, Fail> {
        let mut ev = self.start_fields(ast, src)?;
        self.run_sync(ast, &mut ev)?;
        Ok(ev.segs)
    }

    pub(super) fn start_fields(&mut self, ast: &Ast, src: Src<'_>) -> Result<WordEval, Fail> {
        let mut ev = WordEval::new(self, false, false);
        ev.at_tilde = false;
        ev.standalone = match src {
            Src::Word(w) => standalone(ast, &ast.parts[ast.words[w.0 as usize].parts.range()]),
            Src::Parts(parts) => standalone(ast, parts),
            Src::One(..) => None,
        };
        ev.push_src(ast, src, false)?;
        Ok(ev)
    }

    /// Runs tasks until the word is done or waits on a substitution (`ev.pending`).
    pub(super) fn run_tasks(&mut self, ast: &Ast, ev: &mut WordEval) -> Result<(), Fail> {
        while ev.pending.is_none() {
            if ev.resumable && !self.tick() {
                ev.yielded = true;
                break;
            }
            let Some(task) = ev.tasks.pop() else { break };
            self.charge_work(1)?;
            match task {
                Task::Parts { span, idx, dq, split } => {
                    let Some(&part) = ast.parts[span.range()].get(idx as usize) else { continue };
                    ev.tasks.try_push(Task::Parts { span, idx: idx + 1, dq, split })?;
                    self.eval_part(ast, ev, part, dq, split)?;
                }
                Task::One { part, dq } => self.eval_part(ast, ev, part, dq, false)?,
                Task::Op { op, name, dq, stage, pat, vector } => {
                    self.resume_op(ast, ev, op, name, dq, stage, pat, vector)?;
                }
                Task::Key { idx, dq } => {
                    let key = ev.take_scalar(self);
                    let (base, _) = split_sub(ast.bytes(ast.param_expands[idx as usize].parameter)).unwrap_or_default();
                    let name = self.joined(&[base, b"['", &key, b"']"])?;
                    self.start_named_param(ast, ev, idx, &name, dq)?;
                }
                Task::Arith { dq } => {
                    let text = ev.take_scalar(self);
                    let val = self.eval_arith_text(&text)?;
                    ev.emit(self, &val, if dq { Kind::Quoted } else { Kind::Split })?;
                }
            }
        }
        Ok(())
    }

    fn eval_part(&mut self, ast: &Ast, ev: &mut WordEval, part: WordPart, dq: bool, split: bool) -> Result<(), Fail> {
        match part {
            WordPart::CommandSubst { .. } | WordPart::ProcessSubst { .. } => {
                ev.at_tilde = false;
                ev.pending = Some((part, dq));
                Ok(())
            }
            WordPart::DoubleQuoted(inner) => {
                ev.at_tilde = false;
                if inner.is_empty() {
                    return ev.emit(self, b"", Kind::Quoted);
                }
                ev.tasks.try_push(Task::Parts { span: inner, idx: 0, dq: true, split: false })?;
                Ok(())
            }
            WordPart::ParamExpand(i) => {
                ev.at_tilde = false;
                self.start_param(ast, ev, i, dq)
            }
            WordPart::ArithExpand { expr, .. } if matches!(ast.arith_nodes[expr.0 as usize], ArithExpr::TextWord { .. }) => {
                let ArithExpr::TextWord { word, .. } = ast.arith_nodes[expr.0 as usize] else { return Ok(()) };
                ev.at_tilde = false;
                ev.tasks.try_push(Task::Arith { dq })?;
                ev.push_level(self, LevelMode::Scalar)?;
                ev.tasks.try_push(Task::Parts { span: ast.words[word.0 as usize].parts, idx: 0, dq: true, split: false })?;
                Ok(())
            }
            _ => {
                let mut tmp = KBytes::new_in(&self.live);
                self.expand_one_part_l4(ast, part, dq, ev.colon_tilde, ev.brace_literal, &mut ev.at_tilde, &mut tmp)?;
                let kind = match part {
                    WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) | WordPart::Escaped(_) => Kind::Quoted,
                    // A tilde result is not split and keeps an empty word (`HOME=''; echo ~`).
                    WordPart::TildeExpand { .. } => Kind::Quoted,
                    _ if dq => Kind::Quoted,
                    WordPart::Literal(_) if split => Kind::Field,
                    WordPart::ArithExpand { .. } | WordPart::CommandSubst { .. } => Kind::Split,
                    _ => Kind::Text,
                };
                let regex_esc = !dq && matches!(part, WordPart::Escaped(_) | WordPart::TildeExpand { .. });
                ev.emit_inner(self, &tmp, kind, regex_esc)
            }
        }
    }

    fn start_param(&mut self, ast: &Ast, ev: &mut WordEval, idx: u32, dq: bool) -> Result<(), Fail> {
        let pe = ast.param_expands[idx as usize];
        let raw = ast.bytes(pe.parameter);
        if let Some(word) = pe.key.map(KeyWord::get).filter(|_| split_sub(raw).is_some_and(|(base, _)| self.arrays.is_assoc(base))) {
            ev.tasks.try_push(Task::Key { idx, dq })?;
            return self.push_operand(ast, ev, word, false, false);
        }
        self.start_named_param(ast, ev, idx, raw, dq)
    }

    /// Starts parameter `idx`, named `raw`.
    fn start_named_param(&mut self, ast: &Ast, ev: &mut WordEval, idx: u32, raw: &[u8], dq: bool) -> Result<(), Fail> {
        let pe = ast.param_expands[idx as usize];
        let alone = ev.levels.is_empty() && ev.standalone == Some(idx);
        let (name, op) = match pe.op {
            Some(ParamOp::BadSubstitution { text }) => {
                return Err(Fail::BadSubstitution(bytes_in(ast.bytes(text), &self.live)?));
            }
            Some(ParamOp::LengthSliceError) => return Err(Fail::BadSubstitution(bytes_in(raw, &self.live)?)),
            Some(ParamOp::Indirection { inner_op }) => {
                let op = inner_op.and_then(|i| ast.param_expands[i as usize].op);
                match self.indirect_target(raw, op, alone)? {
                    Ok(name) => (name, op),
                    Err(value) => return self.emit_val(ev, PVal::Str(value), dq, alone),
                }
            }
            op => (bytes_in(raw, &self.live)?, op),
        };
        self.apply_op(ast, ev, name, op, dq, alone)
    }

    /// `${!ref}`: the target name, or (as `Err`) the final value for a nameref or an empty target.
    fn indirect_target(&mut self, r: &[u8], op: Option<ParamOp>, alone: bool) -> Result<Result<KBytes, KBytes>, Fail> {
        let value = self.scalar(r)?;
        let list = value.as_deref().is_some_and(|v| !matches!(target(v), Target::Other));
        if !(alone && list) {
            self.hit_coverage("bash:expansion:indirection")?;
        }
        if identifier(r) && self.arrays.has_attr(r, VarAttrs::NAMEREF) {
            return Ok(Err(value.unwrap_or_else(|| KBytes::new_in(&self.live))));
        }
        let Some(value) = value else {
            if matches!(op, Some(ParamOp::UseAlternative { .. })) {
                return Ok(Err(KBytes::new_in(&self.live)));
            }
            return Err(Fail::BadSubstitution(self.braced(b"${!", r)?));
        };
        if value.is_empty() {
            return Ok(Err(value));
        }
        if split_sub(&value).is_some_and(|(_, sub)| sub.contains(&b'~')) {
            return Err(Fail::BadSubstitution(self.braced(b"${!", r)?));
        }
        Ok(Ok(value))
    }

    pub(super) fn braced(&self, open: &[u8], r: &[u8]) -> Result<KBytes, Fail> {
        let mut out = bytes_in(open, &self.live)?;
        out.try_extend_from_slice(r)?;
        out.try_push(b'}')?;
        Ok(out)
    }
}

impl Fiber {
    fn apply_op(&mut self, ast: &Ast, ev: &mut WordEval, name: KBytes, op: Option<ParamOp>, dq: bool, alone: bool) -> Result<(), Fail> {
        let vector = alone && !matches!(target(&name), Target::Other);
        let Some(op) = op else {
            let v = self.pval(&name, true)?;
            return self.emit_val(ev, v, dq, alone);
        };
        let v = match op {
            ParamOp::DefaultValue { word, check_empty }
            | ParamOp::AssignDefault { word, check_empty }
            | ParamOp::UseAlternative { word, check_empty } => {
                return self.default_family(ast, ev, op, name, Some(word), check_empty, dq, alone);
            }
            ParamOp::ErrorIfUnset { word, check_empty } => {
                return self.default_family(ast, ev, op, name, word, check_empty, dq, alone);
            }
            ParamOp::Length => {
                self.hit_coverage("bash:expansion:length")?;
                self.param_length(&name)?
            }
            ParamOp::Substring { offset, length } => {
                if !vector {
                    self.hit_coverage("bash:expansion:substring")?;
                }
                self.substring(ast, &name, offset, length)?
            }
            ParamOp::PatternRemoval { pattern: w, .. }
            | ParamOp::PatternReplacement { pattern: w, .. }
            | ParamOp::CaseModification { pattern: Some(w), .. } => {
                ev.tasks.try_push(Task::Op { op, name, dq, stage: 1, pat: None, vector })?;
                return self.push_operand(ast, ev, w, false, true);
            }
            ParamOp::CaseModification { direction, all, pattern: None } => {
                if !vector {
                    self.hit_coverage("bash:expansion:case_modification")?;
                }
                let v = self.pval(&name, true)?;
                self.map_val(v, |f, s| f.case_mod(s, direction, all, None))?
            }
            ParamOp::Transform { operator } => {
                if !vector {
                    self.hit_coverage("bash:expansion:transform")?;
                }
                self.transform(&name, operator)?
            }
            ParamOp::ArrayKeys { array, star } => {
                self.names_list(ast.bytes(array), star, alone, true)?
            }
            ParamOp::VarNamePrefix { prefix, star } => {
                self.names_list(ast.bytes(prefix), star, alone, false)?
            }
            _ => self.pval(&name, true)?,
        };
        self.emit_val(ev, v, dq, alone)
    }

    fn push_operand(&mut self, ast: &Ast, ev: &mut WordEval, word: WordId, dq: bool, pat: bool) -> Result<(), Fail> {
        ev.push_level(self, if pat { LevelMode::Pattern } else { LevelMode::Scalar })?;
        ev.tasks.try_push(Task::Parts { span: ast.words[word.0 as usize].parts, idx: 0, dq, split: false })?;
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn default_family(&mut self, ast: &Ast, ev: &mut WordEval, op: ParamOp, name: KBytes, word: Option<WordId>, check_empty: bool, dq: bool, alone: bool) -> Result<(), Fail> {
        self.hit_coverage(match op {
            ParamOp::DefaultValue { .. } => "bash:expansion:default_value",
            ParamOp::AssignDefault { .. } => "bash:expansion:assign_default",
            ParamOp::ErrorIfUnset { .. } => "bash:expansion:error_if_unset",
            _ => "bash:expansion:use_alternative",
        })?;
        let (unset, empty) = self.unset_empty(&name, dq)?;
        let hit = unset || (check_empty && empty);
        let use_word = if matches!(op, ParamOp::UseAlternative { .. }) { !hit } else { hit };
        if hit && matches!(op, ParamOp::AssignDefault { .. }) {
            if !matches!(target(&name), Target::Other) {
                return Err(Fail::ParamExit(self.joined(&[&name, b": bad array subscript"])?));
            }
            if !identifier(split_sub(&name).map_or(&name[..], |(b, _)| b)) {
                return Err(Fail::ParamExit(self.joined(&[b"$", &name, b": cannot assign in this way"])?));
            }
        }
        if hit && matches!(op, ParamOp::ErrorIfUnset { .. }) && word.is_none() {
            return Err(Fail::ParamExit(self.joined(&[&name, b": parameter null or not set"])?));
        }
        match word {
            // At the top of a word, a `:-` / `:+` operand expands in place: its unquoted text
            // splits and its `"$@"` keeps one word per element (spec 5.4.3).
            Some(w) if use_word && ev.levels.is_empty() && !matches!(op, ParamOp::AssignDefault { .. } | ParamOp::ErrorIfUnset { .. }) => {
                let span = ast.words[w.0 as usize].parts;
                if span.is_empty() && dq {
                    ev.emit(self, b"", Kind::Quoted)?;
                }
                Ok(ev.tasks.try_push(Task::Parts { span, idx: 0, dq, split: !dq })?)
            }
            Some(w) if use_word => {
                ev.tasks.try_push(Task::Op { op, name, dq, stage: 1, pat: None, vector: false })?;
                self.push_operand(ast, ev, w, dq, false)
            }
            _ if matches!(op, ParamOp::UseAlternative { .. }) => {
                self.emit_val(ev, PVal::Str(KBytes::new_in(&self.live)), dq, alone)
            }
            _ => {
                let v = self.pval(&name, false)?;
                self.emit_val(ev, v, dq, alone)
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn resume_op(&mut self, ast: &Ast, ev: &mut WordEval, op: ParamOp, name: KBytes, dq: bool, stage: u8, pat: Option<KBytes>, vector: bool) -> Result<(), Fail> {
        let level = ev.levels.pop().expect("operand level");
        let alone = ev.levels.is_empty() && vector;
        let v = match op {
            ParamOp::DefaultValue { .. } | ParamOp::UseAlternative { .. } => {
                return self.emit_val(ev, PVal::Str(level.buf), dq || level.quoted, ev.levels.is_empty() && ev.standalone.is_some());
            }
            ParamOp::AssignDefault { .. } => PVal::Str(self.assign_param(&name, level.buf)?),
            ParamOp::ErrorIfUnset { .. } => return Err(Fail::ParamExit(level.buf)),
            ParamOp::PatternRemoval { side, greedy, .. } => {
                if !vector {
                    self.hit_coverage("bash:expansion:pattern_removal")?;
                }
                let v = self.pval(&name, true)?;
                let pat = level.buf;
                self.map_val(v, |f, s| f.strip(s, &pat, side, greedy))?
            }
            ParamOp::PatternReplacement { replacement, all, anchor, .. } => {
                if stage == 1 {
                    if let Some(rep) = replacement {
                        ev.tasks.try_push(Task::Op { op, name, dq, stage: 2, pat: Some(level.buf), vector })?;
                        return self.push_operand(ast, ev, rep, false, false);
                    }
                }
                let (pat, rep) = match pat {
                    Some(p) => (p, level.buf),
                    None => (level.buf, KBytes::new_in(&self.live)),
                };
                if !vector {
                    self.hit_coverage("bash:expansion:pattern_replacement")?;
                }
                let v = self.pval(&name, true)?;
                self.map_val(v, |f, s| f.replace(s, &pat, &rep, all, anchor))?
            }
            ParamOp::CaseModification { direction, all, .. } => {
                if !vector {
                    self.hit_coverage("bash:expansion:case_modification")?;
                }
                let v = self.pval(&name, true)?;
                let pat = level.buf;
                let glob = self.compile_glob(&pat)?;
                self.map_val(v, |f, s| f.case_mod(s, direction, all, Some(glob.as_ref())))?
            }
            _ => unreachable!("operand-free operator"),
        };
        self.emit_val(ev, v, dq, alone)
    }

    pub(super) fn joined(&self, pieces: &[&[u8]]) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(&self.live);
        for p in pieces {
            out.try_extend_from_slice(p)?;
        }
        Ok(out)
    }

    pub(super) fn map_val(&mut self, v: PVal, mut f: impl FnMut(&mut Self, &[u8]) -> Result<KBytes, Fail>) -> Result<PVal, Fail> {
        Ok(match v {
            PVal::Str(s) => PVal::Str(f(self, &s)?),
            PVal::List(mut items, star) => {
                for item in items.as_mut_slice() {
                    *item = f(self, item)?;
                }
                PVal::List(items, star)
            }
        })
    }

    fn emit_val(&mut self, ev: &mut WordEval, v: PVal, quoted: bool, alone: bool) -> Result<(), Fail> {
        match v {
            PVal::Str(s) if ev.levels.is_empty() => {
                ev.emit(self, &s, if quoted { Kind::Quoted } else { Kind::Split })
            }
            PVal::Str(s) => ev.emit(self, &s, if quoted { Kind::Quoted } else { Kind::Text }),
            PVal::List(items, star) if ev.levels.is_empty() => self.emit_list(ev, &items, star, quoted, alone),
            PVal::List(items, star) => {
                let s = self.join_items(&items, star)?;
                ev.emit(self, &s, if quoted { Kind::Quoted } else { Kind::Text })
            }
        }
    }
}
