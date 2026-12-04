//! Shell option state (`ShellOpts`, `ShoptOpts`), variable attributes (`VarAttrs`),
//! sparse indexed / associative array storage (`ArrayStore`), and limit index table.
#![allow(dead_code)]
use crate::mem::{KBytes, MemResult};

pub(crate) const I_SUBST_DEPTH: usize = 3;
pub(crate) const I_LOOP_ITER: usize = 6;
pub(crate) const I_GLOB_OPS: usize = 22;
pub(crate) const I_BRACE_RESULTS: usize = 24;
pub(crate) const I_FILE_DESC: usize = 25;

#[derive(Clone, Copy, Default)]
pub(crate) struct ShellOpts {
    pub errexit: bool,
    pub nounset: bool,
    pub pipefail: bool,
    pub verbose: bool,
    pub xtrace: bool,
    pub posix: bool,
    pub allexport: bool,
    pub noclobber: bool,
    pub noglob: bool,
    pub noexec: bool,
    pub vi: bool,
    pub emacs: bool,
}

impl ShellOpts {
    pub fn set_short(&mut self, flag: u8, val: bool) -> bool {
        match flag {
            b'e' => self.errexit = val,
            b'u' => self.nounset = val,
            b'v' => self.verbose = val,
            b'x' => self.xtrace = val,
            b'f' => self.noglob = val,
            b'C' => self.noclobber = val,
            b'a' => self.allexport = val,
            b'n' => self.noexec = val,
            b'h' | b'B' => {}
            _ => return false,
        }
        true
    }

    pub fn set_named(&mut self, name: &[u8], val: bool) -> bool {
        match name {
            b"errexit" => self.errexit = val,
            b"nounset" => self.nounset = val,
            b"pipefail" => self.pipefail = val,
            b"verbose" => self.verbose = val,
            b"xtrace" => self.xtrace = val,
            b"posix" => self.posix = val,
            b"allexport" => self.allexport = val,
            b"noclobber" => self.noclobber = val,
            b"noglob" => self.noglob = val,
            b"noexec" => self.noexec = val,
            b"vi" => {
                self.vi = val;
                if val {
                    self.emacs = false;
                }
            }
            b"emacs" => {
                self.emacs = val;
                if val {
                    self.vi = false;
                }
            }
            b"braceexpand" | b"hashall" | b"interactive-comments" => {}
            _ => return false,
        }
        true
    }

    pub fn get_named(&self, name: &[u8]) -> Option<bool> {
        Some(match name {
            b"errexit" => self.errexit,
            b"nounset" => self.nounset,
            b"pipefail" => self.pipefail,
            b"verbose" => self.verbose,
            b"xtrace" => self.xtrace,
            b"posix" => self.posix,
            b"allexport" => self.allexport,
            b"noclobber" => self.noclobber,
            b"noglob" => self.noglob,
            b"noexec" => self.noexec,
            b"vi" => self.vi,
            b"emacs" => self.emacs,
            b"braceexpand" | b"hashall" | b"interactive-comments" => true,
            _ => return None,
        })
    }

    /// Formats `$-` matching `just-bash@3.6.0` (`h` + active short flags + `Bs`).
    pub fn format_dash(&self, out: &mut KBytes) -> MemResult<()> {
        out.try_push(b'h')?;
        for (on, ch) in [
            (self.errexit, b'e'),
            (self.noglob, b'f'),
            (self.nounset, b'u'),
            (self.xtrace, b'x'),
            (self.verbose, b'v'),
            (self.noclobber, b'C'),
            (self.allexport, b'a'),
            (self.noexec, b'n'),
        ] {
            if on {
                out.try_push(ch)?;
            }
        }
        out.try_extend_from_slice(b"Bs")
    }

    pub fn format_shellopts(&self, out: &mut KBytes) -> MemResult<()> {
        let entries: [(bool, &[u8]); 15] = [
            (self.allexport, b"allexport"),
            (true, b"braceexpand"),
            (self.emacs, b"emacs"),
            (self.errexit, b"errexit"),
            (true, b"hashall"),
            (true, b"interactive-comments"),
            (self.noclobber, b"noclobber"),
            (self.noexec, b"noexec"),
            (self.noglob, b"noglob"),
            (self.nounset, b"nounset"),
            (self.pipefail, b"pipefail"),
            (self.posix, b"posix"),
            (self.verbose, b"verbose"),
            (self.vi, b"vi"),
            (self.xtrace, b"xtrace"),
        ];
        join_enabled(&entries, out)
    }
}

fn join_enabled(entries: &[(bool, &[u8])], out: &mut KBytes) -> MemResult<()> {
    let mut first = true;
    for &(on, name) in entries {
        if on {
            if !first {
                out.try_push(b':')?;
            }
            out.try_extend_from_slice(name)?;
            first = false;
        }
    }
    Ok(())
}
