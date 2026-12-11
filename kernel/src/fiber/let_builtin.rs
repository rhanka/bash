//! `let [expr ...]` (§5.2): each argument is one arithmetic expression evaluated
//! left to right by the existing evaluator (`eval_arith_str`, the `$(( ))` /
//! `(( ))` entry point). Errors stop evaluation; evaluator messages are
//! re-prefixed `bash: let: <expr>: `.
use super::*;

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
    let mut out = KBytes::new_in(budget);
    out.try_extend_from_slice(tok)?;
    out.try_extend_from_slice(b": syntax error: invalid arithmetic operator (error token is \"")?;
    out.try_extend_from_slice(tok)?;
    out.try_extend_from_slice(b"\")")?;
    Ok(Some(out))
}

/// The quote character (`"` or `'`) left open at the end of `s`, or 0.
/// A backslash escapes the next byte outside single quotes. The reference
/// lexer reaches an unterminated quote before any parser error
/// (`let-quote-token`), so `let` reports it before evaluating.
fn open_quote(s: &[u8]) -> u8 {
    let (mut q, mut i) = (0u8, 0usize);
    while i < s.len() {
        let c = s[i];
        i += 1;
        match q {
            b'\'' => {
                if c == b'\'' {
                    q = 0;
                }
            }
            b'"' => {
                if c == b'\\' {
                    i += 1;
                } else if c == b'"' {
                    q = 0;
                }
            }
            _ => {
                if c == b'\\' {
                    i += 1;
                } else if c == b'"' || c == b'\'' {
                    q = c;
                }
            }
        }
    }
    q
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
            self.diag(&[b"let: expression expected"], 1)?;
            return Ok(Flow::Next);
        }
        let mut last = 0.0f64;
        for expr in rest {
            self.charge_work(1 + (expr.len() / BYTE_CHUNK) as u64)?;
            let open = open_quote(expr.as_slice());
            if open != 0 {
                let q = [open];
                self.diag(&[b"let: ", expr.as_slice(), b": line 1: unexpected EOF while looking for matching `", &q, b"'"], 1)?;
                return Ok(Flow::Next);
            }
            match self.eval_arith_str(expr) {
                Ok(v) => last = v,
                Err(Fail::Arith(m)) => {
                    match shape_arith_msg(&m, &self.live)? {
                        Some(s) => self.diag(&[b"let: ", expr.as_slice(), b": ", s.as_slice()], 1)?,
                        None => self.diag(&[b"let: ", expr.as_slice(), b": ", m.as_slice()], 1)?,
                    }
                    return Ok(Flow::Next);
                }
                Err(Fail::Nounset(n)) => {
                    self.diag(&[b"let: ", expr.as_slice(), b": ", n.as_slice(), b": unbound variable"], 1)?;
                    return Ok(Flow::Next);
                }
                Err(f) => return Err(f),
            }
        }
        self.last_exit = i32::from(last == 0.0);
        Ok(Flow::Next)
    }
}
