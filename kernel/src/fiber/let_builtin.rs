//! `let [expr ...]` (§5.2): each argument is one arithmetic expression evaluated
//! left to right by the existing evaluator (`eval_arith_str`, the `$(( ))` /
//! `(( ))` entry point). Errors stop evaluation; evaluator messages are
//! re-prefixed `bash: let: <expr>: `.
use super::*;

/// `bash: ` + parts + `\n` on stderr with the given status (the `diag`
/// helper of the vm subtree is not visible from this module).
pub(super) fn diag_line(fiber: &mut Fiber, parts: &[&[u8]], code: i32) -> Result<(), Fail> {
    let len = 7 + parts.iter().map(|p| p.len()).sum::<usize>();
    if !fiber.out_len_ok(len as u64) {
        return Err(Fail::Output);
    }
    fiber.write_out(Chan::Stderr, b"bash: ")?;
    for part in parts {
        fiber.write_out(Chan::Stderr, part)?;
    }
    fiber.write_out(Chan::Stderr, b"\n")?;
    fiber.last_exit = code;
    Ok(())
}

/// The recorded `let` diagnostic for an invalid-operator syntax error is
/// `<tok>: syntax error: invalid arithmetic operator (error token is
/// "<tok>")`, while the shared evaluator payload for the same text is
/// `syntax error in expression (error token is "<tok>")`. The snapshot
/// wins (§5.2.2); every other payload passes through unchanged.
fn shape_arith_msg(m: &[u8], budget: &Budget) -> Result<Option<KBytes>, Fail> {
    let Some(tok) = m.strip_prefix(b"syntax error in expression (error token is \"".as_slice()) else {
        return Ok(None);
    };
    let Some(tok) = tok.strip_suffix(b"\")".as_slice()) else {
        return Ok(None);
    };
    if tok.is_empty() || tok.contains(&b'"') {
        return Ok(None);
    }
    let mut out = KBytes::new_in(budget);
    out.try_extend_from_slice(tok)?;
    out.try_extend_from_slice(b": syntax error: invalid arithmetic operator (error token is \"")?;
    out.try_extend_from_slice(tok)?;
    out.try_extend_from_slice(b"\")")?;
    Ok(Some(out))
}

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_let_builtin(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        let mut rest = args;
        if rest.first().is_some_and(|a| a.as_slice() == b"--") {
            rest = &rest[1..];
            if rest.is_empty() {
                // `let --`: silent, the value defaults to 0.
                self.last_exit = 1;
                return Ok(Flow::Next);
            }
        } else if rest.is_empty() {
            diag_line(self, &[b"let: expression expected"], 1)?;
            return Ok(Flow::Next);
        }
        let mut last = 0.0f64;
        for expr in rest {
            self.charge_work(1 + (expr.len() / BYTE_CHUNK) as u64)?;
            match self.eval_arith_str(expr) {
                Ok(v) => last = v,
                Err(Fail::Arith(m)) => {
                    match shape_arith_msg(&m, &self.live)? {
                        Some(s) => diag_line(self, &[b"let: ", expr.as_slice(), b": ", s.as_slice()], 1)?,
                        None => diag_line(self, &[b"let: ", expr.as_slice(), b": ", m.as_slice()], 1)?,
                    }
                    return Ok(Flow::Next);
                }
                Err(Fail::Nounset(n)) => {
                    diag_line(self, &[b"let: ", expr.as_slice(), b": ", n.as_slice(), b": unbound variable"], 1)?;
                    return Ok(Flow::Next);
                }
                Err(f) => return Err(f),
            }
        }
        self.last_exit = i32::from(last == 0.0);
        Ok(Flow::Next)
    }
}
