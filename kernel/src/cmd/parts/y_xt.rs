//! XML/TOML dispatcher for yq. The codecs stay in their own modules; this
//! group only routes by format so the shell frame never sees an unsupported
//! arm once the group is linked. Outlined to keep codec bodies out of the
//! frame dispatch loop (r6/r10).
use super::y_format::{Doc, Format};
use super::{y_toml, y_toml_out, y_xml, y_xml_out};
use crate::cmd::jq_core::{QueryFail, Value};
use crate::mem::KChunks;

#[inline(never)]
pub(crate) fn read(format: Format, input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    match format {
        Format::Xml => y_xml::read(input, doc),
        Format::Toml => y_toml::read(input, doc),
        _ => Err(doc.unsupported()),
    }
}

#[inline(never)]
pub(crate) fn write(format: Format, value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    match format {
        Format::Xml => y_xml_out::write(value, doc, out),
        Format::Toml => y_toml_out::write(value, doc, out),
        _ => Err(doc.unsupported()),
    }
}
