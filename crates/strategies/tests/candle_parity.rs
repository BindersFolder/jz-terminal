use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use serde_json::Value;
use strategies::candles::{Candle, LOOK, PATTERNS, context, detect, round2};

#[test]
fn the_rust_scanner_matches_the_python_detector_on_every_bar() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let bars_path = dir.join("candle_bars.json");
    let out = Command::new("python3")
        .arg("-I")
        .arg(dir.join("candle_parity.py"))
        .arg(&bars_path)
        .output()
        .expect("python3 must be installed for the parity test");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let py: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    let f = |v: &Value| -> Option<f64> { v.as_str().map(|s| s.parse::<f64>().unwrap()) };
    let bars: Vec<Candle> = py
        .iter()
        .map(|p| {
            let b: Vec<f64> = p["bar"]
                .as_array()
                .unwrap()
                .iter()
                .map(|x| f(x).unwrap())
                .collect();
            Candle {
                open: b[0],
                high: b[1],
                low: b[2],
                close: b[3],
                volume: b[4],
            }
        })
        .collect();
    let mut seen: BTreeMap<String, usize> = BTreeMap::new();
    for (i, p) in py.iter().enumerate() {
        let rust: Vec<Value> = detect(&bars, i)
            .into_iter()
            .map(|(a, b)| serde_json::json!([a, b]))
            .collect();
        assert_eq!(
            Value::Array(rust.clone()),
            p["hits"],
            "bar {i}: hits differ"
        );
        for h in &rust {
            *seen.entry(h[0].as_str().unwrap().to_string()).or_default() += 1;
        }
        let c = context(&bars, i, LOOK);
        assert_eq!(c.zone, p["zone"], "bar {i}: zone");
        assert_eq!(
            Some(c.range_pos),
            f(&p["pos_raw"]),
            "bar {i}: range position"
        );
        assert_eq!(
            Some(round2(c.range_pos)),
            f(&p["range_pos"]),
            "bar {i}: rounded position"
        );
        match (c.rel_volume, f(&p["rel_raw"])) {
            (None, None) => assert!(p["rel_volume"].is_null()),
            (Some(r), Some(q)) => {
                assert_eq!(r, q, "bar {i}: relative volume");
                assert_eq!(
                    Some(round2(r)),
                    f(&p["rel_volume"]),
                    "bar {i}: rounded relative volume"
                );
            }
            (a, b) => panic!("bar {i}: relative volume {a:?} vs {b:?}"),
        }
    }
    for (name, _) in PATTERNS {
        assert!(
            seen.get(*name).copied().unwrap_or(0) > 0,
            "no {name} in the parity bars: {seen:?}"
        );
    }
}
