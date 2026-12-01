//! Canonical value codec fuzzing.

#![forbid(unsafe_code)]

use crate::rng::Rng;
use crate::{hex_preview, FuzzStats};
use weave_core::codec::{decode_value, encode_value};
use weave_core::Value;

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(7) {
        0 => Value::Int(rng.next_u64() as i64),
        1 => Value::Float(f64::from_bits(rng.next_u64())),
        2 => Value::Bool(rng.percent(50)),
        3 => {
            let len = rng.below(64);
            let chars: String = (0..len)
                .map(|_| {
                    let code = rng.below(0x11000) as u32;
                    char::from_u32(code).unwrap_or('x')
                })
                .collect();
            Value::Str(chars)
        }
        4 => {
            let len = rng.below(128);
            Value::Blob(rng.bytes(len))
        }
        5 if depth < 40 => {
            let count = rng.below(6);
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(random_value(rng, depth + 1));
            }
            Value::List(items)
        }
        _ => Value::Int(-1),
    }
}

/// Run the codec target.
pub fn run(iterations: u64, seed: u64) -> FuzzStats {
    let mut rng = Rng::new(seed ^ 0x434f_4445_435f_5f31);
    let mut stats = FuzzStats::default();
    for case in 0..iterations {
        let case_seed = seed.wrapping_add(case);
        let random = {
            let len = rng.below(768);
            rng.bytes(len)
        };
        stats.cases += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            if let Ok(value) = decode_value(&random) {
                value.validate().map_err(|error| error.to_string())?;
                let encoded = encode_value(&value).map_err(|error| error.to_string())?;
                if encoded != random {
                    return Err(format!(
                        "accepted non-canonical encoding: {}",
                        hex_preview(&random, 120)
                    ));
                }
                stats.accepted += 1;
            } else {
                stats.rejected += 1;
            }
            let authored = random_value(&mut rng, 0);
            match encode_value(&authored) {
                Ok(encoded) => {
                    let decoded = decode_value(&encoded).map_err(|error| error.to_string())?;
                    if decoded != authored {
                        return Err("authored value did not round-trip".into());
                    }
                    let again = encode_value(&decoded).map_err(|error| error.to_string())?;
                    if again != encoded {
                        return Err("re-encoding changed canonical bytes".into());
                    }
                    stats.accepted += 1;
                }
                Err(_) => stats.rejected += 1,
            }
            Ok::<(), String>(())
        }));
        match result {
            Ok(Ok(())) => {}
            Ok(Err(message)) => {
                stats.panics += 1;
                eprintln!("codec failure seed={case_seed}: {message}");
                eprintln!("input: {}", hex_preview(&random, 240));
            }
            Err(_) => {
                stats.panics += 1;
                eprintln!("codec panicked at seed={case_seed}");
                eprintln!("input: {}", hex_preview(&random, 240));
            }
        }
        stats.checks += 1;
    }
    stats
}
