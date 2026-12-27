//! Math and IEEE-754 classification builtins (JQB PR 4).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail};
use super::{arg_at, Builtin};
use crate::mem::KBytes;
use crate::num::{acos_f64, asin_f64, atan2_f64, atan_f64, cbrt_f64, cos_f64, cosh_f64, exp2_f64, exp_f64, expm1_f64, f64_ceil, f64_floor, f64_round, f64_trunc, fdim_f64, fmax_f64, fmin_f64, hypot_f64, ldexp_f64, ln_f64, log10_f64, log2_f64, log1p_f64, logb_f64, pow_f64, remainder_f64, sign_f64, sin_f64, sinh_f64, sqrt_f64, tan_f64, tanh_f64};

fn log_val(n: f64) -> f64 {
    if n.is_nan() || n < 0.0 { f64::NAN }
    else if n == 0.0 { f64::NEG_INFINITY }
    else if n.is_infinite() { f64::INFINITY }
    else { ln_f64(n) }
}

fn frexp_val(values: &mut Values, x: f64, meter: &mut Meter) -> Result<Value, QueryFail> {
    let out = values.try_array()?;
    let (m, e) = if !x.is_finite() { (x, x) }
        else if x == 0.0 { (0.0, 0.0) }
        else {
            // Matches just-bash 3.6.0: floor(log2(|x|)) + 1 with 2^e overflowing past 1023.
            let e = f64_floor(log2_f64(x.abs())) + 1.0;
            (x / ldexp_f64(1.0, e), e)
        };
    meter.member(true, 0)?;
    values.try_push(out, Value::Num(m))?;
    meter.member(true, 1)?;
    values.try_push(out, Value::Num(e))?;
    Ok(Value::Array(out))
}

fn apply_unary(b: Builtin, n: f64) -> f64 {
    use Builtin::*;
    match b {
        Abs | Fabs => n.abs(),
        Ceil => f64_ceil(n),
        Round | Nearbyint => f64_round(n),
        Trunc => f64_trunc(n),
        Exp => exp_f64(n),
        Exp2 => exp2_f64(n),
        Log2 => log2_f64(n),
        Log10 => log10_f64(n),
        Logb => logb_f64(n),
        Expm1 => expm1_f64(n),
        Log1p => log1p_f64(n),
        Cbrt => cbrt_f64(n),
        Asin => asin_f64(n),
        Acos => acos_f64(n),
        Atan => atan_f64(n),
        Sin => sin_f64(n),
        Cos => cos_f64(n),
        Tan => tan_f64(n),
        Sinh => sinh_f64(n),
        Cosh => cosh_f64(n),
        Tanh => tanh_f64(n),
        _ => n,
    }
}

/// JS `prod + suffix` string concatenation for the `fma` addend (the oracle applies JS `+` to the raw addend value).
fn fma_text(values: &mut Values, prod: f64, suffix: &[u8], meter: &mut Meter) -> Result<Value, QueryFail> {
    let mut buf = crate::num::f64_to_js_text(prod, values.budget())?.into_bytes();
    buf.try_extend_from_slice(suffix)?;
    meter.charge(buf.len() as u64)?;
    let units = count_units(buf.as_slice()) as u32;
    Ok(Value::Text(values.try_text(buf.as_slice(), units)?))
}

fn modf_val(values: &mut Values, x: f64, meter: &mut Meter) -> Result<Value, QueryFail> {
    let out = values.try_array()?;
    let t = f64_trunc(x);
    meter.member(true, 0)?;
    values.try_push(out, Value::Num(x - t))?;
    meter.member(true, 1)?;
    values.try_push(out, Value::Num(t))?;
    Ok(Value::Array(out))
}

fn significand_val(x: f64) -> f64 {
    if !x.is_finite() || x == 0.0 { return f64::NAN; }
    let e = f64_floor(log2_f64(x.abs()));
    x / ldexp_f64(1.0, e)
}

impl Eval {
    /// Extra math builtins (slice 7): unary input-only functions never evaluate their arguments.
    #[inline(never)]
    pub(super) fn dispatch_mathx(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        match b {
            // The oracle `abs`/`fabs` return any string unchanged and `null` for other non-numbers.
            Abs | Fabs => self.emit(match input { Value::Num(n) => Value::Num(n.abs()), Value::Text(_) => input, _ => Value::Null }),
            Atan2 => return self.atan2_op(args, prog),
            Hypot | Copysign | Fmax | Fmin | Fdim | Remainder | Drem | Scalbln =>
                return self.bin_op(b, args, prog, values, meter),
            Fma => return self.fma_op(args, prog, values, meter),
            Modf => {
                let v = match input { Value::Num(n) => modf_val(values, n, meter)?, _ => Value::Null };
                self.emit(v)
            }
            _ => self.emit(match input { Value::Num(n) => Value::Num(apply_unary(b, n)), _ => Value::Null }),
        }
    }

    #[inline(never)]
    pub(super) fn dispatch_pr4(&mut self, b: Builtin, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        match b {
            Infinite => self.emit(Value::Num(f64::INFINITY)),
            Nan => self.emit(Value::Num(f64::NAN)),
            IsInfinite => self.emit(Value::Bool(matches!(input, Value::Num(n) if !n.is_finite()))),
            IsNan => self.emit(Value::Bool(matches!(input, Value::Num(n) if n.is_nan()))),
            IsNormal => self.emit(Value::Bool(matches!(input, Value::Num(n) if n.is_finite() && n != 0.0))),
            Floor => self.emit(match input { Value::Num(n) => Value::Num(f64_floor(n)), _ => Value::Null }),
            Sqrt => self.emit(match input { Value::Num(n) => Value::Num(sqrt_f64(n)), _ => Value::Null }),
            Log => self.emit(match input { Value::Num(n) => Value::Num(log_val(n)), _ => Value::Null }),
            Frexp => {
                let v = match input { Value::Num(n) => frexp_val(values, n, meter)?, _ => Value::Null };
                self.emit(v)
            }
            Significand => self.emit(match input { Value::Num(n) => Value::Num(significand_val(n)), _ => Value::Null }),
            Pow => self.pow_op(args, prog),
            Ldexp => self.ldexp_op(args, prog, values, meter),
            _ => Ok(()),
        }
    }

    #[inline(never)]
    fn pow_op(&mut self, args: Args, prog: &Program) -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            let (Some(a), Some(_)) = (arg_at(prog, args, 0), arg_at(prog, args, 1))
                else { return self.emit(Value::Null) };
            return self.spawn(a, self.current.input);
        }
        if self.current.phase == 1 {
            let Some(b) = arg_at(prog, args, 1) else { return self.emit(Value::Null) };
            if self.len(0) == 0 { return self.emit(Value::Null); }
            return self.spawn(b, self.current.input);
        }
        let out = match (self.get(0, 0), self.last(0)) {
            (Some(Value::Num(x)), Some(Value::Num(y))) => Value::Num(pow_f64(x, y)),
            _ => Value::Null,
        };
        self.emit(out)
    }

    #[inline(never)]
    fn ldexp_op(&mut self, args: Args, prog: &Program, values: &Values, meter: &mut Meter)
        -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            if !matches!(self.current.input, Value::Num(_)) { return self.emit(Value::Null); }
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(node, self.current.input);
        }
        let out = match (self.current.input, self.last(0)) {
            // Matches just-bash 3.6.0: m * Math.pow(2, e) overflows/underflows 2^e before multiplying m.
            (Value::Num(m), Some(arg)) => {
                let e = self.to_num(values, arg, meter)?;
                Value::Num(m * ldexp_f64(1.0, e))
            }
            _ => Value::Null,
        };
        self.emit(out)
    }

    /// `atan2(y; x)`: both arguments are evaluated against the input (even when the first is empty, matching the oracle), the input itself is ignored, and extra arguments are never evaluated.
    #[inline(never)]
    fn atan2_op(&mut self, args: Args, prog: &Program) -> Result<(), QueryFail> {
        if self.current.phase == 0 {
            if arg_at(prog, args, 1).is_none() { return self.emit(Value::Null); }
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(node, self.current.input);
        }
        if self.current.phase == 1 {
            let Some(node) = arg_at(prog, args, 1) else { return self.emit(Value::Null) };
            return self.spawn(node, self.current.input);
        }
        let out = match (self.get(0, 0), self.last(0)) {
            (Some(Value::Num(y)), Some(Value::Num(x))) => Value::Num(atan2_f64(y, x)),
            _ => Value::Null,
        };
        self.emit(out)
    }

    /// Binary input-plus-argument math: a non-number input emits `null` without evaluating the argument (oracle order); otherwise the argument is `to_num`-coerced.
    #[inline(never)]
    fn bin_op(&mut self, b: Builtin, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter)
        -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        if self.current.phase == 0 {
            if !matches!(input, Value::Num(_)) { return self.emit(Value::Null); }
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(node, input);
        }
        let Value::Num(x) = input else { return self.emit(Value::Null) };
        // An empty argument stream coerces like JS `undefined` (NaN); only a missing argument gives `null` above.
        let y = match self.last(0) {
            Some(arg) => self.to_num(values, arg, meter)?,
            None => f64::NAN,
        };
        let out = match b {
            Hypot => hypot_f64(x, y),
            Copysign => x.abs() * sign_f64(y),
            Fmax => fmax_f64(x, y),
            Fmin => fmin_f64(x, y),
            Fdim => fdim_f64(x, y),
            Remainder | Drem => remainder_f64(x, y),
            Scalbln => x * ldexp_f64(1.0, y),
            _ => x,
        };
        self.emit(Value::Num(out))
    }

    /// `fma(y; z)` on input `x` computes the unfused `x * y + z` in JS semantics: `y` is `to_num`-coerced, while `z` keeps JS `+` behaviour on the raw value (string/array addends concatenate).
    #[inline(never)]
    fn fma_op(&mut self, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter)
        -> Result<(), QueryFail> {
        let input = self.current.input;
        if self.current.phase == 0 {
            if !matches!(input, Value::Num(_)) { return self.emit(Value::Null); }
            if arg_at(prog, args, 1).is_none() { return self.emit(Value::Null); }
            let Some(node) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
            return self.spawn(node, input);
        }
        if self.current.phase == 1 {
            let Some(node) = arg_at(prog, args, 1) else { return self.emit(Value::Null) };
            return self.spawn(node, input);
        }
        let Value::Num(x) = input else { return self.emit(Value::Null) };
        // Empty argument streams coerce like JS `undefined` (NaN); only a missing argument gives `null` above.
        let prod = match self.get(0, 0) {
            Some(a) => x * self.to_num(values, a, meter)?,
            None => f64::NAN,
        };
        let out = match self.last(0) {
            Some(Value::Num(n)) => Value::Num(prod + n),
            Some(Value::Bool(b)) => Value::Num(prod + if b { 1.0 } else { 0.0 }),
            Some(Value::Null | Value::Missing) => Value::Num(prod),
            Some(Value::Text(tid)) => {
                let mut suf = KBytes::new_in(values.budget());
                suf.try_extend_from_slice(values.text(tid))?;
                fma_text(values, prod, suf.as_slice(), meter)?
            }
            Some(Value::Array(aid)) => {
                let suf = self.js_str_buf(values, aid, meter)?;
                fma_text(values, prod, suf.as_slice(), meter)?
            }
            Some(Value::Object(_)) =>
                return Err(message(values.budget(), &[b"Cannot convert object to primitive value"])),
            None => Value::Num(f64::NAN),
        };
        self.emit(out)
    }
}
