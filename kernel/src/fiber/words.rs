//! Resumable `WordEval`-backed pattern and regex word helpers for `case`, `[[ == ]]`, and `[[ =~ ]]`.
use super::param::{LevelMode, Src, WordEval};
use super::syntax::{Ast, WordId, WordPart};
use super::{Fail, Fiber};

/// True when every top-level part of `word` is quoted (`'...'`, `$'...'`, or `"..."`, not `\x`),
/// so `[[ s =~ word ]]` treats the expanded word as a literal regex match (§5.7.2).
pub(crate) fn is_fully_quoted_regex_word(ast: &Ast, word: WordId) -> bool {
    let parts = &ast.parts[ast.words[word.0 as usize].parts.range()];
    !parts.is_empty()
        && parts.iter().all(|p| {
            matches!(
                p,
                WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) | WordPart::DoubleQuoted(_)
            )
        })
}

impl Fiber {
    /// Starts resumable pattern-word expansion for `case` and `[[ == ]]` / `[[ != ]]`:
    /// quoted parts are escaped to match literally; unquoted text and expansions stay active.
    #[inline(never)]
    pub(super) fn start_pattern_word(&mut self, ast: &Ast, word: WordId) -> Result<WordEval, Fail> {
        self.start_level_word(ast, Src::Word(word), false, false, LevelMode::Pattern)
    }

    /// Starts resumable regex-word expansion for `[[ =~ ]]`:
    /// fully quoted words escape all regex metacharacters; mixed/unquoted words escape only
    /// top-level `\x` escapes and tilde expansions while keeping regex syntax active (§5.7.2).
    #[inline(never)]
    pub(super) fn start_regex_word(&mut self, ast: &Ast, word: WordId) -> Result<WordEval, Fail> {
        let mode = if is_fully_quoted_regex_word(ast, word) {
            LevelMode::RegexLit
        } else {
            LevelMode::Regex
        };
        self.start_level_word(ast, Src::Word(word), false, false, mode)
    }

    #[cfg(test)]
    pub(crate) fn expand_pattern_word(&mut self, ast: &Ast, word: WordId) -> Result<crate::mem::KBytes, Fail> {
        let mut ev = self.start_pattern_word(ast, word)?;
        self.run_sync(ast, &mut ev)?;
        Ok(ev.take_scalar(self))
    }

    #[cfg(test)]
    pub(crate) fn expand_regex_word(&mut self, ast: &Ast, word: WordId) -> Result<crate::mem::KBytes, Fail> {
        let mut ev = self.start_regex_word(ast, word)?;
        self.run_sync(ast, &mut ev)?;
        Ok(ev.take_scalar(self))
    }
}
