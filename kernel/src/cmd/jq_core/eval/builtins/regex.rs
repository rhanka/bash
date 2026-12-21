//! Regex dispatch (`test`, `match`, `capture`) reusing `crate::regex` in Perl mode (JQB PR 2).
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail, DONE};
use super::{arg_at, text_of, Builtin};
use crate::mem::{Budget, KBytes};
use crate::regex::{Captures, CompileLimits, CompiledRegex, RegexFlags, RegexMode};

fn parse_flags(bytes: &[u8]) -> (RegexFlags, bool) {
    let mut f = RegexFlags { js_quantifiers: true, ..RegexFlags::default() };
    let mut g = false;
    for &b in bytes {
        match b {
            b'i' => f.ignore_case = true,
            b'm' => f.multiline = true,
            b's' => f.dot_all = true,
            b'g' => g = true,
            _ => {}
        }
    }
    (f, g)
}

pub(super) fn cap_at<'a>(hay: &'a [u8], caps: &Captures, idx: usize) -> Option<&'a [u8]> {
    let sp = caps.group(idx)?;
    hay.get(sp.start..sp.end)
}

#[inline(never)]
pub(super) fn run_cap(re: &mut CompiledRegex, hay: &[u8], at: usize, budget: &Budget, meter: &mut Meter)
    -> Result<Option<Captures>, QueryFail>
{
    let mut failed = false;
    let res = match re.captures_at(hay, at, budget, &mut |w| {
        if meter.charge_step(w).is_err() { failed = true; Err(()) } else { Ok(()) }
    }) {
        Ok(c) => c,
        Err(_) => None,
    };
    if failed { meter.charge(0)?; }
    Ok(res)
}

impl Eval {
    #[inline(never)]
    pub(super) fn regex_op(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail>
    {
        let p = self.current.phase as usize;
        if p < args.len as usize {
            if let Some(node) = arg_at(prog, args, p) { return self.spawn(node, self.current.input); }
        }
        let is_sub = matches!(b, Builtin::Sub | Builtin::Gsub);
        let input = self.current.input;
        let Value::Text(hid) = input else {
            return match b {
                Builtin::Test => self.emit(Value::Bool(false)),
                Builtin::Scan | Builtin::Splits => { self.phase(DONE); Ok(()) }
                _ => self.emit(Value::Null),
            };
        };
        let pat_id = self.coerce_text(values, self.get(0, 0).unwrap_or(Value::Null), meter)?;
        let budget = values.budget().clone();
        let mut fl_bytes = KBytes::new_in(&budget);
        if let Some(Value::Text(id)) = self.get(if is_sub { 2 } else { 1 }, 0) {
            fl_bytes.try_extend_from_slice(values.text(id))?;
        }
        let (flags, gflag) = parse_flags(fl_bytes.as_slice());
        let (mut pat, mut hay) = (KBytes::new_in(&budget), KBytes::new_in(&budget));
        pat.try_extend_from_slice(values.text(pat_id))?;
        hay.try_extend_from_slice(values.text(hid))?;
        meter.charge(pat.len() as u64 + hay.len() as u64)?;
        let Ok(mut re) = CompiledRegex::compile(pat.as_slice(), RegexMode::Perl, flags,
            CompileLimits::default(), &budget) else {
            return match b {
                Builtin::Test => self.emit(Value::Bool(false)),
                Builtin::Scan | Builtin::Splits => { self.phase(DONE); Ok(()) }
                Builtin::Sub | Builtin::Gsub => self.emit(input),
                _ => self.emit(Value::Null),
            };
        };
        let hs = hay.as_slice();
        match b {
            Builtin::Test => {
                let mut failed = false;
                let hit = re.is_match(hs, &budget, &mut |w| {
                    if meter.charge_step(w).is_err() { failed = true; Err(()) } else { Ok(()) }
                }).unwrap_or(false);
                if failed { meter.charge(0)?; }
                self.emit(Value::Bool(hit))?;
            }
            Builtin::Match => {
                let Some(caps) = run_cap(&mut re, hs, 0, &budget, meter)? else {
                    self.phase(DONE); return Ok(());
                };
                let obj = self.match_obj(&re, hs, &caps, values, meter)?;
                self.emit(obj)?;
            }
            Builtin::Capture => {
                let hit = run_cap(&mut re, hs, 0, &budget, meter)?;
                let out = values.try_object()?;
                if let Some(caps) = hit {
                    for (name, idx) in re.group_names() {
                        if let Some(s) = cap_at(hs, &caps, *idx as usize) {
                            let kid = values.try_text(name.as_slice(), count_units(name.as_slice()) as u32)?;
                            let vv = text_of(values, s)?;
                            meter.member(false, 0)?;
                            values.try_set(out, kid, vv)?;
                        }
                    }
                }
                self.emit(Value::Object(out))?;
            }
            Builtin::Scan => self.re_scan(&mut re, hs, &budget, values, meter)?,
            Builtin::Splits => self.re_splits(&mut re, hs, &budget, values, meter)?,
            _ => self.re_sub(&mut re, hs, b == Builtin::Gsub || gflag, &budget, values, meter)?,
        }
        Ok(())
    }

    #[inline(never)]
    fn match_obj(&self, re: &CompiledRegex, hay: &[u8], caps: &Captures,
        values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail>
    {
        let sp = caps.full();
        let off = count_units(hay.get(..sp.start).unwrap_or(&[])) as f64;
        let full = hay.get(sp.start..sp.end).unwrap_or(&[]);
        let (obj, carr) = (values.try_object()?, values.try_array()?);
        for i in 1..=re.capture_count() {
            let s = cap_at(hay, caps, i).unwrap_or(&[]);
            let co = values.try_object()?;
            let (k_o, k_l, k_s, k_n) = (values.try_text(b"offset", 6)?, values.try_text(b"length", 6)?,
                values.try_text(b"string", 6)?, values.try_text(b"name", 4)?);
            let sv = text_of(values, s)?;
            values.try_set(co, k_o, Value::Null)?;
            values.try_set(co, k_l, Value::Num(count_units(s) as f64))?;
            values.try_set(co, k_s, sv)?;
            values.try_set(co, k_n, Value::Null)?;
            meter.member(true, i - 1)?;
            values.try_push(carr, Value::Object(co))?;
        }
        let (k_o, k_l, k_s, k_c) = (values.try_text(b"offset", 6)?, values.try_text(b"length", 6)?,
            values.try_text(b"string", 6)?, values.try_text(b"captures", 8)?);
        let fv = text_of(values, full)?;
        values.try_set(obj, k_o, Value::Num(off))?;
        values.try_set(obj, k_l, Value::Num(count_units(full) as f64))?;
        values.try_set(obj, k_s, fv)?;
        values.try_set(obj, k_c, Value::Array(carr))?;
        Ok(Value::Object(obj))
    }
}
