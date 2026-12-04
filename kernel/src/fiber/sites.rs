//! Static command-site analysis over the runtime parser's arenas.
use super::syntax::{identifier, Ast, Error, Span, WordId, WordPart};
use crate::mem::KBytes;

const FIELD_CAP: usize = 1024;

pub(super) struct Folded {
    pub value: Option<KBytes>,
    pub pilot: bool,
    pub opaque: bool,
}

struct Fold {
    data: [u8; FIELD_CAP],
    len: usize,
    dynamic: bool,
    pilot: bool,
    opaque: bool,
}

impl Fold {
    fn parts(
        &mut self,
        ast: &Ast,
        parts: Span,
        quoted: bool,
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<(), Error> {
        for index in parts.range() {
            work(1).map_err(|()| Error::Work)?;
            let span = match ast.parts[index] {
                WordPart::Literal(span) | WordPart::Escaped(span) | WordPart::SingleQuoted(span) => span,
                WordPart::AnsiCQuoted(span) => {
                    self.pilot = false;
                    work((span.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
                    self.opaque |= core::str::from_utf8(ast.bytes(span)).is_err();
                    span
                }
                WordPart::DoubleQuoted(inner) => {
                    self.parts(ast, inner, true, work)?;
                    continue;
                }
                WordPart::ParamExpand(index) if quoted => {
                    let param = ast.param_expands[index as usize];
                    work((param.parameter.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
                    self.dynamic = true;
                    self.pilot &= param.op.is_none() && identifier(ast.bytes(param.parameter));
                    continue;
                }
                _ => {
                    self.dynamic = true;
                    self.pilot = false;
                    continue;
                }
            };
            work((span.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
            let end = self.len + span.len();
            if let Some(slot) = self.data.get_mut(self.len..end) {
                slot.copy_from_slice(ast.bytes(span));
            }
            self.len = end;
        }
        Ok(())
    }
}

pub(super) fn fold(
    ast: &Ast,
    word: WordId,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Folded, Error> {
    let mut state = Fold {
        data: [0; FIELD_CAP],
        len: 0,
        dynamic: false,
        pilot: true,
        opaque: false,
    };
    state.parts(ast, ast.words[word.0 as usize].parts, false, work)?;
    let value = if state.dynamic {
        None
    } else {
        let bytes = state.data.get(..state.len).ok_or(Error::Work)?;
        work((bytes.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
        if core::str::from_utf8(bytes).is_ok() {
            Some(crate::util::bytes_in(bytes, ast.bytes.budget())?)
        } else {
            state.opaque = true;
            None
        }
    };
    Ok(Folded { value, pilot: state.pilot, opaque: state.opaque })
}
