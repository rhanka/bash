//! Explicit-stack brace expansion (`{a,b}`, nested braces, numeric/char ranges with zero-padding)
//! and tilde expansion (`~`, `~root`, post-brace tilde, and `:`-separated assignment RHS tilde).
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
#[inline(never)]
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

/// Expands a single tilde prefix (`~` -> `HOME ?? "/home/user"`, `~root` -> `"/root"`,
/// other `~user` -> literal `"~user"`).
pub(crate) fn expand_tilde_user(env: &Env, user: Option<&[u8]>, out: &mut KBytes) -> MemResult<()> {
    match user {
        None | Some(b"") => {
            let home = env.get(b"HOME").map_or(b"/home/user".as_slice(), |e| &e.value);
            out.try_extend_from_slice(home)
        }
        Some(b"root") => out.try_extend_from_slice(b"/root"),
        Some(u) => {
            out.try_push(b'~')?;
            out.try_extend_from_slice(u)
        }
    }
}

/// Applies post-brace tilde expansion when a brace-generated word starts with unquoted `~`.
pub(crate) fn apply_post_brace_tilde(
    fiber: &mut Fiber,
    word: &mut KBytes,
    unquoted_prefix_len: usize,
) -> Result<(), Fail> {
    if unquoted_prefix_len == 0 || word.first() != Some(&b'~') {
        return Ok(());
    }
    let slash = word.iter().position(|&b| b == b'/').unwrap_or(word.len());
    if slash > unquoted_prefix_len {
        return Ok(());
    }
    fiber.hit_coverage("bash:expansion:tilde")?;
    let user = &word[1..slash];
    let mut replaced = KBytes::with_capacity_in(word.len() + 16, &fiber.live)?;
    let u = if user.is_empty() { None } else { Some(user) };
    expand_tilde_user(&fiber.env, u, &mut replaced)?;
    replaced.try_extend_from_slice(&word[slash..])?;
    *word = replaced;
    Ok(())
}

/// Reconstructs a `WordPart::BraceExpand` literally (iterative, zero Rust recursion).
pub(crate) fn reconstruct_brace_literal(
    ast: &Ast,
    span: Span,
    budget: &Budget,
    out: &mut KBytes,
) -> MemResult<()> {
    enum Step {
        Byte(u8),
        Span(Span),
        Part(WordPart),
    }
    let mut stack = KVec::new_in(budget);
    stack.try_push(Step::Span(span))?;
    while let Some(step) = stack.pop() {
        match step {
            Step::Byte(b) => out.try_push(b)?,
            Step::Span(sp) => {
                let items = &ast.brace_items[sp.range()];
                if items.len() == 1 {
                    if let BraceItem::Range { raw, .. } = items[0] {
                        out.try_extend_from_slice(ast.bytes(raw))?;
                        continue;
                    }
                }
                out.try_push(b'{')?;
                stack.try_push(Step::Byte(b'}'))?;
                for (idx, &item) in items.iter().enumerate().rev() {
                    if let BraceItem::Word(w) = item {
                        for &p in ast.parts[ast.words[w.0 as usize].parts.range()].iter().rev() {
                            stack.try_push(Step::Part(p))?;
                        }
                    }
                    if idx > 0 {
                        stack.try_push(Step::Byte(b','))?;
                    }
                }
            }
            Step::Part(p) => match p {
                WordPart::Literal(s)
                | WordPart::SingleQuoted(s)
                | WordPart::AnsiCQuoted(s)
                | WordPart::Escaped(s)
                | WordPart::Glob { pattern: s } => out.try_extend_from_slice(ast.bytes(s))?,
                WordPart::BraceExpand(sub) => stack.try_push(Step::Span(sub))?,
                _ => {}
            },
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::fiber::{Fiber, Opts, Status, Step};
    use crate::fs::Vfs;
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell};

    const CEIL: u64 = 1 << 30;

    fn run_cfg(
        script: &str,
        env: &[(&[u8], &[u8], bool)],
        overrides: &[(&str, u64)],
    ) -> (crate::fiber::ExecResult, std::string::String, std::string::String) {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
        let cfg = Config { profile: 0, overrides, env, ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
        let res = loop {
            match f.run(200_000) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => panic!("unexpected host call"),
            }
        };
        let mut out = std::vec::Vec::new();
        f.drain_output(false, 65536, |c| out.extend_from_slice(c));
        let mut err = std::vec::Vec::new();
        f.drain_output(true, 65536, |c| err.extend_from_slice(c));
        (res, std::string::String::from_utf8_lossy(&out).into_owned(), std::string::String::from_utf8_lossy(&err).into_owned())
    }

    fn run(script: &str) -> (crate::fiber::ExecResult, std::string::String, std::string::String) {
        run_cfg(script, &[(b"HOME", b"/home/u", true)], &[])
    }

    #[test]
    fn brace_comma_lists_and_cartesian() {
        let (r, out, _) = run("echo {a,b}{1,2}");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "a1 a2 b1 b2\n");
    }

    #[test]
    fn brace_nested_and_deferred_side_effects() {
        let (r, out, _) = run("i=0; echo pre{a,{b,c}}post {x,y}$((++i))");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "preapost prebpost precpost x1 y2\n");
        assert_eq!(r.env.get(b"i").unwrap().value.as_slice(), b"2");
    }

    #[test]
    fn brace_numeric_ascending_descending_step() {
        let (r, out, _) = run("echo {1..5} {5..1..2} {5..1..-2} {1..4..0}");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "1 2 3 4 5 5 3 1 5 3 1 1 2 3 4\n");
    }

    #[test]
    fn brace_zero_padding_positive_negative_and_mixed_sign() {
        let (r, out, _) = run("echo {01..04} {-01..-03} {-01..03}");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "01 02 03 04 -01 -02 -03 -01 00 01 02 03\n");
    }

    #[test]
    fn brace_char_sequences_and_cross_case_error() {
        let (r, out, err) = run("echo {a..e} {e..a..2}; echo {z..A}; echo after:$?");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "a b c d e e c a\nafter:1\n");
        assert_eq!(err, "bash: {z..A}: invalid sequence\n");
    }

    #[test]
    fn brace_max_results_cap_exits_126() {
        let (r, _, err) = run_cfg("echo {1..20}", &[], &[("maxBraceExpansionResults", 5)]);
        assert_eq!(r.exit, 126);
        assert_eq!(r.status, Status::LimitExceeded);
        assert_eq!(r.limit_name.as_deref(), Some("maxBraceExpansionResults"));
        assert!(err.contains("brace_operations work limit exceeded (5)"));
    }

    #[test]
    fn tilde_home_root_unknown_and_quotes() {
        let (r, out, _) = run("echo ~ ~/dir ~root ~root/x ~unknown \"~\"");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "/home/u /home/u/dir /root /root/x ~unknown ~\n");
    }

    #[test]
    fn tilde_unset_and_empty_home() {
        let (_, out1, _) = run_cfg("echo ~", &[], &[]);
        assert_eq!(out1, "/home/user\n");
        let (_, out2, _) = run_cfg("HOME=''; echo [~] [~/a]", &[(b"HOME", b"/h", true)], &[]);
        assert_eq!(out2, "[~] [~/a]\n");
        let (_, out3, _) = run_cfg("HOME=''; echo ~ ~/a", &[(b"HOME", b"/h", true)], &[]);
        assert_eq!(out3, " /a\n");
    }

    #[test]
    fn tilde_colon_assign_rhs_and_post_brace() {
        let (r, out, _) = run("p=~/a:~/b:~root/c; echo \"$p\" {~,~/sub} ~{/src,root}");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "/home/u/a:/home/u/b:/root/c /home/u /home/u/sub /home/u/src /root\n");
    }

    #[test]
    fn tilde_on_every_colon_segment_when_the_value_starts_with_tilde() {
        let (r, out, _) = run("y=~:~; z=~root:~/b; echo \"$y $z\" ~:x");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "/home/u:/home/u /root:/home/u/b ~:x\n");
    }

    #[test]
    fn array_literal_indexed_sparse_append_assoc_and_brace_suppression() {
        let (r, out, _) = run("a=(one two [5]=five); a+=(six); declare -A m=([k1]=v1 ['k 2']={a,b}); m[k3]=v3; echo \"${a[0]}|${a[1]}|${a[5]}|${a[6]}|${m[k1]}|${m['k 2']}|${m[k3]}\"");
        assert_eq!(r.exit, 0);
        assert_eq!(out, "one|two|five|six|v1|{a,b}|v3\n");
    }
}
