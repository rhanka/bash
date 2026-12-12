//! `set` builtin, 27-option table, `-o`/`+o` listings, and bare `set` variable listing (§5.11).
use super::super::expand::number;
use super::super::xform::quote_value;
use super::*;

#[path = "shopt.rs"] mod shopt;
#[path = "errexit.rs"] mod errexit;
#[path = "xtrace.rs"] mod xtrace;
pub(super) use errexit::OptState;
pub(super) use xtrace::{TraceBuf, XtraceState};

pub(self) const SET_OPT_NAMES: &[u8] = b"\
allexport\0braceexpand\0emacs\0errexit\0errtrace\0functrace\0hashall\0histexpand\0\
history\0ignoreeof\0interactive-comments\0keyword\0monitor\0noclobber\0noexec\0\
noglob\0nolog\0notify\0nounset\0onecmd\0physical\0pipefail\0posix\0privileged\0\
verbose\0vi\0xtrace";
/// 0..=11 = effective `ShellOpts` slot; 12 = accepted no-op; 13 = display-only (`history`, `nolog`).
pub(self) const SET_OPT_KIND: [u8; 27] = [
    0, 12, 1, 2, 12, 12, 12, 12, 13, 12, 12, 12, 12, 3, 4, 5, 13, 12, 6, 12, 12, 7, 8, 12, 9, 10, 11,
];
const SET_USAGE: &[u8] = b"set: usage: set [-eux] [+eux] [-o option] [+o option]\n\
Options:\n  -e            Exit immediately if a command exits with non-zero status\n  \
+e            Disable -e\n  -u            Treat unset variables as an error when substituting\n  \
+u            Disable -u\n  -x            Print commands and their arguments as they are executed\n  \
+x            Disable -x\n  -o errexit    Same as -e\n  +o errexit    Disable errexit\n  \
-o nounset    Same as -u\n  +o nounset    Disable nounset\n  \
-o pipefail   Return status of last failing command in pipeline\n  \
+o pipefail   Disable pipefail\n  -o xtrace     Same as -x\n  +o xtrace     Disable xtrace\n";

pub(self) fn nul_next<'a>(rest: &mut &'a [u8]) -> Option<&'a [u8]> {
    if rest.is_empty() { return None; }
    match rest.iter().position(|&b| b == 0) {
        Some(i) => { let s = rest.get(..i).unwrap_or(b""); *rest = rest.get(i.saturating_add(1)..).unwrap_or(b""); Some(s) }
        None => Some(core::mem::take(rest)),
    }
}
pub(super) fn nul_lookup(mut table: &[u8], name: &[u8]) -> Option<usize> {
    let mut i = 0usize;
    while let Some(entry) = nul_next(&mut table) { if entry == name { return Some(i); } i = i.saturating_add(1); }
    None
}
pub(self) fn lookup_set_opt(name: &[u8]) -> Option<u8> { nul_lookup(SET_OPT_NAMES, name).and_then(|i| SET_OPT_KIND.get(i).copied()) }

/// Leading `-x` clusters over `valid` letters: first operand index, bitmask by position in
/// `valid`, and the last valid letter seen. Unknown letters are ignored.
pub(super) fn scan_flags(args: &[KBytes], valid: &[u8]) -> (usize, u32, Option<u8>) {
    let (mut idx, mut mask, mut last) = (0usize, 0u32, None);
    while let Some(a) = args.get(idx) {
        let s = a.as_slice();
        if s == b"--" { idx += 1; break; }
        if s.len() > 1 && s[0] == b'-' {
            for &c in &s[1..] {
                if let Some(bit) = valid.iter().position(|&v| v == c) {
                    mask |= 1 << bit;
                    last = Some(c);
                }
            }
            idx += 1;
            continue;
        }
        break;
    }
    (idx, mask, last)
}
pub(self) fn set_opt_is_on(opts: &ShellOpts, kind: u8) -> bool { kind < 12 && opts.get_eff(kind) }

fn push_dquoted(val: &[u8], out: &mut KBytes) -> Result<(), Fail> {
    out.try_push(b'"')?;
    for &b in val { if matches!(b, b'\\' | b'"' | b'$' | b'`') { out.try_push(b'\\')?; } out.try_push(b)?; }
    Ok(out.try_push(b'"')?)
}

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_set_builtin(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        if args.is_empty() { self.list_set_vars()?; self.last_exit = 0; return Ok(()); }
        let (mut i, mut changed, mut set_pos) = (0usize, false, false);
        while let Some(arg) = args.get(i) {
            let a = arg.as_slice();
            if a == b"--help" { self.write_out(Chan::Stdout, SET_USAGE)?; self.last_exit = 0; return Ok(()); }
            if a == b"--" { i = i.saturating_add(1); set_pos = true; break; }
            if a == b"-" { i = i.saturating_add(1); self.opts.xtrace = false; self.opts.verbose = false; changed = true; set_pos = i < args.len(); break; }
            if a == b"+" { i = i.saturating_add(1); continue; }
            if !matches!(a.first(), Some(b'-' | b'+')) { set_pos = true; break; }
            let enable = a.first() == Some(&b'-');
            i = i.saturating_add(1);
            for &flag in a.get(1..).unwrap_or(b"") {
                if flag == b'o' {
                    let Some(opt) = args.get(i) else { self.list_set_opts(!enable)?; continue; };
                    i = i.saturating_add(1);
                    match lookup_set_opt(opt) {
                        Some(k) if k <= 12 => { if k < 12 { self.opts.set_eff(k, enable); } changed = true; }
                        _ => return self.set_invalid(opt, true),
                    }
                    continue;
                }
                if !self.opts.set_short(flag, enable) { return self.set_invalid(&[if enable { b'-' } else { b'+' }, flag], false); }
                changed = true;
            }
        }
        if set_pos {
            let tail = args.get(i..).unwrap_or(&[]);
            if tail.len() as u64 > self.shell.lim.vals[I_ARRAY_ELEMENTS] { return Err(Fail::Arguments); }
            let mut next = KVec::with_capacity_in(tail.len(), &self.live)?;
            for arg in tail { next.try_push(bytes_in(arg, &self.live)?)?; }
            let old = core::mem::replace(&mut self.params, next).len();
            self.sync_positional_env(old, true)?;
        }
        if changed { self.sync_shellopts()?; }
        self.last_exit = 0;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn write_parts(&mut self, ch: Chan, parts: &[&[u8]]) -> Result<(), Fail> { for p in parts { self.write_out(ch, p)?; } Ok(()) }
    #[inline(never)]
    fn set_invalid(&mut self, arg: &[u8], is_name: bool) -> Result<(), Fail> {
        let suf: &[u8] = if is_name { b": invalid option name\n" } else { b": invalid option\n" };
        if self.opts.posix {
            let mut msg = bytes_in(b"bash: set: ", &self.live)?;
            for p in [arg, suf, SET_USAGE] { msg.try_extend_from_slice(p)?; }
            return Err(Fail::PosixFatal { exit: 1, msg });
        }
        self.write_parts(Chan::Stderr, &[b"bash: set: ", arg, suf, SET_USAGE])?; self.last_exit = 1; Ok(())
    }
    #[inline(never)]
    fn list_set_opts(&mut self, reusable: bool) -> Result<(), Fail> {
        const SPACES: &[u8] = b"                ";
        let (mut rest, mut idx) = (SET_OPT_NAMES, 0usize);
        while let Some(name) = nul_next(&mut rest) {
            let on = set_opt_is_on(&self.opts, SET_OPT_KIND.get(idx).copied().unwrap_or(12)); idx = idx.saturating_add(1);
            if reusable { self.write_parts(Chan::Stdout, &[if on { b"set -o " } else { b"set +o " }, name, b"\n"])?; }
            else { self.write_parts(Chan::Stdout, &[name, SPACES.get(..16usize.saturating_sub(name.len())).unwrap_or(b""), if on { b"on\n" } else { b"off\n" }])?; }
        }
        Ok(())
    }
    #[inline(never)]
    fn list_set_vars(&mut self) -> Result<(), Fail> {
        self.materialize_pipestatus()?;
        let mut names = KVec::new_in(&self.scratch);
        for (n, _) in self.env.iter() { let b = n.bytes(); if identifier(b) && !self.arrays.arrays.contains_key(b) { names.try_push(bytes_in(b, &self.scratch)?)?; } }
        for k in self.arrays.arrays.keys() { if identifier(k) { names.try_push(bytes_in(k, &self.scratch)?)?; } }
        Self::sort_kbytes(names.as_mut_slice());
        let mut line = KBytes::new_in(&self.scratch);
        for name in names.iter() {
            line.clear(); line.try_extend_from_slice(name)?; line.try_push(b'=')?;
            if let Some(arr) = self.arrays.arrays.get(name.as_slice()) {
                line.try_push(b'(')?;
                match arr {
                    ShellArray::Indexed(v) => for (j, (k, val)) in v.iter().enumerate() {
                        if j > 0 { line.try_push(b' ')?; }
                        for p in [b"[".as_slice(), number(*k as i64).bytes(), b"]="] { line.try_extend_from_slice(p)?; }
                        push_dquoted(val, &mut line)?;
                    },
                    ShellArray::Assoc(v) => for (k, val) in v.iter() {
                        for p in [b"[".as_slice(), k, b"]="] { line.try_extend_from_slice(p)?; }
                        push_dquoted(val, &mut line)?; line.try_push(b' ')?;
                    },
                }
                line.try_extend_from_slice(b")\n")?;
            } else if let Some(e) = self.env.get(name.as_slice()) {
                if e.value.iter().all(|&b| b.is_ascii_alphanumeric() || b"_/.-:+,@%".contains(&b)) { line.try_extend_from_slice(&e.value)?; }
                else { quote_value(&e.value, &mut line)?; }
                line.try_push(b'\n')?;
            }
            self.charge_work(1u64.saturating_add((line.len() / BYTE_CHUNK) as u64))?; self.write_out(Chan::Stdout, &line)?;
        }
        Ok(())
    }
}
#[cfg(test)] #[path = "opts_tests.rs"] mod opts_tests;
