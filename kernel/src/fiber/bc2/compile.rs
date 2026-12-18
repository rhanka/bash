//! The initial lowering accepts literal argument lists for command polling.
//! Control-flow and expansion instructions are admitted by later slices.
use super::*;
use syntax::{SimpleCmd, Span, WordId};

fn simple(ast: &Ast, index: usize) -> Option<&SimpleCmd> {
    let id = ast.stmt_lists.get(ast.root.range())?.get(index)?;
    let stmt = ast.stmts.get(id.0 as usize)?;
    let [pipe] = ast.pipelines.get(stmt.pipelines.range())? else { return None };
    if stmt.background || stmt.deferred_error.is_some() || pipe.has_negation || pipe.timed {
        return None;
    }
    let [cmd] = ast.cmd_lists.get(pipe.commands.range())? else { return None };
    let Command::Simple(simple) = ast.commands.get(cmd.0 as usize)? else { return None };
    (simple.assigns.is_empty() && simple.redirs.is_empty()).then_some(simple)
}

fn literal(ast: &Ast, id: WordId) -> Option<(u8, Span)> {
    let word = ast.words.get(id.0 as usize)?;
    let [part] = ast.parts.get(word.parts.range())? else { return None };
    match part {
        WordPart::Literal(span) => Some((LIT, *span)),
        WordPart::SingleQuoted(span) => Some((code::QUOTED, *span)),
        _ => None,
    }
}

impl Fiber {
    // One input word or one instruction checked per turn. No command can
    // observe a partial list, even when rejection comes at the last word.
    #[inline(never)]
    pub(super) fn prepare_chunk(&mut self, ast: &Ast) -> Result<Option<Step>, Fail> {
        while self.vm.bc.chunk.is_none() {
            if !self.bc_credit()? { return Ok(Some(Step::OutOfFuel)); }
            self.charge_work(1)?;
            let m = &mut self.vm.bc;
            if let Some(check) = m.checking.as_mut() {
                if check.step(&[])? {
                    let done = m.checking.take().ok_or(code::Fault::Invalid)?;
                    m.chunk = Some(done.finish()?);
                }
            } else if m.next == ast.root.len() {
                let mut code = m.writing.take().ok_or(code::Fault::Invalid)?;
                code.emit(RETURN, &[EXIT])?;
                m.checking = Some(Check::begin(code, ROOT, ast.bytes.len())?);
            } else {
                let Some(cmd) = simple(ast, m.next) else { return Ok(Some(self.unsupported())) };
                let args = ast.word_lists.get(cmd.args.range()).ok_or(code::Fault::Invalid)?;
                let code = m.writing.as_mut().ok_or(code::Fault::Invalid)?;
                if m.word > args.len() {
                    code.emit(INVOKE, &[0, u32::try_from(m.word).map_err(|_| Fail::Arguments)?])?;
                    m.word = 0;
                    m.next = m.next.checked_add(1).ok_or(code::Fault::Invalid)?;
                    continue;
                }
                let id = if m.word == 0 { cmd.name } else { args.get(m.word - 1).copied() };
                let Some((op, span)) = id.and_then(|id| literal(ast, id))
                    else { return Ok(Some(self.unsupported())) };
                let text = ast.bytes.get(span.range()).ok_or(code::Fault::Invalid)?;
                if op == LIT && text.iter().any(|b| matches!(b, b'*' | b'?' | b'[')) {
                    return Ok(Some(self.unsupported()));
                }
                if m.word == 0 {
                    let name = text;
                    if name == b"echo" && !self.shell.is_custom(name) {
                        let first = args.first().and_then(|id| literal(ast, *id))
                            .and_then(|(_, s)| ast.bytes.get(s.range()));
                        // Stage B admits option processing. A leading dash stays
                        // outside this literal-only command adapter until then.
                        if first.is_some_and(|arg| arg.starts_with(b"-")) {
                            return Ok(Some(self.unsupported()));
                        }
                    }
                    if !matches!(name, b"echo" | b"cat") && !self.shell.is_custom(name) {
                        return Ok(Some(self.unsupported()));
                    }
                }
                code.emit(op, &[span.start, span.end])?;
                code.emit(END_WORD, &[])?;
                m.word = m.word.checked_add(1).ok_or(Fail::Arguments)?;
            }
        }
        Ok(None)
    }
}
