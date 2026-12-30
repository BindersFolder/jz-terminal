//! The pack file: writing it, and reading single sessions back.
//!
//! ```text
//! "JZHIST1\n"
//! u32 header length, then `key=value` lines
//! u32 session count, then 64 bytes per session
//! the bars, session by session, as variable-length numbers in price ticks
//! ```

use crate::{allowed, bars::Bar, date_text, days_from_date, SESSION_SECONDS};
use std::fs::File;
use std::io::{Error, ErrorKind, Read, Result, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const MAGIC: &[u8; 8] = b"JZHIST1\n";
const ROW: usize = 64;
const MAX_SESSIONS: u32 = 5_000;
/// The longest a bar can be when stored: six numbers of at most 10 bytes.
const MAX_BAR_BYTES: u64 = 60;

/// What a pack holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Info {
    /// `NQ`
    pub market: String,
    /// `Nasdaq 100 futures`
    pub name: String,
    pub tick: f64,
    pub decimals: usize,
    /// Dollars per 1.00 of price, one contract.
    pub point_value: f64,
    /// 60 or 1.
    pub base: u32,
}

/// One trading session.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// The New York day it ends, `yyyymmdd`.
    pub date: u32,
    /// 18:00 New York the evening before, in UTC seconds.
    pub open: i64,
    pub bars: u32,
    /// The contract at the end of the session.
    pub contract: String,
    /// The earlier contract and when it was swapped, for a session with a roll in it.
    pub roll: Option<(String, i64)>,
    offset: u64,
    len: u32,
    sum: u64,
}

/// A bar as the exporter hands it over.
#[derive(Debug, Clone, PartialEq)]
pub struct SourceBar {
    pub date: u32,
    pub open_utc: i64,
    pub time: i64,
    pub ohlc: [f64; 4],
    pub volume: u64,
    pub contract: String,
}

/// Two sessions further apart than this belong to separate stretches of history.
pub(crate) const GAP: i64 = 7 * 86_400;

fn bad(msg: impl Into<String>) -> Error {
    Error::new(ErrorKind::InvalidData, msg.into())
}

fn put(out: &mut Vec<u8>, mut n: u64) {
    while n >= 0x80 {
        out.push(n as u8 | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn put_signed(out: &mut Vec<u8>, n: i64) {
    put(out, ((n << 1) ^ (n >> 63)) as u64);
}

struct Cursor<'a>(&'a [u8]);

impl Cursor<'_> {
    fn next(&mut self) -> Result<u64> {
        let mut n = 0u64;
        for shift in (0..64).step_by(7) {
            let (&b, rest) = self
                .0
                .split_first()
                .ok_or_else(|| bad("a session ends too early"))?;
            self.0 = rest;
            n |= u64::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Ok(n);
            }
        }
        Err(bad("a number is too long"))
    }
    fn signed(&mut self) -> Result<i64> {
        let n = self.next()?;
        Ok((n >> 1) as i64 ^ -((n & 1) as i64))
    }
}

fn checksum(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn name12(s: &str) -> Result<[u8; 12]> {
    let mut out = [0; 12];
    if s.len() > 12 || !s.is_ascii() {
        return Err(bad(format!("contract name too long: {s}")));
    }
    out[..s.len()].copy_from_slice(s.as_bytes());
    Ok(out)
}

fn text12(b: &[u8]) -> Result<String> {
    let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
    let s = std::str::from_utf8(&b[..end]).map_err(|_| bad("odd contract name"))?;
    if !s.bytes().all(|c| c.is_ascii_alphanumeric()) {
        return Err(bad("odd contract name"));
    }
    Ok(s.to_string())
}

/// The session opens 18:00 New York on the day before its date: 22:00 or 23:00 UTC.
fn open_fits(date: u32, open: i64) -> bool {
    let day_before = (days_from_date(date) - 1) * 86_400;
    open == day_before + 22 * 3600 || open == day_before + 23 * 3600
}

/// Packs bars that are already in time order. Refuses sealed sessions, prices that are not whole
/// ticks, bars out of order and anything outside its session.
pub fn write_pack(info: &Info, bars: &[SourceBar]) -> Result<Vec<u8>> {
    if info.tick.is_nan() || info.tick <= 0.0 || !matches!(info.base, 1 | 60) || bars.is_empty() {
        return Err(bad("nothing to pack"));
    }
    let ticks = |p: f64| -> Result<i64> {
        let n = (p / info.tick).round();
        if !p.is_finite() || (n * info.tick - p).abs() > info.tick * 1e-6 {
            return Err(bad(format!(
                "{} price {p} is not a whole number of ticks",
                info.market
            )));
        }
        Ok(n as i64)
    };
    let mut rows: Vec<u8> = Vec::new();
    let mut blob: Vec<u8> = Vec::new();
    let mut count = 0u32;
    let mut last_date = 0;
    let mut i = 0;
    while i < bars.len() {
        let first = &bars[i];
        let n = bars[i..]
            .iter()
            .take_while(|b| b.date == first.date)
            .count();
        let day = &bars[i..i + n];
        i += n;
        if !allowed(first.date) {
            return Err(bad(format!(
                "session {} is sealed and can't be packed",
                date_text(first.date)
            )));
        }
        if first.date <= last_date || !open_fits(first.date, first.open_utc) {
            return Err(bad(format!(
                "session {} is out of order or opens at an odd time",
                date_text(first.date)
            )));
        }
        last_date = first.date;
        let start = blob.len();
        let mut prev_dt: i64 = -1;
        let mut prev_close = 0i64;
        let mut roll: Option<(String, i64)> = None;
        let mut contract = first.contract.clone();
        for b in day {
            let dt = b.time - first.open_utc;
            if b.open_utc != first.open_utc
                || dt <= prev_dt
                || dt >= i64::from(SESSION_SECONDS)
                || dt % i64::from(info.base) != 0
            {
                return Err(bad(format!(
                    "a bar in {} is out of place",
                    date_text(first.date)
                )));
            }
            if b.contract != contract {
                if roll.is_some() {
                    return Err(bad(format!(
                        "two contract changes in {}",
                        date_text(first.date)
                    )));
                }
                roll = Some((std::mem::replace(&mut contract, b.contract.clone()), dt));
            }
            let [o, h, l, c] = [
                ticks(b.ohlc[0])?,
                ticks(b.ohlc[1])?,
                ticks(b.ohlc[2])?,
                ticks(b.ohlc[3])?,
            ];
            if h < o.max(c) || l > o.min(c) {
                return Err(bad(format!(
                    "a bar in {} has a high or low that can't be right",
                    date_text(first.date)
                )));
            }
            put(&mut blob, (dt - prev_dt - 1) as u64);
            put_signed(&mut blob, o - prev_close);
            put_signed(&mut blob, c - o);
            put(&mut blob, (h - o.max(c)) as u64);
            put(&mut blob, (o.min(c) - l) as u64);
            put(&mut blob, b.volume);
            (prev_dt, prev_close) = (dt, c);
        }
        let (before, roll_dt) = roll.unwrap_or_default();
        rows.extend(first.date.to_le_bytes());
        rows.extend(first.open_utc.to_le_bytes());
        rows.extend((start as u64).to_le_bytes());
        rows.extend(((blob.len() - start) as u32).to_le_bytes());
        rows.extend((n as u32).to_le_bytes());
        rows.extend(name12(&contract)?);
        rows.extend(name12(&before)?);
        rows.extend((roll_dt as u32).to_le_bytes());
        rows.extend(checksum(&blob[start..]).to_le_bytes());
        count += 1;
    }
    let head = format!(
        "market={}\nname={}\ntick={}\ndecimals={}\npoint_value={}\nbase={}\n",
        info.market, info.name, info.tick, info.decimals, info.point_value, info.base
    );
    let mut out = MAGIC.to_vec();
    out.extend((head.len() as u32).to_le_bytes());
    out.extend(head.as_bytes());
    out.extend(count.to_le_bytes());
    out.extend(rows);
    out.extend(blob);
    Ok(out)
}

/// An open pack file.
#[derive(Debug)]
pub struct Pack {
    pub info: Info,
    pub sessions: Vec<Session>,
    path: PathBuf,
    blob_at: u64,
    file: Mutex<File>,
}

impl Pack {
    pub fn open(path: &Path) -> Result<Pack> {
        let mut f = File::open(path)?;
        let size = f.metadata()?.len();
        let mut magic = [0; 8];
        f.read_exact(&mut magic)?;
        if &magic != MAGIC {
            return Err(bad("not a price history file"));
        }
        let mut four = [0; 4];
        f.read_exact(&mut four)?;
        let head_len = u32::from_le_bytes(four);
        if head_len > 4096 {
            return Err(bad("the header is too long"));
        }
        let mut head = vec![0; head_len as usize];
        f.read_exact(&mut head)?;
        let info = parse_info(std::str::from_utf8(&head).map_err(|_| bad("odd header"))?)?;
        f.read_exact(&mut four)?;
        let count = u32::from_le_bytes(four);
        if count == 0 || count > MAX_SESSIONS {
            return Err(bad("odd session count"));
        }
        let mut rows = vec![0; count as usize * ROW];
        f.read_exact(&mut rows)?;
        let blob_at = 16 + u64::from(head_len) + rows.len() as u64;
        let mut sessions: Vec<Session> = Vec::with_capacity(count as usize);
        for r in rows.as_chunks::<ROW>().0 {
            let mut s = parse_session(r)?;
            if !allowed(s.date) {
                return Err(bad(format!("holds sealed session {}", date_text(s.date))));
            }
            if !open_fits(s.date, s.open) || sessions.last().is_some_and(|p| p.date >= s.date) {
                return Err(bad(format!(
                    "session {} is out of order",
                    date_text(s.date)
                )));
            }
            let most = u64::from(SESSION_SECONDS / info.base);
            let end = s
                .offset
                .checked_add(u64::from(s.len))
                .and_then(|e| e.checked_add(blob_at));
            if s.bars == 0
                || u64::from(s.bars) > most
                || u64::from(s.len) > u64::from(s.bars) * MAX_BAR_BYTES
                || end.is_none_or(|e| e > size)
            {
                return Err(bad(format!(
                    "session {} doesn't fit the file",
                    date_text(s.date)
                )));
            }
            // A change of contract that came with the session's open.
            if let (None, Some(p)) = (&s.roll, sessions.last()) {
                if p.contract != s.contract && s.open - p.open < GAP {
                    s.roll = Some((p.contract.clone(), s.open));
                }
            }
            sessions.push(s);
        }
        Ok(Pack {
            info,
            sessions,
            path: path.to_path_buf(),
            blob_at,
            file: Mutex::new(f),
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The bars of session number `i`, at the base size.
    pub fn read(&self, i: usize) -> Result<Vec<Bar>> {
        let s = self.sessions.get(i).ok_or_else(|| bad("no such session"))?;
        let mut buf = vec![0; s.len as usize];
        {
            let mut f = self.file.lock().unwrap_or_else(|e| e.into_inner());
            f.seek(SeekFrom::Start(self.blob_at + s.offset))?;
            f.read_exact(&mut buf)?;
        }
        if checksum(&buf) != s.sum {
            return Err(bad(format!("session {} is damaged", date_text(s.date))));
        }
        let scale = 10f64.powi(self.info.decimals as i32);
        let price = |t: i64| (t as f64 * self.info.tick * scale).round() / scale;
        let mut cur = Cursor(&buf);
        let mut out = Vec::with_capacity(s.bars as usize);
        let (mut dt, mut close) = (-1i64, 0i64);
        for _ in 0..s.bars {
            let step = cur.next()?;
            dt = i64::try_from(step)
                .ok()
                .and_then(|n| dt.checked_add(n)?.checked_add(1))
                .unwrap_or(i64::MAX);
            if dt >= i64::from(SESSION_SECONDS) {
                return Err(bad(format!(
                    "session {} runs past its close",
                    date_text(s.date)
                )));
            }
            let wide = || bad("a price is out of range");
            let o = close.checked_add(cur.signed()?).ok_or_else(wide)?;
            let c = o.checked_add(cur.signed()?).ok_or_else(wide)?;
            let up = i64::try_from(cur.next()?).map_err(|_| wide())?;
            let down = i64::try_from(cur.next()?).map_err(|_| wide())?;
            let h = o.max(c).checked_add(up).ok_or_else(wide)?;
            let l = o.min(c).checked_sub(down).ok_or_else(wide)?;
            let volume = cur.next()? as f64;
            out.push(Bar {
                time: s.open + dt,
                open: price(o),
                high: price(h),
                low: price(l),
                close: price(c),
                volume,
            });
            close = c;
        }
        if !cur.0.is_empty() {
            return Err(bad(format!(
                "session {} has bytes left over",
                date_text(s.date)
            )));
        }
        Ok(out)
    }
}

fn parse_info(head: &str) -> Result<Info> {
    let get = |k: &str| {
        head.lines()
            .find_map(|l| {
                l.split_once('=')
                    .filter(|(key, _)| *key == k)
                    .map(|(_, v)| v.to_string())
            })
            .ok_or_else(|| bad(format!("the header has no {k}")))
    };
    let num = |k: &str| {
        get(k)?
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite() && *n > 0.0)
            .ok_or_else(|| bad(format!("odd {k}")))
    };
    let info = Info {
        market: get("market")?,
        name: get("name")?,
        tick: num("tick")?,
        decimals: get("decimals")?
            .parse()
            .ok()
            .filter(|d| *d <= 8)
            .ok_or_else(|| bad("odd decimals"))?,
        point_value: num("point_value")?,
        base: get("base")?
            .parse()
            .ok()
            .filter(|b| matches!(b, 1 | 60))
            .ok_or_else(|| bad("odd bar size"))?,
    };
    if info.market.is_empty()
        || info.market.len() > 8
        || !info
            .market
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Err(bad("odd market"));
    }
    Ok(info)
}

fn parse_session(r: &[u8; ROW]) -> Result<Session> {
    let u32_at = |i: usize| u32::from_le_bytes([r[i], r[i + 1], r[i + 2], r[i + 3]]);
    let u64_at = |i: usize| u64::from(u32_at(i)) | u64::from(u32_at(i + 4)) << 32;
    let open = u64_at(4) as i64;
    let before = text12(&r[40..52])?;
    Ok(Session {
        date: u32_at(0),
        open,
        offset: u64_at(12),
        len: u32_at(20),
        bars: u32_at(24),
        contract: text12(&r[28..40])?,
        roll: (!before.is_empty()).then(|| (before, open.saturating_add(i64::from(u32_at(52))))),
        sum: u64_at(56),
    })
}
