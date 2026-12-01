//! JSON, value and transaction request fuzzing.
//!
//! Starts from a small original corpus and applies deterministic mutations to
//! it. Every parse is wrapped in `catch_unwind`; a valid parse is re-serialized
//! and checked for round-trip stability, then run through the value and
//! transaction request parsers.

#![forbid(unsafe_code)]

use crate::rng::Rng;
use crate::{hex_preview, FuzzStats};
use std::path::PathBuf;

const SEEDS: &[&[u8]] = &[
    br#"{"ops":[]}"#,
    br#"{"ops":[{"op":"set_value","node":"A1","value":42}]}"#,
    br#"{"name":"q","kind":"sum","inputs":["A1","B2"]}"#,
    br#"{"scenario":"metrics"}"#,
    br#"[true,false,null,1,-2,1.5e3,"text"]"#,
    br#"{"$blob":"00ff10"}"#,
    br#""\u00e9\uD83D\uDE00""#,
    br#"{"a":{"b":[1,2,3,{"c":null}]}}"#,
    b"123456789012345678901234567890",
    b"",
];

fn corpus() -> Vec<Vec<u8>> {
    let mut seeds: Vec<Vec<u8>> = SEEDS.iter().map(|seed| seed.to_vec()).collect();
    let dir = PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/corpus"));
    if let Ok(reader) = std::fs::read_dir(dir) {
        for entry in reader.flatten() {
            if entry
                .path()
                .extension()
                .map(|ext| ext == "json")
                .unwrap_or(false)
            {
                if let Ok(bytes) = std::fs::read(entry.path()) {
                    if bytes.len() <= 65536 {
                        seeds.push(bytes);
                    }
                }
            }
        }
    }
    seeds
}

fn mutate(rng: &mut Rng, seeds: &[Vec<u8>]) -> Vec<u8> {
    let mut bytes = if rng.percent(20) {
        {
            let len = rng.below(2048);
            rng.bytes(len)
        }
    } else {
        seeds[rng.below(seeds.len())].clone()
    };
    let operations = 1 + rng.below(4);
    for _ in 0..operations {
        if bytes.is_empty() {
            bytes.push((rng.next_u64() & 0x7f) as u8);
            continue;
        }
        match rng.below(6) {
            0 => {
                let index = rng.below(bytes.len());
                bytes[index] ^= 1 << rng.below(8);
            }
            1 => {
                let index = rng.below(bytes.len());
                bytes.truncate(index);
            }
            2 => {
                let index = rng.below(bytes.len() + 1);
                let byte = (rng.next_u64() & 0xff) as u8;
                bytes.insert(index, byte);
            }
            3 => {
                let start = rng.below(bytes.len());
                let end = start + rng.below(bytes.len() - start + 1);
                let slice = bytes[start..end].to_vec();
                let at = rng.below(bytes.len() + 1);
                bytes.splice(at..at, slice);
            }
            4 => {
                // Splice a corpus fragment.
                let other = &seeds[rng.below(seeds.len())];
                if !other.is_empty() {
                    let start = rng.below(other.len());
                    let end = start + rng.below(other.len() - start + 1);
                    let at = rng.below(bytes.len() + 1);
                    bytes.splice(at..at, other[start..end].iter().copied());
                }
            }
            _ => {
                if bytes.len() < 8192 {
                    let depth = rng.below(80);
                    bytes = vec![b'['; depth];
                    bytes.push(b'1');
                    bytes.extend(std::iter::repeat(b']').take(depth));
                }
            }
        }
        if bytes.len() > 16384 {
            bytes.truncate(16384);
        }
    }
    bytes
}

/// Run the JSON target.
pub fn run(iterations: u64, seed: u64) -> FuzzStats {
    let seeds = corpus();
    let mut rng = Rng::new(seed ^ 0x4a53_4f4e_5f5f_5f31);
    let mut stats = FuzzStats::default();
    for case in 0..iterations {
        let case_seed = seed.wrapping_add(case);
        let bytes = mutate(&mut rng, &seeds);
        stats.cases += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let parsed = weave_studio::json::parse(&bytes);
            match parsed {
                Err(_) => Ok(false),
                Ok(value) => {
                    // Serialization must always be valid JSON.
                    let encoded = value.to_string();
                    let reparsed = weave_studio::json::parse(encoded.as_bytes());
                    if reparsed.is_err() {
                        return Err(format!(
                            "serialized JSON did not reparse: {}",
                            hex_preview(encoded.as_bytes(), 120)
                        ));
                    }
                    if reparsed.ok().as_ref() != Some(&value) {
                        return Err(format!("JSON round-trip mismatch at case {case_seed}"));
                    }
                    let _ = weave_studio::api::value_from_json(&value);
                    let _ = weave_studio::api::parse_transaction(&value);
                    let _ = weave_studio::api::parse_scenario(&value);
                    let _ = weave_studio::api::parse_query_id(&value);
                    Ok(true)
                }
            }
        }));
        match result {
            Ok(Ok(true)) => stats.accepted += 1,
            Ok(Ok(false)) => stats.rejected += 1,
            Ok(Err(message)) => {
                stats.panics += 1;
                eprintln!("json target failure seed={case_seed}: {message}");
                eprintln!("input: {}", hex_preview(&bytes, 240));
            }
            Err(_) => {
                stats.panics += 1;
                eprintln!("json target panicked at seed={case_seed}");
                eprintln!("input: {}", hex_preview(&bytes, 240));
            }
        }
        stats.checks += 1;
    }
    stats
}
