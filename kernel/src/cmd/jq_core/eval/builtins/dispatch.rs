//! Builtin dispatcher routing zero-arg, single-arg, HOF, and walk builtins (JQB PR 1).
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail, DONE};
use super::simple::{ascii_map, pred_match, type_name};
use super::{arg_at, has_key, Builtin};
use crate::mem::KBytes;

impl Eval {
    #[inline(never)]
    pub(super) fn dispatch(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        match b {
            Type => {
                let s = type_name(input);
                let id = values.try_text(s, s.len() as u32)?;
                self.emit(Value::Text(id))?;
            }
            Values | Nulls | Arrays | Objects | Iterables | Booleans | Numbers | Strings | Scalars => {
                if pred_match(b, input) { self.emit(input)?; } else { self.phase(DONE); }
            }
            Length => self.emit(self.length_val(values, input))?,
            Utf8ByteLen => match input {
                Value::Text(id) => self.emit(Value::Num(values.text(id).len() as f64))?,
                _ => return Err(self.err_val(values, input, b" only strings have UTF-8 byte length", meter)),
            },
            Keys | KeysUnsorted => match input {
                Value::Object(id) => { let o = self.key_array(values, id, b == Keys, meter)?; self.emit(o)?; }
                Value::Array(id) => { let o = self.index_array(values, values.array(id).len(), meter)?; self.emit(o)?; }
                _ => self.emit(Value::Null)?,
            },
            ToString => {
                let id = self.coerce_text(values, input, meter)?;
                self.emit(Value::Text(id))?;
            }
            ToJson => {
                let bytes = self.compact(values, input, meter)?;
                let units = count_units(bytes.as_slice()) as u32;
                let id = values.try_text(bytes.as_slice(), units)?;
                self.emit(Value::Text(id))?;
            }
            ToNumber => { let v = self.tonumber(values, input, meter)?; self.emit(v)?; }
            FromJson => { let v = self.fromjson(values, input, meter)?; self.emit(v)?; }
            Reverse => { let v = self.reverse_val(values, input, meter)?; self.emit(v)?; }
            Downcase | Upcase => { let v = ascii_map(values, input, b == Upcase, meter)?; self.emit(v)?; }
            Add if args.len == 0 => match input {
                Value::Array(id) => { let v = self.add_fold(values, Some(id), meter)?; self.emit(v)?; }
                _ => self.emit(Value::Null)?,
            },
            ToEntries => { let v = self.to_entries(values, input, meter)?; self.emit(v)?; }
            FromEntries => { let v = self.from_entries(values, input, meter)?; self.emit(v)?; }
            Sort | Unique | Min | Max => match input {
            Value::Array(id) => {
                let mut ks = crate::mem::KVec::new_in(values.budget());
                ks.try_extend_from_slice(values.array(id))?;
                let v = self.finish_by(b, id, ks.as_slice(), values, meter)?;
                self.emit(v)?;
            },
                _ => self.emit(Value::Null)?,
            },
            Flatten if args.len == 0 => {
                let v = self.flatten_arr(values, input, usize::MAX, meter)?;
                self.emit(v)?;
            }
            Has | In | StartsWith | EndsWith | LTrimStr | RTrimStr | Split | Join
            | Contains | Inside | Flatten | Add | Index | RIndex | Indices | BSearch => self.arg_op(b, args, prog, values, meter)?,
            ToBoolean | Trim | LTrim | RTrim | Combinations | Transpose | InStream
            | IndexMap | IsEmpty | IsValid | Skip | Until | While | Repeat
            | RecurseDown | Walk | Pick => self.dispatch_pr3(b, args, prog, values, meter)?,
            AtBase64 | AtBase64d | AtUri | AtCsv | AtTsv | AtSh | AtHtml | AtText
            | Ascii | Explode | Implode => { let v = self.fmt_op(b, input, values, meter)?; self.emit(v)?; }
            Test | Match | Capture | Scan | Splits | Sub | Gsub => self.regex_op(b, args, prog, values, meter)?,
            Map | MapValues | WithEntries => self.map_op(b, args, prog, values, meter)?,
            Any | All => self.any_all(b, args, prog, values, meter)?,
            First | Last => self.first_last(b, args, prog, values, meter)?,
            Nth | Limit => self.nth_limit(b, args, prog, values, meter)?,
            Range => self.range_op(args, prog, values, meter)?,
            SortBy | GroupBy | UniqueBy | MinBy | MaxBy => self.by_op(b, args, prog, values, meter)?,
            Recurse if args.len == 0 => self.recurse(input, values, meter)?,
            Recurse => self.recurse_op(args, prog, values, meter)?,
            Paths | LeafPaths => self.paths_op(b, args, prog, values, meter)?,
            Floor | Sqrt | Pow | Log | Infinite | Nan | IsInfinite | IsNan
            | IsNormal | Frexp | Ldexp | Significand => self.dispatch_pr4(b, args, prog, values, meter)?,
            Abs | Ceil | Round | Nearbyint | Trunc | Fabs | Modf | Exp | Exp2 | Log2 | Log10
            | Logb | Expm1 | Log1p | Cbrt | Asin | Acos | Atan | Atan2 | Sin | Cos | Tan
            | Sinh | Cosh | Tanh | Hypot | Copysign | Fmax | Fmin | Fdim | Remainder | Drem
            | Scalbln | Fma => self.dispatch_mathx(b, args, prog, values, meter)?,
            Now | ToDate | FromDate | GmTime | MkTime | StrfTime | StrpTime
            | ToStream | FromStream | TruncateStream | Builtins | Debug
            | InputLineNumber => self.dispatch_pr5(b, args, prog, values, meter)?,
        }
        Ok(())
    }

    #[inline(never)]
    fn dispatch_pr3(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        match b {
            ToBoolean | Trim | LTrim | RTrim => { let v = self.helper_op(b, input, values, meter)?; self.emit(v)?; }
            Combinations => self.combinations_op(args, prog, values, meter)?,
            Transpose => { let v = self.transpose_val(input, values, meter)?; self.emit(v)?; }
            InStream => self.in_stream_op(args, prog, values, meter)?,
            IndexMap => self.index_op(args, prog, values, meter)?,
            IsEmpty | IsValid => self.check_op(b, args, prog)?,
            Skip => self.skip_op(args, prog, values, meter)?,
            Until | While => self.loop_op(b, args, prog, meter)?,
            Repeat => self.repeat_op(args, prog, meter)?,
            RecurseDown if args.len == 0 => self.recurse(input, values, meter)?,
            RecurseDown => self.recurse_op(args, prog, values, meter)?,
            Walk => self.walk_op(args, prog, values, meter)?,
            Pick => self.pick_op(args, prog, values, meter)?,
            _ => {}
        }
        Ok(())
    }

    pub(super) fn str_arg_op(&mut self, b: Builtin, arg: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let input = self.current.input;
        match b {
            Builtin::Has => Ok(Value::Bool(has_key(values, input, arg))),
            Builtin::In => Ok(Value::Bool(has_key(values, arg, input))),
            Builtin::StartsWith | Builtin::EndsWith => {
                let Value::Text(a) = input else { return Ok(Value::Bool(false)) };
                let b_id = self.js_string(values, arg, meter)?;
                let (hay, nd) = (values.text(a), values.text(b_id));
                meter.charge(nd.len() as u64)?;
                Ok(Value::Bool(if b == Builtin::StartsWith { hay.starts_with(nd) } else { hay.ends_with(nd) }))
            }
            Builtin::LTrimStr | Builtin::RTrimStr => {
                let Value::Text(a) = input else { return Ok(input) };
                let b_id = self.js_string(values, arg, meter)?;
                let (hay, nd) = (values.text(a), values.text(b_id));
                meter.charge(nd.len() as u64)?;
                let Some(s) = (if b == Builtin::LTrimStr { hay.strip_prefix(nd) } else { hay.strip_suffix(nd) })
                    else { return Ok(input) };
                let mut tmp = KBytes::new_in(values.budget());
                tmp.try_extend_from_slice(s)?;
                let units = count_units(tmp.as_slice()) as u32;
                Ok(Value::Text(values.try_text(tmp.as_slice(), units)?))
            }
            Builtin::Index | Builtin::RIndex | Builtin::Indices => self.search_op(b, arg, values, meter),
            Builtin::BSearch => self.bsearch_val(input, arg, values, meter),
            Builtin::Split => {
                let Value::Text(src) = input else { return Ok(Value::Null) };
                let sep = self.js_string(values, arg, meter)?;
                self.split(values, src, sep, meter)
            }
            Builtin::Join => self.join_arr(values, input, arg, meter),
            Builtin::Contains => Ok(Value::Bool(self.contains_val(values, input, arg, meter)?)),
            Builtin::Inside => Ok(Value::Bool(self.contains_val(values, arg, input, meter)?)),
            _ => {
                if !matches!(input, Value::Array(_)) { return Ok(Value::Null); }
                let n = self.to_num(values, arg, meter)?;
                if n < 0.0 {
                    return Err(super::super::super::json::message(
                        values.budget(), &[b"flatten depth must not be negative"]));
                }
                let depth = if n.is_nan() { 0 }
                    else if n.is_finite() { crate::num::f64_trunc(n) as usize }
                    else { usize::MAX };
                self.flatten_arr(values, input, depth, meter)
            }
        }
    }

    #[inline(never)]
    fn arg_op(&mut self, b: Builtin, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(node, self.current.input);
        }
        if b == Builtin::Add { let v = self.add_fold(values, None, meter)?; return self.emit(v); }
        if matches!(b, Builtin::Join | Builtin::Flatten | Builtin::BSearch) {
            if self.last_len() == 0 && b != Builtin::BSearch && !matches!(self.current.input, Value::Array(_)) {
                return self.emit(Value::Null);
            }
            for i in 0..self.last_len() {
                if let Some(arg) = self.last(i) {
                    let v = self.str_arg_op(b, arg, values, meter)?;
                    self.check_slot(self.current.acc.len(), meter)?;
                    self.acc(v)?;
                }
            }
            self.phase(DONE);
        } else if let Some(arg) = self.last(0) {
            let v = self.str_arg_op(b, arg, values, meter)?;
            self.emit(v)?;
        } else {
            let inp = self.current.input;
            let v = match b {
                Builtin::LTrimStr | Builtin::RTrimStr => inp,
                Builtin::Split if matches!(inp, Value::Text(_)) => {
                    let id = values.try_array()?; values.try_push(id, inp)?; Value::Array(id)
                }
                Builtin::Split => Value::Null,
                _ => Value::Bool(false),
            };
            self.emit(v)?;
        }
        Ok(())
    }
}
