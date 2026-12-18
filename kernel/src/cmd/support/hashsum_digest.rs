//! The digest state shared by the three checksum commands (spec L9c-hash §3): one bounded step over a
//! chunk list, resumable from a `(chunk, off)` cursor, over the L8b `kernel::hash` primitives.
use crate::cmd::CmdCtx;
use crate::fiber::{Fail, BYTE_CHUNK};
use crate::hash::{HashAlg, Md5, Sha1, Sha256};
use crate::mem::KChunks;

/// One digest step, also the poll bound of the `wc` and `grep` scans.
pub(crate) const STEP: usize = 16_384;

/// Whether one bounded step run reached the end of its source or stopped to yield.
pub(crate) enum Feed {
    Exhausted,
    Yielded,
}

/// The command name of an algorithm, as every diagnostic and help text spells it.
pub(crate) fn cmd_of(alg: HashAlg) -> &'static str {
    match alg {
        HashAlg::Md5 => "md5sum",
        HashAlg::Sha1 => "sha1sum",
        HashAlg::Sha256 => "sha256sum",
    }
}

/// The three L8b digest states behind one interface (they finalize by value).
pub(crate) enum Hasher {
    Md5(Md5),
    Sha1(Sha1),
    Sha256(Sha256),
}

impl Hasher {
    pub(crate) fn new(alg: HashAlg) -> Self {
        match alg {
            HashAlg::Md5 => Self::Md5(Md5::default()),
            HashAlg::Sha1 => Self::Sha1(Sha1::default()),
            HashAlg::Sha256 => Self::Sha256(Sha256::default()),
        }
    }
    pub(crate) fn update(&mut self, data: &[u8]) {
        match self {
            Self::Md5(h) => h.update(data),
            Self::Sha1(h) => h.update(data),
            Self::Sha256(h) => h.update(data),
        }
    }
    /// Lowercase hex of the digest, copied into `out`; returns its length.
    pub(crate) fn hex(self, out: &mut [u8; 64]) -> usize {
        match self {
            Self::Md5(h) => fill(out, &Md5::hex_lower(&h.finalize())),
            Self::Sha1(h) => fill(out, &Sha1::hex_lower(&h.finalize())),
            Self::Sha256(h) => fill(out, &Sha256::hex_lower(&h.finalize())),
        }
    }
}

fn fill(out: &mut [u8; 64], hex: &[u8]) -> usize {
    for (slot, &b) in out.iter_mut().zip(hex.iter()) {
        *slot = b;
    }
    hex.len()
}

/// One bounded run of digest steps over `data`, resumable from `chunk` and `off`.
pub(crate) fn feed(
    hasher: &mut Hasher,
    data: &KChunks,
    chunk: &mut usize,
    off: &mut usize,
    ctx: &mut CmdCtx<'_>,
) -> Result<Feed, Fail> {
    while let Some(part) = data.chunks().nth(*chunk) {
        if ctx.should_yield() {
            return Ok(Feed::Yielded);
        }
        let end = (*off).saturating_add(STEP).min(part.len());
        let slice = part.get(*off..end).unwrap_or(b"");
        ctx.charge_work((slice.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
        hasher.update(slice);
        if end < part.len() {
            *off = end;
        } else {
            *chunk = chunk.saturating_add(1);
            *off = 0;
        }
    }
    Ok(Feed::Exhausted)
}
