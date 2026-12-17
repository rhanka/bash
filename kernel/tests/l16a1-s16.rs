use sentropic_bash_kernel::{base64, mem};
#[allow(dead_code)]
#[path = "../src/cmd/parts/bz_bits.rs"]
mod bz_bits;

use bz_bits::{
    fold_crc, BitReader, BitWriter, Crc, WriteError,
};
use mem::{Budget, LimitId, MemError};

const PACKING_SNAPSHOT: &str = include_str!("../../test/cases/l16a1-s16/35-packing.snap.json");

#[test]
fn packing_prefix_matches_oracle() -> Result<(), &'static str> {
    let stdout = PACKING_SNAPSHOT
        .split_once("\"stdout\": \"")
        .ok_or("missing stdout")?
        .1;
    let encoded = stdout.split_once("\\n").ok_or("missing encoded prefix")?.0;
    let budget = Budget::root(LimitId(42), 128).map_err(|_| "budget")?;
    let limits = base64::Base64Limits {
        max_string_length: 128,
        max_output_size: 128,
        max_array_elements: 128,
    };
    let expected = base64::decode(
        encoded.as_bytes(),
        base64::Base64DecodeMode::Strict,
        limits,
        &budget,
        &mut |_| Ok(()),
    )
    .map_err(|_| "base64 prefix")?;
    let mut writer = BitWriter::new(&budget, 10);
    writer.put(0x425a_6839, 32).map_err(|_| "stream magic")?;
    writer.put(0x314, 12).map_err(|_| "block magic high bits")?;
    writer
        .put(0x1592_6535, 32)
        .map_err(|_| "block magic middle bits")?;
    writer.put(0x9, 4).map_err(|_| "block magic low bits")?;
    let actual = writer.finish().map_err(|_| "padding")?;
    if actual != &*expected {
        return Err("packing prefix differs from oracle");
    }
    let mut reader = BitReader::new(actual);
    for (value, width) in [(0x425a, 16), (0x6839, 16), (0x3141, 16), (0x5926_5359, 32)] {
        if reader.read(width) != Some(value) {
            return Err("wrong field");
        }
    }
    if reader.read(1).is_some() || writer.into_bytes().is_none() {
        return Err("expected aligned end of stream");
    }
    Ok(())
}

#[test]
fn bit_limits_and_padding_are_transactional() -> Result<(), &'static str> {
    let budget = Budget::root(LimitId(42), 1).map_err(|_| "budget")?;
    let mut writer = BitWriter::new(&budget, 1);
    writer.put(0b101, 3).map_err(|_| "first field")?;
    if !matches!(writer.put(0, 6), Err(WriteError::Limit))
        || !matches!(writer.put(0, 33), Err(WriteError::Field))
        || !matches!(writer.put(8, 3), Err(WriteError::Field))
        || !matches!(writer.put(1, 0), Err(WriteError::Field))
        || writer.finish().ok() != Some(&[0xa0])
        || budget.used() != 1
    {
        return Err("writer limit, validation or padding");
    }
    drop(writer);
    let mut writer = BitWriter::new(&budget, 2);
    if budget.used() != 0
        || !matches!(
            writer.put(0, 16),
            Err(WriteError::Memory(MemError::Limit(LimitId(42))))
        )
        || writer.finish().ok() != Some(&[])
    {
        return Err("failed write changed the writer or leaked its budget");
    }
    let mut reader = BitReader::new(&[0xab, 0xcd]);
    if reader.read(4) != Some(0xa)
        || reader.read(13).is_some()
        || reader.read(33).is_some()
        || reader.read(0) != Some(0)
        || reader.read(12) != Some(0xbcd)
    {
        return Err("failed read changed the cursor");
    }
    Ok(())
}

#[test]
fn block_crc_and_combination_match_known_vectors() -> Result<(), &'static str> {
    let mut crc = Crc::new();
    for &byte in b"123456789" {
        crc.update(byte);
    }
    let block = crc.finish();
    if Crc::new().finish() != 0
        || block != 0xfc89_1918
        || fold_crc(fold_crc(0, block), 0x1234_5678) != 0xeb26_6449
    {
        return Err("incorrect bzip2 CRC");
    }
    Ok(())
}
