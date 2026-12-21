//! INI/CSV dispatcher for yq. The codecs stay in their own modules; this
//! group only routes by format so the shell frame never sees an unsupported
//! arm once the group is linked. Outlined to keep codec bodies out of the
//! frame dispatch loop (r6/r10).
use super::y_format::{Doc, Format};
use super::{y_csv, y_csv_out, y_ini};
use crate::cmd::jq_core::{QueryFail, Value};
use crate::mem::KChunks;

#[inline(never)]
pub(crate) fn read(format: Format, input: &[u8], doc: &mut Doc<'_>) -> Result<Value, QueryFail> {
    match format {
        Format::Ini => y_ini::read(input, doc),
        Format::Csv => y_csv::read(input, doc),
        _ => Err(doc.unsupported()),
    }
}

#[inline(never)]
pub(crate) fn write(format: Format, value: Value, doc: &mut Doc<'_>, out: &mut KChunks) -> Result<(), QueryFail> {
    match format {
        Format::Ini => y_ini::write(value, doc, out),
        Format::Csv => y_csv_out::write(value, doc, out),
        _ => Err(doc.unsupported()),
    }
}
