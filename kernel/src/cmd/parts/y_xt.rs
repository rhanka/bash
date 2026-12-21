//! XML/TOML dispatcher for yq. The codecs stay in their own modules; this
//! group only routes by format so the shell frame never sees an unsupported
//! arm once the group is linked. Each format is outlined separately so a
//! codec body cannot inflate the dispatcher or the frame loop (r6/r10).
use super::y_format::{Doc, Format};
use super::{y_toml, y_toml_out, y_xml, y_xml_out};
use crate::cmd::jq_core::{QueryFail, Value};
use crate::mem::KChunks;

#[inline(never)]
fn read_xml(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> { y_xml::read(input, doc) }

#[inline(never)]
fn read_toml(input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> { y_toml::read(input, doc) }

#[inline(never)]
fn write_xml(value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    y_xml_out::write(value, doc, out)
}

#[inline(never)]
fn write_toml(value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    y_toml_out::write(value, doc, out)
}

#[inline(never)]
pub(crate) fn read(format: Format, input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    match format {
        Format::Xml => read_xml(input, doc),
        Format::Toml => read_toml(input, doc),
        _ => Err(doc.unsupported()),
    }
}

#[inline(never)]
pub(crate) fn write(format: Format, value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    match format {
        Format::Xml => write_xml(value, doc, out),
        Format::Toml => write_toml(value, doc, out),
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
    fn xml_input_and_output() -> Test {
        let got = convert(&[b"-p", b"xml", b"-o", b"json", b"-c", b"."],
            b"<r id='1'><a>ok</a><a>2</a><b/></r>", false)?;
        if got != b"{\"r\":{\"a\":[\"ok\",\"2\"],\"b\":\"\",\"+@id\":\"1\"}}\n" { return Err("xml read"); }
        let got = convert(&[b"-p", b"json", b"-o", b"xml", b"."],
            b"{\"r\":{\"+@id\":\"5\",\"a\":[1,2],\"b\":null,\"+content\":\"ok\"}}", true)?;
        if got != b"<r id=\"5\">\n  <a>1</a>\n  <a>2</a>\n  <b/>\nok</r>\n\n" { return Err("xml write"); }
        Ok(())
    }

    #[test]
    fn toml_input_and_output() -> Test {
        let got = convert(&[b"-p", b"toml", b"-o", b"json", b"-c", b"."],
            b"a = [1, 2, 3] # tail\no = {k = \"v\"}", false)?;
        if got != b"{\"a\":[1,2,3],\"o\":{\"k\":\"v\"}}\n" { return Err("toml read"); }
        let got = convert(&[b"-p", b"json", b"-o", b"toml", b"."],
            b"{\"n\":3,\"s\":\"a\\nb\",\"v\":[true,false],\"a\":{\"x\":1}}", true)?;
        if got != b"n = 3\ns = \"a\\nb\"\nv = [ true, false ]\n\n[a]\nx = 1\n\n" { return Err("toml write"); }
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
        if super::read(Format::Yaml, b"a=1", &mut doc).is_ok() { return Err("yaml read routed"); }
        let mut out = KChunks::new_in(&b);
        if super::write(Format::Yaml, Value::Null, &mut doc, &mut out).is_ok() || out.len() != 0 {
            return Err("yaml write routed");
        }
        Ok(())
    }
}
