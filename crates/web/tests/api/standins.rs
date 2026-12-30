//! The scanner's made-up sources: one stand-in for them all, and the answers most stand-ins share.

use web::scanner::feed::{
    BarVolumes, DayVolumes, Feed, FloatRead, Found, NOT_OFFERED, News, NewsSnapshot, Print,
    Sources, Tape,
};
use web::scanner::sources::StoredNews;

use super::*;

/// The program at `now`, set up, the scanner on.
pub async fn scanner_world(now: DateTime<Utc>) -> World {
    let w = world_at(Arc::new(move || now), Arc::new(Fake::default()));
    w.set_up().await;
    w.store.set_scanner_setting("on", "true", "jeszie").unwrap();
    w
}

/// `feed` as each source the scanner asks.
pub fn one_source<F: Feed + 'static>(feed: &Arc<F>) -> Sources {
    Sources {
        market_wide: vec![feed.clone()],
        sweep: None,
        prints: feed.clone(),
        history: feed.clone(),
        float: feed.clone(),
        news: feed.clone(),
        instrument: None,
        overnight: None,
    }
}

/// The news the store keeps, read symbol by symbol.
pub fn stored_news(w: &World) -> Arc<StoredNews> {
    let store = w.store.clone();
    Arc::new(StoredNews {
        read: Box::new(move |s| {
            store
                .news_screen(None, &[s.to_string()], None, 50)
                .map_err(|e| e.to_string())
        }),
    })
}

pub fn no_bars(source: &'static str, now: DateTime<Utc>) -> BarVolumes {
    BarVolumes {
        bars: vec![],
        candles: vec![],
        minutes: 5,
        source,
        tape: Tape::Whole,
        read_at: now,
    }
}

pub fn days_of(
    days: Vec<(NaiveDate, f64)>,
    source: &'static str,
    now: DateTime<Utc>,
) -> DayVolumes {
    DayVolumes {
        days,
        candles: vec![],
        split_adjusted: None,
        source,
        tape: Tape::Whole,
        read_at: now,
    }
}

/// `volume` on each of the sixty days before.
pub fn sixty_days(volume: f64, source: &'static str, now: DateTime<Utc>) -> DayVolumes {
    let today = calendar::scanner_day(now);
    let days = (1..=60).map(|i| (today - chrono::Duration::days(i), volume));
    days_of(days.collect(), source, now)
}

/// A float of five million shares, as SEC gives it.
pub fn five_million(now: DateTime<Utc>) -> FloatRead {
    FloatRead {
        float: Some((5_000_000.0, calendar::scanner_day(now))),
        ceiling: None,
        stale: None,
        foreign: false,
        profile: None,
        corporate_actions: None,
        ipo: None,
        source: "SEC",
        short_interest: None,
        read_at: now,
    }
}

/// A story of ten minutes ago.
pub fn catalyst(now: DateTime<Utc>) -> News {
    News::Found {
        headline: "Catalyst".into(),
        source: "PR".into(),
        at: now - chrono::Duration::minutes(10),
        id: "1".into(),
        screen_only: false,
    }
}

/// Each of `symbols` up 50% on Nasdaq.
pub fn up_half(symbols: &[String], source: &'static str, now: DateTime<Utc>) -> Vec<Print> {
    symbols
        .iter()
        .map(|s| Print {
            symbol: s.clone(),
            last: Some(6.0),
            bid: Some(5.99),
            ask: Some(6.01),
            prev_close: Some(4.0),
            change_pct: Some(50.0),
            volume: Some(2_000_000.0),
            high: Some(6.2),
            low: Some(5.0),
            open: Some(5.1),
            week52_high: None,
            week52_low: None,
            regular_last: None,
            print_at: Some(now),
            realtime: Some(true),
            exchange: Some("NASDAQ".into()),
            asset_sub_type: None,
            source,
            tape: Tape::Whole,
            read_at: now,
        })
        .collect()
}

pub fn not_offered(_: DateTime<Utc>) -> Result<NewsSnapshot, String> {
    Err(NOT_OFFERED.into())
}

/// GAIN alone, up 60% on heavy volume, with no float; its news is the test's.
pub struct GainFeed {
    pub name: &'static str,
    /// From the time the news is asked since, and now.
    pub news: fn(DateTime<Utc>, DateTime<Utc>) -> News,
    pub snapshot: fn(DateTime<Utc>) -> Result<NewsSnapshot, String>,
}

impl Feed for GainFeed {
    fn name(&self) -> &'static str {
        self.name
    }
    fn discover(&self, now: DateTime<Utc>) -> Result<Vec<Found>, String> {
        Ok(vec![Found {
            symbol: "GAIN".into(),
            feed: self.name,
            rank: Some(1),
            at: now,
            print: None,
        }])
    }
    fn prints(&self, symbols: &[String], now: DateTime<Utc>) -> Result<Vec<Print>, String> {
        Ok(symbols
            .iter()
            .map(|s| Print {
                symbol: s.clone(),
                last: Some(8.0),
                bid: Some(7.99),
                ask: Some(8.01),
                prev_close: Some(5.0),
                change_pct: Some(60.0),
                volume: Some(1_600_000.0),
                high: Some(8.2),
                low: Some(5.0),
                open: Some(5.0),
                week52_high: None,
                week52_low: None,
                regular_last: None,
                print_at: Some(now),
                realtime: Some(true),
                exchange: None,
                asset_sub_type: None,
                source: self.name,
                tape: Tape::Whole,
                read_at: now,
            })
            .collect())
    }
    fn day_volumes(&self, _: &str, now: DateTime<Utc>) -> Result<DayVolumes, String> {
        Ok(sixty_days(300_000.0, self.name, now))
    }
    fn bar_volumes(&self, _: &str, now: DateTime<Utc>) -> Result<BarVolumes, String> {
        Ok(no_bars(self.name, now))
    }
    fn float(&self, _: &str, _: DateTime<Utc>) -> Result<FloatRead, String> {
        Err("none".into())
    }
    fn news(&self, _: &str, since: DateTime<Utc>, now: DateTime<Utc>) -> Result<News, String> {
        Ok((self.news)(since, now))
    }
    fn news_snapshot(&self, _: &str, now: DateTime<Utc>) -> Result<NewsSnapshot, String> {
        (self.snapshot)(now)
    }
}
