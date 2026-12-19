//! Array literals, subscript assignment and declare-family operands (SZ-BC2 S5a).
//! Indexed and associative storage, attribute bits and scope snapshots are shared
//! with the shipped engine; only the bc2 lowering lives here.
use super::code::{Fault::Invalid, Insn, ASETA};
use super::*;
use crate::fiber::array::{ShellArray, VarAttrs};
use crate::fiber::expand::{number, BYTE_CHUNK};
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
pub(super) const F_PRINT: u16 = 128;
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
            let src = core::mem::replace(&mut self.vm.bc.source, KBytes::new_in(&self.live));
            let name = bytes_in(src.get(i.a as usize..i.b as usize).ok_or(Invalid)?, &self.live)?;
            self.vm.bc.source = src;
            self.arrays.is_assoc(&name)
        };
        let r = &mut self.vm.bc.run;
        r.arr = Some(ArrR { ns: i.a, ne: i.b, append: i.op == ASETA, base: r.marks.len(), opened: false, assoc });
        Ok(())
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
}
