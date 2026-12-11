//! `shopt` builtin: 11 effective options, 43 stubs, `-o` bridge, listings & diagnostics (§5.11).
use super::{lookup_set_opt, nul_lookup, nul_next, set_opt_is_on, SET_OPT_KIND, SET_OPT_NAMES};
use super::super::*;

pub(super) const SHOPT_EFF: &[u8] = b"\
extglob\0dotglob\0nullglob\0failglob\0globstar\0globskipdots\0\
nocaseglob\0nocasematch\0expand_aliases\0lastpipe\0xpg_echo";

pub(super) const SHOPT_STUBS: &[u8] = b"\
autocd\0cdable_vars\0cdspell\0checkhash\0checkjobs\0checkwinsize\0cmdhist\0\
compat31\0compat32\0compat40\0compat41\0compat42\0compat43\0compat44\0\
complete_fullquote\0direxpand\0dirspell\0execfail\0extdebug\0extquote\0\
force_fignore\0globasciiranges\0gnu_errfmt\0histappend\0histreedit\0histverify\0\
hostcomplete\0huponexit\0inherit_errexit\0interactive_comments\0lithist\0\
localvar_inherit\0localvar_unset\0login_shell\0mailwarn\0no_empty_cmd_completion\0\
progcomp\0progcomp_alias\0promptvars\0restricted_shell\0shift_verbose\0sourcepath";

/// Returns `Some(Some(eff_id))` for effective options, `Some(None)` for stubs, `None` if unknown.
fn lookup_shopt(name: &[u8]) -> Option<Option<u8>> {
    if let Some(idx) = nul_lookup(SHOPT_EFF, name) { return Some(Some(idx as u8)); }
    nul_lookup(SHOPT_STUBS, name).map(|_| None)
}

impl Fiber {
    /// The two name tables for `compgen -A shopt` (L6b-1 S5 access without a second stored copy).
    pub(crate) fn shopt_name_tables(&self) -> (&'static [u8], &'static [u8]) { (SHOPT_EFF, SHOPT_STUBS) }

    #[inline(never)]
    fn shopt_diag(&mut self, parts: &[&[u8]]) -> Result<(), Fail> {
        self.write_out(Chan::Stderr, b"shopt: ")?;
        self.write_parts(Chan::Stderr, parts)?;
        self.write_out(Chan::Stderr, b"\n")
    }

    #[inline(never)]
    fn shopt_print(&mut self, name: &[u8], on: bool, use_o: bool, print_p: bool) -> Result<(), Fail> {
        if print_p {
            let pfx: &[u8] = match (use_o, on) {
                (true, true) => b"set -o ", (true, false) => b"set +o ",
                (false, true) => b"shopt -s ", (false, false) => b"shopt -u ",
            };
            self.write_parts(Chan::Stdout, &[pfx, name, b"\n"])
        } else {
            self.write_parts(Chan::Stdout, &[name, if on { b"\t\ton\n" } else { b"\t\toff\n" }])
        }
    }

    #[inline(never)]
    pub(in super::super) fn exec_shopt_builtin(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let (mut set_f, mut unset_f, mut quiet, mut print_p, mut use_o) = (false, false, false, false, false);
        let mut i = 0usize;
        while let Some(a) = args.get(i).map(KBytes::as_slice).filter(|a| a.len() >= 2 && a.first() == Some(&b'-')) {
            i = i.saturating_add(1);
            if a == b"--" { break; }
            for &f in a.get(1..).unwrap_or(b"") {
                match f {
                    b's' => set_f = true, b'u' => unset_f = true, b'q' => quiet = true, b'p' => print_p = true, b'o' => use_o = true,
                    _ => { self.shopt_diag(&[&[b'-', f], b": invalid option"])?; self.last_exit = 2; return Ok(()); }
                }
            }
        }
        if set_f && unset_f {
            self.shopt_diag(&[b"cannot set and unset shell options simultaneously"])?;
            self.last_exit = 1;
            return Ok(());
        }
        let tail = args.get(i..).unwrap_or(&[]);
        if tail.is_empty() {
            if !quiet {
                if use_o {
                    let (mut rest, mut idx) = (SET_OPT_NAMES, 0usize);
                    while let Some(name) = nul_next(&mut rest) {
                        let on = set_opt_is_on(&self.opts, SET_OPT_KIND.get(idx).copied().unwrap_or(12));
                        idx = idx.saturating_add(1);
                        if (!set_f || on) && (!unset_f || !on) { self.shopt_print(name, on, true, print_p)?; }
                    }
                } else {
                    let (mut rest, mut idx) = (SHOPT_EFF, 0usize);
                    while let Some(name) = nul_next(&mut rest) {
                        let on = self.shopt.get_eff(idx as u8);
                        idx = idx.saturating_add(1);
                        if (!set_f || on) && (!unset_f || !on) { self.shopt_print(name, on, false, print_p)?; }
                    }
                }
            }
            self.last_exit = 0;
            return Ok(());
        }
        let (mut code, mut changed) = (0i32, false);
        for arg in tail {
            let opt = arg.as_slice();
            if use_o {
                let Some(kind) = lookup_set_opt(opt) else { self.shopt_diag(&[opt, b": invalid option name"])?; code = 1; continue; };
                if set_f || unset_f { if kind < 12 { self.opts.set_eff(kind, set_f); } changed = true; }
                else {
                    let on = set_opt_is_on(&self.opts, kind);
                    if !on { code = 1; }
                    if !quiet { self.shopt_print(opt, on, true, print_p)?; }
                }
            } else {
                let Some(entry) = lookup_shopt(opt) else { self.shopt_diag(&[opt, b": invalid shell option name"])?; code = 1; continue; };
                if set_f || unset_f { if let Some(id) = entry { self.shopt.set_eff(id, set_f); } changed = true; }
                else {
                    let on = entry.is_some_and(|id| self.shopt.get_eff(id));
                    if !on { code = 1; }
                    if !quiet { self.shopt_print(opt, on, false, print_p)?; }
                }
            }
        }
        if changed { if use_o { self.sync_shellopts()?; } else { self.sync_bashopts()?; } }
        self.last_exit = code;
        Ok(())
    }
}
