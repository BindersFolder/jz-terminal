//! Reads the exporter's bars from standard input and writes one pack file.
//!
//!     jzhistory-pack <output folder> < bars
//!
//! Input: one line `market|name|tick|decimals|point_value|base`, then 72-byte rows
//! (u32 session date, u32 padding, i64 session open, i64 bar time, 4 x f64 prices, u64 volume,
//! 8 bytes of contract name). The new file is read back and compared before it takes its name.

use jzhistory::{write_pack, Info, Pack, SourceBar};
use std::io::{BufRead, Read};
use std::path::Path;

fn run() -> Result<String, String> {
    let dir = std::env::args()
        .nth(1)
        .ok_or("usage: jzhistory-pack <output folder>")?;
    let mut input = std::io::stdin().lock();
    let mut head = String::new();
    input.read_line(&mut head).map_err(|e| e.to_string())?;
    let f: Vec<&str> = head.trim_end().split('|').collect();
    let [market, name, tick, decimals, point_value, base] = f[..] else {
        return Err("odd first line".into());
    };
    let num = |s: &str| s.parse::<f64>().map_err(|_| format!("odd number: {s}"));
    let info = Info {
        market: market.into(),
        name: name.into(),
        tick: num(tick)?,
        decimals: num(decimals)? as usize,
        point_value: num(point_value)?,
        base: num(base)? as u32,
    };
    let mut raw = Vec::new();
    input.read_to_end(&mut raw).map_err(|e| e.to_string())?;
    if raw.len() % 72 != 0 {
        return Err("the bars were cut off".into());
    }
    let bars: Vec<SourceBar> = raw
        .as_chunks::<72>()
        .0
        .iter()
        .map(|r| {
            let eight = |i: usize| -> [u8; 8] { r[i..i + 8].try_into().unwrap_or_default() };
            let price = |i: usize| f64::from_le_bytes(eight(i));
            SourceBar {
                date: u32::from_le_bytes([r[0], r[1], r[2], r[3]]),
                open_utc: i64::from_le_bytes(eight(8)),
                time: i64::from_le_bytes(eight(16)),
                ohlc: [price(24), price(32), price(40), price(48)],
                volume: u64::from_le_bytes(eight(56)),
                contract: String::from_utf8_lossy(&eight(64))
                    .trim_end_matches('\0')
                    .to_string(),
            }
        })
        .collect();
    let bytes = write_pack(&info, &bars).map_err(|e| e.to_string())?;
    let label = if info.base == 60 { "1m" } else { "1s" };
    let path = Path::new(&dir).join(format!("{market}-{label}.jzh"));
    let part = path.with_extension("part");
    std::fs::write(&part, &bytes).map_err(|e| e.to_string())?;

    let pack = Pack::open(&part).map_err(|e| e.to_string())?;
    let mut at = 0;
    for i in 0..pack.sessions.len() {
        for b in pack.read(i).map_err(|e| e.to_string())? {
            let s = &bars[at];
            let same = b.time == s.time
                && [b.open, b.high, b.low, b.close]
                    .iter()
                    .zip(s.ohlc)
                    .all(|(a, z)| (a - z).abs() < info.tick * 1e-6)
                && b.volume == s.volume as f64;
            if !same {
                return Err(format!("bar {at} reads back differently"));
            }
            at += 1;
        }
    }
    if at != bars.len() || pack.info != info {
        return Err("the file reads back differently".into());
    }
    std::fs::rename(&part, &path).map_err(|e| e.to_string())?;
    Ok(format!(
        "{}: {} sessions, {at} bars, {:.1} MB, reads back the same",
        path.display(),
        pack.sessions.len(),
        bytes.len() as f64 / 1e6
    ))
}

fn main() {
    match run() {
        Ok(msg) => println!("{msg}"),
        Err(e) => {
            eprintln!("jzhistory-pack: {e}");
            std::process::exit(1);
        }
    }
}
