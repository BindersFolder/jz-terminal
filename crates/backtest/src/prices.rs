use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use chrono::{NaiveDate, Utc};
use parquet::file::reader::{FileReader, SerializedFileReader};
use parquet::record::{Field, RowAccessor};
use station_core::{Bar, ResearchSettings, Settings, WindowDates};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Window {
    Training,
    GateTest,
    LockedTest,
}

impl Window {
    pub fn name(self) -> &'static str {
        match self {
            Window::Training => "training",
            Window::GateTest => "gate_test",
            Window::LockedTest => "locked_test",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unlock(());

pub fn locked_window() -> WindowDates {
    WindowDates {
        start: NaiveDate::from_ymd_opt(2025, 7, 1).expect("date"),
        end: NaiveDate::from_ymd_opt(2026, 11, 25).expect("date"),
    }
}

#[derive(Debug, Clone)]
pub struct WindowData {
    pub window: Window,
    pub dates: WindowDates,
    pub series: BTreeMap<String, Vec<Bar>>,
    pub unlock: Option<Unlock>,
}

pub struct PriceStore {
    research: ResearchSettings,
    file: PathBuf,
    log: PathBuf,
    extra: BTreeSet<String>,
}

impl PriceStore {
    pub fn open(settings: &Settings) -> Self {
        Self::with_paths(
            settings.research.clone(),
            settings.root.join(&settings.research.data.file),
            settings.root.join(&settings.research.access_log),
        )
    }

    pub fn with_paths(research: ResearchSettings, file: PathBuf, log: PathBuf) -> Self {
        Self {
            research,
            file,
            log,
            extra: BTreeSet::new(),
        }
    }

    pub fn other_file(
        settings: &Settings,
        rel: &str,
        tickers: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut s = Self::with_paths(
            settings.research.clone(),
            settings.root.join(rel),
            settings.root.join(&settings.research.access_log),
        );
        s.extra = tickers.into_iter().collect();
        s
    }

    fn dates(&self, w: Window) -> WindowDates {
        let ws = &self.research.windows;
        match w {
            Window::Training => ws.training,
            Window::GateTest => ws.gate_test,
            Window::LockedTest => ws.locked_test,
        }
    }

    pub fn read(&self, window: Window, tickers: &[&str]) -> Result<WindowData> {
        if window == Window::LockedTest {
            bail!("the locked test is read only through unlock_locked_test, which logs the reason");
        }
        let dates = self.dates(window);
        let series = self.load(dates.end, tickers)?;
        Ok(WindowData {
            window,
            dates,
            series,
            unlock: None,
        })
    }

    pub fn unlock_locked_test(&self, reason: &str, tickers: &[&str]) -> Result<WindowData> {
        let reason = reason.trim();
        if reason.is_empty() {
            bail!("an unlock must name its reason");
        }
        let dates = self.dates(Window::LockedTest);
        let line = serde_json::json!({
            "time": Utc::now().to_rfc3339(),
            "window": Window::LockedTest.name(),
            "start": dates.start,
            "end": dates.end,
            "tickers": tickers,
            "reason": reason,
        });
        if let Some(dir) = self.log.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.log)
            .with_context(|| format!("opening {}", self.log.display()))?;
        writeln!(f, "{line}")?;
        f.sync_all()?;
        let series = self.load(dates.end, tickers)?;
        Ok(WindowData {
            window: Window::LockedTest,
            dates,
            series,
            unlock: Some(Unlock(())),
        })
    }

    fn known(&self) -> BTreeSet<&str> {
        let mut known: BTreeSet<&str> = self
            .research
            .study_tickers
            .iter()
            .map(String::as_str)
            .collect();
        if let Some(b) = &self.research.bot1 {
            known.extend(b.trade_as.values().map(String::as_str));
        }
        known.extend(self.extra.iter().map(String::as_str));
        known
    }

    pub fn available(&self) -> Result<Vec<String>> {
        use parquet::column::page::Page;
        let known = self.known();
        let file =
            File::open(&self.file).with_context(|| format!("opening {}", self.file.display()))?;
        let reader = SerializedFileReader::new(file)?;
        let meta = reader.metadata();
        let col = meta
            .file_metadata()
            .schema_descr()
            .columns()
            .iter()
            .position(|c| c.path().string() == "ticker")
            .with_context(|| format!("{} has no ticker column", self.file.display()))?;
        let unlisted = || {
            anyhow::anyhow!(
                "{}: its ticker names have no dictionary, so they cannot be listed without reading its rows",
                self.file.display()
            )
        };
        let mut seen = BTreeSet::new();
        for g in 0..meta.num_row_groups() {
            if meta
                .row_group(g)
                .column(col)
                .dictionary_page_offset()
                .is_none()
            {
                return Err(unlisted());
            }
            let mut pages = reader.get_row_group(g)?.get_column_page_reader(col)?;
            let Some(Page::DictionaryPage {
                buf, num_values, ..
            }) = pages.get_next_page()?
            else {
                return Err(unlisted());
            };
            let mut at = 0usize;
            for _ in 0..num_values {
                let len = buf
                    .get(at..at + 4)
                    .and_then(|b| b.try_into().ok())
                    .map(u32::from_le_bytes)
                    .context("ticker dictionary")? as usize;
                let name = buf.get(at + 4..at + 4 + len).context("ticker dictionary")?;
                let name = std::str::from_utf8(name).context("ticker dictionary")?;
                if known.contains(name) {
                    seen.insert(name.to_string());
                }
                at += 4 + len;
            }
        }
        Ok(seen.into_iter().collect())
    }

    fn load(&self, last: NaiveDate, tickers: &[&str]) -> Result<BTreeMap<String, Vec<Bar>>> {
        let known = self.known();
        for t in tickers {
            if !known.contains(t) {
                bail!("{t} is not a study or trade-as ticker");
            }
        }
        let wanted: BTreeSet<&str> = tickers.iter().copied().collect();
        let first = self.research.data.start;
        let epoch = NaiveDate::from_ymd_opt(1970, 1, 1).expect("valid date");

        let file =
            File::open(&self.file).with_context(|| format!("opening {}", self.file.display()))?;
        let reader = SerializedFileReader::new(file)?;
        let cols = reader.metadata().file_metadata().schema_descr();
        let col = |name: &str| {
            let mut all = cols.columns().iter();
            all.position(|c| c.path().string() == name)
                .with_context(|| format!("{} has no {name} column", self.file.display()))
        };
        let (ticker, date, volume) = (col("ticker")?, col("date")?, col("volume")?);
        let (open, high, low, close) = (col("open")?, col("high")?, col("low")?, col("close")?);
        let mut out: BTreeMap<String, Vec<Bar>> = BTreeMap::new();
        for row in reader.get_row_iter(None)? {
            let row = row?;
            if row.is_null(ticker)? || row.is_null(date)? {
                continue;
            }
            let t = row.get_string(ticker)?;
            if !wanted.contains(t.as_str()) {
                continue;
            }
            let Some((_, Field::Date(d))) = row.get_column_iter().nth(date) else {
                bail!("date type");
            };
            let d = epoch + chrono::Duration::days(*d as i64);
            if d < first || d > last {
                continue;
            }
            // An empty cell reads as 0.
            let number = |i: usize| match row.is_null(i)? {
                true => Ok(0.0),
                false => row.get_double(i),
            };
            out.entry(t.clone()).or_default().push(Bar {
                date: d,
                open: number(open)?,
                high: number(high)?,
                low: number(low)?,
                close: number(close)?,
                volume: number(volume)?,
            });
        }
        for t in tickers {
            match out.get_mut(*t) {
                None => bail!("{t} has no bars in {}", self.file.display()),
                Some(bars) => {
                    bars.sort_by_key(|b| b.date);
                    if bars.windows(2).any(|w| w[0].date == w[1].date) {
                        bail!("{t} has two bars on one date");
                    }
                }
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn settings() -> ResearchSettings {
        Settings::load(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."))
            .unwrap()
            .research
    }

    fn fake_file(dir: &Path) -> PathBuf {
        let start = NaiveDate::from_ymd_opt(2019, 6, 3).unwrap();
        let end = NaiveDate::from_ymd_opt(2026, 11, 25).unwrap();
        let bars: Vec<Bar> = start
            .iter_days()
            .take_while(|d| *d <= end)
            .map(|date| Bar {
                date,
                open: 100.0,
                high: 100.0,
                low: 100.0,
                close: 100.0,
                volume: 0.0,
            })
            .collect();
        let all = ["SPY", "BTC-USD"].map(|n| (n.to_string(), bars.clone()));
        let path = dir.join("prices.parquet");
        crate::desk::write_prices(&path, &all.into()).unwrap();
        path
    }

    fn store(dir: &Path) -> PriceStore {
        PriceStore::with_paths(
            settings(),
            fake_file(dir),
            dir.join("logs/access_log.jsonl"),
        )
    }

    fn last_date(w: &WindowData) -> NaiveDate {
        w.series
            .values()
            .map(|b| b.last().unwrap().date)
            .max()
            .unwrap()
    }

    #[test]
    fn training_stops_at_training_end() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let w = s.read(Window::Training, &["SPY", "BTC-USD"]).unwrap();
        assert_eq!(
            last_date(&w),
            NaiveDate::from_ymd_opt(2023, 12, 29).unwrap()
        );
        assert_eq!(
            w.series["SPY"][0].date,
            NaiveDate::from_ymd_opt(2019, 6, 3).unwrap()
        );
        let g = s.read(Window::GateTest, &["BTC-USD"]).unwrap();
        assert_eq!(last_date(&g), NaiveDate::from_ymd_opt(2025, 6, 30).unwrap());
        assert!(!dir.path().join("logs/access_log.jsonl").exists());
    }

    #[test]
    fn the_locked_window_here_is_the_one_in_research_yaml() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let s = Settings::load(&root).unwrap();
        assert_eq!(super::locked_window(), s.research.windows.locked_test);
    }

    #[test]
    fn the_backtester_refuses_locked_bars_without_an_unlock() {
        use crate::engine::Market;
        let w = super::locked_window();
        let days = |from: NaiveDate, n: usize| -> Vec<NaiveDate> {
            (0..n as u64).map(|i| from + chrono::Days::new(i)).collect()
        };
        let bars = |d: &[NaiveDate]| -> BTreeMap<String, Vec<Bar>> {
            [(
                "SPY".to_string(),
                d.iter()
                    .map(|x| Bar {
                        date: *x,
                        open: 1.0,
                        high: 1.0,
                        low: 1.0,
                        close: 1.0,
                        volume: 1.0,
                    })
                    .collect(),
            )]
            .into_iter()
            .collect()
        };
        let before = days(w.start - chrono::Days::new(10), 10);
        assert!(Market::new(w, before.clone(), bars(&before)).is_ok());
        let inside = days(w.start - chrono::Days::new(5), 6);
        let err = Market::new(w, inside.clone(), bars(&inside)).unwrap_err();
        assert!(err.to_string().contains("no unlock"), "{err}");
        let m = Market {
            window: w,
            dates: inside.clone(),
            bars: bars(&inside),
            unlock: None,
        };
        let mut rule =
            strategies::trend::TrendSwitch::new("SPY", "SPY", strategies::trend::Line::Sma(2));
        assert!(
            crate::engine::run(
                &mut rule,
                &m,
                &crate::engine::RunConfig {
                    start_cash: 1000.0,
                    shares: crate::engine::Shares::Fractional,
                    sizing: crate::engine::Sizing::Equity,
                    costs: station_core::CostModel::ibkr_pro(),
                }
            )
            .unwrap_err()
            .to_string()
            .contains("no unlock")
        );
        let unlocked = Market::new_with(w, inside.clone(), bars(&inside), Some(super::Unlock(())));
        assert!(unlocked.is_ok());
    }

    #[test]
    fn locked_needs_unlock_with_reason() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        assert!(s.read(Window::LockedTest, &["SPY"]).is_err());
        assert!(s.unlock_locked_test("  ", &["SPY"]).is_err());
        assert!(!dir.path().join("logs/access_log.jsonl").exists());
    }

    #[test]
    fn unlock_is_logged() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        let w = s.unlock_locked_test("guard test", &["SPY"]).unwrap();
        assert_eq!(
            last_date(&w),
            NaiveDate::from_ymd_opt(2026, 11, 25).unwrap()
        );
        s.unlock_locked_test("second read", &["SPY"]).unwrap();
        let log = std::fs::read_to_string(dir.path().join("logs/access_log.jsonl")).unwrap();
        let lines: Vec<serde_json::Value> = log
            .lines()
            .map(|l| serde_json::from_str(l).unwrap())
            .collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["reason"], "guard test");
        assert_eq!(lines[0]["window"], "locked_test");
        assert_eq!(lines[1]["reason"], "second read");
    }

    #[test]
    fn unknown_and_futures_tickers_refused() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        assert!(s.read(Window::Training, &["ES=F"]).is_err());
        assert!(s.read(Window::Training, &["QQQ"]).is_err());
    }

    #[test]
    fn the_ticker_list_reads_no_row_of_the_file() {
        use parquet::file::reader::{FileReader, SerializedFileReader};
        use std::io::{Seek, SeekFrom};
        let dir = tempfile::tempdir().unwrap();
        let s = store(dir.path());
        assert_eq!(s.available().unwrap(), ["BTC-USD", "SPY"]);
        let path = dir.path().join("prices.parquet");
        let spans: Vec<(u64, u64)> = {
            let r = SerializedFileReader::new(File::open(&path).unwrap()).unwrap();
            let rg = r.metadata().row_group(0);
            rg.columns()
                .iter()
                .map(|c| {
                    let start = c.dictionary_page_offset().unwrap_or(c.data_page_offset()) as u64;
                    let data = c.data_page_offset() as u64;
                    (data, start + c.compressed_size() as u64 - data)
                })
                .collect()
        };
        let mut f = OpenOptions::new().write(true).open(&path).unwrap();
        for (at, len) in spans {
            f.seek(SeekFrom::Start(at)).unwrap();
            f.write_all(&vec![0xff; len as usize]).unwrap();
        }
        drop(f);
        assert!(
            s.read(Window::Training, &["SPY"]).is_err(),
            "rows unreadable"
        );
        assert_eq!(s.available().unwrap(), ["BTC-USD", "SPY"]);
        assert!(!dir.path().join("logs/access_log.jsonl").exists());
        assert!(s.read(Window::LockedTest, &["SPY"]).is_err());
    }

    #[test]
    fn real_file_ticker_list() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let settings = Settings::load(&root).unwrap();
        let s = PriceStore::open(&settings);
        let got = s.available().unwrap();
        for t in &settings.research.study_tickers {
            assert!(got.contains(t), "{t}");
        }
    }

    #[test]
    fn real_file_training_read() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let settings = Settings::load(&root).unwrap();
        assert!(
            root.join(&settings.research.data.file).exists(),
            "the research price file {} is missing; this test needs it",
            settings.research.data.file.display()
        );
        let dir = tempfile::tempdir().unwrap();
        let s = PriceStore::with_paths(
            settings.research.clone(),
            root.join(&settings.research.data.file),
            dir.path().join("access_log.jsonl"),
        );
        let tickers: Vec<&str> = settings
            .research
            .study_tickers
            .iter()
            .map(String::as_str)
            .collect();
        let w = s.read(Window::Training, &tickers).unwrap();
        assert_eq!(w.series.len(), 24);
        assert_eq!(
            last_date(&w),
            NaiveDate::from_ymd_opt(2023, 12, 29).unwrap()
        );
        assert!(!dir.path().join("access_log.jsonl").exists());
    }
}
