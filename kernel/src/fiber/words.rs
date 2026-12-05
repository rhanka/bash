//! Pattern and regex words for `case`, `[[ == ]]` and `[[ =~ ]]` (consumed by L5): each part
//! expands on its own, and the parts that quote their text get their metacharacters escaped.
use super::param::Src;
use super::syntax::{Ast, WordId, WordPart};
use super::{Fail, Fiber, BYTE_CHUNK};
use crate::mem::KBytes;

const PATTERN_META: &[u8] = b"*?[]()|\\";
const REGEX_META: &[u8] = b"\\^$.*+?()[]{}|";

impl Fiber {
    /// `expand_pattern_word`: quoted parts match literally; unquoted text and expansions stay active.
    #[allow(dead_code)]
    pub(crate) fn expand_pattern_word(&mut self, ast: &Ast, word: WordId) -> Result<KBytes, Fail> {
        let quoted = |p: &WordPart| {
            matches!(p, WordPart::SingleQuoted(_) | WordPart::AnsiCQuoted(_) | WordPart::DoubleQuoted(_) | WordPart::Escaped(_))
        };
        self.escaped_word(ast, word, PATTERN_META, quoted)
    }

    /// `expand_regex_word`: only `\x` escapes and tilde results are literal; quoted text is not.
    #[allow(dead_code)]
    pub(crate) fn expand_regex_word(&mut self, ast: &Ast, word: WordId) -> Result<KBytes, Fail> {
        let literal = |p: &WordPart| matches!(p, WordPart::Escaped(_) | WordPart::TildeExpand { .. });
        self.escaped_word(ast, word, REGEX_META, literal)
    }

    fn escaped_word(&mut self, ast: &Ast, word: WordId, meta: &[u8], escape: impl Fn(&WordPart) -> bool) -> Result<KBytes, Fail> {
        let mut out = KBytes::new_in(&self.live);
        for part in &ast.parts[ast.words[word.0 as usize].parts.range()] {
            let val = self.eval_scalar(ast, Src::Parts(core::slice::from_ref(part)), false, false)?;
            self.charge_work(1 + (val.len() / BYTE_CHUNK) as u64)?;
            let on = escape(part);
            for &c in val.iter() {
                if on && meta.contains(&c) {
                    out.try_push(b'\\')?;
                }
                out.try_push(c)?;
            }
        }
        Ok(out)
    }
}
