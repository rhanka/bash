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
