//! String-encoding format builtins (`@base64`, `@base64d`, `@uri`, `@html`, `@sh`) for JQB PR 2.
use super::super::super::value::{Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail};
use super::{text_of, Builtin};
use crate::base64::{decode, encode, Base64DecodeMode, Base64Limits};
use crate::mem::KBytes;

const HEX: &[u8; 16] = b"0123456789ABCDEF";
const NO_CAP: Base64Limits = Base64Limits {
    max_string_length: usize::MAX, max_output_size: usize::MAX, max_array_elements: usize::MAX,
};

fn push_utf8_lossy(raw: &[u8], out: &mut KBytes) -> Result<(), QueryFail> {
    let mut rem = raw;
    while !rem.is_empty() {
        match core::str::from_utf8(rem) {
            Ok(s) => { out.try_extend_from_slice(s.as_bytes())?; break; }
            Err(e) => {
                let valid = e.valid_up_to();
                if let Some(ok) = rem.get(..valid) { out.try_extend_from_slice(ok)?; }
                out.try_extend_from_slice(&[0xEF, 0xBF, 0xBD])?;
                let skip = valid.saturating_add(e.error_len().unwrap_or(rem.len()));
                rem = rem.get(skip..).unwrap_or(&[]);
            }
        }
    }
    Ok(())
}

impl Eval {
    pub(super) fn fmt_op(&mut self, b: Builtin, v: Value, values: &mut Values, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        match b {
            Builtin::AtBase64 => self.at_base64(v, values, meter),
            Builtin::AtBase64d => self.at_base64d(v, values, meter),
            Builtin::AtUri | Builtin::AtHtml | Builtin::AtSh => self.at_str_esc(b, v, values, meter),
            _ => self.fmt_seq_op(b, v, values, meter),
        }
    }

    fn at_base64(&self, v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Text(id) = v else { return Ok(Value::Null) };
        let src = values.text(id);
        meter.charge(src.len() as u64)?;
        let est = src.len().div_ceil(3).saturating_mul(4);
        meter.string(est as u64)?;
        let mut failed = None;
        let mut out = KBytes::new_in(values.budget());
        match encode(src, 0, NO_CAP, values.budget(), &mut |w| {
            if let Err(e) = meter.charge(w) { failed = Some(e); return Err(()); }
            Ok(())
        }) {
            Ok(enc) => out.try_extend_from_slice(enc.as_slice())?,
            Err(crate::base64::Base64Error::Mem(e)) => return Err(e.into()),
            Err(_) => if let Some(e) = failed { return Err(e); },
        }
        text_of(values, out.as_slice())
    }

    fn at_base64d(&self, v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
        let Value::Text(id) = v else { return Ok(Value::Null) };
        let src = values.text(id);
        meter.charge(src.len() as u64)?;
        let mut norm = KBytes::new_in(values.budget());
        for &ch in src {
            norm.try_push(match ch { b'-' => b'+', b'_' => b'/', x => x })?;
        }
        let mut failed = None;
        let mut out = KBytes::new_in(values.budget());
        match decode(norm.as_slice(), Base64DecodeMode::Permissive, NO_CAP, values.budget(), &mut |w| {
            if let Err(e) = meter.charge(w) { failed = Some(e); return Err(()); }
            Ok(())
        }) {
            Ok(raw) => push_utf8_lossy(raw.as_slice(), &mut out)?,
            Err(crate::base64::Base64Error::Mem(e)) => return Err(e.into()),
            Err(_) => if let Some(e) = failed { return Err(e); },
        }
        meter.string(count_units(out.as_slice()) as u64)?;
        text_of(values, out.as_slice())
    }

    fn at_str_esc(&self, b: Builtin, v: Value, values: &mut Values, meter: &mut Meter)
        -> Result<Value, QueryFail>
    {
        let Value::Text(id) = v else { return Ok(Value::Null) };
        let src = values.text(id);
        meter.charge(src.len() as u64)?;
        let mut out = KBytes::new_in(values.budget());
        if b == Builtin::AtSh { out.try_push(b'\'')?; }
        for &ch in src {
            match b {
                Builtin::AtUri if ch.is_ascii_alphanumeric() || matches!(ch, b'-' | b'_' | b'.' | b'~') => {
                    out.try_push(ch)?;
                }
                Builtin::AtUri => {
                    let hi = HEX.get((ch >> 4) as usize).copied().unwrap_or(b'0');
                    let lo = HEX.get((ch & 0xF) as usize).copied().unwrap_or(b'0');
                    out.try_extend_from_slice(&[b'%', hi, lo])?;
                }
                Builtin::AtHtml => out.try_extend_from_slice(match ch {
                    b'&' => b"&amp;", b'<' => b"&lt;", b'>' => b"&gt;",
                    b'"' => b"&quot;", b'\'' => b"&apos;", _ => core::slice::from_ref(&ch),
                })?,
                _ if ch == b'\'' => out.try_extend_from_slice(b"'\\''")?,
                _ => out.try_push(ch)?,
            }
        }
        if b == Builtin::AtSh { out.try_push(b'\'')?; }
        meter.string(count_units(out.as_slice()) as u64)?;
        text_of(values, out.as_slice())
    }
}
