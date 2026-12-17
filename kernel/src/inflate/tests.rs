//! Replay the original gzip payloads through the decoder before zcat is registered.
use super::*;
use crate::base64::{decode, Base64DecodeMode, Base64Limits};
use crate::cmd::jq_core::{Caps, JsonMode, Meter, Next, Reader, Value, Values};
use crate::limits::Resolved;
use crate::mem::LimitId;

type Test = Result<(), String>;

fn budget() -> Result<Budget, String> {
    crate::mem::testing::reset(1 << 30);
    Budget::root(LimitId(40), 8 << 20).map_err(|e| format!("{e:?}"))
}

fn run(input: &[u8], budget: &Budget, cap: u64, quantum: u64) -> Result<KBytes, Error> {
    let mut stream = Decoder::new(budget, cap);
    for _ in 0..100_000 {
        let mut fuel = quantum;
        match stream.poll(input, &mut fuel) {
            Ok(true) => {
                if stream.poll(input, &mut 0) != Ok(true) { return Err(Error::Code); }
                return stream.into_output().ok_or(Error::Code);
            }
            Ok(false) if fuel == 0 => {}
            Ok(false) => return Err(Error::Block),
            Err(e) => {
                if stream.poll(input, &mut 1) != Err(e) || stream.into_output().is_some() {
                    return Err(Error::Code);
                }
                return Err(e);
            }
        }
    }
    Err(Error::Block)
}

fn field(path: &str, keys: &[&str], b: &Budget) -> Result<Vec<u8>, String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let mut vals = Values::new_in(b);
    let mut meter = Meter::new(Caps::of_limits(&Resolved::of_profile(0)), b);
    let mut reader = Reader::new(&data, JsonMode::Single, b).map_err(|_| path)?;
    let Ok(Next::Item(mut value)) = reader.next(&mut vals, &mut meter) else {
        return Err(format!("bad document {path}"));
    };
    for key in keys {
        value = match value {
            Value::Object(id) => {
                let text = vals.try_text(key.as_bytes(), key.len() as u32).map_err(|_| path)?;
                vals.object_get(id, text)
            }
            Value::Array(id) if *key == "0" => vals.array(id).first().copied(),
            _ => None,
        }.ok_or_else(|| format!("missing {key} in {path}"))?;
    }
    match value {
        Value::Text(id) => Ok(vals.text(id).to_vec()),
        Value::Num(n) => Ok(n.to_string().into_bytes()),
        _ => Err(format!("bad value in {path}")),
    }
}

fn replay(stem: &str, b: &Budget) -> Test {
    let case = format!("{stem}.case.json");
    let snap = format!("{stem}.snap.json");
    let encoded = field(&case, &["files", "/f.gz", "base64"], b)?;
    let limits = Base64Limits {
        max_string_length: 65536, max_output_size: 65536, max_array_elements: 65536,
    };
    let input = decode(&encoded, Base64DecodeMode::Strict, limits, b, &mut |_| Ok(()))
        .map_err(|e| format!("{case}: {e:?}"))?;
    let stdout = field(&snap, &["steps", "0", "stdout"], b)?;
    let stderr = field(&snap, &["steps", "0", "stderr"], b)?;
    let status = field(&snap, &["steps", "0", "exitCode"], b)?;
    for quantum in [1, 7, 65_536] {
        let got = run(input.as_slice(), b, 65536, quantum);
        let matches = match got {
            Ok(bytes) => bytes.as_slice() == stdout && stderr.is_empty() && status == b"0",
            Err(e) => {
                let message = match e {
                    Error::Checksum => "incorrect data check",
                    Error::Size => "incorrect length check",
                    Error::Format => "not in gzip format",
                    Error::Truncated => "unexpected end of file",
                    _ => return Err(format!("{case}: {e:?}")),
                };
                status == b"1" && stdout.is_empty() &&
                    stderr == format!("zcat: f.gz: {message}\n").as_bytes()
            }
        };
        if !matches { return Err(format!("{case} with quantum {quantum}")); }
    }
    Ok(())
}

#[test]
fn recorded_zcat_members() -> Test {
    let b = budget()?;
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../test/cases/l16a1-s1");
    let mut count = 0;
    for entry in std::fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        if let Some(stem) = path.to_str().and_then(|s| s.strip_suffix(".case.json")) {
            replay(stem, &b)?;
            count += 1;
        }
    }
    if count != 10 || b.used() != 0 { return Err(format!("{count} cases, {} retained", b.used())); }
    Ok(())
}

const HEADER: [u8; 10] = [31, 139, 8, 0, 0, 0, 0, 0, 0, 3];

fn stored(data: &[u8]) -> Vec<u8> {
    let mut input = HEADER.to_vec();
    let n = data.len() as u16;
    input.push(1);
    input.extend(n.to_le_bytes());
    input.extend((!n).to_le_bytes());
    input.extend(data);
    input.extend(crc32(0, data).to_le_bytes());
    input.extend((n as u32).to_le_bytes());
    input
}

#[test]
fn crc_and_optional_fields_across_yields() -> Test {
    let b = budget()?;
    if crc32(crc32(0, b"123"), b"456789") != 0xcbf4_3926 { return Err("crc32".into()); }
    let mut gzip = HEADER.to_vec();
    gzip[3] = 31;
    gzip.extend(512u16.to_le_bytes());
    gzip.extend([0xff; 512]);
    gzip.extend([b'a'; 257]);
    gzip.extend([0, b'b', 0]);
    gzip.extend((crc32(0, &gzip) as u16).to_le_bytes());
    let bytes = [0xab; 514];
    gzip.extend(&stored(&bytes)[10..]);
    let data = run(&gzip, &b, 514, 1).map_err(|e| format!("{e:?}"))?;
    if data.as_slice() != bytes { return Err("optional fields".into()); }
    gzip[20] ^= 1;
    if run(&gzip, &b, 514, 1).err() != Some(Error::Header) { return Err("header crc".into()); }
    Ok(())
}

#[test]
fn bounded_output_and_release() -> Test {
    let b = budget()?;
    let input = [stored(b"ABC"), stored(b"DE")].concat();
    let mut decoder = Decoder::new(&b, 5);
    if decoder.poll(&input, &mut 0) != Ok(false) || decoder.into_output().is_some() {
        return Err("zero fuel".into());
    }
    if run(&input, &b, 4, 1).err() != Some(Error::OutputLimit) {
        return Err("aggregate limit".into());
    }
    if run(&input, &b, 5, 1).map_err(|e| format!("{e:?}"))?.as_slice() != b"ABCDE" {
        return Err("aggregate exact".into());
    }
    let mut cancelled = Decoder::new(&b, 5);
    if cancelled.poll(&input, &mut 4) != Ok(false) || b.used() == 0 {
        return Err("expected suspended member".into());
    }
    drop(cancelled);
    if b.used() != 0 { return Err("cancel retained data".into()); }
    b.set_cap(0);
    if run(&input, &b, 5, 1).err() != Some(Error::Memory(MemError::Limit(LimitId(40)))) {
        return Err("allocation failure".into());
    }
    Ok(())
}

#[test]
fn padding_does_not_hide_a_suffix() -> Test {
    let b = budget()?;
    for suffix in [&b"\0XYZ"[..], b"\0X", b"\0A", b"\0\x1f", b"\0\0X"] {
        let mut input = stored(b"ABC");
        input.extend(suffix);
        if run(&input, &b, 5, 1).err() != Some(Error::Format) {
            return Err(format!("accepted or misclassified {suffix:?}"));
        }
    }
    for n in [1, 2, 3, 513] {
        let mut input = stored(b"ABC");
        input.resize(input.len() + n, 0);
        let out = run(&input, &b, 5, 1).map_err(|e| format!("{e:?}"))?;
        if out.as_slice() != b"ABC" { return Err("trailing padding".into()); }

        // L16a-1 §5.1 requires concatenation even when zcat ignores the padded member.
        input.extend(stored(b"DE"));
        let out = run(&input, &b, 5, 1).map_err(|e| format!("{e:?}"))?;
        if out.as_slice() != b"ABCDE" { return Err("padded member".into()); }
        let crc = input.len() - 8;
        input[crc] ^= 1;
        if run(&input, &b, 5, 1).err() != Some(Error::Checksum) {
            return Err("unchecked padded member".into());
        }
    }
    Ok(())
}

#[test]
fn long_padding_yields_before_rejecting_garbage() -> Test {
    let b = budget()?;
    let mut input = stored(b"ABC");
    let start = input.len();
    input.extend([0; 513]);
    input.push(b'X');
    let mut decoder = Decoder::new(&b, 3);
    // The trailer starts the scan. One more unit still leaves a zero before the garbage.
    if decoder.poll(&input, &mut 5) != Ok(false) || decoder.bits.pos != start + 256 ||
        decoder.poll(&input, &mut 1) != Ok(false) || decoder.bits.pos != start + 512 {
        return Err("incorrect padding work per unit".into());
    }
    if decoder.poll(&input, &mut 2) != Err(Error::Format) || decoder.into_output().is_some() {
        return Err("released invalid stream".into());
    }
    if b.used() != 0 { return Err("retained output".into()); }
    Ok(())
}

#[test]
fn malformed_and_cross_member_backrefs() -> Test {
    let b = budget()?;
    for (body, want) in [
        (&[7][..], Error::Block),
        (&[1, 0, 0, 0, 0], Error::Block),
        (&[5, 0, 0, 0, 0], Error::Tree),
        (&[5, 255, 255], Error::Tree),
        (&[3, 2, 0], Error::Distance), // fixed length 3, distance 1 before any literal
    ] {
        let input = [&stored(b"ABC")[..], &HEADER, body].concat();
        let got = run(&input, &b, 64, 1).err();
        if got != Some(want) { return Err(format!("got {got:?}, expected {want:?}")); }
    }
    let mut tree = Tree::empty();
    for lens in [&[1, 1, 1][..], &[2, 2], &[16]] {
        if tree.build(lens, false) != Err(Error::Tree) { return Err("invalid lengths".into()); }
    }
    Ok(())
}

#[test]
fn every_truncation_and_small_mutations_terminate() -> Test {
    let b = budget()?;
    let input = stored(b"small");
    for n in 0..input.len() {
        if run(&input[..n], &b, 64, 1).is_ok() { return Err(format!("prefix {n}")); }
    }
    for i in 0..input.len() * 8 {
        let mut damaged = input.clone();
        damaged[i / 8] ^= 1 << (i % 8);
        let _ = run(&damaged, &b, 128, 1);
    }
    if b.used() != 0 { return Err("retained memory".into()); }
    Ok(())
}

#[test]
fn full_window_across_blocks_on_small_stack() -> Test {
    std::thread::Builder::new().stack_size(64 * 1024).spawn(|| {
        let b = budget()?;
        let mut plain = vec![0; 32768];
        plain[..3].copy_from_slice(b"xyz");
        let mut input = stored(&plain);
        input.truncate(input.len() - 8);
        input[10] = 0; // Clear BFINAL, then add a final fixed-code block.
        // Literal/length 257, distance 29 plus 13 one bits (distance 32768), EOB.
        input.extend([0x03, 0xde, 0xff, 0x0f, 0]);
        plain.extend(b"xyz");
        input.extend(crc32(0, &plain).to_le_bytes());
        input.extend((plain.len() as u32).to_le_bytes());
        let out = run(&input, &b, 32771, 1).map_err(|e| format!("{e:?}"))?;
        if out.as_slice() != plain { return Err(String::from("wrong full-window copy")); }
        if run(&input, &b, 32770, 1).err() != Some(Error::OutputLimit) {
            return Err(String::from("backref crossed cap"));
        }
        Ok(())
    }).map_err(|e| e.to_string())?.join().map_err(|_| "small stack")?
}

#[test]
fn overlap_and_truncation_in_dynamic_blocks() -> Test {
    // Independent stream from node:zlib gzipSync("abacab".repeat(6000)).
    let b = budget()?;
    let packed = b"H4sIAAAAAAAAA+3EMQEAAAjAoKzT/h2s4QEHTdtk27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt27Zt+8EHe6l8eKCMAAA=";
    let limits = Base64Limits {
        max_string_length: 256, max_output_size: 256, max_array_elements: 256,
    };
    let compressed = decode(packed, Base64DecodeMode::Strict, limits, &b, &mut |_| Ok(()))
        .map_err(|e| format!("{e:?}"))?;
    let input = compressed.as_slice();
    for n in 0..input.len() {
        if run(&input[..n], &b, 36000, 1).is_ok() { return Err(format!("prefix {n}")); }
    }
    let plain = run(input, &b, 36000, 1).map_err(|e| format!("{e:?}"))?;
    if plain.as_slice() != b"abacab".repeat(6000) { return Err("overlapping match".into()); }
    Ok(())
}
