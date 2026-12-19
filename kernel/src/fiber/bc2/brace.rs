//! Brace words. The compiler admits a short word that the shared word parser reads with a
//! brace expansion, whose only expansions are plain parameters. A run expands it once
//! through the shared brace expansion, whose fields neither split nor glob.
use super::*;
use syntax::{BraceItem, WordPart};

/// `Some(0)` when its braces are literal, otherwise 1 plus 2 when it reads a parameter.
/// A mixed-case letter range is a command error, which only an argument can report.
pub(super) fn admit(raw: &[u8], list: bool, live: &Budget) -> Result<Option<u8>, Fail> {
    if raw.len() > lex::SCAN_STEP { return Ok(None); }
    let Some((ast, _)) = pexp::parse(raw, true, live, &mut |_| Ok(()))? else { return Ok(None) };
    if !ast.parts.iter().any(|p| matches!(p, WordPart::BraceExpand(_))) { return Ok(Some(0)); }
    let seq = |i: &BraceItem| matches!(*i, BraceItem::Range { start_char: Some(a), end_char: Some(b), .. } if a.is_ascii_lowercase() != b.is_ascii_lowercase());
    let plain = |p: &syntax::ParamExpand| p.op.is_none() && { let n = ast.bytes(p.parameter); syntax::identifier(n) || matches!(n, b"?" | b"#") };
    let bad = ast.parts.iter().any(|p| matches!(p, WordPart::CommandSubst { .. } | WordPart::ArithExpand { .. } | WordPart::ProcessSubst { .. } | WordPart::TildeExpand { .. }));
    if bad || raw.iter().any(|c| b"`~".contains(c)) || !ast.param_expands.iter().all(plain) || (list && ast.brace_items.iter().any(seq)) { return Ok(None); }
    Ok(Some(if ast.param_expands.is_empty() { 1 } else { 3 }))
}

impl Fiber {
    pub(super) fn bc_brace(&mut self, raw: &[u8]) -> Result<KVec<KBytes>, Fail> {
        let Some((ast, w)) = pexp::parse(raw, true, &self.live, &mut |u| self.charge_work(u).map_err(drop))? else { return Err(Fail::Unsupported("invalid shell chunk")) };
        let mut out = KVec::new_in(&self.live);
        self.expand_brace_word_args(&ast, w, &mut out)?;
        Ok(out)
    }
}
