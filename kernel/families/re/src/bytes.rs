//! Byte search over one line of input, as `grep` performs it.

use crate::regex::{char_matches_icase, decode_scalar};

/// The first occurrence of `needle` at or after `start`, or `None`.
pub fn find_bytes(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    let Some(&first) = needle.first() else { return Some(start) };
    if needle.len() > haystack.len().saturating_sub(start) {
        return None;
    }
    let last = haystack.len() - needle.len();
    let mut i = start;
    while i <= last {
        if haystack.get(i) == Some(&first) && haystack.get(i..i + needle.len()) == Some(needle) {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// True when `haystack` holds `needle`, folding case the way the regex engine folds it.
pub fn contains_icase(haystack: &[u8], needle: &[u8]) -> bool {
    let Some(&first) = needle.first() else { return true };
    if needle.is_ascii() {
        if needle.len() > haystack.len() {
            return false;
        }
        let (lo, hi, last) = (first.to_ascii_lowercase(), first.to_ascii_uppercase(), haystack.len() - needle.len());
        let mut i = 0;
        while i <= last {
            let Some(&c) = haystack.get(i) else { break };
            if (c == lo || c == hi)
                && haystack.get(i..i + needle.len()).is_some_and(|s| s.eq_ignore_ascii_case(needle))
            {
                return true;
            }
            i += 1;
        }
        return false;
    }
    let mut h_pos = 0;
    while h_pos < haystack.len() {
        let (mut hi, mut ni, mut ok) = (h_pos, 0, true);
        while ni < needle.len() {
            if hi >= haystack.len() {
                ok = false;
                break;
            }
            let ((nc, nl), (hc, hl)) = (decode_scalar(needle, ni), decode_scalar(haystack, hi));
            if !char_matches_icase(nc, hc) {
                ok = false;
                break;
            }
            ni += nl;
            hi += hl;
        }
        if ok {
            return true;
        }
        h_pos += decode_scalar(haystack, h_pos).1;
    }
    false
}
