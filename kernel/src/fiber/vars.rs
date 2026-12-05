//! Variable access for parameter expansion: scalars, elements, lists, `nounset`, `${p:=w}`,
//! length, substring slicing, array keys and name prefixes (L4-2).
use super::array::{index_from_end, ShellArray, VarAttrs};
use super::expand::{number, strip_key_quotes};
use super::param::{split_sub, target, PVal, Target};
use super::syntax::{identifier, ArithId, Ast};
use super::xform::{char_count, char_slice};
use super::{Fail, Fiber};
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{KBytes, KVec};
use crate::util::{bytes_in, parse_u64};

impl Fiber {
    /// Follows `declare -n` references (at most 100 hops).
    pub(super) fn deref_name(&self, name: &[u8]) -> Result<KBytes, Fail> {
        let mut cur = bytes_in(name, &self.live)?;
        for _ in 0..100 {
            if !identifier(&cur) || !self.arrays.has_attr(&cur, VarAttrs::NAMEREF) {
                break;
            }
            match self.env.get(&cur) {
                Some(e) if !e.value.is_empty() && e.value.as_slice() != cur.as_slice() => {
                    cur = bytes_in(&e.value, &self.live)?;
                }
                _ => break,
            }
        }
        Ok(cur)
    }

    /// The value of a scalar, special or positional parameter or array element (`None`: unset).
    pub(super) fn scalar(&mut self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        if let Some((base, sub)) = split_sub(name) {
            if self.arrays.is_assoc(base) {
                let v = self.arrays.arrays.get(base).and_then(|a| a.get_assoc(strip_key_quotes(sub)));
                return Ok(v.map(|v| bytes_in(v, &self.live)).transpose()?);
            }
            let i = crate::num::f64_trunc(self.eval_arith_str(sub)?) as i64;
            let arr = self.arrays.arrays.get(base);
            let max = arr.and_then(ShellArray::max_index).or_else(|| self.env.get(base).map(|_| 0));
            let Some(u) = (if i >= 0 { Some(i as u64) } else { index_from_end(max, i) }) else {
                return Ok(None);
            };
            let v = match arr {
                Some(arr) => arr.get_indexed(u),
                None if u == 0 => self.env.get(base).map(|e| e.value.as_slice()),
                None => None,
            };
            return Ok(v.map(|v| bytes_in(v, &self.live)).transpose()?);
        }
        let info = self.shell.process_info;
        let n = match name {
            b"?" => Some(self.last_exit as i64),
            b"#" => Some(self.params.len() as i64),
            b"$" => Some(info.pid as i64),
            b"BASHPID" => Some(self.bash_pid as i64),
            b"PPID" => Some(info.ppid as i64),
            b"UID" | b"EUID" => Some(info.uid as i64),
            _ => None,
        };
        if let Some(n) = n {
            return Ok(Some(bytes_in(number(n).bytes(), &self.live)?));
        }
        let v: Option<&[u8]> = match name {
            b"" => None,
            b"!" => Some(b"0"),
            b"-" => {
                let mut buf = KBytes::new_in(&self.live);
                self.opts.format_dash(&mut buf)?;
                return Ok(Some(buf));
            }
            b"_" => self.last_arg.as_deref().map(KBytes::as_slice),
            b"BASH_VERSION" => Some(b"5.1.0(1)-release"),
            b"@" | b"*" if self.params.is_empty() => None,
            b"@" | b"*" => {
                let items = self.positional()?;
                return Ok(Some(self.join_items(&items, name == b"*")?));
            }
            _ if identifier(name) => match self.arrays.arrays.get(name) {
                Some(arr @ ShellArray::Indexed(_)) => arr.get_indexed(0),
                Some(arr) => arr.get_assoc(b"0"),
                None => self.env.get(name).map(|e| e.value.as_slice()),
            },
            _ if !name[0].is_ascii_alphanumeric() && !b"_?$!#@*-".contains(&name[0]) => {
                return Err(Fail::BadSubstitution(bytes_in(name, &self.live)?));
            }
            _ => match parse_u64(name) {
                Some(0) => Some(self.env.get(b"0").map_or(b"bash".as_slice(), |e| &e.value)),
                Some(n) if n <= self.params.len() as u64 => Some(&self.params[n as usize - 1]),
                _ => None,
            },
        };
        Ok(v.map(|v| bytes_in(v, &self.live)).transpose()?)
    }

    fn positional(&self) -> Result<KVec<KBytes>, Fail> {
        let mut items = KVec::with_capacity_in(self.params.len(), &self.live)?;
        for p in self.params.iter() {
            items.try_push(bytes_in(p, &self.live)?)?;
        }
        Ok(items)
    }

    /// Element values of `base` in index/key order (a set scalar is a one-element array).
    pub(super) fn array_values(&self, base: &[u8]) -> Result<KVec<KBytes>, Fail> {
        let mut out = KVec::new_in(&self.live);
        match self.arrays.arrays.get(base) {
            Some(ShellArray::Indexed(v)) => {
                for (_, x) in v.iter() {
                    out.try_push(bytes_in(x, &self.live)?)?;
                }
            }
            Some(ShellArray::Assoc(v)) => {
                for (_, x) in v.iter() {
                    out.try_push(bytes_in(x, &self.live)?)?;
                }
            }
            None => {
                if let Some(e) = self.env.get(base) {
                    out.try_push(bytes_in(&e.value, &self.live)?)?;
                }
            }
        }
        Ok(out)
    }

