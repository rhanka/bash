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
