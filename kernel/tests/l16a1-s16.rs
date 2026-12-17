use sentropic_bash_kernel::{base64, mem};
#[path = "../src/cmd/parts/bz_bits.rs"]
mod bz_bits;

use bz_bits::{
    fold_crc, mtf_rank, mtf_take, BitReader, BitWriter, Crc, Huffman, SymbolMap, WriteError,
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

#[test]
fn canonical_codes_and_invalid_prefixes() -> Result<(), &'static str> {
    let table = Huffman::new(&[3, 1, 3, 3]).ok_or("incomplete table")?;
    let mut codes = [0; 4];
    table.codes(&mut codes).ok_or("code generation")?;
    if codes != [4, 0, 5, 6] || table.codes(&mut [0; 3]).is_some() {
        return Err("wrong code assignment");
    }
    let mut reader = BitReader::new(&[0x4b, 0x80]); // 0 | 100 | 101 | 110
    for symbol in [1, 0, 2, 3] {
        if table.read(&mut reader) != Some(symbol) {
            return Err("wrong decoded symbol");
        }
    }
    let mut reader = BitReader::new(&[0xff]);
    if table.read(&mut reader).is_some() || reader.read(8) != Some(0xff) {
        return Err("invalid prefix advanced the reader");
    }
    let long = Huffman::new(&[20]).ok_or("maximum code length")?;
    let mut reader = BitReader::new(&[0; 2]);
    if long.read(&mut reader).is_some() || reader.read(16) != Some(0) {
        return Err("truncation advanced the reader");
    }
    let mut reader = BitReader::new(&[0; 3]);
    if long.read(&mut reader) != Some(0) || reader.read(4) != Some(0) {
        return Err("20-bit code was not decoded");
    }
    for invalid in [&[][..], &[0], &[21], &[1, 1, 2], &[9; 259]] {
        if Huffman::new(invalid).is_some() {
            return Err("invalid length table accepted");
        }
    }
    let full = Huffman::new(&[9; 258]).ok_or("maximum alphabet size")?;
    if full.read(&mut BitReader::new(&[0x80, 0x80])) != Some(257) {
        return Err("last symbol in a full alphabet");
    }
    Ok(())
}

#[test]
fn symbol_map_wire_order_and_move_to_front() -> Result<(), &'static str> {
    let budget = Budget::root(LimitId(42), 128).map_err(|_| "budget")?;
    let mut map = SymbolMap::default();
    for byte in [0, 15, 16, 32, 255] {
        map.include(byte);
    }
    let expected = [0xe0, 1, 0x80, 1, 0x80, 0, 0x80, 0, 0, 1];
    let mut writer = BitWriter::new(&budget, expected.len());
    map.put(&mut writer).map_err(|_| "write symbol map")?;
    if writer.finish().ok() != Some(&expected) {
        return Err("wrong symbol map wire order");
    }
    let mut writer = BitWriter::new(&budget, expected.len() - 1);
    if !matches!(map.put(&mut writer), Err(WriteError::Limit)) || writer.finish().ok() != Some(&[])
    {
        return Err("oversize map was partially written");
    }
    for prefix in 0..expected.len() {
        let truncated = expected.get(..prefix).ok_or("test prefix")?;
        let mut reader = BitReader::new(truncated);
        if SymbolMap::read(&mut reader).is_some()
            || reader.read(8) != truncated.first().copied().map(u32::from)
        {
            return Err("truncated map advanced the reader");
        }
    }
    let map = SymbolMap::read(&mut BitReader::new(&expected)).ok_or("read symbol map")?;
    let (mut enc, mut dec) = ([0; 256], [0; 256]);
    let enc = map.alphabet(&mut enc).ok_or("encoder alphabet")?;
    let dec = map.alphabet(&mut dec).ok_or("decoder alphabet")?;
    if enc != [0, 15, 16, 32, 255] {
        return Err("wrong symbol map order");
    }
    for (byte, rank) in [(32, 3), (32, 0), (255, 4), (15, 3), (0, 3)] {
        if mtf_rank(enc, byte) != Some(rank) || mtf_take(dec, rank) != Some(byte) || enc != dec {
            return Err("incorrect move-to-front rank");
        }
    }
    if mtf_rank(enc, 17).is_some() || mtf_take(dec, usize::MAX).is_some() || enc != dec {
        return Err("invalid move-to-front operation changed the alphabet");
    }
    Ok(())
}
