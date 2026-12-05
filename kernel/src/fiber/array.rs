//! Shell option state (`ShellOpts`, `ShoptOpts`), variable attributes (`VarAttrs`),
//! sparse indexed / associative array storage (`ArrayStore`), and limit index table.
use super::syntax::Span;
use super::Fail;
use crate::mem::{Budget, KBytes, KMap, KVec, MemResult, TryClone};
use crate::util::bytes_in;

// Reserved for the L4-3 substitution, glob and descriptor caps.
#[allow(dead_code)]
pub(crate) const I_SUBST_DEPTH: usize = 3;
pub(crate) const I_LOOP_ITER: usize = 6;
#[allow(dead_code)]
pub(crate) const I_GLOB_OPS: usize = 22;
pub(crate) const I_BRACE_RESULTS: usize = 24;
#[allow(dead_code)]
pub(crate) const I_FILE_DESC: usize = 25;

/// Resolves a negative subscript `i` against the highest index `max` (`max + 1 + i`) without
/// overflow; `None` when the result falls before index 0.
pub(crate) fn index_from_end(max: Option<u64>, i: i64) -> Option<u64> {
    let r = max.map_or(-1, i128::from) + 1 + i128::from(i);
    u64::try_from(r).ok()
}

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

#[derive(Clone, Copy)]
pub(crate) struct ShoptOpts {
    pub extglob: bool,
    pub dotglob: bool,
    pub nullglob: bool,
    pub failglob: bool,
    pub globstar: bool,
    pub globskipdots: bool,
    pub nocaseglob: bool,
    pub nocasematch: bool,
    pub expand_aliases: bool,
    pub lastpipe: bool,
    pub xpg_echo: bool,
}

impl Default for ShoptOpts {
    fn default() -> Self {
        Self {
            extglob: false,
            dotglob: false,
            nullglob: false,
            failglob: false,
            globstar: false,
            globskipdots: true,
            nocaseglob: false,
            nocasematch: false,
            expand_aliases: false,
            lastpipe: false,
            xpg_echo: false,
        }
    }
}

impl ShoptOpts {
    pub fn set_opt(&mut self, name: &[u8], val: bool) -> bool {
        match name {
            b"extglob" => self.extglob = val,
            b"dotglob" => self.dotglob = val,
            b"nullglob" => self.nullglob = val,
            b"failglob" => self.failglob = val,
            b"globstar" => self.globstar = val,
            b"globskipdots" => self.globskipdots = val,
            b"nocaseglob" => self.nocaseglob = val,
            b"nocasematch" => self.nocasematch = val,
            b"expand_aliases" => self.expand_aliases = val,
            b"lastpipe" => self.lastpipe = val,
            b"xpg_echo" => self.xpg_echo = val,
            _ => return false,
        }
        true
    }

    pub fn get_opt(&self, name: &[u8]) -> Option<bool> {
        Some(match name {
            b"extglob" => self.extglob,
            b"dotglob" => self.dotglob,
            b"nullglob" => self.nullglob,
            b"failglob" => self.failglob,
            b"globstar" => self.globstar,
            b"globskipdots" => self.globskipdots,
            b"nocaseglob" => self.nocaseglob,
            b"nocasematch" => self.nocasematch,
            b"expand_aliases" => self.expand_aliases,
            b"lastpipe" => self.lastpipe,
            b"xpg_echo" => self.xpg_echo,
            _ => return None,
        })
    }

    pub fn format_bashopts(&self, out: &mut KBytes) -> MemResult<()> {
        let entries: [(bool, &[u8]); 11] = [
            (self.dotglob, b"dotglob"),
            (self.expand_aliases, b"expand_aliases"),
            (self.extglob, b"extglob"),
            (self.failglob, b"failglob"),
            (self.globskipdots, b"globskipdots"),
            (self.globstar, b"globstar"),
            (self.lastpipe, b"lastpipe"),
            (self.nocaseglob, b"nocaseglob"),
            (self.nocasematch, b"nocasematch"),
            (self.nullglob, b"nullglob"),
            (self.xpg_echo, b"xpg_echo"),
        ];
        join_enabled(&entries, out)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct VarAttrs(pub u8);

impl VarAttrs {
    pub const EXPORTED: u8 = 1 << 0;
    pub const READONLY: u8 = 1 << 1;
    pub const INTEGER: u8 = 1 << 2;
    pub const LOWER: u8 = 1 << 3;
    pub const UPPER: u8 = 1 << 4;
    pub const NAMEREF: u8 = 1 << 5;
}

pub(crate) enum ShellArray {
    Indexed(KVec<(u64, KBytes)>),
    Assoc(KVec<(KBytes, KBytes)>),
}

impl ShellArray {
    pub fn try_clone_in(&self, budget: &Budget) -> MemResult<Self> {
        match self {
            Self::Indexed(v) => {
                let mut out = KVec::with_capacity_in(v.len(), budget)?;
                for (i, val) in v.iter() {
                    out.try_push((*i, bytes_in(val, budget)?))?;
                }
                Ok(Self::Indexed(out))
            }
            Self::Assoc(v) => {
                let mut out = KVec::with_capacity_in(v.len(), budget)?;
                for (k, val) in v.iter() {
                    out.try_push((bytes_in(k, budget)?, bytes_in(val, budget)?))?;
                }
                Ok(Self::Assoc(out))
            }
        }
    }

    pub fn max_index(&self) -> Option<u64> {
        match self {
            Self::Indexed(v) => v.last().map(|(i, _)| *i),
            Self::Assoc(_) => None,
        }
    }

    pub fn get_indexed(&self, idx: u64) -> Option<&[u8]> {
        match self {
            Self::Indexed(v) => v
                .binary_search_by_key(&idx, |(i, _)| *i)
                .ok()
                .map(|p| v[p].1.as_slice()),
            Self::Assoc(_) => None,
        }
    }

    pub fn get_assoc(&self, key: &[u8]) -> Option<&[u8]> {
        match self {
            Self::Assoc(v) => v
                .binary_search_by(|(k, _)| k.as_slice().cmp(key))
                .ok()
                .map(|p| v[p].1.as_slice()),
            Self::Indexed(_) => None,
        }
    }

    pub fn set_indexed(
        &mut self,
        idx: u64,
        val: &[u8],
        append: bool,
        max_elems: u64,
        budget: &Budget,
    ) -> Result<(), Fail> {
        let Self::Indexed(v) = self else {
            return Ok(());
        };
        match v.binary_search_by_key(&idx, |(i, _)| *i) {
            Ok(pos) => {
                if append {
                    v.as_mut_slice()[pos].1.try_extend_from_slice(val)?;
                } else {
                    v.as_mut_slice()[pos].1 = bytes_in(val, budget)?;
                }
            }
            Err(pos) => {
                if v.len() as u64 >= max_elems {
                    return Err(Fail::Elements);
                }
                let copy = bytes_in(val, budget)?;
                v.try_reserve(1)?;
                v.try_insert(pos, (idx, copy))?;
            }
        }
        Ok(())
    }

    pub fn set_assoc(
        &mut self,
        key: &[u8],
        val: &[u8],
        append: bool,
        max_elems: u64,
        budget: &Budget,
    ) -> Result<(), Fail> {
        let Self::Assoc(v) = self else {
            return Ok(());
        };
        match v.binary_search_by(|(k, _)| k.as_slice().cmp(key)) {
            Ok(pos) => {
                if append {
                    v.as_mut_slice()[pos].1.try_extend_from_slice(val)?;
                } else {
                    v.as_mut_slice()[pos].1 = bytes_in(val, budget)?;
                }
            }
            Err(pos) => {
                if v.len() as u64 >= max_elems {
                    return Err(Fail::Elements);
                }
                let kcopy = bytes_in(key, budget)?;
                let vcopy = bytes_in(val, budget)?;
                v.try_reserve(1)?;
                v.try_insert(pos, (kcopy, vcopy))?;
            }
        }
        Ok(())
    }
}

pub(crate) struct ArrayStore {
    pub arrays: KMap<KBytes, ShellArray>,
    pub attrs: KMap<KBytes, VarAttrs>,
}

impl ArrayStore {
    pub fn new_in(budget: &Budget) -> Self {
        Self {
            arrays: KMap::new_in(budget),
            attrs: KMap::new_in(budget),
        }
    }

    pub fn try_clone_in(&self, budget: &Budget) -> MemResult<Self> {
        let mut arrays = KMap::new_in(budget);
        for (k, arr) in self.arrays.iter() {
            arrays.try_insert(bytes_in(k, budget)?, arr.try_clone_in(budget)?)?;
        }
        let mut attrs = KMap::new_in(budget);
        for (k, &a) in self.attrs.iter() {
            attrs.try_insert(bytes_in(k, budget)?, a)?;
        }
        Ok(Self { arrays, attrs })
    }

    pub fn is_assoc(&self, name: &[u8]) -> bool {
        matches!(self.arrays.get(name), Some(ShellArray::Assoc(_)))
    }

    pub fn has_attr(&self, name: &[u8], flag: u8) -> bool {
        self.attrs.get(name).is_some_and(|a| a.0 & flag != 0)
    }

    pub fn set_attr(&mut self, name: &[u8], flag: u8, budget: &Budget) -> MemResult<()> {
        if let Some(a) = self.attrs.get_mut(name) {
            a.0 |= flag;
        } else {
            self.attrs.try_insert(bytes_in(name, budget)?, VarAttrs(flag))?;
        }
        Ok(())
    }

    pub fn clear_attr(&mut self, name: &[u8], flag: u8) {
        if let Some(a) = self.attrs.get_mut(name) {
            a.0 &= !flag;
        }
    }

    pub fn ensure_indexed(&mut self, name: &[u8], budget: &Budget) -> MemResult<&mut ShellArray> {
        if !self.arrays.contains_key(name) {
            self.arrays
                .try_insert(bytes_in(name, budget)?, ShellArray::Indexed(KVec::new_in(budget)))?;
        }
        Ok(self.arrays.get_mut(name).expect("just inserted"))
    }

    pub fn ensure_assoc(&mut self, name: &[u8], budget: &Budget) -> MemResult<&mut ShellArray> {
        if !matches!(self.arrays.get(name), Some(ShellArray::Assoc(_))) {
            self.arrays
                .try_insert(bytes_in(name, budget)?, ShellArray::Assoc(KVec::new_in(budget)))?;
        }
        Ok(self.arrays.get_mut(name).expect("just inserted"))
    }
}

#[allow(dead_code)]
pub(crate) struct ProcSubstEntry {
    pub fd: u8,
    pub path: KBytes,
    pub output_body: Option<Span>,
}

impl TryClone for ShellOpts {
    fn try_clone(&self) -> MemResult<Self> {
        Ok(*self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::limits::LIMITS;
    use crate::mem::LimitId;

    fn budget() -> Budget {
        Budget::root(LimitId::HEADROOM, u64::MAX).unwrap()
    }

    #[test]
    fn limit_indices_match_table() {
        assert_eq!(LIMITS[I_SUBST_DEPTH].name, "maxSubstitutionDepth");
        assert_eq!(LIMITS[I_LOOP_ITER].name, "maxLoopIterations");
        assert_eq!(LIMITS[I_GLOB_OPS].name, "maxGlobOperations");
        assert_eq!(LIMITS[I_BRACE_RESULTS].name, "maxBraceExpansionResults");
        assert_eq!(LIMITS[I_FILE_DESC].name, "maxFileDescriptors");
    }

    #[test]
    fn shell_and_shopt_defaults_and_formatting() {
        let b = budget();
        let mut opts = ShellOpts::default();
        let mut buf = KBytes::new_in(&b);
        opts.format_dash(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), b"hBs");
        opts.set_short(b'u', true);
        opts.set_short(b'f', true);
        buf.clear();
        opts.format_dash(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), b"hfuBs");
        buf.clear();
        opts.format_shellopts(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), b"braceexpand:hashall:interactive-comments:noglob:nounset");

        let mut shopt = ShoptOpts::default();
        buf.clear();
        shopt.format_bashopts(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), b"globskipdots");
        assert!(shopt.set_opt(b"extglob", true));
        assert!(shopt.set_opt(b"nullglob", true));
        buf.clear();
        shopt.format_bashopts(&mut buf).unwrap();
        assert_eq!(buf.as_slice(), b"extglob:globskipdots:nullglob");
    }

    #[test]
    fn sparse_indexed_and_assoc_array_ordering() {
        let b = budget();
        let mut store = ArrayStore::new_in(&b);
        let arr = store.ensure_indexed(b"a", &b).unwrap();
        arr.set_indexed(5, b"five", false, 10, &b).unwrap();
        arr.set_indexed(1, b"one", false, 10, &b).unwrap();
        arr.set_indexed(5, b"!", true, 10, &b).unwrap();
        assert_eq!(arr.get_indexed(1), Some(b"one".as_slice()));
        assert_eq!(arr.get_indexed(5), Some(b"five!".as_slice()));
        assert_eq!(arr.max_index(), Some(5));

        let map = store.ensure_assoc(b"m", &b).unwrap();
        map.set_assoc(b"k2", b"v2", false, 10, &b).unwrap();
        map.set_assoc(b"k1", b"v1", false, 10, &b).unwrap();
        assert_eq!(map.get_assoc(b"k1"), Some(b"v1".as_slice()));
        assert_eq!(map.get_assoc(b"k2"), Some(b"v2".as_slice()));
    }

    #[test]
    fn index_from_end_never_overflows() {
        use super::index_from_end;
        assert_eq!(index_from_end(Some(4), -1), Some(4));
        assert_eq!(index_from_end(Some(4), -5), Some(0));
        assert_eq!(index_from_end(Some(4), -6), None);
        assert_eq!(index_from_end(None, -1), None);
        assert_eq!(index_from_end(Some(u64::MAX), -1), Some(u64::MAX));
        assert_eq!(index_from_end(Some(i64::MAX as u64), i64::MIN), Some(0));
        assert_eq!(index_from_end(Some(0), i64::MIN), None);
    }
}
