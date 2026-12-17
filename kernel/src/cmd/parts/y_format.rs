//! L15b-1 §4.1. Adapters exchange roots in one invocation's jq arena.
use crate::cmd::jq_core::{json, Meter, QueryFail, Value, Values};
use crate::cmd::support;
use crate::fiber::BYTE_CHUNK;
use crate::limits::Resolved;
use crate::mem::{KBytes, KChunks};

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Format {
    #[default]
    Yaml,
    Json,
    Xml,
    Toml,
    Ini,
    Csv,
}

impl Format {
    fn parse(name: &[u8]) -> Option<Self> {
        Some(match name {
            b"yaml" => Self::Yaml,
            b"json" => Self::Json,
            b"xml" => Self::Xml,
            b"toml" => Self::Toml,
            b"ini" => Self::Ini,
            b"csv" => Self::Csv,
            _ => return None,
        })
    }

    // Inspect only the longest possible suffix, even for a very long path.
    fn infer(path: &[u8]) -> Self {
        let tail = path.get(path.len().saturating_sub(5)..).unwrap_or_default();
        let Some(dot) = tail.iter().rposition(|&b| b == b'.') else { return Self::Yaml };
        let ext = tail.get(dot + 1..).unwrap_or_default();
        let mut lower = [0; 4];
        for (slot, b) in lower.iter_mut().zip(ext) { *slot = b.to_ascii_lowercase(); }
        match lower.get(..ext.len()) {
            Some(b"tsv") => Self::Csv,
            Some(name) => Self::parse(name).unwrap_or_default(),
            None => Self::Yaml,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(crate) struct Flags {
    pub inplace: bool,
    pub raw: bool,
    pub compact: bool,
    pub exit_status: bool,
    pub slurp: bool,
    pub null_input: bool,
    pub join: bool,
    pub front_matter: bool,
    pub pretty: bool,
}

/// Views into the frame's argv. Only the scanner's offsets survive a yield.
pub(crate) struct Options<'a> {
    pub input: Format,
    pub output: Format,
    pub indent: u8,
    pub flags: Flags,
    pub xml_attribute_prefix: &'a [u8],
    pub xml_content_name: &'a [u8],
    pub csv_delimiter: Option<&'a [u8]>,
    pub csv_header: bool,
    pub filter: &'a [u8],
    pub file: Option<&'a [u8]>,
}

/// Shared across documents. Reserve rows and cells before inserting any fields.
pub(crate) struct Csv {
    rows: u64,
    cells: u64,
    max_rows: u64,
    max_cells: u64,
}

impl Csv {
    pub(crate) fn new(limits: &Resolved) -> Self {
        // Same indices as the two CSV rows of limits::LIMITS.
        Self { rows: 0, cells: 0, max_rows: limits.vals[17], max_cells: limits.vals[18] }
    }
}

pub(crate) struct Doc<'a> {
    pub options: &'a Options<'a>,
    pub values: &'a mut Values,
    pub meter: &'a mut Meter,
    pub csv: &'a mut Csv,
}

pub(crate) type Read = fn(&[u8], &mut Doc<'_>) -> Result<Value, QueryFail>;
pub(crate) type Write = fn(Value, &mut Doc<'_>, &mut KChunks) -> Result<(), QueryFail>;

impl Doc<'_> {
    pub(crate) fn csv_row(&mut self) -> Result<(), QueryFail> {
        if self.csv.rows >= self.csv.max_rows {
            return Err(QueryFail::Fail(support::build_limit(self.values.budget(), b"yq",
                b"CSV row", self.csv.max_rows, false, "maxCsvRows", false)));
        }
        self.csv.rows += 1;
        Ok(())
    }

    pub(crate) fn csv_cells(&mut self, count: u64) -> Result<(), QueryFail> {
        if count > self.csv.max_cells.saturating_sub(self.csv.cells) {
            return Err(QueryFail::Fail(support::build_limit(self.values.budget(), b"yq",
                b"CSV cell", self.csv.max_cells, false, "maxCsvCells", false)));
        }
        self.csv.cells += count;
        Ok(())
    }

    /// The command chooses the dispatcher. An inactive group must fail explicitly.
    pub(crate) fn unsupported(&mut self) -> QueryFail {
        let detail = b"unsupported format";
        if let Err(fail) = self.meter.charge(detail.len() as u64)
            .and_then(|_| self.meter.string(detail.len() as u64)) {
            return fail;
        }
        json::build(self.values.budget(), |parts| parts.bytes(detail))
    }
}
