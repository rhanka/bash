//! Shell builtin classification and function source lookup for `bc2` (SZ-BC2 S7a).
//! Execution reuses `vm.rs`'s native builtin, wrapper and help services.
use super::*;

// Builtins executed directly via `run_builtin_io` -> `try_shell_builtin`.
pub(in crate::fiber) fn is_io_builtin(name: &[u8]) -> bool {
    matches!(
        name,
        b":" | b"true" | b"false" | b"[" | b"test" | b"set" | b"exit" | b"unset" | b"return"
            | b"shopt" | b"cd" | b"shift" | b"wait" | b"dirs" | b"pushd" | b"popd"
            | b"let" | b"getopts" | b"read" | b"mapfile" | b"readarray" | b"type"
            | b"declare" | b"typeset" | b"local" | b"export" | b"readonly" | b"trap"
            | b"compgen" | b"complete" | b"compopt" | b"history"
    )
}

// Builtins admitted in `bc2` command position (including kernel commands and wrappers).
pub(super) fn is_admitted(name: &[u8]) -> bool {
    is_io_builtin(name) || matches!(name, b"echo" | b"printf" | b"pwd" | b"help" | b"command" | b"builtin")
}

// Wrapper builtins peeled by `dispatch_builtins::peel_wrappers` in S7a (`exec` stays out).
pub(in crate::fiber) fn is_wrapper(name: &[u8]) -> bool {
    matches!(name, b"command" | b"builtin")
}

impl Fiber {
    pub(in crate::fiber) fn bc_mark_return(&mut self, args: &[KBytes]) {
        self.vm.bc.run.ret = (!self.vm.bc.run.calls.is_empty() || self.bc_in_fn_trap()) && dispatch::func::ret_ok(args);
    }

    /// Formats a `bc2`-defined function body for `type <name>`.
    pub(in crate::fiber) fn bc_fn_source(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let Some((body_pc, u, swap)) = self.bc_fn_loc(name) else { return Ok(None); };
        let m = &self.vm.bc;
        let (sp, p) = match swap.and_then(|i| m.traps.get(i)) {
            Some(tf) if u == tf.unit => (Some(tf.fn_spans.as_slice()), Some(&tf.pool)),
            Some(tf) => (tf.units.get(u as usize).and_then(|o| o.as_ref().map(|x| x.2.as_slice())), tf.units.get(u as usize).and_then(|o| o.as_ref().map(|x| &x.0))),
            None => (m.unit_spans(u), m.unit_pool(u)),
        };
        let Some(&(_, s, e)) = sp.and_then(|sp| sp.iter().find(|&&(pc, _, _)| pc == body_pc)) else {
            return Ok(None);
        };
        let raw = p.and_then(|p| p.slice(s as usize, e as usize)).unwrap_or(b"").trim_ascii();
        let mut out = KBytes::new_in(&self.live);
        let mut first = true;
        for line in raw.split(|&b| b == b'\n') {
            let t = line.trim_ascii();
            let t = t.strip_suffix(b";").map_or(t, |x| x.trim_ascii_end());
            if t.is_empty() { continue; }
            if !first { out.try_extend_from_slice(b"; ")?; }
            out.try_extend_from_slice(t)?;
            first = false;
        }
        Ok(Some(out))
    }
}
