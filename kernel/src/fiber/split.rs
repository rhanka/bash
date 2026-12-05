//! `IFS` word splitting of expanded segments and the `"$@"` / `${a[@]}` word matrix (L4-2).
use super::expand::{Delimiters, Expander, Fields, Piece, BYTE_CHUNK};
use super::param::{Kind, Seg, Src, WordEval};
use super::syntax::{utf16_len, Ast};
use super::{Fail, Fiber};
use crate::limits::I_STRING_LENGTH;
use crate::mem::{KBytes, KVec};

impl Fiber {
    fn ifs_bytes(&self) -> &[u8] {
        self.env.get(b"IFS").map_or(b" \t\n".as_slice(), |e| &e.value)
    }

    /// The `*` joiner: the first `IFS` character, `""` for an empty `IFS`.
    pub(super) fn ifs_sep(&self) -> &[u8] {
        let ifs = self.ifs_bytes();
        let size = ifs[..ifs.len().min(4)].utf8_chunks().next().map_or(0, |p| {
            p.valid().chars().next().map_or_else(|| usize::from(!p.invalid().is_empty()), char::len_utf8)
        });
        &ifs[..size]
    }

    /// Joins list elements with `" "` (`@`) or the first `IFS` character (`*`).
    pub(super) fn join_items(&self, items: &[KBytes], star: bool) -> Result<KBytes, Fail> {
        let sep = if star { self.ifs_sep() } else { b" ".as_slice() };
        let mut out = KBytes::new_in(&self.live);
        for (i, item) in items.iter().enumerate() {
            if i > 0 {
                out.try_extend_from_slice(sep)?;
            }
            out.try_extend_from_slice(item)?;
            self.charge_work(1 + item.len() as u64 / BYTE_CHUNK as u64)?;
        }
        if utf16_len(&out) > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        Ok(out)
    }

    /// Emits a list at the top level of a word: quoted `@` keeps one word per element,
    /// quoted `*` joins; unquoted lists drop or keep empty elements by `IFS` class.
    pub(super) fn emit_list(&mut self, ev: &mut WordEval, items: &[KBytes], star: bool, quoted: bool, alone: bool) -> Result<(), Fail> {
        let ifs = self.ifs_bytes();
        if quoted || (star && alone && !ifs.is_empty()) {
            if star {
                let s = self.join_items(items, true)?;
                return ev.emit(self, &s, if quoted { Kind::Quoted } else { Kind::Split });
            }
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    ev.emit(self, b"", Kind::Break)?;
                }
                ev.emit(self, item, Kind::Quoted)?;
            }
            return Ok(());
        }
        let ws_only = ifs.iter().all(|c| b" \t\n".contains(c));
        let mut n = items.len();
        if !ws_only {
            while n > 0 && items[n - 1].is_empty() {
                n -= 1;
            }
        }
        let empty_ifs = ifs.is_empty();
        for (i, item) in items[..n].iter().enumerate() {
            if i > 0 {
                ev.emit(self, b"", Kind::Break)?;
            }
            let kind = if empty_ifs {
                Kind::Text
            } else if item.is_empty() && !ws_only {
                Kind::Quoted
            } else {
                Kind::Split
            };
            ev.emit(self, item, kind)?;
        }
        Ok(())
    }

    /// Expands a word (or element parts) into fields: quote removal plus `IFS` splitting.
    pub(super) fn expand_fields(&mut self, ast: &Ast, src: Src<'_>, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let segs = self.eval_fields(ast, src)?;
        self.finish_fields(ast, &segs, out)
    }

    /// Splits and assembles the segments of an expanded word into fields.
    pub(super) fn finish_fields(&mut self, ast: &Ast, segs: &[Seg], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        if !self.ifs_bytes().is_empty() && segs.iter().any(|s| matches!(s.kind, Kind::Split | Kind::Field)) {
            self.hit_coverage("bash:expansion:word_split")?;
        }
        self.assemble(ast, segs, out)
    }

    fn assemble(&mut self, ast: &Ast, segs: &[Seg], out: &mut KVec<KBytes>) -> Result<(), Fail> {
        let ex = Expander { fiber: self, ast };
        let split = !self.ifs_bytes().is_empty();
        let mut delims = Delimiters::new();
        delims.fill(&ex)?;
        let mut fields = Fields::new(&ex, split);
        fields.begin(out);
        for seg in segs {
            let mut offset = 0;
            loop {
                let bytes = &seg.bytes[offset..];
                let piece = Piece {
                    bytes,
                    quoted: seg.kind == Kind::Quoted,
                    split: split && matches!(seg.kind, Kind::Split | Kind::Field),
                    separate: seg.kind == Kind::Break,
                    start: offset == 0 && seg.kind != Kind::Field,
                };
                offset += fields.add(&ex, out, &delims, piece)?;
                self.charge_work(1)?;
                if offset >= seg.bytes.len() {
                    break;
                }
            }
        }
        fields.finish(&ex, out)
    }
}
