//! Prints every bar of one market at one size, for checking a pack against another source.
//!
//!     jzhistory-dump <folder> <MARKET> <seconds | 1D>

use jzhistory::{Library, Size};
use std::io::Write;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [folder, market, size] = &args[..] else {
        eprintln!("usage: jzhistory-dump <folder> <MARKET> <seconds | 1D>");
        std::process::exit(2);
    };
    let lib = Library::open(folder.as_ref());
    for r in &lib.refused {
        eprintln!("refused: {r}");
    }
    let size = size.parse().map_or(Size::Days(1), Size::Seconds);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let Some(m) = lib.market(market) else { return };
    let mut after = i64::MIN / 2;
    // One stretch of days at a time: the 1-second packs hold separate months.
    while let Some(s) = m
        .sessions(size)
        .ok()
        .and_then(|all| all.iter().find(|s| s.open > after))
    {
        after = s.open - 1;
        while let Ok(w) = m.next(size, after, 20_000) {
            for b in &w.bars {
                let _ = writeln!(
                    out,
                    "{},{},{},{},{},{}",
                    b.time, b.open, b.high, b.low, b.close, b.volume
                );
            }
            let Some(last) = w.bars.last() else { break };
            after = last.time;
        }
        after = after.max(s.open);
    }
}
