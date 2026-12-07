//! `trap` builtin command parsing and display formatting (L5-7, §5.8.5 item 1).
use super::trap::{parse_sig, sig_name, SIG_ERR, SIG_EXIT, SIG_SLOTS};
use super::*;
use crate::mem::MemError;

#[inline(never)]
fn fmt_trap_line(out: &mut KBytes, sig: u8, action: &[u8]) -> Result<(), MemError> {
    out.try_extend_from_slice(b"trap -- '")?;
    for &b in action {
        if b == b'\'' { out.try_extend_from_slice(b"'\\''")?; } else { out.try_push(b)?; }
    }
    let pre: &[u8] = if sig == SIG_EXIT || sig == SIG_ERR { b"' " } else { b"' SIG" };
    out.try_extend_from_slice(pre)?;
    out.try_extend_from_slice(sig_name(sig))?;
    out.try_extend_from_slice(b"\n")
}

impl Fiber {
    /// `trap [-lp] [[arg] signal_spec ...]` (§5.8.5 item 1).
    #[inline(never)]
    pub(super) fn exec_trap(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let (mut idx, mut flags) = (0usize, 0u8);
        while let Some(arg) = args.get(idx) {
            let b = arg.as_slice();
            if b == b"--" { idx = idx.wrapping_add(1); break; }
            if b.len() < 2 || b.first() != Some(&b'-') { break; }
            for &ch in b.get(1..).unwrap_or(&[]) {
                if ch == b'l' { flags |= 1; }
                else if ch == b'p' { flags |= 2; }
                else {
                    return self.diag(&[
                        b"trap: ", &[b'-', ch], b": invalid option\ntrap: usage: trap [-lp] [[arg] signal_spec ...]",
                    ], 2);
                }
            }
            idx = idx.wrapping_add(1);
        }
        let ops = args.get(idx..).unwrap_or(&[]);
        let mut out = KBytes::new_in(&self.live);
        let mut failed = false;
        let show = flags != 0 || ops.is_empty();
        if flags & 1 != 0 {
            let mut n = 1u8;
            while n <= 31 {
                let hdr = [if n < 10 { b' ' } else { b'0' + n / 10 }, b'0' + n % 10, b')', b' ', b'S', b'I', b'G'];
                out.try_extend_from_slice(&hdr)?;
                out.try_extend_from_slice(sig_name(n))?;
                out.try_extend_from_slice(if n % 5 == 0 || n == 31 { b"\n" } else { b"\t" })?;
                n = n.wrapping_add(1);
            }
        } else if show && ops.is_empty() {
            for sig in 0..SIG_SLOTS {
                if let Some(act) = self.traps.display_get(sig as u8) { fmt_trap_line(&mut out, sig as u8, act)?; }
            }
        } else {
            let (action, skip) = if show {
                (None, 0)
            } else {
                let first = ops.first().map_or(&[][..], KBytes::as_slice);
                let reset = first == b"-" || (!first.is_empty() && first.iter().all(u8::is_ascii_digit)) || ops.len() == 1;
                if reset { (None, usize::from(first == b"-")) } else { (Some(first), 1) }
            };
            for spec in ops.get(skip..).unwrap_or(&[]) {
                match parse_sig(spec) {
                    Some(sig) if show => {
                        if let Some(act) = self.traps.display_get(sig) { fmt_trap_line(&mut out, sig, act)?; }
                    }
                    Some(sig) => self.traps.set_trap(sig, action, self.vm.call_depth, &self.live)?,
                    None => {
                        self.diag(&[b"trap: ", spec, b": invalid signal specification"], 1)?;
                        failed = true;
                    }
                }
            }
        }
        if !out.is_empty() { self.write_out(Chan::Stdout, &out)?; }
        self.last_exit = i32::from(failed);
        Ok(())
    }
}
