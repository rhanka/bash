//! Date, stream-dispatch, and introspection builtins (JQB PR 5).
use super::super::super::json::message;
use super::super::super::query::{Args, Program};
use super::super::super::value::{Value, Values};
use super::super::{Eval, Meter, QueryFail};
use super::date_fmt::{array_to_sec, check_sec, format_dt, gmtime_yday, parse_iso_utc, tm_array, todate_val};
use super::{arg_at, Builtin};
use crate::format::civil_from_timestamp;
use crate::mem::KBytes;

const BUILTINS_LIST: &[u8] = concat!(
    "add/0\nall/0\nall/1\nall/2\nany/0\nany/1\nany/2\narrays/0\nascii/0\nascii_downcase/0\n",
    "ascii_upcase/0\nbooleans/0\nbsearch/1\nbuiltins/0\ncombinations/0\ncombinations/1\n",
    "contains/1\ndebug/0\ndel/1\ndelpaths/1\nempty/0\nenv/0\nerror/0\nerror/1\nexplode/0\n",
    "first/0\nfirst/1\nflatten/0\nflatten/1\nfloor/0\nfrom_entries/0\nfromdate/0\nfromjson/0\n",
    "getpath/1\ngmtime/0\ngroup_by/1\ngsub/2\ngsub/3\nhas/1\nimplode/0\nIN/1\nIN/2\nINDEX/1\n",
    "INDEX/2\nindex/1\nindices/1\ninfinite/0\ninside/1\nisempty/1\nisnan/0\nisnormal/0\n",
    "isvalid/1\niterables/0\njoin/1\nkeys/0\nkeys_unsorted/0\nlast/0\nlast/1\nlength/0\n",
    "limit/2\nltrimstr/1\nmap/1\nmap_values/1\nmatch/1\nmatch/2\nmax/0\nmax_by/1\nmin/0\n",
    "min_by/1\nmktime/0\nmodulemeta/1\nnan/0\nnot/0\nnth/1\nnth/2\nnull/0\nnulls/0\nnumbers/0\n",
    "objects/0\npath/1\npaths/0\npaths/1\npick/1\nrange/1\nrange/2\nrange/3\nrecurse/0\n",
    "recurse/1\nrecurse_down/0\nrepeat/1\nreverse/0\nrindex/1\nrtrimstr/1\nscalars/0\nscan/1\n",
    "scan/2\nselect/1\nsetpath/2\nskip/2\nsort/0\nsort_by/1\nsplit/1\nsplits/1\nsplits/2\n",
    "sqrt/0\nstartswith/1\nstrftime/1\nstrings/0\nstrptime/1\nsub/2\nsub/3\ntest/1\ntest/2\n",
    "to_entries/0\ntoboolean/0\ntodate/0\ntojson/0\ntostream/0\nfromstream/1\ntruncate_stream/1\n",
    "tonumber/0\ntostring/0\ntranspose/0\ntrim/0\nltrim/0\nrtrim/0\ntype/0\nunique/0\n",
    "unique_by/1\nuntil/2\nutf8bytelength/0\nvalues/0\nwalk/1\nwhile/2\nwith_entries/1",
).as_bytes();

fn builtins_array(values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
    let out = values.try_array()?;
    for (i, name) in BUILTINS_LIST.split(|&b| b == b'\n').enumerate() {
        meter.member(true, i)?;
        let id = values.try_text(name, name.len() as u32)?;
        values.try_push(out, Value::Text(id))?;
    }
    Ok(Value::Array(out))
}

impl Eval {
    #[inline(never)]
    pub(super) fn dispatch_pr5(&mut self, b: Builtin, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        use Builtin::*;
        let input = self.current.input;
        match b {
            Now => self.emit(Value::Num(self.now_ms as f64 / 1000.0)),
            Debug => self.emit(input),
            InputLineNumber => self.emit(Value::Num(1.0)),
            Builtins => { let v = builtins_array(values, meter)?; self.emit(v) }
            ToDate => { let v = todate_val(values, input, meter)?; self.emit(v) }
            FromDate => {
                let Value::Text(tid) = input else { return Err(message(values.budget(), &[b"fromdate requires a string input"])); };
                let raw = values.text(tid);
                meter.charge(raw.len() as u64)?;
                match parse_iso_utc(raw) {
                    Some((_, _, _, _, _, _, _, sec)) => self.emit(Value::Num(sec as f64)),
                    None => Err(message(values.budget(), &[b"date \"", raw, b"\" does not match format \"%Y-%m-%dT%H:%M:%SZ\""])),
                }
            }
            GmTime => match input {
                Value::Num(n) => {
                    let Some(sec) = check_sec(n) else { return Err(message(values.budget(), &[b"gmtime timestamp is outside the supported range"])); };
                    let dt = civil_from_timestamp(sec, 0);
                    let v = tm_array(values, dt.year, dt.month - 1, dt.day, dt.hour, dt.minute, dt.second, dt.weekday, gmtime_yday(sec, dt.year), meter)?;
                    self.emit(v)
                }
                _ => self.emit(Value::Null),
            },
            MkTime => match input {
                Value::Array(aid) => match array_to_sec(values, aid, true) {
                    Ok(Some(sec)) => self.emit(Value::Num(sec as f64)),
                    Ok(None) => self.emit(Value::Num(f64::NAN)),
                    Err(()) => Err(message(values.budget(), &[b"mktime requires parsed datetime inputs"])),
                },
                _ => Err(message(values.budget(), &[b"mktime requires parsed datetime inputs"])),
            },
            StrfTime | StrpTime => self.date_arg_op(b, args, prog, values, meter),
            ToStream => self.tostream_op(values, meter),
            FromStream => self.fromstream_op(args, prog, values, meter),
            TruncateStream => self.truncate_stream_op(args, prog, values, meter),
            _ => Ok(()),
        }
    }

    #[inline(never)]
    fn date_arg_op(&mut self, b: Builtin, args: Args, prog: &Program, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        if self.current.phase == 0 {
            let Some(node) = arg_at(prog, args, 0) else {
                let msg: &[u8] = if b == Builtin::StrfTime { b"strftime/1 requires a string format" } else { b"strptime/1 requires a string format" };
                return Err(message(values.budget(), &[msg]));
            };
            return self.spawn(node, input);
        }
        if b == Builtin::StrfTime {
            let sec = match input {
                Value::Num(n) => Some(check_sec(n).ok_or_else(|| message(values.budget(), &[b"strftime timestamp is outside the supported range"]))?),
                Value::Array(aid) => array_to_sec(values, aid, false).map_err(|()| message(values.budget(), &[b"strftime/1 requires parsed datetime inputs"]))?,
                _ => return Err(message(values.budget(), &[b"strftime/1 requires parsed datetime inputs"])),
            };
            let Some(Value::Text(fid)) = self.last(0) else { return Err(message(values.budget(), &[b"strftime/1 requires a string format"])); };
            let mut fmt = KBytes::new_in(values.budget());
            fmt.try_extend_from_slice(values.text(fid))?;
            let v = format_dt(values, fmt.as_slice(), sec, meter)?;
            return self.emit(v);
        }
        let Value::Text(iid) = input else { return Err(message(values.budget(), &[b"strptime/1 requires a string input"])); };
        let Some(Value::Text(fid)) = self.last(0) else { return Err(message(values.budget(), &[b"strptime/1 requires a string format"])); };
        let fmt = values.text(fid);
        if fmt != b"%Y-%m-%dT%H:%M:%SZ" { return Err(message(values.budget(), &[b"strptime format is not supported: ", fmt])); }
        let raw = values.text(iid);
        meter.charge(raw.len() as u64)?;
        let Some((y, mo, d, h, mi, s, w, sec)) = parse_iso_utc(raw) else {
            return Err(message(values.budget(), &[b"Cannot parse date: ", raw]));
        };
        let v = tm_array(values, y, mo - 1, d, h, mi, s, w, gmtime_yday(sec, y), meter)?;
        self.emit(v)
    }
}
