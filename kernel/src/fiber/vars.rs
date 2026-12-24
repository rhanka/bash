//! Variable access for parameter expansion: scalars, elements, lists, `nounset`, `${p:=w}`,
//! length, substring slicing, array keys and name prefixes (L4-2).
use super::array::{index_from_end, ShellArray, VarAttrs};
use super::expand::{number, strip_key_quotes, BYTE_CHUNK};
use super::param::{split_sub, target, PVal, Src, Target};
use super::syntax::{has_key_meta, identifier, ArithId, Ast, Error, WordId};
use super::xform::{char_count, char_slice};
use super::{Fail, Fiber};

/// Cap on nested `text_key` calls.
const MAX_KEY_DEPTH: u8 = 16;

fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)) | 1
}
use crate::limits::I_ARRAY_ELEMENTS;
use crate::mem::{KBytes, KRc, KVec};
use crate::util::{bytes_in, parse_u64};

impl Fiber {
    /// Follows `declare -n` references; a circular chain reads as the empty name (§5.5 item 3).
    pub(super) fn deref_name(&self, name: &[u8]) -> Result<KBytes, Fail> {
        if !self.arrays.has_attr(name, VarAttrs::NAMEREF) || self.arrays.has_attr(name, VarAttrs::INERT_NAMEREF) {
            return Ok(bytes_in(name, &self.live)?);
        }
        Ok(self.ref_chain(name)?.unwrap_or_else(|| KBytes::new_in(&self.live)))
    }

    /// `$RANDOM` (`0..=32767`, the shell's fixed-seed generator, or a fiber-local xorshift64
    /// re-seeded by `RANDOM=seed`) and `$SECONDS` (virtual-clock seconds, offset by `SECONDS=n`).
    pub(super) fn dynamic_special(&self, name: &[u8]) -> Option<i64> {
        let slot = usize::from(name == b"SECONDS");
        let now = self.shell.virt_ms.get();
        let Some(e) = self.env.get(name) else {
            return Some(if slot == 0 { (self.shell.next_random() & 0x7fff) as i64 } else { (now / 1000) as i64 });
        };
        let mut st = self.dyn_vars.borrow_mut();
        let state = match &st[slot] {
            Some((v, s)) if KRc::ptr_eq(v, &e.value) => *s,
            _ if slot == 0 => fnv(&e.value),
            _ => now,
        };
        if slot == 1 {
            st[1] = Some((e.value.clone(), state));
            let n = core::str::from_utf8(&e.value).ok().and_then(|t| t.trim().parse::<i64>().ok()).unwrap_or(0);
            return Some(n.saturating_add(((now - state.min(now)) / 1000) as i64));
        }
        let mut x = state;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        st[0] = Some((e.value.clone(), x));
        Some((x & 0x7fff) as i64)
    }

    /// The env entry of `name`, recorded as read: a prefix temp-env binding becomes materialised,
    /// and `local` copies that marker into its cell (§4.1, §5.5.1 item 3).
    #[inline]
    fn seen_env(&self, name: &[u8]) -> Option<&crate::util::EnvValue> {
        let e = self.env.get(name)?;
        e.materialized.set(true);
        Some(e)
    }

    /// The associative key that subscript text names: `'...'` holds a key as is (expanded keys are
    /// passed on in that form), other text with a quote or an expansion is read as a word.
    pub(super) fn text_key(&mut self, raw: &[u8]) -> Result<KBytes, Fail> {
        let lit = strip_key_quotes(raw);
        if (raw.first() == Some(&b'\'') && lit.len() < raw.len()) || !has_key_meta(lit) {
            return Ok(bytes_in(lit, &self.live)?);
        }
        // Text can name itself (`r='m[${!r}]'`), so its nesting on the Rust stack is bounded.
        if self.vm.key_depth >= MAX_KEY_DEPTH {
            return Err(Fail::Arith(bytes_in(b"maximum variable indirection depth exceeded", &self.live)?));
        }
        let mut word = WordId(0);
        let parsed = Ast::parse_word(raw, &self.live, &mut |u| self.charge_work(u).map_err(|_| ()), &mut word);
        let ast = match parsed {
            Ok(ast) => ast,
            Err(Error::Memory(e)) => return Err(Fail::Mem(e)),
            Err(Error::Work) => return Err(Fail::Work),
            // Not a word (`it's`): the text is the key.
            Err(_) => return Ok(bytes_in(lit, &self.live)?),
        };
        self.vm.key_depth += 1;
        let key = self.eval_scalar(&ast, Src::Word(word), false, false);
        self.vm.key_depth -= 1;
        key
    }

    /// The value of a scalar, special or positional parameter or array element (`None`: unset).
    pub(super) fn scalar(&mut self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let (base, sub) = split_sub(name).unwrap_or((name, b"0"));
        if base == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        if let Some(list) = self.call_stack(base)? {
            let i = crate::num::f64_trunc(self.eval_arith_str(sub)?) as i64;
            let i = if i < 0 { i.saturating_add(list.len() as i64) } else { i };
            return Ok(usize::try_from(i).ok().and_then(|i| list.get(i)).map(|v| bytes_in(v, &self.live)).transpose()?);
        }
        if let Some((base, sub)) = split_sub(name) {
            if self.arrays.is_assoc(base) {
                let key = self.text_key(sub)?;
                let v = self.arrays.arrays.get(base).and_then(|a| a.get_assoc(&key));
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
            b"LINENO" => Some(i64::from(self.current_line)),
            b"RANDOM" | b"SECONDS" => self.dynamic_special(name),
            b"PPID" => Some(info.ppid as i64),
            b"UID" | b"EUID" => Some(info.uid as i64),
            _ => None,
        };
        if let Some(n) = n {
            return Ok(Some(bytes_in(number(n).bytes(), &self.live)?));
        }
        let v: Option<&[u8]> = match name {
            b"" => None,
            // No background job runs: "0" (l2/vars-special), unset under `set -u` (spec l.371).
            b"!" if self.opts.nounset => None,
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
            // A scalar beside an array of the same name (`printf -v` and `getopts` destination
            // writes both leave one behind) shadows element 0, as the reference does.
            _ if identifier(name) => self.seen_env(name).map(|e| e.value.as_slice()).or_else(|| match self.arrays.arrays.get(name) {
                Some(arr @ ShellArray::Indexed(_)) => arr.get_indexed(0),
                Some(arr) => arr.get_assoc(b"0"),
                None => None,
            }),
            _ if !name[0].is_ascii_alphanumeric() && !b"_?$!#@*-".contains(&name[0]) => {
                return Err(Fail::BadSubstitution(bytes_in(name, &self.live)?));
            }
            _ => match parse_u64(name) {
                Some(0) => Some(self.env.get(b"0").map_or(b"bash".as_slice(), |e| &e.value)),
                Some(n) if n >= 1 => self.positional_arg(n),
                _ => None,
            },
        };
        Ok(v.map(|v| bytes_in(v, &self.live)).transpose()?)
    }

    /// Copies one value, charging 1 work unit plus 1 per `BYTE_CHUNK` bytes.
    pub(super) fn copy_charged(&self, x: &[u8]) -> Result<KBytes, Fail> {
        self.charge_work(1 + (x.len() / BYTE_CHUNK) as u64)?;
        Ok(bytes_in(x, &self.live)?)
    }

    fn positional(&self) -> Result<KVec<KBytes>, Fail> {
        let mut items = KVec::with_capacity_in(self.params.len(), &self.live)?;
        for p in self.params.iter() {
            items.try_push(self.copy_charged(p)?)?;
        }
        Ok(items)
    }

    /// Element values of `base` in index/key order (a set scalar is a one-element array).
    pub(super) fn array_values(&self, base: &[u8]) -> Result<KVec<KBytes>, Fail> {
        if let Some(list) = self.call_stack(base)? {
            return Ok(list);
        }
        let mut out = KVec::new_in(&self.live);
        if base == b"PIPESTATUS" {
            if let Some(code) = self.arrays.pipestatus {
                out.try_push(self.copy_charged(number(i64::from(code)).bytes())?)?;
                return Ok(out);
            }
        }
        match self.arrays.arrays.get(base) {
            Some(ShellArray::Indexed(v)) => {
                for (_, x) in v.iter() {
                    out.try_push(self.copy_charged(x)?)?;
                }
            }
            Some(ShellArray::Assoc(v)) => {
                for (_, x) in v.iter() {
                    out.try_push(self.copy_charged(x)?)?;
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

    /// The value of `name`; with `nounset` an unset scalar fails under `set -u`.
    pub(super) fn pval(&mut self, name: &[u8], nounset: bool) -> Result<PVal, Fail> {
        let name = self.deref_name(name)?;
        match target(&name) {
            Target::Pos(star) => Ok(PVal::List(self.positional()?, star)),
            Target::Arr(base, star) => Ok(PVal::List(self.array_values(base)?, star)),
            Target::Other => match self.scalar(&name)? {
                Some(v) => Ok(PVal::Str(v)),
                None if nounset && self.opts.nounset => Err(Fail::Nounset(name)),
                None => Ok(PVal::Str(KBytes::new_in(&self.live))),
            },
        }
    }

    /// `(is_unset, is_empty)` for the `:-`, `:=`, `:?` and `:+` family.
    pub(super) fn unset_empty(&mut self, name: &[u8], dq: bool) -> Result<(bool, bool), Fail> {
        let name = self.deref_name(name)?;
        Ok(match target(&name) {
            Target::Pos(star) => {
                let p = &self.params;
                (p.is_empty(), p.is_empty() || (!star && p.len() == 1 && p[0].is_empty()))
            }
            Target::Arr(base, star) => {
                let items = self.array_values(base)?;
                let empty = if star {
                    items.is_empty() || (dq && self.join_items(&items, true)?.is_empty())
                } else {
                    items.is_empty() || (items.len() == 1 && items[0].is_empty())
                };
                (items.is_empty(), empty)
            }
            Target::Other => {
                let v = self.scalar(&name)?;
                (v.is_none(), v.is_none_or(|v| v.is_empty()))
            }
        })
    }

    /// `${p:=w}`: assigns a scalar or an array element and returns the stored value.
    pub(super) fn assign_param(&mut self, name: &[u8], value: KBytes) -> Result<KBytes, Fail> {
        let name = self.deref_name(name)?;
        let base = split_sub(&name).map_or(&name[..], |(b, _)| b);
        if base == b"PIPESTATUS" {
            self.materialize_pipestatus()?;
            self.arrays.pipestatus_dirty = true;
        }
        if self.is_readonly(base) {
            return Err(Fail::Readonly(bytes_in(base, &self.live)?));
        }
        let value = self.apply_var_attrs(base, value)?;
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        if let Some((base, sub)) = split_sub(&name) {
            self.assign_subscript(base, sub, &value, false)?;
        } else if let Some(arr) = self.arrays.arrays.get_mut(&name[..]) {
            match arr {
                ShellArray::Indexed(_) => arr.set_indexed(0, &value, false, cap, &self.live)?,
                ShellArray::Assoc(_) => arr.set_assoc(b"0", &value, false, cap, &self.live)?,
            }
        } else {
            let exported = self.opts.allexport
                || self.arrays.has_attr(&name, VarAttrs::EXPORTED)
                || self.env.get(&name).is_some_and(|e| e.exported);
            self.env.set(&name, &value, exported)?;
        }
        Ok(value)
    }
}

impl Fiber {
    /// `${#p}`: Unicode scalar count, element count for `${#a[@]}`, joined length for `${#@}`.
    pub(super) fn param_length(&mut self, name: &[u8]) -> Result<PVal, Fail> {
        let name = self.deref_name(name)?;
        let n = match target(&name) {
            Target::Pos(star) => {
                let sep = if star { char_count(self.ifs_sep()) } else { 1 };
                let chars: usize = self.params.iter().map(|p| char_count(p)).sum();
                chars + self.params.len().saturating_sub(1) * sep
            }
            Target::Arr(base, _) => {
                if base == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
                    1
                } else {
                    match (self.call_stack(base)?, self.arrays.arrays.get(base)) {
                        (Some(list), _) => list.len(),
                        (None, Some(ShellArray::Indexed(v))) => v.len(),
                        (None, Some(ShellArray::Assoc(v))) => v.len(),
                        (None, None) => usize::from(self.env.get(base).is_some()),
                    }
                }
            }
            Target::Other => match self.pval(&name, true)? {
                PVal::Str(s) => char_count(&s),
                PVal::List(..) => 0,
            },
        };
        Ok(PVal::Str(bytes_in(number(n as i64).bytes(), &self.live)?))
    }

    fn arith_i64(&mut self, ast: &Ast, id: ArithId) -> Result<i64, Fail> {
        Ok(crate::num::f64_trunc(self.eval_arith_cmd(ast, id)?) as i64)
    }

    /// `${p:off[:len]}` over a string (scalar clamping), positional parameters (with `$0`
    /// at offset 0) or a sparse indexed array.
    pub(super) fn substring(&mut self, ast: &Ast, name: &[u8], offset: ArithId, length: Option<ArithId>) -> Result<PVal, Fail> {
        let name = self.deref_name(name)?;
        let off = self.arith_i64(ast, offset)?;
        let len = length.map(|l| self.arith_i64(ast, l)).transpose()?;
        let end_of = |start: i64, total: i64| match len {
            None => total,
            Some(l) if l < 0 => total.saturating_add(l).max(start),
            Some(l) => start.saturating_add(l).min(total),
        };
        match target(&name) {
            Target::Pos(star) => {
                let mut list = KVec::new_in(&self.live);
                if off <= 0 {
                    list.try_push(bytes_in(self.env.get(b"0").map_or(b"bash".as_slice(), |e| &e.value), &self.live)?)?;
                }
                for p in self.params.iter() {
                    list.try_push(bytes_in(p, &self.live)?)?;
                }
                let total = list.len() as i64;
                let start = if off > 0 { off - 1 } else { total.saturating_add(off) };
                let start = if off == 0 { 0 } else { start };
                let mut out = KVec::new_in(&self.live);
                if start >= 0 && start < total {
                    let end = end_of(start, total);
                    for item in list.as_mut_slice()[start as usize..end.max(start) as usize].iter_mut() {
                        out.try_push(core::mem::replace(item, KBytes::new_in(&self.live)))?;
                    }
                }
                Ok(PVal::List(out, star))
            }
            Target::Arr(base, star) => {
                if base == b"PIPESTATUS" && self.arrays.pipestatus.is_some() {
                    self.materialize_pipestatus()?;
                }
                if self.arrays.is_assoc(base) {
                    return Err(Fail::ParamExit(self.joined(&[b"${", base, b"[@]: 0: 3}: bad substitution"])?));
                }
                if len.is_some_and(|l| l < 0) {
                    return Err(Fail::Arith(self.joined(&[base, b"[@]: substring expression < 0"])?));
                }
                let mut tmp = KVec::new_in(&self.live);
                if let (None, Some(e)) = (self.arrays.arrays.get(base), self.env.get(base)) {
                    tmp.try_push((0u64, bytes_in(&e.value, &self.live)?))?;
                }
                let pairs = match self.arrays.arrays.get(base) {
                    Some(ShellArray::Indexed(v)) => v.as_slice(),
                    _ => tmp.as_slice(),
                };
                let first = |t: i64| pairs.iter().position(|(i, _)| i64::try_from(*i).unwrap_or(i64::MAX) >= t);
                let start = match pairs.last() {
                    _ if off >= 0 => first(off).unwrap_or(pairs.len()),
                    None => 0,
                    Some((max, _)) => {
                        let t = i64::try_from(*max).unwrap_or(i64::MAX).saturating_add(1).saturating_add(off);
                        if t < 0 { pairs.len() } else { first(t).unwrap_or(pairs.len()) }
                    }
                };
                let end = match len {
                    None => pairs.len(),
                    Some(l) => start.saturating_add(usize::try_from(l).unwrap_or(usize::MAX)).min(pairs.len()),
                };
                let mut out = KVec::new_in(&self.live);
                for (_, v) in &pairs[start..end.max(start)] {
                    out.try_push(bytes_in(v, &self.live)?)?;
                }
                Ok(PVal::List(out, star))
            }
            Target::Other => {
                let PVal::Str(s) = self.pval(&name, true)? else { unreachable!("scalar target") };
                let total = char_count(&s) as i64;
                let start = if off < 0 { total.saturating_add(off).max(0) } else { off.min(total) };
                let end = end_of(start, total);
                Ok(PVal::Str(bytes_in(char_slice(&s, start as usize, end as usize), &self.live)?))
            }
        }
    }

    /// `${!a[@]}` keys or `${!prefix@}` variable names, sorted.
    pub(super) fn names_list(&mut self, raw: &[u8], star: bool, alone: bool, keys: bool) -> Result<PVal, Fail> {
        if self.arrays.pipestatus.is_some() {
            self.materialize_pipestatus()?;
        }
        if !alone {
            self.hit_coverage(if keys { "bash:expansion:array_keys" } else { "bash:expansion:var_name_prefix" })?;
            if self.opts.nounset {
                return Err(Fail::Nounset(KBytes::new_in(&self.live)));
            }
        }
        let mut out = KVec::new_in(&self.live);
        if keys {
            match self.arrays.arrays.get(raw) {
                Some(ShellArray::Indexed(v)) => {
                    for (i, _) in v.iter() {
                        out.try_push(self.copy_charged(number(*i as i64).bytes())?)?;
                    }
                }
                Some(ShellArray::Assoc(v)) => {
                    for (k, _) in v.iter() {
                        out.try_push(self.copy_charged(k)?)?;
                    }
                }
                None => {}
            }
            return Ok(PVal::List(out, star));
        }
        let env_names = self.env.iter().map(|(n, _)| n.bytes());
        for n in env_names.chain(self.arrays.arrays.keys().map(KBytes::as_slice)) {
            self.charge_work(1)?;
            if identifier(n) && n.starts_with(raw) {
                out.try_push(bytes_in(n, &self.live)?)?;
            }
        }
        Self::sort_kbytes(out.as_mut_slice());
        let mut uniq: KVec<KBytes> = KVec::with_capacity_in(out.len(), &self.live)?;
        for n in out.as_mut_slice() {
            if uniq.last().is_none_or(|u| u.as_slice() != n.as_slice()) {
                uniq.try_push(core::mem::replace(n, KBytes::new_in(&self.live)))?;
            }
        }
        Ok(PVal::List(uniq, star))
    }

    #[inline(never)]
    pub(super) fn sort_kbytes(s: &mut [KBytes]) {
        s.sort_unstable_by(|a, b| a.as_slice().cmp(b.as_slice()));
    }
}
