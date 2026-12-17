#[path = "../src/cmd/parts/def_tree.rs"]
mod def_tree;

use def_tree::{permutation, Builder, Runs};
use sentropic_bash_kernel::{
    base64,
    mem::{Budget, LimitId},
};

type Check = Result<(), &'static str>;

fn table<const N: usize>(freq: &[u32; N], limit: u8) -> Option<([u8; N], [u16; N])> {
    let (mut widths, mut codes) = ([0; N], [0; N]);
    let mut tree = Builder::new(freq, limit)?;
    for _ in 0..N {
        let mut fuel = 1;
        if tree.poll(&mut fuel, &mut widths, &mut codes)? {
            return Some((widths, codes));
        }
    }
    None
}

#[test]
fn fuel_and_invalid_inputs() -> Check {
    let mut tree = Builder::new(&[2, 3, 4], 2).ok_or("builder")?;
    let (mut widths, mut codes) = ([0; 3], [0; 3]);
    let mut fuel = 2;
    if tree.poll(&mut fuel, &mut widths, &mut codes) != Some(false)
        || fuel != 0
        || tree.poll(&mut fuel, &mut widths, &mut codes) != Some(false)
        || widths != [0; 3]
        || codes != [0; 3]
    {
        return Err("yield published a partial tree");
    }
    // Cancelling here discards only fixed scratch. A fresh builder starts at the first merge.
    if table(&[2, 3, 4], 2) != Some(([2, 2, 1], [2, 3, 0]))
        || table(&[0, 0, 0], 1) != Some(([1, 1, 0], [0, 1, 0]))
        || table(&[0, 0, 9], 1) != Some(([1, 0, 1], [0, 0, 1]))
        || table(&[u32::MAX, 1], 15).is_some()
        || Builder::new(&[1; 287], 15).is_some()
        || Builder::new(&[1; 129], 7).is_some()
        || Builder::new(&[1; 2], 16).is_some()
        || Builder::new(&[1; 2], 0).is_some()
        || Builder::new(&[], 7).is_some()
    {
        return Err("invalid limits, overflow or sparse tree");
    }
    Ok(())
}

#[test]
fn capped_trees_are_complete_and_canonical() -> Check {
    fn verify<const N: usize>(freq: &[u32; N], cap: u8) -> Check {
        let (widths, codes) = table(freq, cap).ok_or("capped tree")?;
        let mut next = 0u32;
        for bits in 1..=cap {
            next *= 2;
            for (&width, &code) in widths.iter().zip(&codes) {
                if width == bits {
                    if u32::from(code) != next {
                        return Err("noncanonical code");
                    }
                    next += 1;
                }
            }
        }
        if next != 1 << cap || widths.iter().any(|&w| w == 0 || w > cap) || !widths.contains(&cap) {
            return Err("incomplete tree or wrong ceiling");
        }
        Ok(())
    }
    verify(&[1; 128], 7)?;
    // Geometric weights force deep uncapped paths.
    verify(&core::array::from_fn::<_, 19, _>(|i| 1 << i), 7)?;
    verify(&core::array::from_fn::<_, 286, _>(|i| 1 << (i % 24)), 15)
}

#[test]
fn repeat_boundaries_and_header_trimming() -> Check {
    for (value, count, expected) in [
        (0, 2, &[(0, 0, 0), (0, 0, 0)][..]),
        (0, 3, &[(17, 0, 3)]),
        (0, 10, &[(17, 7, 3)]),
        (0, 11, &[(18, 0, 7)]),
        (0, 139, &[(18, 127, 7), (0, 0, 0)]),
        (5, 3, &[(5, 0, 0); 3]),
        (5, 4, &[(5, 0, 0), (16, 0, 2)]),
        (15, 10, &[(15, 0, 0), (16, 3, 2), (16, 0, 2)]),
    ] {
        let input = [value; 286];
        let runs = Runs::new(input.get(..count).ok_or("count")?).ok_or("runs")?;
        if !runs
            .map(|r| (r.symbol, r.extra, r.bits))
            .eq(expected.iter().copied())
        {
            return Err("unexpected repeat encoding");
        }
    }
    if Runs::new(&[16]).is_some()
        || Runs::new(&[1; 287]).is_some()
        || permutation(&[8; 19], &mut [0; 19]).is_some()
        || permutation(&[0; 19], &mut [0; 19]) != Some(4)
    {
        return Err("invalid width, alphabet size or HCLEN");
    }
    Ok(())
}

// Compare the entire DEFLATE block. The token boundaries below were decoded
// from 34-codes so this test does not need the S14 matcher or S2 writer.
struct Block {
    bytes: [u8; 84],
    pos: usize,
}

impl Block {
    fn put(&mut self, value: u16, width: u8) -> Check {
        for bit in 0..width {
            let byte = self.bytes.get_mut(self.pos / 8).ok_or("block overflow")?;
            *byte |= ((value >> bit) as u8 & 1) << (self.pos % 8);
            self.pos += 1;
        }
        Ok(())
    }

    fn symbol<const N: usize>(&mut self, tree: &([u8; N], [u16; N]), id: usize) -> Check {
        let width = *tree.0.get(id).ok_or("symbol")?;
        let code = tree.1.get(id).ok_or("code")?.reverse_bits();
        self.put(
            code.checked_shr(16 - u32::from(width)).ok_or("unused")?,
            width,
        )
    }
}

fn recorded_block() -> Result<Block, &'static str> {
    let data = include_str!("../../test/cases/l16a1-s15/34-codes.case.json")
        .split_once("\"/data\":\"")
        .ok_or("input")?
        .1;
    let prefix = data.as_bytes().get(..51).ok_or("prefix")?;
    let mut freq = [0; 286];
    for &byte in prefix.iter().chain(b"z.") {
        *freq.get_mut(usize::from(byte)).ok_or("literal")? += 1;
    }
    for (symbol, count) in [(256, 1), (257, 1), (258, 1), (259, 1), (277, 1), (285, 19)] {
        *freq.get_mut(symbol).ok_or("length")? = count;
    }
    let lit = table(&freq, 15).ok_or("literal tree")?;
    let dist = table(&[1, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 20], 15).ok_or("distance tree")?;
    let runs = Runs::new(&lit.0)
        .ok_or("literal runs")?
        .chain(Runs::new(&dist.0).ok_or("distance runs")?);
    let mut histogram = [0; 19];
    for run in runs.clone() {
        *histogram.get_mut(usize::from(run.symbol)).ok_or("run")? += 1;
    }
    let cl = table(&histogram, 7).ok_or("length tree")?;
    let mut order = [0; 19];
    let used = permutation(&cl.0, &mut order).ok_or("order")?;
    let mut block = Block {
        bytes: [0; 84],
        pos: 0,
    };
    block.put(5, 3)?; // Final dynamic block
    block.put(286 - 257, 5)?;
    block.put(12 - 1, 5)?;
    block.put(used as u16 - 4, 4)?;
    for &bits in order.iter().take(used) {
        block.put(u16::from(bits), 3)?;
    }
    for run in runs {
        block.symbol(&cl, usize::from(run.symbol))?;
        block.put(u16::from(run.extra), run.bits)?;
    }
    if block.pos != 239 {
        return Err("wrong dynamic header length");
    }
    for &byte in prefix {
        block.symbol(&lit, usize::from(byte))?;
    }
    // Matches (length, distance) = (4,40), (5,1), (3,26) with two literal gaps.
    block.symbol(&lit, 258)?;
    block.symbol(&dist, 10)?;
    block.put(7, 4)?;
    block.symbol(&lit, b'z' as usize)?;
    block.symbol(&lit, 259)?;
    block.symbol(&dist, 0)?;
    block.symbol(&lit, b'.' as usize)?;
    block.symbol(&lit, 257)?;
    block.symbol(&dist, 9)?;
    block.put(1, 3)?;
    for i in 0..20 {
        if i == 19 {
            block.symbol(&lit, 277)?; // Last 73 bytes
            block.put(6, 4)?;
        } else {
            block.symbol(&lit, 285)?;
        }
        block.symbol(&dist, 11)?;
        block.put(14, 4)?; // Distance 63
    }
    block.symbol(&lit, 256)?;
    Ok(block)
}

#[test]
fn both_recorded_dynamic_blocks_match_bit_for_bit() -> Check {
    let block = recorded_block()?;
    let snapshot = include_str!("../../test/cases/l16a1-s15/34-codes.snap.json");
    let budget = Budget::root(LimitId(1), 1024).map_err(|_| "budget")?;
    let mut seen = 0;
    for field in snapshot.split("\"stdout\": \"").skip(1) {
        let encoded = field.split_once('"').ok_or("stdout")?.0.replace("\\n", "");
        let limits = base64::Base64Limits {
            max_string_length: 256,
            max_output_size: 256,
            max_array_elements: 256,
        };
        let gzip = base64::decode(
            encoded.as_bytes(),
            base64::Base64DecodeMode::Strict,
            limits,
            &budget,
            &mut |_| Ok(()),
        )
        .map_err(|_| "base64")?;
        if gzip.len() != 102 || gzip.get(10..94) != Some(&block.bytes[..]) {
            return Err("DEFLATE bits differ from 34-codes");
        }
        seen += 1;
    }
    if seen != 2 || block.pos != 669 {
        return Err("incomplete oracle coverage");
    }
    Ok(())
}
