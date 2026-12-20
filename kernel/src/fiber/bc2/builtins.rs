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
            | b"declare" | b"typeset" | b"local" | b"export" | b"readonly"
            | b"alias" | b"unalias" | b"trap"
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

    /// Removes a `bc2`-defined function from the active table (for `unset`/`unset -f`).
    pub(in crate::fiber) fn bc_unset_fn(&mut self, name: &[u8]) {
        if let Some(k) = self.vm.bc.fns.iter().position(|&(a, b, _, u)| self.bc_unit_slice(u, a, b) == Some(name)) {
            let _ = self.vm.bc.fns.swap_remove(k);
        }
    }

    /// Formats a `bc2`-defined function body for `type <name>`.
    pub(in crate::fiber) fn bc_fn_source(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let Some((body_pc, unit)) = self.bc_fn_entry(name).map(|e| (e.2, e.3)) else { return Ok(None); };
        let Some((s, e)) = self.bc_unit_span(unit, body_pc) else { return Ok(None); };
        let raw = self.bc_unit_slice(unit, s, e).unwrap_or(b"").trim_ascii();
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
