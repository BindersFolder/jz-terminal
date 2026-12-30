//! A folder of pack files, and the stretch of bars a chart asks for.

use crate::bars::{resample, Bar, Size};
use crate::pack::{Info, Pack, Session, GAP};
use std::io::{Error, ErrorKind, Result};
use std::path::Path;

/// One market, with its 1-minute pack and, for some, a 1-second pack.
#[derive(Debug)]
pub struct Market {
    pub info: Info,
    pub minutes: Pack,
    pub seconds: Option<Pack>,
}

impl Market {
    fn pack(&self, size: Size) -> Result<&Pack> {
        if size.base() == 60 {
            return Ok(&self.minutes);
        }
        self.seconds.as_ref().ok_or_else(|| {
            Error::new(
                ErrorKind::NotFound,
                format!("{} has no bars under 1 minute", self.info.market),
            )
        })
    }

    /// The sessions that have bars of this size.
    pub fn sessions(&self, size: Size) -> Result<&[Session]> {
        Ok(&self.pack(size)?.sessions)
    }

    /// Up to `back` bars that start before `at`, then up to `ahead` from there on.
    pub fn around(&self, size: Size, at: i64, back: usize, ahead: usize) -> Result<Window> {
        let pack = self.pack(size)?;
        // The last session that opened by `at` (the first one if `at` is earlier than all).
        let here = pack
            .sessions
            .partition_point(|s| s.open <= at)
            .saturating_sub(1);
        let open = pack.sessions[here].open;
        if at >= open.saturating_add(GAP) || at < open.saturating_sub(GAP) {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("{} has no bars of this size at that time", self.info.market),
            ));
        }
        // The 1-second packs hold separate months: never join bars across a gap.
        let joined = |i: usize| pack.sessions[i].open - pack.sessions[i - 1].open < GAP;
        let floor = (1..=here).rev().find(|i| !joined(*i)).unwrap_or(0);
        let ceiling = (here + 1..pack.sessions.len())
            .find(|i| !joined(*i))
            .unwrap_or(pack.sessions.len());
        let mut first = here;
        let mut bars = join(pack, first, here + 1, size)?;
        let before = |bars: &[Bar]| bars.partition_point(|b| b.time < at);
        // Grow backwards a few sessions at a time. A longer bar can start in an earlier session,
        // so each step rebuilds from the new start; the first bar may then be cut short and goes.
        let per = i64::from(crate::SESSION_SECONDS)
            / size.seconds().min(i64::from(crate::SESSION_SECONDS));
        while before(&bars) <= back && first > floor {
            let missing = (back - before(&bars)) as i64;
            let step = (missing / per.max(1) + 1)
                .max(size.seconds() / 86_400 * missing.max(1))
                .clamp(1, 400) as usize;
            first = first.saturating_sub(step).max(floor);
            bars = join(pack, first, here + 1, size)?;
        }
        let mut next = here + 1;
        while bars.len() - before(&bars) <= ahead && next < ceiling {
            resample(&mut bars, &pack.sessions[next], &pack.read(next)?, size);
            next += 1;
        }
        let split = before(&bars);
        let from = split.saturating_sub(back).max(usize::from(
            first > floor && !matches!(size, Size::Seconds(_)),
        ));
        let to = (split + ahead).min(bars.len());
        let more = to < bars.len() || next < ceiling;
        // A bar whose sessions were not all read is unfinished; reading one past `ahead` avoids that.
        Ok(Window {
            bars: bars[from.min(to)..to].to_vec(),
            more,
        })
    }

    /// The recorded bars of the pack with this base that start in `from..to`. None when no session
    /// there was recorded that finely.
    pub fn between(&self, base: u32, from: i64, to: i64) -> Result<Option<Vec<Bar>>> {
        let Ok(pack) = self.pack(Size::Seconds(base)) else {
            return Ok(None);
        };
        let mut out = None;
        for (i, s) in pack.sessions.iter().enumerate() {
            if s.open < to && s.open + i64::from(crate::SESSION_SECONDS) > from {
                let bars = pack.read(i)?;
                out.get_or_insert_with(Vec::new)
                    .extend(bars.into_iter().filter(|b| (from..to).contains(&b.time)));
            }
        }
        Ok(out)
    }

    /// Up to `limit` bars that start after `after`.
    pub fn next(&self, size: Size, after: i64, limit: usize) -> Result<Window> {
        self.around(size, after.saturating_add(1), 0, limit)
    }
}

/// A run of bars. `more` is false once the recorded history ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Window {
    pub bars: Vec<Bar>,
    pub more: bool,
}

fn join(pack: &Pack, from: usize, to: usize, size: Size) -> Result<Vec<Bar>> {
    let mut out = Vec::new();
    for i in from..to {
        resample(&mut out, &pack.sessions[i], &pack.read(i)?, size);
    }
    Ok(out)
}

/// Every market found in a folder.
#[derive(Debug, Default)]
pub struct Library {
    pub markets: Vec<Market>,
    /// Files that were refused, with the reason.
    pub refused: Vec<String>,
}

impl Library {
    /// Opens `<MARKET>-1m.jzh` and `<MARKET>-1s.jzh` files. A missing folder is an empty library;
    /// a file that can't be trusted is left out and named in `refused`.
    pub fn open(dir: &Path) -> Library {
        let mut lib = Library::default();
        let Ok(entries) = std::fs::read_dir(dir) else {
            return lib;
        };
        let mut minutes = Vec::new();
        let mut seconds = Vec::new();
        for path in entries.flatten().map(|e| e.path()) {
            let name = path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_string();
            if !name.ends_with(".jzh") || name.starts_with('.') {
                continue;
            }
            match Pack::open(&path) {
                Ok(p)
                    if name
                        != format!(
                            "{}-{}.jzh",
                            p.info.market,
                            if p.info.base == 60 { "1m" } else { "1s" }
                        ) =>
                {
                    lib.refused
                        .push(format!("{name}: the name doesn't match what's inside"));
                }
                Ok(p) if p.info.base == 60 => minutes.push(p),
                Ok(p) => seconds.push(p),
                Err(e) => lib.refused.push(format!("{name}: {e}")),
            }
        }
        // The two everyday markets first, then the rest by name.
        minutes.sort_by_key(|p| {
            let rank = ["NQ", "ES", "GC", "CL", "ZN", "6E"]
                .iter()
                .position(|m| *m == p.info.market)
                .unwrap_or(99);
            (rank, p.info.market.clone())
        });
        for m in minutes {
            let at = seconds.iter().position(|s| s.info.market == m.info.market);
            lib.markets.push(Market {
                info: m.info.clone(),
                seconds: at.map(|i| seconds.swap_remove(i)),
                minutes: m,
            });
        }
        lib
    }

    pub fn market(&self, id: &str) -> Option<&Market> {
        self.markets
            .iter()
            .find(|m| m.info.market.eq_ignore_ascii_case(id))
    }
}
