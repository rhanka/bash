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
