//! Syntax diagnostic classification for the candidate compiler.
//! All errors are detected before execution begins (no mid-execution abort).
use super::compile::End;

/// Maps an open compound frame kind to the shipped `Expected <X>, got <GOT>` message.
pub(super) fn close_err(top: u8, line: u32, col: u32, got: &[u8]) -> Option<End> {
    let msg: &'static [u8] = match (top, got) {
        (0, b"RBRACE") => b"Expected RPAREN, got RBRACE",
        (0, b"FI") => b"Expected RPAREN, got FI",
        (0, b"DONE") => b"Expected RPAREN, got DONE",
        (1 | 13, b"RPAREN") => b"Expected RBRACE, got RPAREN",
        (1 | 13, b"FI") => b"Expected RBRACE, got FI",
        (1 | 13, b"DONE") => b"Expected RBRACE, got DONE",
        (2, b"RBRACE") => b"Expected THEN, got RBRACE",
        (2, b"RPAREN") => b"Expected THEN, got RPAREN",
        (2, b"SEMICOLON") => b"Expected THEN, got SEMICOLON",
        (3, b"RBRACE") => b"Expected FI, got RBRACE",
        (3, b"RPAREN") => b"Expected FI, got RPAREN",
        (3, b"DONE") => b"Expected FI, got DONE",
        (4, b"RBRACE") => b"Expected DO, got RBRACE",
        (4, b"RPAREN") => b"Expected DO, got RPAREN",
        (4, b"SEMICOLON") => b"Expected DO, got SEMICOLON",
        (5, b"RBRACE") => b"Expected DONE, got RBRACE",
        (5, b"RPAREN") => b"Expected DONE, got RPAREN",
        (5, b"FI") => b"Expected DONE, got FI",
        _ => return None,
    };
    Some(End::Syntax(line, col, msg))
}

/// Checks whether an unquoted `{` word piece has no brace-expansion syntax (`,` or `..`).
/// Scans at most `lex::SCAN_STEP` bytes so per-poll work stays bounded.
pub(super) fn is_literal_brace(src: &[u8]) -> bool {
    let mut depth = 0u32;
    let (mut has_op, mut closed) = (false, false);
    for (i, &b) in src.iter().enumerate() {
        if i >= super::lex::SCAN_STEP { return false; }
        match b {
            b'{' => depth += 1,
            b'}' if depth > 0 => {
                depth -= 1;
                if depth == 0 { closed = true; break; }
            }
            b',' if depth >= 1 => has_op = true,
            b'.' if depth >= 1 && src.get(i + 1) == Some(&b'.') => has_op = true,
            _ => {}
        }
    }
    !closed || !has_op
}
