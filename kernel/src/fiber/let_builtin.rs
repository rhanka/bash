//! `let [expr ...]` (§5.2): each argument is one arithmetic expression evaluated
//! left to right by the existing evaluator (`eval_arith_str`, the `$(( ))` /
//! `(( ))` entry point). Errors stop evaluation; evaluator messages are
//! re-prefixed `bash: let: <expr>: `.
use super::*;

/// The error token of an evaluator payload of the form `syntax error in
/// expression (error token is "<tok>")`. The recorded `let` diagnostic
/// reshapes that payload to `<tok>: syntax error: invalid arithmetic
/// operator (error token is "<tok>")` (§5.2.2, snapshot wins); the caller
/// emits it from parts so no shaped copy is allocated.
fn arith_tok(m: &[u8]) -> Option<&[u8]> {
    m.strip_prefix(b"syntax error in expression (error token is \"".as_slice())
        .and_then(|t| t.strip_suffix(b"\")".as_slice()))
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
                    match arith_tok(&m) {
                        Some(t) => self.diag(&[b"let: ", expr.as_slice(), b": ", t, b": syntax error: invalid arithmetic operator (error token is \"", t, b"\")"], 1)?,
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
