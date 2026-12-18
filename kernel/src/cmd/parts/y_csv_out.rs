//! L15b-3 §5.3. Stage one CSV result in the caller's output chunks.
use super::y_format::Doc;
use crate::cmd::jq_core::{emit::put, json, value::scalar, Meter, QueryFail, TextId, Value};
use crate::cmd::jq_core::walk::{Step, Walk};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{KChunks, KString, KVec};

fn delimiter(sep: Option<&[u8]>) -> &[u8] {
    let sep = sep.unwrap_or_default();
    sep.get(..scalar(sep, 0).1).unwrap_or(b",")
}

// A quote may be discovered at the very end of a long field. Scan first,
// then copy from the arena in pieces without buffering a second string.
#[derive(Default)]
struct Field {
    at: usize,
    copying: bool,
    quoted: bool,
    seen: bool,
    trailing_space: bool,
    part: Option<Value>,
}

impl Field {
    // Visit array members twice, joining them with literal commas even for TSV.
    // Only the outer edges of the joined field participate in space quoting.
    fn step(&mut self, root: Value, walk: &mut Walk, number: &mut KString, doc: &mut Doc<'_>,
        out: &mut KChunks) -> Result<bool, QueryFail>
    {
        let sep = delimiter(doc.options.csv_delimiter);
        if let Some(v) = self.part {
            let bytes: &[u8] = match v {
                Value::Array(id) => {
                    walk.push_array(id, doc.meter)?;
                    self.part = None;
                    return Ok(false);
                }
                Value::Missing | Value::Null => b"",
                Value::Bool(true) => b"true",
                Value::Bool(false) => b"false",
                Value::Text(id) => doc.values.text(id),
                Value::Num(n) => {
                    number.clear();
                    crate::num::fmt_f64_js(n, number)
                        .map_err(|e| QueryFail::Fail(Fail::Mem(e.into_mem_error())))?;
                    number.as_str().as_bytes()
                }
                Value::Object(_) => return Err(unrecognized(doc)),
            };
            if !self.piece(bytes, sep, doc.meter, out)? { return Ok(false); }
            self.part = None;
            if !walk.is_root() { return Ok(false); }
        } else {
            match walk.step(doc.values) {
                Some(Step::Member { first, value, .. }) => {
                    if !first { self.piece(b",", sep, doc.meter, out)?; }
                    self.part = Some(value);
                    return Ok(false);
                }
                Some(Step::Close { .. }) if !walk.is_root() => return Ok(false),
                _ => {}
            }
        }
        self.quoted |= self.trailing_space;
        if self.quoted { put(out, doc.meter, b"\"")?; }
        if self.copying { return Ok(true); }
        self.copying = true;
        self.part = Some(root);
        Ok(false)
    }

    fn piece(&mut self, bytes: &[u8], sep: &[u8], meter: &mut Meter, out: &mut KChunks)
        -> Result<bool, QueryFail>
    {
        let end = self.at.saturating_add(BYTE_CHUNK).min(bytes.len());
        meter.charge(end.saturating_sub(self.at) as u64)?;
        if !self.copying {
            if self.at == 0 && !bytes.is_empty() {
                self.quoted |= !self.seen && bytes.first() == Some(&b' ');
                self.trailing_space = bytes.last() == Some(&b' ');
                self.seen = true;
            }
            while !self.quoted && self.at < end {
                let tail = bytes.get(self.at..).unwrap_or_default();
                self.quoted = matches!(tail.first(), Some(b'"' | b'\r' | b'\n')) || tail.starts_with(sep);
                self.at += 1;
            }
            if !self.quoted && self.at < bytes.len() { return Ok(false); }
            self.at = 0;
            return Ok(true);
        }

        let mut start = self.at;
        while self.at < end {
            let (cp, width) = scalar(bytes, self.at);
            let replacement: &[u8] = match cp {
                0x22 => b"\"\"",
                0xd800..=0xdfff => b"\xef\xbf\xbd",
                _ => {
                    self.at += width;
                    continue;
                }
            };
            put(out, meter, bytes.get(start..self.at).unwrap_or_default())?;
            put(out, meter, replacement)?;
            self.at += width;
            start = self.at;
        }
        put(out, meter, bytes.get(start..self.at).unwrap_or_default())?;
        if self.at < bytes.len() { return Ok(false); }
        self.at = 0;
        Ok(true)
    }
}

fn unrecognized(doc: &mut Doc<'_>) -> QueryFail {
    let detail = b"Unable to serialize unrecognized input";
    if let Err(e) = doc.meter.charge(detail.len() as u64)
        .and_then(|_| doc.meter.string(detail.len() as u64)) {
        return e;
    }
    json::build(doc.values.budget(), |p| p.bytes(detail))
}

enum Phase {
    Row,
    Column,
    Cell(Value, Field),
    Done,
}

pub(crate) struct CsvWriter {
    root: Value,
    keys: KVec<TextId>,
    number: KString,
    walk: Walk,
    phase: Phase,
    row: usize,
    column: usize,
    header: bool,
    start: u64,
}

impl CsvWriter {
    pub(crate) fn new(root: Value, doc: &Doc<'_>) -> Self {
        let budget = doc.values.budget();
        Self { root, keys: KVec::new_in(budget), number: KString::new_in(budget),
            walk: Walk::new(budget), phase: Phase::Row, row: 0, column: 0, header: false, start: 0 }
    }

    // Reserve data cells including projected gaps. Header keys are views
    // of the first record, never a second set of data cells.
    fn begin(&mut self, row: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
        if self.row == 0 { self.start = out.len(); }
        doc.csv_row()?;
        match row {
            Value::Object(id) if self.row == 0 => {
                let width = doc.values.object_len(id) as u64;
                doc.csv_cells(width)?;
                doc.meter.charge(width.saturating_mul(10))?;
                doc.values.keys_in_order(id, &mut self.keys, doc.meter)?;
                // The header option controls CSV input. Object output always lists its keys.
                self.header = !self.keys.is_empty();
            }
            Value::Object(_) => doc.csv_cells(self.keys.len() as u64)?,
            Value::Array(id) if self.keys.is_empty() =>
                doc.csv_cells(doc.values.array(id).len() as u64)?,
            Value::Array(_) => doc.csv_cells(self.keys.len() as u64)?,
            _ => return Err(unrecognized(doc)),
        }
        if self.row != 0 { put(out, doc.meter, b"\r\n")?; }
        self.phase = Phase::Column;
        Ok(())
    }
}

impl CsvWriter {
    fn next_cell(&mut self, row: Value, doc: &mut Doc<'_>, out: &mut KChunks)
        -> Result<(), QueryFail>
    {
        let value = match row {
            Value::Object(id) => self.keys.as_slice().get(self.column).map(|&key| {
                if self.header { Value::Text(key) }
                else { doc.values.object_get(id, key).unwrap_or(Value::Null) }
            }),
            Value::Array(id) if self.keys.is_empty() => doc.values.array(id).get(self.column).copied(),
            Value::Array(id) => self.keys.as_slice().get(self.column).map(|&key| {
                let items = doc.values.array(id);
                if doc.values.text(key) == b"length" { return Value::Num(items.len() as f64); }
                doc.values.index_key(key).and_then(|n| items.get(n as usize)).copied().unwrap_or(Value::Null)
            }),
            _ => return Err(unrecognized(doc)),
        };
        if let Some(v) = value {
            // Empty records keep the row break but have no field separators.
            let empty = match row {
                Value::Array(id) => doc.values.array(id).is_empty(),
                Value::Object(id) => doc.values.object_len(id) == 0,
                _ => false,
            };
            if self.column != 0 && !empty { put(out, doc.meter, delimiter(doc.options.csv_delimiter))?; }
            self.phase = Phase::Cell(v, Field { part: Some(v), ..Field::default() });
        } else {
            self.column = 0;
            if self.header {
                self.header = false;
                put(out, doc.meter, b"\r\n")?;
            } else {
                self.row += 1;
                self.phase = Phase::Row;
            }
        }
        Ok(())
    }

    /// Keep the same document and staged output between polls. Drop both
    /// on cancellation. The frame supplies its fuel check via should_yield.
    pub(crate) fn poll(&mut self, doc: &mut Doc<'_>, out: &mut KChunks,
        mut should_yield: impl FnMut() -> bool) -> Result<bool, QueryFail>
    {
        for _ in 0..64 {
            if matches!(self.phase, Phase::Done) { return Ok(true); }
            if should_yield() { break; }
            doc.meter.charge(1)?;
            let row = match self.root {
                Value::Missing => None,
                Value::Array(id) => doc.values.array(id).get(self.row).copied(),
                v => (self.row == 0).then_some(v),
            };
            let Some(row) = row else {
                if self.row != 0 && out.len() > self.start && !doc.options.flags.join { put(out, doc.meter, b"\n")?; }
                self.phase = Phase::Done;
                return Ok(true);
            };
            match &mut self.phase {
                Phase::Row => self.begin(row, doc, out)?,
                Phase::Column => self.next_cell(row, doc, out)?,
                Phase::Cell(v, field) => {
                    if field.step(*v, &mut self.walk, &mut self.number, doc, out)? {
                        self.column += 1;
                        self.phase = Phase::Column;
                    }
                }
                Phase::Done => return Ok(true),
            }
        }
        Ok(false)
    }
}

/// Y1 document interface for the INI/CSV dispatcher.
pub(crate) fn write(root: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    let mut writer = CsvWriter::new(root, doc);
    while !writer.poll(doc, out, || false)? {}
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Scan, Scanner, Write};
    use crate::cmd::jq_core::{Caps, JsonMode, Next, Reader, Values};
    use crate::limits::Resolved;
    use crate::mem::{Budget, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "budget")
    }

    fn decode(src: &[u8], values: &mut Values) -> Test<Value> {
        let mut meter = Meter::new(Caps::of_limits(&Resolved::of_profile(0)), values.budget());
        let mut reader = Reader::new(src, JsonMode::Single, values.budget()).map_err(|_| "reader")?;
        let Ok(Next::Item(v)) = reader.next(values, &mut meter) else { return Err("invalid JSON") };
        Ok(v)
    }

    fn field(values: &mut Values, obj: Value, name: &[u8]) -> Test<Value> {
        let Value::Object(id) = obj else { return Err("object") };
        let key = values.try_text(name, name.len() as u32).map_err(|_| "key")?;
        values.object_get(id, key).ok_or("missing field")
    }

    fn text<'a>(values: &'a mut Values, obj: Value, name: &[u8]) -> Test<&'a [u8]> {
        let Value::Text(id) = field(values, obj, name)? else { return Err("text") };
        Ok(values.text(id))
    }

    fn steps(src: &[u8], values: &mut Values) -> Test<Vec<Value>> {
        let obj = decode(src, values)?;
        let Value::Array(id) = field(values, obj, b"steps")? else { return Err("steps") };
        Ok(values.array(id).to_vec())
    }

    fn render(b: &Budget, src: &[u8], args: &[&[u8]], limits: &[(&str, u64)], tiny: bool)
        -> Test<(Vec<u8>, Result<(), QueryFail>)>
    {
        let mut values = Values::new_in(b);
        let root = decode(src, &mut values)?;
        let mut lim = Resolved::of_profile(0);
        let argv = args.iter().map(|arg| bytes_in(arg, b)).collect::<Result<Vec<_>, _>>()
            .map_err(|_| "argv")?;
        let mut scan_meter = Meter::new(Caps::of_limits(&lim), b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&argv, &mut scan_meter, || false)
            else { return Err("options") };
        for &(name, cap) in limits {
            if !lim.set(name, cap) { return Err("limit name"); }
        }
        let mut meter = Meter::new(Caps::of_limits(&lim), b);
        let mut csv = Csv::new(&lim);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        let mut out = KChunks::new_in(b);
        let status = if tiny {
            let mut writer = CsvWriter::new(root, &doc);
            for _ in 0..10000 {
                let before = out.len();
                if !matches!(writer.poll(&mut doc, &mut out, || true), Ok(false)) || out.len() != before {
                    return Err("zero fuel");
                }
                let mut spent = false;
                match writer.poll(&mut doc, &mut out, || core::mem::replace(&mut spent, true)) {
                    Ok(false) => continue,
                    done => return Ok((out.chunks().flatten().copied().collect(), done.map(|_| ()))),
                }
            }
            return Err("stalled writer");
        } else {
            let dispatch: Write = write;
            dispatch(root, &mut doc, &mut out)
        };
        Ok((out.chunks().flatten().copied().collect(), status))
    }

    #[test]
    fn recorded_csv_results() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s3/05-csv-out.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s3/05-csv-out.snap.json"), 5)
    }

    #[test]
    fn recorded_csv_fields() -> Test {
        replay(include_bytes!("../../../../test/cases/l15b3-s3/07-csv-fields.case.json"),
            include_bytes!("../../../../test/cases/l15b3-s3/07-csv-fields.snap.json"), 19)
    }

    fn replay(case: &[u8], snapshot: &[u8], count: usize) -> Test {
        let b = budget()?;
        let mut values = Values::new_in(&b);
        let inputs = steps(case, &mut values)?;
        let expected = steps(snapshot, &mut values)?;
        if inputs.len() != count || expected.len() != count { return Err("probe count"); }
        for (step, snap) in inputs.into_iter().zip(expected) {
            let args: &[&[u8]] = match text(&mut values, step, b"script")? {
                b"yq -p json -o csv ." => &[b"-p", b"json", b"-o", b"csv", b"."],
                b"yq -p json -o csv --csv-delimiter='|' ." =>
                    &[b"-p", b"json", b"-o", b"csv", b"--csv-delimiter=|", b"."],
                b"yq -p json -o csv --no-csv-header -j ." =>
                    &[b"-p", b"json", b"-o", b"csv", b"--no-csv-header", b"-j", b"."],
                _ => return Err("script"),
            };
            for tiny in [false, true] {
                let (bytes, result) = render(&b, text(&mut values, step, b"stdin")?, args, &[], tiny)?;
                let (code, stderr) = match result {
                    Ok(()) => (0.0, Vec::new()),
                    Err(QueryFail::Parse(detail)) =>
                        (5.0, [b"yq: parse error: ".as_slice(), detail.as_slice(), b"\n"].concat()),
                    Err(_) => return Err("unexpected terminal failure"),
                };
                if field(&mut values, snap, b"exitCode")? != Value::Num(code)
                    || text(&mut values, snap, b"stdout")? != bytes
                    || text(&mut values, snap, b"stderr")? != stderr {
                    return Err("CSV snapshot mismatch");
                }
            }
        }
        Ok(())
    }

    #[test]
    fn options_and_ordered_columns() -> Test {
        let b = budget()?;
        let rows = br#"[{"z|a":true,"2":"x,y","1":-0.5},{"1":false,"new":2,"z|a":"|"}]"#;
        let (out, result) = render(&b, rows, &[b"--csv-delimiter=|"], &[], true)?;
        if result.is_err() || out != b"1|2|\"z|a\"\r\n-0.5|x,y|true\r\nfalse||\"|\"\n" {
            return Err("projection or quoting");
        }
        let (out, result) = render(&b, rows, &[b"--no-csv-header", b"-j"], &[], false)?;
        if result.is_err() || out != b"1,2,z|a\r\n-0.5,\"x,y\",true\r\nfalse,,|" {
            return Err("object header or join");
        }
        let binary = br#"[["a\u0000b","c\rd","\ud800"],["=1+1"]]"#;
        let (out, result) = render(&b, binary, &[b"--csv-delimiter=\t"], &[], true)?;
        if result.is_err() || out != b"a\0b\t\"c\rd\"\t\xef\xbf\xbd\r\n=1+1\n" {
            return Err("binary, CR or literal formula");
        }
        Ok(())
    }

    #[test]
    fn nested_field_limits_and_chunk_boundaries() -> Test {
        let b = budget()?;
        let mut src = br#"[[[[1],null,[""#.to_vec();
        let run = vec![b'x'; BYTE_CHUNK * 2 + 1];
        src.extend_from_slice(&run);
        src.extend_from_slice(br#" "]]]]"#);
        let expected = [b"\"1,,".as_slice(), &run, b" \"\n"].concat();
        let args = [b"--csv-delimiter=|".as_slice()];
        let len = expected.len() as u64;
        for tiny in [false, true] {
            let limits = [("maxQueryDepth", 2), ("maxCsvCells", 1), ("maxOutputSize", len)];
            let (out, result) = render(&b, &src, &args, &limits, tiny)?;
            if result.is_err() || out != expected { return Err("joined field"); }
            for (name, cap) in [("maxQueryDepth", 1), ("maxOutputSize", len - 1), ("maxWorkUnits", 8)] {
                let (_, result) = render(&b, &src, &args, &[(name, cap)], tiny)?;
                if !matches!(result, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name) {
                    return Err(name);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn late_delimiter_and_quotes_across_chunks() -> Test {
        let b = budget()?;
        let mut src = br#"[[""#.to_vec();
        let mut expected = vec![b'"'];
        let run = vec![b'x'; BYTE_CHUNK * 40 - 1];
        src.extend_from_slice(&run);
        expected.extend_from_slice(&run);
        src.extend_from_slice("§\\\"z\"]]".as_bytes());
        expected.extend_from_slice("§\"\"z\"\n".as_bytes());
        for tiny in [true, false] {
            let (out, status) = render(&b, &src, &["--csv-delimiter=§".as_bytes()], &[], tiny)?;
            if status.is_err() || out != expected { return Err("chunk boundary"); }
        }
        Ok(())
    }

    #[test]
    fn csv_and_output_caps() -> Test {
        let b = budget()?;
        let rows = br#"[{"a":"x","b":1},{"b":2}]"#;
        let expected = b"a,b\r\nx,1\r\n,2\n";
        for (name, cap) in [("maxCsvRows", 2), ("maxCsvCells", 4),
            ("maxOutputSize", expected.len() as u64), ("maxStringLength", expected.len() as u64)] {
            let (out, result) = render(&b, rows, &[], &[(name, cap)], true)?;
            if result.is_err() || out != expected { return Err(name); }
            let (out, result) = render(&b, rows, &[], &[(name, cap - 1)], true)?;
            if out.len() >= expected.len() ||
                !matches!(result, Err(QueryFail::Fail(Fail::CmdLimit { limit, .. })) if limit == name) {
                return Err(name);
            }
        }
        let (out, result) = render(&b, rows, &[], &[("maxWorkUnits", 0)], false)?;
        if !out.is_empty() || !matches!(result,
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxWorkUnits", .. }))) {
            return Err("work refusal");
        }
        Ok(())
    }

    #[test]
    fn projected_arrays_reserve_header_width() -> Test {
        let b = budget()?;
        let rows = br#"[{"0":1,"a":2},[3,4,5],[],{}]"#;
        let (out, status) = render(&b, rows, &[], &[("maxCsvCells", 8)], true)?;
        if status.is_err() || out != b"0,a\r\n1,2\r\n3,\r\n\r\n\n" {
            return Err("projected width");
        }
        let (out, status) = render(&b, rows, &[], &[("maxCsvCells", 5)], true)?;
        if out != b"0,a\r\n1,2\r\n3," || !matches!(status,
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxCsvCells", .. }))) {
            return Err("missing cells count before row break");
        }
        Ok(())
    }

    #[test]
    fn wide_row_is_reserved_before_emission() -> Test {
        let b = budget()?;
        let mut src = b"[[".to_vec();
        src.extend_from_slice(&b"null,".repeat(512));
        src.extend_from_slice(b"true]]");
        let (out, status) = render(&b, &src, &[], &[("maxCsvCells", 513)], true)?;
        if status.is_err() || out != [b",".repeat(512), b"true\n".to_vec()].concat() {
            return Err("wide row");
        }
        let (out, status) = render(&b, &src, &[], &[("maxCsvCells", 512)], true)?;
        if !out.is_empty() || !matches!(status,
            Err(QueryFail::Fail(Fail::CmdLimit { limit: "maxCsvCells", .. }))) {
            return Err("wide row refusal");
        }
        Ok(())
    }
}
