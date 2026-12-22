//! Streaming UTF-8 validation, scalar counting, and BOM detection across chunk boundaries.

#[derive(Clone, Copy)]
pub(crate) struct Utf8Scan {
    carry: [u8; 4],
    carry_len: u8,
    valid: bool,
    scalars: u64,
    bom: [u8; 3],
    seen: u8,
}

impl Utf8Scan {
    pub(crate) const fn new() -> Self {
        Self { carry: [0; 4], carry_len: 0, valid: true, scalars: 0, bom: [0; 3], seen: 0 }
    }

    pub(crate) fn step(&mut self, slice: &[u8]) {
        let mut bi = 0usize;
        while self.seen < 3 {
            let Some(&b) = slice.get(bi) else { break; };
            if let Some(slot) = self.bom.get_mut(self.seen as usize) { *slot = b; }
            self.seen = self.seen.saturating_add(1);
            bi = bi.saturating_add(1);
        }
        if !self.valid || slice.is_empty() { return; }
        for &b in slice {
            if (b & 0xC0) != 0x80 { self.scalars = self.scalars.saturating_add(1); }
        }
        let mut rest = slice;
        if self.carry_len > 0 {
            let need = match self.carry[0] {
                0xC2..=0xDF => 2usize,
                0xE0..=0xEF => 3usize,
                0xF0..=0xF4 => 4usize,
                _ => { self.valid = false; return; }
            };
            let clen = self.carry_len as usize;
            let take = need.saturating_sub(clen).min(rest.len());
            if let (Some(dst), Some(src)) = (self.carry.get_mut(clen..clen.saturating_add(take)), rest.get(..take)) {
                dst.copy_from_slice(src);
            }
            let total = clen.saturating_add(take);
            if total < need {
                if let Err(e) = core::str::from_utf8(self.carry.get(..total).unwrap_or(b"")) {
                    if e.error_len().is_some() { self.valid = false; return; }
                }
                self.carry_len = total as u8;
                return;
            }
            if core::str::from_utf8(self.carry.get(..need).unwrap_or(b"")).is_err() {
                self.valid = false;
                return;
            }
            self.carry_len = 0;
            rest = rest.get(take..).unwrap_or(b"");
        }
        if let Err(e) = core::str::from_utf8(rest) {
            if e.error_len().is_some() {
                self.valid = false;
                return;
            }
            let tail = rest.get(e.valid_up_to()..).unwrap_or(b"");
            for (dst, &src) in self.carry.iter_mut().zip(tail.iter()) { *dst = src; }
            self.carry_len = tail.len() as u8;
        }
    }

    /// Returns `(is_valid_utf8, starts_with_bom, scalar_count_excluding_leading_bom)`.
    pub(crate) fn finish(&self, total_bytes: u64) -> (bool, bool, u64) {
        let is_utf8 = self.valid && self.carry_len == 0;
        let has_bom = is_utf8 && self.seen == 3 && self.bom == [0xEF, 0xBB, 0xBF];
        let chars = if is_utf8 { self.scalars.saturating_sub(u64::from(has_bom)) } else { total_bytes };
        (is_utf8, has_bom, chars)
    }
}

/// UTF-16 unit count of the lossy UTF-8 view: scalars by UTF-16 units, invalid bytes by 1 each.
pub(crate) fn utf16_len(bytes: &[u8]) -> u64 {
    if bytes.is_ascii() {
        return bytes.len() as u64;
    }
    bytes
        .utf8_chunks()
        .map(|c| c.valid().encode_utf16().count() as u64 + c.invalid().len() as u64)
        .sum()
}

/// Byte length of the first scalar in `s`, or 1 when `s` is empty or starts with an invalid byte.
pub(crate) fn next_char_len(s: &[u8]) -> usize {
    match s.utf8_chunks().next() {
        Some(chunk) if !chunk.valid().is_empty() => chunk.valid().chars().next().map_or(1, char::len_utf8),
        _ => 1,
    }
}

pub(crate) fn is_cased(c: char) -> bool { c.is_lowercase() || c.is_uppercase() || c.to_lowercase().next() != Some(c) }

pub(crate) fn is_case_ignorable(c: char) -> bool {
    // Combining marks, modifier letters/symbols, format chars and mid-word
    // punctuation of Unicode's Final_Sigma condition (probed blocks).
    matches!(c, '\'' | '\u{2019}' | '\u{00B7}' | '\u{0387}' | '\u{2027}' | ':' | '.'
        | '^' | '`' | '\u{00A8}' | '\u{00AF}' | '\u{00B4}' | '\u{00B8}'
        | '\u{02B0}'..='\u{02FF}' | '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}'
        | '\u{1DC0}'..='\u{1DFF}' | '\u{20D0}'..='\u{20FF}' | '\u{FE00}'..='\u{FE0F}'
        | '\u{200C}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
        | '\u{FEFF}' | '\u{FE20}'..='\u{FE2F}'
        | '\u{0483}'..='\u{0489}' | '\u{0591}'..='\u{05BD}' | '\u{05BF}'
        | '\u{05C1}'..='\u{05C2}' | '\u{05C4}'..='\u{05C7}'
        | '\u{0610}'..='\u{061A}' | '\u{064B}'..='\u{065F}' | '\u{0670}'
        | '\u{06D6}'..='\u{06DC}' | '\u{06DF}'..='\u{06E4}' | '\u{06E7}'..='\u{06E8}'
        | '\u{06EA}'..='\u{06ED}' | '\u{0900}'..='\u{0903}' | '\u{093A}' | '\u{093C}'
        | '\u{0941}'..='\u{0948}' | '\u{094D}' | '\u{0951}'..='\u{0957}'
        | '\u{0962}'..='\u{0963}' | '\u{0E31}' | '\u{0E34}'..='\u{0E3A}'
        | '\u{0E47}'..='\u{0E4E}')
}
