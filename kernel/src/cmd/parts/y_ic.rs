//! INI/CSV dispatcher for yq. The codecs stay in their own modules; this
//! group only routes by format so the shell frame never sees an unsupported
//! arm once the group is linked. Each format is outlined separately so a
//! codec body cannot inflate the dispatcher or the frame loop (r6/r10).
use super::y_format::{Doc, Format};
use super::{y_csv, y_csv_out, y_ini};
use crate::cmd::jq_core::{QueryFail, Value};
use crate::mem::KChunks;

#[inline(never)]
fn read_ini(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> { y_ini::read(input, doc) }

#[inline(never)]
fn read_csv(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> { y_csv::read(input, doc) }

#[inline(never)]
fn write_ini(value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    y_ini::write(value, doc, out)
}

#[inline(never)]
fn write_csv(value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    y_csv_out::write(value, doc, out)
}

#[inline(never)]
pub(crate) fn read(format: Format, input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    match format {
        Format::Ini => read_ini(input, doc),
        Format::Csv => read_csv(input, doc),
        _ => Err(doc.unsupported()),
    }
}

#[inline(never)]
pub(crate) fn write(format: Format, value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    match format {
        Format::Ini => write_ini(value, doc, out),
        Format::Csv => write_csv(value, doc, out),
        _ => Err(doc.unsupported()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::y_format::{Csv, Scan, Scanner};
    use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Style, Writer};
    use crate::limits::Resolved;
    use crate::mem::{Budget, LimitId};
    use crate::util::bytes_in;

    type Test<T = ()> = core::result::Result<T, &'static str>;

    fn budget() -> Test<Budget> {
        crate::mem::testing::reset(1 << 30);
        Budget::root(LimitId(40), 1 << 40).map_err(|_| "root budget")
    }

    // Route through the scanner so -p/-o selection is part of the test.
    // Reading renders compact JSON; writing decodes JSON input first.
    fn convert(words: &[&[u8]], input: &[u8], writing: bool) -> Test<Vec<u8>> {
        let b = budget()?;
        let limits = Resolved::of_profile(0);
        let mut values = crate::cmd::jq_core::Values::new_in(&b);
        let mut meter = Meter::new(Caps::of_limits(&limits), &b);
        let argv = words.iter().map(|w| bytes_in(w, &b)).collect::<Result<Vec<_>, _>>()
            .map_err(|_| "argv")?;
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&argv, &mut meter, || false)
            else { return Err("scan") };
        let root = if writing {
            let mut reader = Reader::new(input, JsonMode::Single, &b).map_err(|_| "json input")?;
            let Ok(Next::Item(root)) = reader.next(&mut values, &mut meter) else { return Err("json root") };
            root
        } else {
            Value::Null
        };
        let mut csv = Csv::new(&limits);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        let mut out = KChunks::new_in(&b);
        if writing {
            super::write(options.output, root, &mut doc, &mut out).map_err(|_| "dispatch write")?;
            return Ok(out.chunks().flatten().copied().collect());
        }
        let root = super::read(options.input, input, &mut doc).map_err(|_| "dispatch read")?;
        let style = Style { compact: true, ..Style::default() };
        let mut writer = Writer::new(style, &b);
        while let Next::Item(()) = writer.poll(root, doc.values, doc.meter, &mut out)
            .map_err(|_| "json render")? {}
        Ok(out.chunks().flatten().copied().collect())
    }

    #[test]
    fn ini_input_and_output() -> Test {
        let got = convert(&[b"-p", b"ini", b"-o", b"json", b"-c", b"."],
            b"; comment\nx=1\n[a.b]\ny=true\nz= test # tail", false)?;
        if got != b"{\"x\":\"1\",\"a\":{\"b\":{\"y\":true,\"z\":\"test\"}}}\n" { return Err("ini read"); }
        let got = convert(&[b"-p", b"json", b"-o", b"ini", b"."],
            b"{\"a\":1,\"s\":{\"x\":true,\"b\":[1,2]}}", true)?;
        if got != b"a=1\n\n[s]\nx=true\nb[]=1\nb[]=2\n\n" { return Err("ini write"); }
        Ok(())
    }

    #[test]
    fn csv_input_and_output() -> Test {
        let got = convert(&[b"-p", b"csv", b"-o", b"json", b"-c", b"."],
            b"a,b\n1,true\n2,\n", false)?;
        if got != b"[{\"a\":1,\"b\":true},{\"a\":2,\"b\":null}]\n" { return Err("csv read"); }
        let got = convert(&[b"-p", b"json", b"-o", b"csv", b"."],
            b"[[1,2],[3,null]]", true)?;
        if got != b"1,2\r\n3,\n" { return Err("csv write"); }
        Ok(())
    }

    #[test]
    fn other_formats_are_rejected_before_output() -> Test {
        let b = budget()?;
        let limits = Resolved::of_profile(0);
        let mut values = crate::cmd::jq_core::Values::new_in(&b);
        let mut meter = Meter::new(Caps::of_limits(&limits), &b);
        let Ok(Scan::Ready(options)) = Scanner::default().poll(&[], &mut meter, || false)
            else { return Err("scan") };
        let mut csv = Csv::new(&limits);
        let mut doc = Doc { options: &options, values: &mut values, meter: &mut meter, csv: &mut csv };
        if super::read(Format::Json, b"{}", &mut doc).is_ok() { return Err("json read routed"); }
        let mut out = KChunks::new_in(&b);
        if super::write(Format::Json, Value::Null, &mut doc, &mut out).is_ok() || out.len() != 0 {
            return Err("json write routed");
        }
        Ok(())
    }
}
