//! Array literals, subscript assignment and declare-family operands (SZ-BC2 S5a).
//! Indexed and associative storage, attribute bits and scope snapshots are shared
//! with the shipped engine; only the bc2 lowering lives here.
use super::code::{Fault::Invalid, Insn, ASETA};
use super::*;
use crate::fiber::array::{ShellArray, VarAttrs};
use crate::fiber::expand::number;
use crate::fiber::param::{split_sub, PVal};
use crate::fiber::syntax::utf16_len;
use crate::limits::{I_ARRAY_ELEMENTS, I_STRING_LENGTH};
use crate::util::bytes_in;

// `base[@]` / `base[*]` list span of a parameter name.
pub(super) fn arr_list(name: &[u8]) -> Option<(&[u8], bool)> {
    if let Some(b) = name.strip_suffix(b"[@]") { Some((b, false)) } else { name.strip_suffix(b"[*]").map(|b| (b, true)) }
}

// An open array literal between ASET/ASETA and AEND.
#[derive(Clone, Copy)]
pub(super) struct ArrR {
    pub ns: u32,
    pub ne: u32,
    pub append: bool,
    pub assoc: bool,
    pub base: usize,
    pub opened: bool,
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
pub(super) const D_DECLARE: u8 = 0;
pub(super) const D_READONLY: u8 = 1;
pub(super) const D_EXPORT: u8 = 2;
pub(super) const D_LOCAL: u8 = 3;

impl Fiber {
    pub(super) fn bc_aset(&mut self, i: &Insn) -> Result<(), Fail> {
        // The declare kind (-A/-a) is already banked in dflags: pick the storage kind
        // now, so elements are stored before AEND applies the remaining attributes.
        let kind = self.vm.bc.run.dflags & (F_ASSOC | F_INDEX);
        let assoc = if kind & F_ASSOC != 0 {
            true
        } else if kind & F_INDEX != 0 {
            false
        } else {
            let src = core::mem::replace(&mut self.vm.bc.pool, Pool::new(&self.live));
            let name = bytes_in(src.slice(i.a as usize, i.b as usize).ok_or(Invalid)?, &self.live)?;
            self.vm.bc.pool = src;
            self.arrays.is_assoc(&name)
        };
        let r = &mut self.vm.bc.run;
        r.arr = Some(ArrR { ns: i.a, ne: i.b, append: i.op == ASETA, base: r.marks.len(), opened: false, assoc });
        Ok(())
    }

    // One literal element: a keyed `[k]=v` (key span) or an auto index (NONE, n).
    pub(super) fn bc_elem(&mut self, i: &Insn) -> Result<(), Fail> {
        let (a, value) = {
            let r = &mut self.vm.bc.run;
            let base = r.marks.pop().ok_or(Invalid)?;
            if r.values.len() != base + 1 { return Err(Invalid.into()); }
            let value = r.values.pop().ok_or(Invalid)?;
            let a = r.arr.ok_or(Invalid)?;
            if a.base != base { return Err(Invalid.into()); }
            (a, value)
        };
        let (name, key) = {
            let src = core::mem::replace(&mut self.vm.bc.pool, Pool::new(&self.live));
            let name = bytes_in(src.slice(a.ns as usize, a.ne as usize).ok_or(Invalid)?, &self.live)?;
            let key = if i.a == u32::MAX {
                None
            } else {
                Some(bytes_in(src.slice(i.a as usize, i.b as usize).ok_or(Invalid)?, &self.live)?)
            };
            self.vm.bc.pool = src;
            (name, key)
        };
        let mut a = a;
        self.arr_elem_apply(&name, key.as_deref(), i.b as u64, value, &mut a)?;
        self.vm.bc.run.arr = Some(a);
        Ok(())
    }

    // Finalizes a literal: an empty `name=()` still creates the array, and pending
    // declare flags (attributes, readonly/export/local kind) apply to it.
    pub(super) fn bc_aend(&mut self, i: &Insn) -> Result<(), Fail> {
        let (a, flags) = {
            let r = &mut self.vm.bc.run;
            let a = r.arr.take().ok_or(Invalid)?;
            if i.a as usize != a.base || r.values.len() != a.base || r.marks.len() != a.base {
                return Err(Invalid.into());
            }
            (a, core::mem::take(&mut r.dflags))
        };
        let name = {
            let src = core::mem::replace(&mut self.vm.bc.pool, Pool::new(&self.live));
            let name = bytes_in(src.slice(a.ns as usize, a.ne as usize).ok_or(Invalid)?, &self.live)?;
            self.vm.bc.pool = src;
            name
        };
        if !a.opened {
            if self.is_readonly(&name) { return Err(Fail::Readonly(bytes_in(&name, &self.live)?)); }
            if !a.append {
                self.arrays.arrays.remove(&name);
                if let Some(pos) = self.env.position(&name) { drop(self.env.remove_at(pos)); }
            }
            if a.assoc { self.arrays.ensure_assoc(&name, &self.live)?; }
            else { self.arrays.ensure_indexed(&name, &self.live)?; }
        }
        // `readonly`/`export` literal operands lock or export the array once it is built.
        let kind = ((flags >> KIND_SHIFT) & 3) as u8;
        let fl = if kind == D_READONLY { F_READONLY } else if kind == D_EXPORT { F_EXPORT } else { 0 };
        self.decl_flags_apply(&name, flags | fl)
    }

    // Stores one literal element, opening (or replacing) the array on the first.
    fn arr_elem_apply(&mut self, name: &[u8], key: Option<&[u8]>, auto: u64, value: KBytes, a: &mut ArrR) -> Result<(), Fail> {
        if self.is_readonly(name) { return Err(Fail::Readonly(bytes_in(name, &self.live)?)); }
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        if !a.opened {
            if !a.append {
                self.arrays.arrays.remove(name);
                if let Some(pos) = self.env.position(name) { drop(self.env.remove_at(pos)); }
            }
            if a.assoc { self.arrays.ensure_assoc(name, &self.live)?; }
            else { self.arrays.ensure_indexed(name, &self.live)?; }
            a.opened = true;
        }
        let val = self.apply_var_attrs(name, value)?;

        match key {
            Some(k) => self.assign_subscript(name, k, &val, false)?,
            None => {
                if self.arrays.is_assoc(name) {
                    self.assign_subscript(name, number(auto as i64).bytes(), &val, false)?;
                } else {
                    let next = self.arrays.arrays.get(name).and_then(ShellArray::max_index).map_or(0, |m| m.saturating_add(1));
                    let arr = self.arrays.ensure_indexed(name, &self.live)?;
                    if matches!(arr, ShellArray::Indexed(v) if v.len() as u64 >= cap) { return Err(Fail::Elements); }
                    arr.set_indexed(next, &val, false, cap, &self.live)?;
                }
            }
        }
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
        let name = {
            let src = core::mem::replace(&mut self.vm.bc.pool, Pool::new(&self.live));
            let name = bytes_in(src.slice(i.a as usize, i.b as usize).ok_or(Invalid)?, &self.live)?;
            self.vm.bc.pool = src;
            name
        };
        let kind = ((flags >> KIND_SHIFT) & 3) as u8;
        // Attributes guard and apply to the base name, not a subscript operand.
        let base: &[u8] = split_sub(&name).map_or(&name[..], |(b, _)| b);
        // `readonly`/`export` are `declare -r`/`declare -x`: the kind implies the attribute bit.
        if kind == D_READONLY { flags |= F_READONLY; }
        if kind == D_EXPORT { flags |= F_EXPORT; }
        if kind == D_LOCAL {
            self.write_out(Chan::Stderr, b"bash: local: can only be used in a function\n")?;
            self.last_exit = 1;
            return Ok(());
        }
        if flags & F_VAL != 0 {
            // The readonly guard fires before any attribute is set; the bit itself is
            // applied after the value, so `readonly r=1` assigns and then locks. An
            // indexed attribute applies only to valueless operands (`declare -a c=1`
            // keeps the scalar), while `-A` also converts a valued operand to assoc.
            if self.is_readonly(base) { return Err(Fail::Readonly(bytes_in(base, &self.live)?)); }
            self.decl_flags_apply(base, flags & !(F_READONLY | F_INDEX))?;
            self.bc_assign(&name, value, flags & F_APP != 0)?;
            if flags & F_READONLY != 0 { self.arrays.set_attr(base, VarAttrs::READONLY, &self.live)?; }
        } else {
            self.decl_flags_apply(base, flags)?;
            if kind == D_EXPORT {
                // `export name` marks an existing scalar exported and creates a missing
                // one as an empty exported variable; arrays are skipped.
                if !self.arrays.arrays.contains_key(base) {
                    match self.env.position(base) {
                        Some(pos) => {
                            let (_, e) = self.env.remove_at(pos);
                            self.env.set(base, &e.value, true)?;
                        }
                        None => { self.env.set(base, b"", true)?; }
                    }
                }
            }
        }
        self.last_exit = 0;
        Ok(())
    }

    // Applies the attribute bits of a declare operand or literal to its name.
    fn decl_flags_apply(&mut self, name: &[u8], flags: u16) -> Result<(), Fail> {
        let fl = flags & 0xFF;
        if fl & F_ASSOC != 0 && !self.arrays.arrays.contains_key(name) {
            // An existing scalar becomes an empty associative array, not a converted element.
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
