//! Braced and special parameter expansions. The compiler admits one only when the
//! shared word parser reads it as a single expansion without substitution, within one
//! scan step. A run evaluates it once through the shared word evaluator.
use super::*;
use crate::fiber::param::{LevelMode, Seg, Src};
use syntax::{Ast, ParamOp, WordId, WordPart};

/// May expand to a list: an unquoted one needs a whole word.
pub(super) const P_LIST: u8 = 1;
/// May report an unbound variable.
pub(super) const P_UNSET: u8 = 2;
/// May end the script or stage: `?` and `=` operators, arithmetic.
pub(super) const P_FATAL: u8 = 4;
/// May fail the command (bad substitution, arithmetic): only an argument or assignment drops it.
pub(super) const P_ERR: u8 = 8;

// An argument word also reads braces and globs.
pub(super) fn parse(text: &[u8], arg: bool, live: &Budget, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Option<(Ast, WordId)>, Fail> {
    let mut w = WordId(0);
    match if arg { Ast::parse_arg_word(text, live, work, &mut w) } else { Ast::parse_word(text, live, work, &mut w) } {
        Ok(a) => Ok(Some((a, w))),
        Err(syntax::Error::Memory(e)) => Err(Fail::Mem(e)),
        Err(syntax::Error::Work) => Err(Fail::Work),
        Err(_) => Ok(None),
    }
}

// The expansion text, double-quoted when it stands inside quotes.
fn text(span: &[u8], quoted: bool, live: &Budget) -> Result<KBytes, Fail> {
    let mut t = KBytes::with_capacity_in(span.len() + 2, live)?;
    if quoted { t.try_push(b'"')?; }
    t.try_extend_from_slice(span)?;
    if quoted { t.try_push(b'"')?; }
    Ok(t)
}

// The `}` closing a braced expansion: quotes and escapes skip, `${` nests.
fn close(rest: &[u8]) -> Option<usize> {
    let (mut i, mut depth, mut q) = (1, 1u32, 0u8);
    while i < lex::SCAN_STEP {
        let c = *rest.get(i)?;
        match (q, c) {
            (b'\'', b'\'') | (b'"', b'"') => q = 0,
            (b'\'', _) => {}
            (_, b'\\') => i += 1,
            (_, b'`') => return None,
            (_, b'$') if rest.get(i + 1) == Some(&b'(') && rest.get(i + 2) != Some(&b'(') => return None,
            (0, b'\'' | b'"') => q = c,
            (0, b'$') if rest.get(i + 1) == Some(&b'{') => { depth += 1; i += 1; }
            (0, b'{') => return None,
            (0, b'}') => { depth -= 1; if depth == 0 { return Some(i + 1); } }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Bytes after the dollar sign and the class of an admitted expansion.
pub(super) fn admit(rest: &[u8], quoted: bool, live: &Budget) -> Result<Option<(usize, u8)>, Fail> {
    let used = match rest.first() {
        Some(b'{') => match close(rest) { Some(n) => n, None => return Ok(None) },
        Some(b'$' | b'!' | b'-' | b'@' | b'*') => 1,
        _ => return Ok(None),
    };
    let mut span = bytes_in(b"$", live)?;
    span.try_extend_from_slice(rest.get(..used).unwrap_or(b""))?;
    let Some((ast, w)) = parse(&text(&span, quoted, live)?, false, live, &mut |_| Ok(()))? else { return Ok(None) };
    let parts = ast.words.get(w.0 as usize).and_then(|w| ast.parts.get(w.parts.range()));
    let single = match parts {
        Some([WordPart::ParamExpand(_)]) => !quoted,
        Some([WordPart::DoubleQuoted(inner)]) => quoted && matches!(ast.parts.get(inner.range()), Some([WordPart::ParamExpand(_)])),
        _ => false,
    };
    if !single || ast.parts.iter().any(|p| matches!(p, WordPart::CommandSubst { .. } | WordPart::ProcessSubst { .. } | WordPart::BraceExpand(_))) {
        return Ok(None);
    }
    // Arithmetic reads names. Only an assignment can fail on a read-only one.
    let assigns = span.contains(&b'=') || span.windows(2).any(|w| w == b"++" || w == b"--");
    let mut class = if ast.arith_nodes.is_empty() { 0 } else if assigns { P_UNSET | P_FATAL | P_ERR } else { P_UNSET | P_ERR };
    for pe in ast.param_expands.iter() {
        let name = ast.bytes(pe.parameter);
        if name.contains(&b'[') || matches!(name, b"FUNCNAME" | b"BASH_LINENO" | b"BASH_SOURCE") { return Ok(None); }
        if matches!(name, b"@" | b"*") { class |= P_LIST; }
        class |= match pe.op {
            Some(ParamOp::DefaultValue { .. } | ParamOp::UseAlternative { .. }) => 0,
            Some(ParamOp::AssignDefault { .. } | ParamOp::ErrorIfUnset { .. }) => P_FATAL,
            Some(ParamOp::ArrayKeys { .. }) => return Ok(None), // Unmodelled with S5a arrays.
            Some(ParamOp::Indirection { .. } | ParamOp::VarNamePrefix { .. }) => P_LIST | P_UNSET | P_ERR,
            Some(ParamOp::BadSubstitution { .. } | ParamOp::LengthSliceError) => P_ERR,
            _ if matches!(name, b"?" | b"#" | b"@" | b"*") => 0,
            _ => P_UNSET,
        };
    }
    Ok(Some((used, class)))
}

impl Fiber {
    // One shared evaluation: split fields as segments, any other context a scalar,
    // in pattern mode for an unquoted pattern operand.
    pub(super) fn bc_pexp(&mut self, span: &[u8], quoted: bool, split: bool, pat: bool) -> Result<Result<KBytes, KVec<Seg>>, Fail> {
        let t = text(span, quoted, &self.live)?;
        let Some((ast, w)) = parse(&t, false, &self.live, &mut |u| self.charge_work(u).map_err(drop))? else { return Err(Fail::Unsupported("invalid shell chunk")) };
        if split { return Ok(Err(self.eval_fields(&ast, Src::Word(w))?)); }
        let mut ev = self.start_level_word(&ast, Src::Word(w), false, false, if pat { LevelMode::Pattern } else { LevelMode::Scalar })?;
        self.run_sync(&ast, &mut ev)?;
        Ok(Ok(ev.take_scalar(self)))
    }
}
