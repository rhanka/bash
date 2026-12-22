//! Core jq builtins (JQB PR 1): compact table-driven dispatch for values, inspection,
//! conversions, strings, entries, collections, HOF combinators, and dynamic path walks.
use super::super::json::message;
use super::super::query::{Args, Program};
use super::super::value::{ObjectId, TextId, Value, Values};
use super::{kind, Eval, Meter, QueryFail};

mod cmp;
mod contains;
mod conv;
mod ctrl;
mod date_fmt;
mod dates;
mod dispatch;
mod fmt;
mod fmt_seq;
mod fromstream;
mod helpers;
mod hof;
mod loops;
mod math;
mod pick;
mod re_stream;
mod regex;
mod search;
mod simple;
mod stream;
mod streams;
mod walk;
mod walk_op;
#[cfg(test)]
mod tests;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Builtin {
    Type, Values, Nulls, Arrays, Objects, Iterables, Booleans, Numbers, Strings, Scalars,
    Length, Utf8ByteLen, Keys, KeysUnsorted, Has, In,
    ToString, ToNumber, ToJson, FromJson, Reverse,
    Join, Split, Downcase, Upcase, StartsWith, EndsWith, LTrimStr, RTrimStr,
    Flatten, Sort, SortBy, GroupBy, Unique, UniqueBy, Min, Max, MinBy, MaxBy, Contains, Inside,
    ToEntries, FromEntries, WithEntries,
    Map, MapValues, Add, Any, All, Range, First, Last, Nth, Limit, Recurse, Paths, LeafPaths,
    AtBase64, AtBase64d, AtUri, AtCsv, AtTsv, AtSh, AtHtml, AtText, Ascii, Explode, Implode,
    Index, RIndex, Indices, Test, Match, Capture, Scan, Splits, Sub, Gsub,
    ToBoolean, Trim, LTrim, RTrim, BSearch, Combinations, Transpose,
    InStream, IndexMap, IsEmpty, IsValid, Skip, Until, While, Repeat, RecurseDown, Walk, Pick,
    Floor, Sqrt, Pow, Log, Infinite, Nan, IsInfinite, IsNan, IsNormal, Frexp, Ldexp, Significand,
    Abs, Ceil, Round, Nearbyint, Trunc, Fabs, Modf,
    Exp, Exp2, Log2, Log10, Logb, Expm1, Log1p, Cbrt,
    Asin, Acos, Atan, Atan2,
    Sin, Cos, Tan, Sinh, Cosh, Tanh,
    Hypot, Copysign, Fmax, Fmin, Fdim, Remainder, Drem, Scalbln, Fma,
    Now, ToDate, FromDate, GmTime, MkTime, StrfTime, StrpTime,
    ToStream, FromStream, TruncateStream, Builtins, Debug, InputLineNumber,
}

impl Builtin {
    #[inline(never)]
    fn from_bytes(s: &[u8]) -> Option<Builtin> {
        use Builtin::*;
        const TABLE: &[(&[u8], Builtin)] = &[
            (b"type", Type), (b"values", Values), (b"nulls", Nulls), (b"arrays", Arrays),
            (b"objects", Objects), (b"iterables", Iterables), (b"booleans", Booleans),
            (b"numbers", Numbers), (b"strings", Strings), (b"scalars", Scalars),
            (b"length", Length), (b"utf8bytelength", Utf8ByteLen),
            (b"keys", Keys), (b"keys_unsorted", KeysUnsorted), (b"has", Has), (b"in", In),
            (b"tostring", ToString), (b"tonumber", ToNumber), (b"tojson", ToJson),
            (b"@json", ToJson), (b"fromjson", FromJson), (b"reverse", Reverse),
            (b"join", Join), (b"split", Split), (b"ascii_downcase", Downcase),
            (b"ascii_upcase", Upcase), (b"startswith", StartsWith), (b"endswith", EndsWith),
            (b"ltrimstr", LTrimStr), (b"rtrimstr", RTrimStr),
            (b"flatten", Flatten), (b"sort", Sort), (b"sort_by", SortBy),
            (b"group_by", GroupBy), (b"unique", Unique), (b"unique_by", UniqueBy),
            (b"min", Min), (b"max", Max), (b"min_by", MinBy), (b"max_by", MaxBy),
            (b"contains", Contains), (b"inside", Inside),
            (b"to_entries", ToEntries), (b"from_entries", FromEntries),
            (b"with_entries", WithEntries),
            (b"map", Map), (b"map_values", MapValues), (b"add", Add),
            (b"any", Any), (b"all", All), (b"range", Range),
            (b"first", First), (b"last", Last), (b"nth", Nth), (b"limit", Limit),
            (b"recurse", Recurse), (b"paths", Paths), (b"leaf_paths", LeafPaths),
            (b"@base64", AtBase64), (b"@base64d", AtBase64d), (b"@uri", AtUri),
            (b"@csv", AtCsv), (b"@tsv", AtTsv), (b"@sh", AtSh), (b"@html", AtHtml),
            (b"@text", AtText), (b"ascii", Ascii), (b"explode", Explode), (b"implode", Implode),
            (b"index", Index), (b"rindex", RIndex), (b"indices", Indices),
            (b"test", Test), (b"match", Match), (b"capture", Capture), (b"scan", Scan),
            (b"splits", Splits), (b"sub", Sub), (b"gsub", Gsub),
            (b"toboolean", ToBoolean), (b"trim", Trim), (b"ltrim", LTrim),
            (b"rtrim", RTrim), (b"bsearch", BSearch), (b"combinations", Combinations),
            (b"transpose", Transpose), (b"IN", InStream), (b"INDEX", IndexMap),
            (b"isempty", IsEmpty), (b"isvalid", IsValid), (b"skip", Skip),
            (b"until", Until), (b"while", While), (b"repeat", Repeat),
            (b"recurse_down", RecurseDown), (b"walk", Walk), (b"pick", Pick),
            (b"floor", Floor), (b"sqrt", Sqrt), (b"pow", Pow), (b"log", Log),
            (b"infinite", Infinite), (b"nan", Nan), (b"isinfinite", IsInfinite),
            (b"isnan", IsNan), (b"isnormal", IsNormal), (b"frexp", Frexp),
            (b"ldexp", Ldexp), (b"significand", Significand),
            (b"abs", Abs), (b"fabs", Fabs), (b"ceil", Ceil), (b"round", Round),
            (b"nearbyint", Nearbyint), (b"trunc", Trunc), (b"modf", Modf),
            (b"exp", Exp), (b"exp2", Exp2), (b"log2", Log2), (b"log10", Log10),
            (b"logb", Logb), (b"expm1", Expm1), (b"log1p", Log1p), (b"cbrt", Cbrt),
            (b"asin", Asin), (b"acos", Acos), (b"atan", Atan), (b"atan2", Atan2),
            (b"sin", Sin), (b"cos", Cos), (b"tan", Tan), (b"sinh", Sinh),
            (b"cosh", Cosh), (b"tanh", Tanh),
            (b"hypot", Hypot), (b"copysign", Copysign), (b"fmax", Fmax), (b"fmin", Fmin),
            (b"fdim", Fdim), (b"remainder", Remainder), (b"drem", Drem), (b"scalbln", Scalbln),
            (b"fma", Fma),
            (b"now", Now), (b"todate", ToDate), (b"fromdate", FromDate), (b"gmtime", GmTime),
            (b"mktime", MkTime), (b"strftime", StrfTime), (b"strptime", StrpTime),
            (b"tostream", ToStream), (b"fromstream", FromStream),
            (b"truncate_stream", TruncateStream), (b"builtins", Builtins),
            (b"debug", Debug), (b"input_line_number", InputLineNumber),
        ];
        for &(name, b) in TABLE {
            if name == s { return Some(b); }
        }
        None
    }
}

pub(super) fn text_of(values: &mut Values, bytes: &[u8]) -> Result<Value, QueryFail> {
    let units = super::count_units(bytes) as u32;
    Ok(Value::Text(values.try_text(bytes, units)?))
}

pub(super) fn arg_at(prog: &Program, args: Args, mut n: usize) -> Option<u32> {
    if n >= args.len as usize { return None; }
    let mut cur = args.first as usize;
    loop {
        let e = prog.entries.as_slice().get(cur)?;
        if n == 0 { return Some(e.value); }
        n -= 1;
        cur = e.link as usize;
    }
}

fn has_key(values: &Values, container: Value, key: Value) -> bool {
    match (container, key) {
        (Value::Object(id), Value::Text(k)) => values.object_get(id, k).is_some(),
        (Value::Array(id), Value::Num(n)) => {
            let t = crate::num::f64_trunc(n);
            n >= 0.0 && t.is_finite() && t >= 0.0 && (t as usize) < values.array(id).len()
        }
        (Value::Array(id), Value::Text(k)) => {
            values.index_key(k).is_some_and(|i| (i as usize) < values.array(id).len())
        }
        _ => false,
    }
}

impl Eval {
    pub(super) fn coerce_text(&mut self, values: &mut Values, v: Value, meter: &mut Meter)
        -> Result<TextId, QueryFail>
    {
        if let Value::Text(id) = v { return Ok(id); }
        let bytes = self.compact(values, v, meter)?;
        let units = super::count_units(bytes.as_slice()) as u32;
        Ok(values.try_text(bytes.as_slice(), units)?)
    }

    pub(super) fn err_val(&mut self, values: &Values, v: Value, suffix: &[u8], meter: &mut Meter)
        -> QueryFail
    {
        let shown = match self.compact(values, v, meter) {
            Ok(b) => b,
            Err(f) => return f,
        };
        message(values.budget(), &[kind(v), b" (", shown.as_slice(), b")", suffix])
    }

    #[inline(never)]
    pub(super) fn key_array(&mut self, values: &mut Values, id: ObjectId, sorted: bool, meter: &mut Meter)
        -> Result<Value, QueryFail> {
        values.keys_view(id, sorted, &mut self.keys, meter)?;
        let out = values.try_array()?;
        let mut at = 0;
        while let Some(&k) = self.keys.as_slice().get(at) {
            meter.member(true, at)?;
            values.try_push(out, Value::Text(k))?;
            at += 1;
        }
        Ok(Value::Array(out))
    }

    fn index_array(&self, values: &mut Values, len: usize, meter: &mut Meter) -> Result<Value, QueryFail> {
        let out = values.try_array()?;
        for i in 0..len {
            meter.member(true, i)?;
            values.try_push(out, Value::Num(i as f64))?;
        }
        Ok(Value::Array(out))
    }

    #[inline(never)]
    pub(super) fn builtin(&mut self, name: TextId, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<bool, QueryFail> {
        let Some(b) = Builtin::from_bytes(values.text(name)) else { return Ok(false); };
        self.dispatch(b, args, prog, values, meter)?;
        Ok(true)
    }
}
