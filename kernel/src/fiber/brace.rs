//! Explicit-stack brace expansion (`{a,b}`, nested braces, numeric/char ranges with zero-padding)
//! and tilde expansion (`~`, `~root`, post-brace tilde, and `:`-separated assignment RHS tilde).
#![allow(dead_code)]
use super::syntax::{Ast, BraceItem, Span, WordId, WordPart};
use super::{Fail, Fiber};
use crate::mem::{Budget, KBytes, KVec, MemResult};
use crate::util::{bytes_in, fmt_in, Env};
use core::fmt::Write;

pub(crate) enum BracePiece {
    Part(WordPart),
    RangeText(KBytes),
}

pub(crate) fn word_has_brace(ast: &Ast, word: WordId) -> bool {
    ast.parts[ast.words[word.0 as usize].parts.range()]
        .iter()
        .any(|p| matches!(p, WordPart::BraceExpand(_)))
}

struct PartialBranch {
    done: KVec<BracePiece>,
    /// Remaining `WordPart`s in reverse order so `.pop()` yields left-to-right.
    pending: KVec<WordPart>,
}

fn clone_done(src: &KVec<BracePiece>, b: &Budget) -> MemResult<KVec<BracePiece>> {
    let mut out = KVec::with_capacity_in(src.len(), b)?;
    for p in src.iter() {
        match p {
            BracePiece::Part(wp) => out.try_push(BracePiece::Part(*wp))?,
            BracePiece::RangeText(bytes) => out.try_push(BracePiece::RangeText(bytes_in(bytes, b)?))?,
        }
    }
    Ok(out)
}

fn clone_parts(src: &KVec<WordPart>, extra: usize, b: &Budget) -> MemResult<KVec<WordPart>> {
    let mut out = KVec::with_capacity_in(src.len() + extra, b)?;
    out.try_extend_from_slice(src)?;
    Ok(out)
}

/// Expands all unquoted `WordPart::BraceExpand` nodes in `word` iteratively (zero Rust recursion),
/// preserving non-brace `WordPart`s unevaluated so side effects (`$((++i))`) run once per branch.
pub(crate) fn expand_brace_word(
    ast: &Ast,
    word: WordId,
    max_results: u64,
    max_str_len: u64,
    budget: &Budget,
    work: &mut impl FnMut(u64) -> Result<(), Fail>,
) -> Result<KVec<KVec<BracePiece>>, Fail> {
    let mut results: KVec<KVec<BracePiece>> = KVec::new_in(budget);
    let mut stack: KVec<PartialBranch> = KVec::new_in(budget);
    let parts = &ast.parts[ast.words[word.0 as usize].parts.range()];
    let mut init_pending = KVec::with_capacity_in(parts.len(), budget)?;
    for &p in parts.iter().rev() {
        init_pending.try_push(p)?;
    }
    stack.try_push(PartialBranch {
        done: KVec::new_in(budget),
        pending: init_pending,
    })?;
    let mut ops: u64 = 0;

    while let Some(mut branch) = stack.pop() {
        let mut split = false;
        while let Some(part) = branch.pending.pop() {
            work(1)?;
            if let WordPart::BraceExpand(span) = part {
                let items = &ast.brace_items[span.range()];
                if items.len() == 1 {
                    if let BraceItem::Range {
                        start_num,
                        end_num,
                        start_char,
                        end_char,
                        step,
                        raw,
                    } = items[0]
                    {
                        let generated = expand_range(
                            ast.bytes(raw),
                            start_num,
                            end_num,
                            start_char,
                            end_char,
                            step,
                            max_results,
                            &mut ops,
                            max_str_len,
                            budget,
                        )?;
                        // Push in reverse so first element is popped & evaluated first.
                        for text in generated.iter().rev() {
                            let mut done = clone_done(&branch.done, budget)?;
                            done.try_push(BracePiece::RangeText(bytes_in(text, budget)?))?;
                            let pending = clone_parts(&branch.pending, 0, budget)?;
                            stack.try_push(PartialBranch { done, pending })?;
                        }
                        split = true;
                        break;
                    }
                }
                // Comma list: push each alternative word in reverse order.
                for &item in items.iter().rev() {
                    ops = ops.saturating_add(1);
                    if ops > max_results {
                        return Err(Fail::BraceLimit(max_results));
                    }
                    if let BraceItem::Word(item_word) = item {
                        let ip = &ast.parts[ast.words[item_word.0 as usize].parts.range()];
                        let done = clone_done(&branch.done, budget)?;
                        let mut pending = clone_parts(&branch.pending, ip.len(), budget)?;
                        for &p in ip.iter().rev() {
                            pending.try_push(p)?;
                        }
                        stack.try_push(PartialBranch { done, pending })?;
                    }
                }
                split = true;
                break;
            }
            branch.done.try_push(BracePiece::Part(part))?;
        }
        if !split {
            if results.len() as u64 >= max_results {
                return Err(Fail::BraceLimit(max_results));
            }
            results.try_push(branch.done)?;
        }
    }
    Ok(results)
}

fn bound_pad(s: &[u8]) -> usize {
    let digits = s.strip_prefix(b"-").or_else(|| s.strip_prefix(b"+")).unwrap_or(s);
    if digits.len() >= 2 && digits[0] == b'0' {
        digits.len()
    } else {
        0
    }
}

#[allow(clippy::too_many_arguments)]
fn expand_range(
    raw: &[u8],
    start_num: Option<i64>,
    end_num: Option<i64>,
    start_char: Option<u8>,
    end_char: Option<u8>,
    step: Option<i64>,
    max_results: u64,
    ops: &mut u64,
    max_str_len: u64,
    budget: &Budget,
) -> Result<KVec<KBytes>, Fail> {
    let mut out = KVec::new_in(budget);
    if let (Some(a), Some(b)) = (start_num, end_num) {
        let inner = raw.strip_prefix(b"{").and_then(|s| s.strip_suffix(b"}")).unwrap_or(raw);
        let (s_str, e_str) = split_range_bounds(inner);
        let pad_width = bound_pad(s_str).max(bound_pad(e_str));
        if pad_width as u64 > max_str_len {
            return Err(Fail::StringLength);
        }
        let mag: i128 = match step {
            None | Some(0) => 1,
            Some(s) => s.unsigned_abs() as i128,
        };
        let a = a as i128;
        let b = b as i128;
        let dir = if a <= b { mag } else { -mag };
        let mut cur = a;
        loop {
            *ops = ops.saturating_add(1);
            if *ops > max_results {
                return Err(Fail::BraceLimit(max_results));
            }
            let s = if pad_width > 0 {
                let abs = cur.unsigned_abs();
                if cur < 0 {
                    fmt_in(budget, |w| write!(w, "-{abs:0pad_width$}"))?
                } else {
                    fmt_in(budget, |w| write!(w, "{abs:0pad_width$}"))?
                }
            } else {
                fmt_in(budget, |w| write!(w, "{cur}"))?
            };
            if s.len() as u64 > max_str_len {
                return Err(Fail::StringLength);
            }
            out.try_push(s.into_bytes())?;
            let next = cur + dir;
            if (dir > 0 && next > b) || (dir < 0 && next < b) {
                break;
            }
            cur = next;
        }
        return Ok(out);
    }
    if let (Some(sc), Some(ec)) = (start_char, end_char) {
        if sc.is_ascii_lowercase() != ec.is_ascii_lowercase() {
            return Err(Fail::BraceSeq(bytes_in(raw, budget)?));
        }
        let mag: i32 = match step {
            None | Some(0) => 1,
            Some(s) => s.unsigned_abs().min(256) as i32,
        };
        let s_i = sc as i32;
        let e_i = ec as i32;
        let dir = if s_i <= e_i { mag } else { -mag };
        let mut cur = s_i;
        loop {
            *ops = ops.saturating_add(1);
            if *ops > max_results {
                return Err(Fail::BraceLimit(max_results));
            }
            out.try_push(bytes_in(&[cur as u8], budget)?)?;
            let next = cur + dir;
            if (dir > 0 && next > e_i) || (dir < 0 && next < e_i) {
                break;
            }
            cur = next;
        }
    }
    Ok(out)
}

fn split_range_bounds(inner: &[u8]) -> (&[u8], &[u8]) {
    let Some(first) = find_dd(inner) else {
        return (b"", b"");
    };
    let s1 = &inner[..first];
    let rest = &inner[first + 2..];
    let s2 = match find_dd(rest) {
        Some(sec) => &rest[..sec],
        None => rest,
    };
    (s1, s2)
}

fn find_dd(s: &[u8]) -> Option<usize> {
    let mut i = 0;
    while i + 1 < s.len() {
        if s[i] == b'.' && s[i + 1] == b'.' {
            return Some(i);
        }
        i += 1;
    }
    None
}
