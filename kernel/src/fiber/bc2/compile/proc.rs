//! The `$(< file)` shorthand target and its compile-time admission.
use super::*;

// `(< file)` with a plain literal target: the offsets of `<`, the target end and the closing parenthesis.
// It inspects one scan step at most; a longer form compiles as a capture child, which rejects it.
pub(super) fn shorthand(rest: &[u8]) -> Option<(usize, usize, usize)> {
    let rest = rest.get(..lex::SCAN_STEP).unwrap_or(rest);
    let blank = |mut i: usize| { while matches!(rest.get(i), Some(b' ' | b'\t')) { i += 1; } i };
    let lt = blank(1);
    if rest.get(lt) != Some(&b'<') { return None; }
    let (s, mut e) = (blank(lt + 1), blank(lt + 1));
    while rest.get(e).is_some_and(|&c| c.is_ascii_alphanumeric() || b"._-+,/@%:".contains(&c)) { e += 1; }
    let close = blank(e);
    (e > s && rest.get(close) == Some(&b')')).then_some((lt, e, close))
}

// Only a VFS file is read in place: `/dev` and host-mount targets are not modelled.
pub(super) fn shorthand_bad(target: &[u8], shell: &Shell, cwd: &[u8]) -> bool {
    shell.root.resolve(cwd, target).map_or(true, |p| p.starts_with(b"/dev/") || shell.root.resolve_host_mount(&p).is_some())
}
