//! Array literals, subscript assignment and declare-family operands (SZ-BC2 S5a).
//! Indexed and associative storage, attribute bits and scope snapshots are shared
//! with the shipped engine; only the bc2 lowering lives here.
use super::code::{Fault::Invalid, Insn, ASETA};
use super::*;
use crate::fiber::array::{index_from_end, ShellArray, VarAttrs};
use crate::fiber::param::{split_sub, PVal};
use crate::fiber::syntax::utf16_len;
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::util::{bytes_in, EnvValue};

// `base[@]` / `base[*]` list span of a parameter name.
pub(super) fn arr_list(name: &[u8]) -> Option<(&[u8], bool)> {
    if let Some(b) = name.strip_suffix(b"[@]") { Some((b, false)) } else { name.strip_suffix(b"[*]").map(|b| (b, true)) }
}

// An open array literal between ASET/ASETA and AEND.
#[derive(Clone, Copy)]
pub(super) struct ArrR {
    pub ns: u32,
    pub ne: u32,
    pub base: usize,
    // The next auto index of an indexed literal.
    pub next: u64,
    pub append: bool,
    pub assoc: bool,
    // A bare assignment, all or nothing; a declare operand keeps a partial build.
    pub plain: bool,
    // A declare operand rejected by an indexed/associative conversion.
    pub skip: bool,
}

// The side of a literal not visible under its name. An indexed literal is staged
// here, so its words still see the old value (except a plain `$name`, see
// `arr_view`); an associative one is built in place and keeps the old value here. `pend` is a key word awaiting its value.
pub(super) struct Stash {
    arr: Option<ShellArray>,
    scalar: Option<EnvValue>,
    pend: Option<KBytes>,
}

// M_DECL flag bits shared with the compiler.
pub(super) const F_ASSOC: u16 = 1;
pub(super) const F_INDEX: u16 = 2;
pub(super) const F_INT: u16 = 4;
pub(super) const F_LOWER: u16 = 8;
pub(super) const F_UPPER: u16 = 16;
pub(super) const F_READONLY: u16 = 32;
pub(super) const F_EXPORT: u16 = 64;
pub(super) const F_VAL: u16 = 1 << 8;
pub(super) const F_APP: u16 = 1 << 9;
pub(super) const KIND_SHIFT: u16 = 10;
// The first operand of a declare command resets its sticky failure.
pub(super) const F_FIRST: u16 = 1 << 12;
pub(super) const F_TYPESET: u16 = 1 << 13;
// Marks every compiled declare operand even when all other flag bits are zero.
pub(super) const F_DECL: u16 = 1 << 14;
// Carries word_glob hits (or skips the next raw assign word's hit) before INVOKE.
pub(super) const F_WG_ONLY: u16 = 1 << 15;
pub(super) const D_DECLARE: u8 = 0;
pub(super) const D_READONLY: u8 = 1;
pub(super) const D_EXPORT: u8 = 2;
pub(super) const D_LOCAL: u8 = 3;

impl Fiber {
    pub(super) fn bc_aset(&mut self, i: &Insn) -> Result<(), Fail> {
        // The declare flags are banked: they pick the storage kind before any element.
        let flags = self.vm.bc.run.dflags;
        let name = self.bc_name(i.a, i.b)?;
        let was = self.arrays.arrays.get(&name).map(|a| matches!(a, ShellArray::Assoc(_)));
        let assoc = if flags & F_ASSOC != 0 { true } else if flags & F_INDEX != 0 { false } else { was == Some(true) };
        let plain = flags & F_VAL == 0;
        let mut a = ArrR { ns: i.a, ne: i.b, base: self.vm.bc.run.marks.len(), next: 0, append: i.op == ASETA, assoc, plain, skip: false };
        let kind = ((flags >> KIND_SHIFT) & 3) as u8;
        if !plain && kind == D_DECLARE && (if assoc { self.full_indexed(&name) } else { was == Some(true) }) {
            self.conv_fail(&name, assoc)?;
            a.skip = true;
            self.vm.bc.run.arr = Some(a);
            return Ok(());
        }
        if self.is_readonly(&name) { return self.ro_fail(&name, kind, true); }
        // `declare -i/-l/-u` already apply to the elements.
        if !plain { self.decl_flags_apply(&name, flags & (F_INT | F_LOWER | F_UPPER))?; }
        let (cap, live) = (self.shell.lim.vals[I_ARRAY_ELEMENTS], &self.live);
        let old = self.arrays.arrays.get(&name).filter(|_| a.append);
        let mut st = match old {
            Some(o) => o.try_clone_in(live)?,
            None if assoc => ShellArray::Assoc(KVec::new_in(live)),
            None => ShellArray::Indexed(KVec::new_in(live)),
        };
        // An appended scalar becomes element 0.
        if let Some(e) = self.env.get(&name).filter(|_| a.append && was.is_none()) {
            if assoc { st.set_assoc(b"0", &e.value, false, cap, live)?; } else { st.set_indexed(0, &e.value, false, cap, live)?; }
        }
        a.next = st.max_index().map_or(0, |m| m.saturating_add(1));
        let mut s = Stash { arr: Some(st), scalar: None, pend: None };
        if assoc { self.arr_swap(&name, &mut s)?; }
        let s = KBox::try_new_in(s, &self.live).map_err(|(_, e)| e)?;
        let r = &mut self.vm.bc.run;
        (r.arr, r.stash) = (Some(a), Some(s));
        Ok(())
    }

    // One literal word: a keyed `[k]=v` (key span) or the fields of a plain word (NONE, n).
    pub(super) fn bc_elem(&mut self, i: &Insn) -> Result<(), Fail> {
        let r = &mut self.vm.bc.run;
        let base = r.marks.pop().ok_or(Invalid)?;
        let mut a = r.arr.ok_or(Invalid)?;
        let keyed = i.a != u32::MAX;
        let n = r.values.len().checked_sub(base).ok_or(Invalid)?;
        if a.base != base || (keyed && n != 1) { return Err(Invalid.into()); }
        let name = self.bc_name(a.ns, a.ne)?;
        let key = if keyed { Some(self.bc_name(i.a, i.b)?) } else { None };
        let mut res = Ok(());
        // An empty associative word still names an empty key.
        let count = if a.skip { 0 } else { n.max(usize::from(a.assoc)) };
        for k in 0..count {
            let v = self.vm.bc.run.values.get_mut(base + k).map(|v| core::mem::replace(v, KBytes::new_in(&self.live)));
            res = self.arr_put(&name, key.as_deref(), v.unwrap_or_else(|| KBytes::new_in(&self.live)), &mut a);
            if res.is_err() { break; }
        }
        self.vm.bc.run.values.truncate(base);
        if let Err(e) = res {
            if matches!(e, Fail::Arith(_)) {
                // A failed declare operand keeps its partial array and still locks it.
                self.arr_finish(&name, &a, !a.plain)?;
                // A restored scalar moves to the end of the environment.
                if let Some(p) = self.env.position(&name).filter(|_| a.plain && !a.assoc) {
                    let (_, e) = self.env.remove_at(p);
                    self.env.set(&name, &e.value, e.exported)?;
                }
                let fl = self.vm.bc.run.dflags;
                if !a.plain && (fl & F_READONLY != 0 || ((fl >> KIND_SHIFT) & 3) as u8 == D_READONLY) {
                    self.arrays.set_attr(&name, VarAttrs::READONLY, &self.live)?;
                }
            }
            return Err(e);
        }
        self.vm.bc.run.arr = Some(a);
        Ok(())
    }

    // Finalizes a literal: an empty `name=()` still creates the array, and pending
    // declare flags (attributes, readonly/export kind) apply to it.
    pub(super) fn bc_aend(&mut self, i: &Insn) -> Result<(), Fail> {
        let (mut a, flags) = {
            let r = &mut self.vm.bc.run;
            let a = r.arr.take().ok_or(Invalid)?;
            if i.a as usize != a.base || r.values.len() != a.base || r.marks.len() != a.base {
                return Err(Invalid.into());
            }
            (a, core::mem::take(&mut r.dflags))
        };
        if a.skip { self.last_exit = 1; return Ok(()); }
        let name = self.bc_name(a.ns, a.ne)?;
        // A last key word gets an empty value.
        if self.vm.bc.run.stash.as_ref().is_some_and(|s| s.pend.is_some()) {
            self.arr_put(&name, None, KBytes::new_in(&self.live), &mut a)?;
        }
        self.arr_finish(&name, &a, true)?;
        // `readonly`/`export` literal operands lock or export the array once it is built.
        let kind = ((flags >> KIND_SHIFT) & 3) as u8;
        let fl = if kind == D_READONLY { F_READONLY } else if kind == D_EXPORT { F_EXPORT } else { 0 };
        self.decl_flags_apply(&name, flags | fl)?;
        if !a.plain { self.last_exit = i32::from(self.vm.bc.run.dfail); }
        Ok(())
    }

    // Stores one value: associative words pair up as key and value (a key word takes
    // even a keyed next word as its value); indexed values continue after the last index.
    fn arr_put(&mut self, name: &[u8], key: Option<&[u8]>, v: KBytes, a: &mut ArrR) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        if a.assoc {
            let s = self.vm.bc.run.stash.as_deref_mut().ok_or(Invalid)?;
            let (k, v) = match (s.pend.take(), key) {
                (None, Some(k)) => {
                    let v = self.apply_var_attrs(name, v)?;
                    return self.assign_subscript(name, k, &v, false);
                }
                (None, None) => { s.pend = Some(v); return Ok(()); }
                (Some(p), Some(k)) => {
                    let mut t = KBytes::with_capacity_in(k.len() + v.len() + 3, &self.live)?;
                    for part in [b"[", k, b"]=", &v[..]] { t.try_extend_from_slice(part)?; }
                    (p, t)
                }
                (Some(p), None) => (p, v),
            };
            let v = self.apply_var_attrs(name, v)?;
            return self.arrays.ensure_assoc(name, &self.live)?.set_assoc(&k, &v, false, cap, &self.live);
        }
        let v = self.apply_var_attrs(name, v)?;
        let idx = match key {
            None => a.next,
            Some(k) => {
                let n = crate::num::f64_trunc(self.eval_arith_str(k)?) as i64;
                let max = self.vm.bc.run.stash.as_ref().and_then(|s| s.arr.as_ref()).and_then(ShellArray::max_index);
                match u64::try_from(n).ok().or_else(|| index_from_end(max, n)) {
                    Some(x) => x,
                    None => {
                        let mut m = KBytes::new_in(&self.live);
                        for part in [name, b"[", k, b"]: bad array subscript"] { m.try_extend_from_slice(part)?; }
                        return Err(Fail::Arith(m));
                    }
                }
            }
        };
        let st = self.vm.bc.run.stash.as_deref_mut().and_then(|s| s.arr.as_mut()).ok_or(Invalid)?;
        st.set_indexed(idx, &v, false, cap, &self.live)?;
        a.next = idx.saturating_add(1);
        Ok(())
    }

    // A plain `$name` of an indexed literal's own target reads the literal being built
    // (its element 0), as shipped does, unless the target was an array or an unquoted
    // old value would glob: those words expand on the old value first.
    pub(super) fn arr_view(&mut self, name: &[u8], split: bool) -> Result<KBytes, Fail> {
        let glob = split && !self.opts.noglob && self.env.get(name).is_some_and(|e| e.value.iter().any(|c| b"*?[".contains(c)));
        let r = &self.vm.bc.run;
        if r.arr.is_some_and(|a| a.assoc || a.skip) || glob || self.arrays.arrays.contains_key(name) { return self.bc_value(name); }
        let v = r.stash.as_ref().and_then(|s| s.arr.as_ref()).and_then(|a| a.get_indexed(0)).unwrap_or(b"");
        Ok(bytes_in(v, &self.live)?)
    }

    // Exchanges the array and scalar under `name` with the stashed ones.
    fn arr_swap(&mut self, name: &[u8], s: &mut Stash) -> Result<(), Fail> {
        let arr = self.arrays.arrays.remove(name);
        let sc = self.env.position(name).map(|p| self.env.remove_at(p).1);
        if let Some(x) = s.arr.take() { self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, x)?; }
        if let Some(e) = s.scalar.take() { self.env.set(name, &e.value, e.exported)?; }
        (s.arr, s.scalar) = (arr, sc);
        Ok(())
    }

    // Ends a literal, keeping the new value or restoring the old one.
    pub(super) fn arr_finish(&mut self, name: &[u8], a: &ArrR, keep: bool) -> Result<(), Fail> {
        let Some(mut s) = self.vm.bc.run.stash.take() else { return Ok(()) };
        if keep != a.assoc { self.arr_swap(name, &mut s)?; }
        Ok(())
    }

    // `name=value`, `name+=value`, `name[sub]=value`: subscript, element 0 of an
    // existing array, or a scalar (concatenated on append), with attributes applied.
    pub(super) fn bc_assign(&mut self, name: &[u8], value: KBytes, append: bool) -> Result<(), Fail> {
        let (base, sub) = match split_sub(name) {
            Some((b, s)) => (b, Some(s)),
            None => (name, None),
        };
        if self.is_readonly(base) { return Err(Fail::Readonly(bytes_in(base, &self.live)?)); }
        let val = self.apply_var_attrs(base, value)?;
        if let Some(sub) = sub {
            return self.assign_subscript(base, sub, &val, append);
        }
        if self.arrays.arrays.contains_key(name) {
            // An implicit element 0 is replaced, even on append.
            return self.assign_subscript(name, b"0", &val, false);
        }
        let exported = self.opts.allexport || self.arrays.has_attr(name, VarAttrs::EXPORTED)
            || self.env.get(name).is_some_and(|e| e.exported);
        if append {
            let old = self.env.get(name).map(|e| e.value.as_slice()).unwrap_or(b"");
            let mut joined = KBytes::with_capacity_in(old.len() + val.len(), &self.live)?;
            joined.try_extend_from_slice(old)?;
            joined.try_extend_from_slice(&val)?;
            if utf16_len(&joined) as u64 > self.shell.lim.vals[I_STRING_LENGTH] { return Err(Fail::StringLength); }
            self.env.set(name, &joined, exported)?;
        } else {
            self.env.set(name, &val, exported)?;
        }
        Ok(())
    }

    // One declare-family operand. The value word was completed for this op.
    pub(super) fn bc_decl(&mut self, i: &Insn) -> Result<(), Fail> {
        let (mut flags, value) = {
            let r = &mut self.vm.bc.run;
            let base = r.marks.pop().ok_or(Invalid)?;
            if r.values.len() != base + 1 { return Err(Invalid.into()); }
            (core::mem::take(&mut r.dflags), r.values.pop().ok_or(Invalid)?)
        };
        let name = self.bc_name(i.a, i.b)?;
        let kind = ((flags >> KIND_SHIFT) & 3) as u8;
        // Attributes guard and apply to the base name, not a subscript operand.
        let base: &[u8] = split_sub(&name).map_or(&name[..], |(b, _)| b);
        // `readonly`/`export` are `declare -r`/`declare -x`: the kind implies the attribute bit.
        if kind == D_READONLY { flags |= F_READONLY; }
        if kind == D_EXPORT { flags |= F_EXPORT; }
        // `readonly`/`export` ignore a subscript operand, except that `export`
        // diagnoses it as not a valid identifier.
        if matches!(kind, D_READONLY | D_EXPORT) && base.len() != name.len() {
            if kind == D_EXPORT {
                self.diag(&[b"export: `", &name, b"': not a valid identifier"], 1)?;
                (self.vm.bc.run.dfail, self.last_exit) = (true, 1);
                return Ok(());
            }
            self.last_exit = i32::from(self.vm.bc.run.dfail);
            return Ok(());
        }
        // A valueless subscript operand of `declare`/`typeset` is not a valid identifier.
        if kind == D_DECLARE && flags & F_VAL == 0 && base.len() != name.len() {
            self.diag(&[b"typeset: `", &name, b"': not a valid identifier"], 1)?;
            (self.vm.bc.run.dfail, self.last_exit) = (true, 1);
            return Ok(());
        }
        if kind == D_LOCAL {
            self.write_out(Chan::Stderr, b"bash: local: can only be used in a function\n")?;
            self.last_exit = 1;
            return Ok(());
        }
        if kind == D_DECLARE && flags & F_ASSOC != 0 && self.full_indexed(base) {
            return self.conv_fail(base, true);
        }
        if flags & F_VAL != 0 {
            // The readonly guard fires before any attribute is set; the bit itself is
            // applied after the value, so `readonly r=1` assigns and then locks. An
            // indexed attribute applies only to valueless operands (`declare -a c=1`
            // keeps the scalar), while `-A` also converts a valued operand to assoc.
            if self.is_readonly(base) { return self.ro_fail(base, kind, false); }
            let mut decl_idx = None;
            if kind == D_DECLARE && !self.arrays.is_assoc(base) && flags & F_ASSOC == 0 {
                if let Some((_, sub)) = split_sub(&name) {
                    let v = if !sub.is_empty() && sub.iter().all(u8::is_ascii_digit) {
                        sub.iter().fold(0u64, |a, &b| a.saturating_mul(10).saturating_add(u64::from(b - b'0')))
                    } else {
                        let f = self.eval_arith_str(sub)?;
                        if f < 0.0 { self.last_exit = i32::from(self.vm.bc.run.dfail); return Ok(()); }
                        if f > array::MAX_SAFE_INT as f64 { u64::MAX } else { f as u64 }
                    };
                    if v > array::MAX_SAFE_INT {
                        let line = expand::number(i64::from(self.current_line.max(1)));
                        self.diag(&[b"line ", line.bytes(), b": ", &name, b": bad array subscript"], 1)?;
                        self.vm.bc.run.dfail = true;
                        return Ok(());
                    }
                    decl_idx = Some(v);
                }
            }
            self.decl_flags_apply(base, flags & !(F_READONLY | F_INDEX))?;
            if let Some(idx) = decl_idx {
                let (cap, append) = (self.shell.lim.vals[I_ARRAY_ELEMENTS], flags & F_APP != 0);
                let v = self.apply_var_attrs(base, value)?;
                self.append_fits(base, Ok(idx), &v, append)?;
                if let Some(pos) = self.env.position(base).filter(|_| !self.arrays.arrays.contains_key(base)) {
                    let (_, prev) = self.env.remove_at(pos);
                    let arr = self.arrays.ensure_indexed(base, &self.live)?;
                    arr.set_indexed(0, &prev.value, false, cap, &self.live)?;
                }
                let arr = self.arrays.ensure_indexed(base, &self.live)?;
                arr.set_indexed(idx, &v, append, cap, &self.live)?;
            } else if kind != D_DECLARE && flags & F_APP == 0 && base.len() == name.len() && self.arrays.arrays.contains_key(base) {
                // `readonly`/`export` set a scalar beside an array of the same name.
                let v = self.apply_var_attrs(base, value)?;
                let ex = self.opts.allexport || self.arrays.has_attr(base, VarAttrs::EXPORTED) || self.env.get(base).is_some_and(|e| e.exported);
                self.env.set(base, &v, ex)?;
            } else {
                self.bc_assign(&name, value, flags & F_APP != 0)?;
            }
            if flags & F_READONLY != 0 { self.arrays.set_attr(base, VarAttrs::READONLY, &self.live)?; }
        } else {
            self.decl_flags_apply(base, flags)?;
            if kind == D_DECLARE && flags & (F_EXPORT | F_INDEX | F_ASSOC) == 0 && self.env.get(base).is_none() {
                self.arrays.set_attr(base, VarAttrs::DECLARED, &self.live)?;
            }
            if kind == D_EXPORT {
                // `export name` marks an existing scalar exported and creates a missing
                // one as an empty exported variable; arrays are skipped.
                if !self.arrays.arrays.contains_key(base) {
                    match self.env.position(base) {
                        Some(pos) => {
                            // In place: the variable keeps its environment position.
                            if let Some(mut e) = self.env.entry(pos).map(|(_, e)| e.clone()) {
                                e.exported = true;
                                drop(self.env.replace_at(pos, e));
                            }
                        }
                        None => { self.env.set(base, b"", true)?; }
                    }
                }
            }
        }
        // `readonly -a`/`export -a` leave an empty indexed array beside a scalar.
        if kind != D_DECLARE && flags & F_INDEX != 0 && !self.arrays.arrays.contains_key(base) { self.arrays.ensure_indexed(base, &self.live)?; }
        self.last_exit = i32::from(self.vm.bc.run.dfail);
        Ok(())
    }

    /// Appends the names of every bc2-defined function (for `declare -f`/`-F` listings).
    pub(in crate::fiber) fn bc_fn_names(&self, out: &mut KVec<KBytes>) -> Result<(), Fail> {
        for &(a, b, _, u) in self.vm.bc.fns.iter() {
            if let Some(name) = self.bc_unit_slice(u, a, b) {
                out.try_push(bytes_in(name, &self.live)?)?;
            }
        }
        Ok(())
    }

    pub(super) fn bc_name(&self, a: u32, b: u32) -> Result<KBytes, Fail> {
        Ok(bytes_in(self.vm.bc.pool.slice(a as usize, b as usize).ok_or(Invalid)?, &self.live)?)
    }

    // Only a non-empty indexed array refuses `declare -A`.
    fn full_indexed(&self, name: &[u8]) -> bool {
        matches!(self.arrays.arrays.get(name), Some(ShellArray::Indexed(v)) if !v.is_empty())
    }

    // A readonly operand is fatal for `declare`; `readonly`/`export` report it with
    // status 1 and skip the operand, or with `stop` (a literal) end the command.
    fn ro_fail(&mut self, name: &[u8], kind: u8, stop: bool) -> Result<(), Fail> {
        let mut m = bytes_in(name, &self.live)?;
        if !matches!(kind, D_READONLY | D_EXPORT) { return Err(Fail::Readonly(m)); }
        m.try_extend_from_slice(b": readonly variable")?;
        if stop { return Err(Fail::Arith(m)); }
        self.vm.bc.run.dfail = true;
        self.bc_arith_error(&m, false)
    }

    // The `declare` indexed/associative conversion error: the operand is skipped.
    fn conv_fail(&mut self, name: &[u8], to_assoc: bool) -> Result<(), Fail> {
        let what: &[u8] = if to_assoc { b": cannot convert indexed to associative array\n" } else { b": cannot convert associative to indexed array\n" };
        for part in [b"bash: declare: ", name, what] { self.write_out(Chan::Stderr, part)?; }
        (self.vm.bc.run.dfail, self.last_exit) = (true, 1);
        Ok(())
    }

    // Applies the attribute bits of a declare operand or literal to its name.
    fn decl_flags_apply(&mut self, name: &[u8], flags: u16) -> Result<(), Fail> {
        let fl = flags & 0xFF;
        if fl & F_ASSOC != 0 && !self.arrays.is_assoc(name) {
            // An existing scalar or empty indexed array becomes an empty associative array.
            if let Some(pos) = self.env.position(name) { drop(self.env.remove_at(pos)); }
            self.arrays.ensure_assoc(name, &self.live)?;
        }
        if fl & F_INDEX != 0 && !self.arrays.arrays.contains_key(name) && self.env.position(name).is_none() {
            // `declare -a` on an existing scalar leaves the scalar untouched.
            self.arrays.ensure_indexed(name, &self.live)?;
        }
        for (bit, attr) in [
            (F_INT, VarAttrs::INTEGER),
            (F_LOWER, VarAttrs::LOWER),
            (F_UPPER, VarAttrs::UPPER),
            (F_READONLY, VarAttrs::READONLY),
            (F_EXPORT, VarAttrs::EXPORTED),
        ] {
            if fl & bit != 0 { self.arrays.set_attr(name, attr, &self.live)?; }
        }
        Ok(())
    }
}

// `${#...}` length of a span without the leading `#`.
pub(super) fn bc_length(fiber: &mut Fiber, span: &[u8]) -> Result<KBytes, Fail> {
    match fiber.param_length(span)? {
        PVal::Str(s) => Ok(s),
        PVal::List(_, _) => Ok(KBytes::new_in(&fiber.live)),
    }
}
