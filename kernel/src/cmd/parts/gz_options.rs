//! Argument and report policy shared by gzip, gunzip and zcat (L16a-1 S4).
use crate::cmd::{support, CmdCtx, CmdPoll};
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::mem::{Budget, KBytes, KVec};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Dialect { Gzip = 1, Gunzip = 2, Zcat = 4 }

const G: u8 = Dialect::Gzip as u8;
const U: u8 = Dialect::Gunzip as u8;
const Z: u8 = Dialect::Zcat as u8;
const ALL: u8 = G | U | Z;

// Help order also determines the accepted spellings. Coverage flags belong to
// the command specs, which deliberately advertise a smaller set.
type Row = (u8, u8, &'static [u8], &'static [u8]);
const ROWS: &[Row] = &[
    (G | U, b'c', b"--stdout", b"write to standard output, keep original files"),
    (G, b'd', b"--decompress", b"decompress"),
    (G | U, b'f', b"--force", b"force overwrite of output file"),
    (Z, b'f', b"--force", b"force; read compressed data even from a terminal"),
    (G | U, b'k', b"--keep", b"keep (don't delete) input files"),
    (ALL, b'l', b"--list", b"list compressed file contents"),
    (G, b'n', b"--no-name", b"do not save or restore the original name and timestamp"),
    (U, b'n', b"--no-name", b"do not restore the original name and timestamp"),
    (G, b'N', b"--name", b"save or restore the original file name and timestamp"),
    (U, b'N', b"--name", b"restore the original file name and timestamp"),
    (ALL, b'q', b"--quiet", b"suppress all warnings"),
    (G | U, b'r', b"--recursive", b"operate recursively on directories"),
    (ALL, b'S', b"--suffix", b"use suffix SUF on compressed files (default: .gz)"),
    (ALL, b't', b"--test", b"test compressed file integrity"),
    (ALL, b'v', b"--verbose", b"verbose mode"),
    (G, b'1', b"--fast", b"compress faster"),
    (G, b'9', b"--best", b"compress better"),
];

impl Dialect {
    pub fn name(self) -> &'static str {
        match self {
            Self::Gzip => "gzip",
            Self::Gunzip => "gunzip",
            Self::Zcat => "zcat",
        }
    }

    fn rows(self) -> impl Iterator<Item = Row> {
        ROWS.iter().copied().filter(move |r| r.0 & self as u8 != 0)
    }

    // The largest response fits in four work chunks. No operand bytes enter help.
    fn help(self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        ctx.charge_work(4)?;
        let (title, description) = match self {
            Self::Gzip => ("compress or expand files", "Compress FILEs (by default, in-place)."),
            Self::Gunzip => ("decompress files", "Decompress FILEs (by default, in-place)."),
            Self::Zcat => ("decompress files to stdout", "Decompress FILEs to standard output."),
        };
        for part in [
            self.name(), " - ", title, "\n\nUsage: ", self.name(),
            " [OPTION]... [FILE]...\n\nDescription:\n  ", description,
            "\n\n  When no FILE is given, or when FILE is -, read from standard input.\n\n",
        ] {
            ctx.stdout(part.as_bytes())?;
        }
        if self == Self::Gzip {
            ctx.stdout(b"  With -d, decompress instead.\n\n")?;
        }
        ctx.stdout(b"Options:\n")?;
        for (_, short, long, text) in self.rows() {
            ctx.stdout(&[b' ', b' ', b'-', short, b',', b' '])?;
            ctx.stdout(long)?;
            if short == b'S' {
                ctx.stdout(b"=SUF  ")?;
            } else if let Some(pad) = b"              ".get(long.len()..) {
                ctx.stdout(pad)?;
            }
            ctx.stdout(text)?;
            ctx.stdout(b"\n")?;
        }
        ctx.stdout(b"      --help        display this help and exit\n")?;
        Ok(CmdPoll::Done(0))
    }
}
