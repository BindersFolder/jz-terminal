//! Moomoo market data on the screen: read only, never an order.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::OrderPort;
use moomoo::feed::QuotePush;
use moomoo::news::{Item as NewsItem, Kind};
use moomoo::shapes::BarAsk;
use moomoo::{Fail, Keys};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::broadcast;

use crate::kept::Kept;
use crate::{Answer, ApiError, App, Inner};

const MARK: &str = "moomoo_test";
const QUOTE_KEEP: Duration = Duration::from_secs(1);
const BOOK_KEEP: Duration = Duration::from_secs(2);
const DAY_KEEP: Duration = Duration::from_secs(600);
const INTRADAY_KEEP: Duration = Duration::from_secs(10);
const QUOTA_KEEP: Duration = Duration::from_secs(60);
const STREAM_BROADCAST_CAP: usize = 512;
/// The watchlist's most symbols in one Moomoo quote read (Moomoo takes 400).
pub const QUOTES_MOST: usize = 50;
/// Trades shown in time and sales (a builder default).
pub const TICKS_SHOWN: u32 = 50;
/// One symbol's news of one kind is kept this long, so the panel and ASKJ ask once (a builder
/// default).
pub const NEWS_KEEP: Duration = Duration::from_secs(120);
/// The news switch's code on Setup; with no row in news_switches it is on.
pub const NEWS_SOURCE: &str = "MOOMOO";
pub const NEWS_OFF: &str = "Moomoo news is off on Setup: nothing was asked";
pub const NEWS_VENDOR: &str = "moomoo-news";

pub type Maker = Arc<dyn Fn(Arc<Keys>) -> moomoo::Client + Send + Sync>;
pub type NewsMaker = Arc<dyn Fn() -> moomoo::news::News + Send + Sync>;

pub struct MState {
    pub(crate) feed: moomoo::feed::Feed,
    pub(crate) gateway: moomoo::gateway::Gateway,
    kept: Kept,
    make: Mutex<Option<Maker>>,
    news_make: Mutex<Option<NewsMaker>>,
    news_last: Mutex<Option<(bool, String, String)>>,
    dir: Mutex<Option<PathBuf>>,
    tx: broadcast::Sender<QuotePush>,
    hooked: AtomicBool,
}

impl Default for MState {
    fn default() -> Self {
        let (tx, _) = broadcast::channel(STREAM_BROADCAST_CAP);
        Self {
            feed: moomoo::feed::Feed::default(),
            gateway: moomoo::gateway::Gateway::default(),
            kept: Kept::default(),
            make: Mutex::new(None),
            news_make: Mutex::new(None),
            news_last: Mutex::new(None),
            dir: Mutex::new(None),
            tx,
            hooked: AtomicBool::new(false),
        }
    }
}

impl MState {
    /// Tests: clients made by this, not on the network.
    pub fn use_client(&self, m: Maker) {
        *self.make.lock().expect("moomoo") = Some(m);
    }

    /// Tests: news clients made by this, not on the network.
    pub fn use_news(&self, m: NewsMaker) {
        *self.news_make.lock().expect("moomoo") = Some(m);
    }

    fn news_client(&self) -> moomoo::news::News {
        match self.news_make.lock().expect("moomoo").as_ref() {
            Some(m) => m(),
            None => moomoo::news::News::new(),
        }
    }

    fn news_said(&self, ok: bool, words: String) {
        *self.news_last.lock().expect("moomoo") = Some((ok, words, read_at()));
    }

    /// The MOOMOO line in Setup's news sources: its switch and its last search.
    pub fn provider_json(&self, switch: Option<&(bool, String, String)>) -> Value {
        let last = self.news_last.lock().expect("moomoo").clone();
        let (state, detail, at) = match last {
            Some((true, w, at)) => ("ok", w, Some(at)),
            Some((false, w, at)) => ("error", w, Some(at)),
            None => (
                "ok",
                "not asked yet: it reads when a symbol is in view".to_string(),
                None,
            ),
        };
        let (used, ceiling, cooling) = moomoo::news::News::shared_used();
        json!({
            "code": NEWS_SOURCE,
            "name": "Moomoo news, notices and research (the symbol in view; ASKJ when asked)",
            "on": switch.is_none_or(|s| s.0),
            "kind": "moomoo",
            "terms": Value::Null,
            "state": state,
            "detail": detail,
            "items": Value::Null,
            "checked_at": at,
            "searches": {"used": used, "ceiling": ceiling, "cooling_s": cooling},
            "src": match switch {
                Some((_, by, at)) => format!("table news_switches, row code={NEWS_SOURCE} (set by {by} at {at})"),
                None => format!("no row code={NEWS_SOURCE} in table news_switches: on, as it starts"),
            },
        })
    }

    /// Tests: the key folder, in place of the settings'.
    pub fn use_key_dir(&self, d: PathBuf) {
        *self.dir.lock().expect("moomoo") = Some(d);
    }

    pub fn feed(&self) -> &moomoo::feed::Feed {
        &self.feed
    }

    pub fn gateway(&self) -> &moomoo::gateway::Gateway {
        &self.gateway
    }

    pub fn subscribe(&self) -> broadcast::Receiver<QuotePush> {
        if self
            .hooked
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok()
        {
            let tx = self.tx.clone();
            self.feed.set_on_quote(Arc::new(move |push| {
                let _ = tx.send(push);
            }));
        }
        self.tx.subscribe()
    }

    fn keep(&self, key: String, v: Value) {
        self.kept.put(key, v, DAY_KEEP, None);
    }
}

async fn off_task<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, Fail> + Send + 'static,
) -> Result<T, Fail> {
    tokio::task::spawn_blocking(f)
        .await
        .unwrap_or_else(|_| Err(Fail::Said("the Moomoo read did not finish".into())))
}

fn read_at() -> String {
    Utc::now().to_rfc3339()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn moomoo_dir(&self) -> Result<PathBuf, String> {
        if let Some(d) = self.moomoo.dir.lock().expect("moomoo").clone() {
            return Ok(d);
        }
        self.host
            .moomoo_key_dir()
            .or_else(moomoo::default_dir)
            .ok_or_else(|| {
                "no home folder: name Moomoo's key folder in config/system.yaml (moomoo: key_dir)"
                    .into()
            })
    }

    fn moomoo_keys(&self) -> Result<Arc<Keys>, Fail> {
        let dir = self.moomoo_dir().map_err(Fail::Said)?;
        Keys::load(&dir).map(Arc::new).map_err(Fail::Said)
    }

    fn moomoo_client(&self) -> Result<moomoo::Client, Fail> {
        let keys = self.moomoo_keys()?;
        Ok(match self.moomoo.make.lock().expect("moomoo").as_ref() {
            Some(m) => m(keys),
            None => moomoo::Client::new(keys),
        })
    }

    fn moomoo_tested(&self) -> Value {
        self.host
            .engine
            .store
            .mark(MARK)
            .ok()
            .flatten()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null)
    }

    /// Chart bars from Moomoo's history. Each new symbol holds one of the account's history slots
    /// for seven days; a symbol read again within that time uses none.
    pub(crate) async fn moomoo_bars_json(
        &self,
        sym: &str,
        size: &str,
        span: &str,
        ext: bool,
    ) -> Result<Value, ApiError> {
        let intra = size != "1d";
        let ext = ext && intra;
        let (ktype, count) = ktype_count(size, span, ext).ok_or_else(|| {
            ApiError::bad(format!(
                "{size} over {span}: not a pair the chart asks Moomoo"
            ))
        })?;
        let key = format!("bars:{sym}:{size}:{span}:{ext}");
        if let Some(mut v) = self
            .moomoo
            .kept
            .get(&key, if intra { INTRADAY_KEEP } else { DAY_KEEP })
        {
            self.attach_volume_stats(sym, &mut v);
            return Ok(v);
        }
        let now = self.host.now();
        let at = read_at();
        let mut v = json!({
            "symbol": sym, "size": size, "span": span, "intraday": intra,
            "source": "moomoo", "ext": ext, "read_at_utc": now.to_rfc3339(),
        });
        let ask = BarAsk {
            ktype,
            autype: if intra { 0 } else { 1 },
            extended: u32::from(ext),
            end: engine::calendar::ny(now).0 + chrono::Duration::days(1),
            want: count,
            pages: count.div_ceil(moomoo::shapes::PAGE_MOST).clamp(1, 5),
        };
        let r = match self.moomoo_client() {
            Ok(c) => {
                let s = sym.to_string();
                off_task(move || c.bars(&s, &ask)).await
            }
            Err(e) => Err(e),
        };
        match r {
            Ok(bars) => {
                let list: Vec<Value> = bars
                    .iter()
                    .filter_map(|b| {
                        let secs = b.time_ms.div_euclid(1000);
                        let time = if intra {
                            json!(crate::ny_wall(secs))
                        } else {
                            let d = b.date.or_else(|| {
                                DateTime::<Utc>::from_timestamp(secs, 0).map(|t| engine::calendar::ny(t).0)
                            })?;
                            json!(d.to_string())
                        };
                        let utc = if intra { json!(secs) } else { Value::Null };
                        Some(json!({"time": time, "utc": utc, "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume}))
                    })
                    .collect();
                v["bars"] = json!(list);
                v["src"] = json!(format!(
                    "Moomoo's history K-line (ktype {ktype}, {count} bars{}), read at {at}; shown only, never kept; times are New York's; daily bars forward-adjusted, minute bars as traded",
                    if ext {
                        ", pre-market, regular and after hours"
                    } else {
                        ", regular hours"
                    }
                ));
                crate::scanner::view::add_session_marks(&mut v);
                if !intra {
                    self.record_day_vols(sym, crate::schwab_market::parse_daily_vols(&v));
                }
                self.moomoo.keep(key, v.clone());
                self.attach_volume_stats(sym, &mut v);
            }
            Err(e) => {
                v["bars"] = json!([]);
                let mut words = e.words().to_string();
                if matches!(e, Fail::Quota(_))
                    && let Some(at) = self
                        .moomoo_quota()
                        .await
                        .ok()
                        .and_then(|q| q["history"]["next_free_at"].as_str().map(str::to_string))
                {
                    words.push_str(&format!("; the next slot frees at {at}"));
                }
                v["problem"] = json!(words);
            }
        }
        Ok(v)
    }

    async fn moomoo_quota(&self) -> Result<Value, String> {
        if let Some(v) = self.moomoo.kept.get("quota", QUOTA_KEEP) {
            return Ok(v);
        }
        let c = self.moomoo_client().map_err(|e| e.words().to_string())?;
        let h = off_task(move || c.history_quota())
            .await
            .map_err(|e| e.words().to_string())?;
        let at = read_at();
        let v = json!({
            "history": {
                "total": h.total, "used": h.used, "reserved": h.reserved, "available": h.available,
                "next_free_at": h.next_free_s.and_then(|s| DateTime::<Utc>::from_timestamp(s, 0)).map(|t| t.to_rfc3339()),
            },
            "src": format!("Moomoo's history K-line quota (standard pool), read at {at}"),
        });
        self.moomoo.keep("quota".into(), v.clone());
        Ok(v)
    }

    /// The Setup chip's facts: the key's presence and the last Test, nothing more.
    pub(crate) fn moomoo_setup_json(&self) -> Value {
        let present = self
            .moomoo_dir()
            .map(|d| moomoo::key_present(&d))
            .unwrap_or(false);
        let t = self.moomoo_tested();
        json!({
            "key": present,
            "tested": if t.is_null() { Value::Null } else { json!({"ok": t["ok"] == true, "at": t["at"], "words": t["words"]}) },
            "src": "the key folder's two file names, and the store's moomoo_test mark",
        })
    }

    /// Setup's switch: off only by a row saying so; a store that cannot be read asks nothing.
    pub(crate) fn moomoo_news_on(&self) -> bool {
        self.host
            .engine
            .store
            .news_switches()
            .map(|s| s.get(NEWS_SOURCE).is_none_or(|x| x.0))
            .unwrap_or(false)
    }

    /// One symbol's Moomoo news of the kinds asked, each kind kept two minutes, newest first, at
    /// most `count` a kind; with the number of searches sent to Moomoo.
    pub(crate) async fn moomoo_news_json(
        &self,
        sym: &str,
        kinds: &[Kind],
        count: usize,
    ) -> (Value, usize) {
        let mut items: Vec<Value> = vec![];
        let mut each = serde_json::Map::new();
        let mut sent = 0;
        for &k in kinds {
            let key = format!("news:{sym}:{}", k.word());
            let got = match self.moomoo.kept.get(&key, NEWS_KEEP) {
                Some(v) => v,
                None => {
                    let c = self.moomoo.news_client();
                    let s = sym.to_string();
                    let r = off_task(move || c.search(&s, k)).await;
                    if !matches!(&r, Err(Fail::Held(w)) if !w.starts_with(moomoo::news::TOO_MANY)) {
                        sent += 1;
                    }
                    match r {
                        Ok(list) => {
                            let at = read_at();
                            let v = json!({
                                "items": list.iter().map(|i| news_item_json(sym, i)).collect::<Vec<_>>(),
                                "read_at": at,
                                "src": format!("Moomoo's news search ({}), read at {at}; kept 2 minutes, never stored", k.word()),
                            });
                            self.moomoo.news_said(
                                true,
                                format!("{sym} {}: {} items", k.word(), list.len()),
                            );
                            self.moomoo.keep(key, v.clone());
                            v
                        }
                        Err(e) => {
                            self.moomoo.news_said(false, e.words().to_string());
                            json!({"items": [], "problem": e.words()})
                        }
                    }
                }
            };
            items.extend(
                got["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .take(count)
                    .cloned(),
            );
            each.insert(
                k.word().into(),
                json!({"read_at": got["read_at"], "problem": got["problem"], "src": got["src"]}),
            );
        }
        items.sort_by(|a, b| {
            b["published_at"]
                .as_str()
                .unwrap_or("")
                .cmp(a["published_at"].as_str().unwrap_or(""))
        });
        (
            json!({
                "symbol": sym,
                "items": items,
                "kinds": each,
                "src": "Moomoo's news search, read when asked (no key), kept 2 minutes and never stored; titles are other people's text",
            }),
            sent,
        )
    }
}

fn news_item_json(sym: &str, i: &NewsItem) -> Value {
    json!({
        "source": NEWS_SOURCE,
        "kind": i.kind.word(),
        "id": i.id,
        "headline": i.title,
        "published_at": i.published_ms.and_then(DateTime::<Utc>::from_timestamp_millis).map(|t| t.to_rfc3339()),
        "link": i.url,
        "symbols": [sym],
    })
}

const PAIRS: [(&str, &str); 14] = [
    ("1m", "1 D"),
    ("5m", "1 D"),
    ("15m", "1 D"),
    ("30m", "1 D"),
    ("5m", "5 D"),
    ("15m", "5 D"),
    ("30m", "5 D"),
    ("15m", "1 M"),
    ("30m", "1 M"),
    ("1d", "1 M"),
    ("1d", "3 M"),
    ("1d", "6 M"),
    ("1d", "1 Y"),
    ("1d", "5 Y"),
];

/// The chart's size and span pairs on Moomoo.
pub fn offers() -> Vec<Value> {
    PAIRS
        .iter()
        .map(|(size, span)| json!({"size": size, "span": span}))
        .collect()
}

fn ktype_count(size: &str, span: &str, ext: bool) -> Option<(u32, u32)> {
    let pairs = offers();
    if !pairs.iter().any(|p| p["size"] == size && p["span"] == span) {
        return None;
    }
    let days: u32 = match span {
        "1 D" => 1,
        "5 D" => 5,
        "1 M" => 22,
        "3 M" => 63,
        "6 M" => 126,
        "1 Y" => 252,
        "5 Y" => 1260,
        _ => return None,
    };
    let minutes = if ext { 960 } else { 390 };
    let (k, per_day) = match size {
        "1m" => (1, minutes),
        "5m" => (6, minutes / 5),
        "15m" => (7, minutes / 15),
        "30m" => (8, minutes / 30),
        "1d" => (2, 1),
        _ => return None,
    };
    Some((k, days * per_day))
}

pub(crate) fn tickers(raw: &str, most: usize) -> Result<Vec<String>, ApiError> {
    let list: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if list.is_empty()
        || list.len() > most
        || !list
            .iter()
            .all(|s| crate::symbol_ok(s) && moomoo::us_symbol(s).is_some())
    {
        return Err(ApiError::bad(format!("1 to {most} US symbols")));
    }
    Ok(list)
}

const NOT_MOOMOO: &str = "not a Moomoo symbol";
const ODD_SHOWN: usize = 12;

/// The watchlist's symbols: those Moomoo can be asked, and the rest, said apart and never asked.
fn split_tickers(raw: &str, most: usize) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let all: Vec<String> = raw
        .split(',')
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty())
        .collect();
    if all.is_empty() || all.len() > most {
        return Err(ApiError::bad(format!("1 to {most} symbols")));
    }
    let (ok, odd): (Vec<String>, Vec<String>) = all
        .into_iter()
        .partition(|s| crate::symbol_ok(s) && moomoo::us_symbol(s).is_some());
    let odd = odd
        .into_iter()
        .map(|s| {
            s.chars()
                .filter(|c| !c.is_control())
                .take(ODD_SHOWN)
                .collect()
        })
        .collect();
    Ok((ok, odd))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsQ {
    symbol: String,
    #[serde(default)]
    kind: Option<String>,
}

/// Moomoo's news for the symbol in view: news, notices and research, each its own kind.
pub async fn news<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<NewsQ>,
) -> Answer {
    app.require(&headers)?;
    let one = q.symbol.trim().to_ascii_uppercase();
    let odd = crate::symbol_ok(&one) && moomoo::us_symbol(&one).is_none();
    let sym = if odd {
        one
    } else {
        tickers(&q.symbol, 1)
            .map_err(|_| ApiError::bad(NOT_MOOMOO))?
            .remove(0)
    };
    let kinds = match q.kind.as_deref() {
        None | Some("all") => Kind::ALL.to_vec(),
        Some(w) => vec![
            Kind::from_word(w)
                .ok_or_else(|| ApiError::bad("kind: news, notices, research or all"))?,
        ],
    };
    if !app.moomoo_news_on() {
        return Ok(Json(
            json!({"symbol": sym, "off": true, "items": [], "words": NEWS_OFF}),
        ));
    }
    if odd {
        return Ok(Json(
            json!({"symbol": sym, "odd": true, "items": [], "words": NOT_MOOMOO}),
        ));
    }
    let (v, _) = app
        .moomoo_news_json(&sym, &kinds, moomoo::news::ASK_SIZE)
        .await;
    Ok(Json(v))
}

pub async fn status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let (dir, present) = match app.moomoo_dir() {
        Ok(d) => (json!(d.display().to_string()), moomoo::key_present(&d)),
        Err(e) => (json!(e), false),
    };
    let (used, ceiling, cooling) = moomoo::Client::shared_used();
    let feed = app.moomoo.feed.snapshot(&[]);
    Ok(Json(json!({
        "key": {
            "present": present,
            "dir": dir,
            "files": [moomoo::sign::ID_FILE, moomoo::sign::PEM_FILE],
        },
        "tested": app.moomoo_tested(),
        "rest": {"used": used, "ceiling": ceiling, "cooling_s": cooling},
        "socket": {"connected": feed["connected"], "slots": feed["slots"], "said": feed["said"]},
        "gateway": app.moomoo.gateway.status(),
        "offers": offers(),
    })))
}

pub async fn test<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let at = read_at();
    let r = match app.moomoo_client() {
        Ok(c) => off_task(move || c.permissions()).await,
        Err(e) => Err(e),
    };
    let v = match r {
        Ok(p) => {
            if p.sub_limit > 0 {
                app.moomoo.feed.set_limit(p.sub_limit as usize);
            }
            let mut v = p.to_json();
            v["ok"] = json!(p.granted);
            v["at"] = json!(at);
            v["words"] = json!(if p.granted {
                "Moomoo answered: market data granted to this key"
            } else {
                "Moomoo answered, but the Web API is not granted to this account (or both quotas are 0)"
            });
            v["src"] = json!(format!("Moomoo's quote permissions, read at {at}"));
            v
        }
        Err(e) => json!({"ok": false, "at": at, "words": e.words()}),
    };
    let _ = app.host.engine.store.set_mark(MARK, Some(&v.to_string()));
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Symbols {
    symbols: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct One {
    symbol: String,
}

/// The watchlist's quotes: one REST read for the whole list, no subscription slot used.
pub async fn quotes<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<Symbols>,
) -> Answer {
    app.require(&headers)?;
    let (list, odd) = split_tickers(&q.symbols, QUOTES_MOST)?;
    let not_ours = |mut v: Value| {
        for s in &odd {
            v["quotes"][s.as_str()] =
                json!({"shown": null, "state": "missing", "source": "moomoo", "words": NOT_MOOMOO});
        }
        v["odd"] = json!(odd);
        v
    };
    if list.is_empty() {
        return Ok(Json(not_ours(json!({"quotes": {}, "source": "moomoo"}))));
    }
    let key = format!("quotes:{}", list.join(","));
    if let Some(v) = app.moomoo.kept.get(&key, QUOTE_KEEP) {
        return Ok(Json(not_ours(v)));
    }
    let r = match app.moomoo_client() {
        Ok(c) => {
            let l = list.clone();
            off_task(move || c.quotes(&l)).await
        }
        Err(e) => Err(e),
    };
    let at = read_at();
    let v = match r {
        Ok((qs, skipped)) => {
            let mut out = serde_json::Map::new();
            let src = format!("Moomoo's stock quote, read at {at}");
            for q in &qs {
                let (change, pct) = q
                    .change()
                    .map_or((Value::Null, Value::Null), |(c, p)| (json!(c), json!(p)));
                out.insert(
                    q.ticker.clone(),
                    json!({
                        "shown": q.last, "last": q.last, "close": q.prev_close, "open": q.open,
                        "high": q.high, "low": q.low, "change": change, "change_pct": pct,
                        "pre": q.pre.as_ref().and_then(|s| s.price),
                        "after": q.after.as_ref().and_then(|s| s.price),
                        "overnight": q.overnight.as_ref().and_then(|s| s.price),
                        "data_time_ms": q.data_time_ms,
                        "state": if q.last.is_some() { "live" } else { "missing" },
                        "words": if q.last.is_some() { "From Moomoo" } else { "Moomoo sent no price" },
                        "source": "moomoo", "src": src,
                    }),
                );
            }
            for s in skipped {
                out.insert(s.clone(), json!({"shown": null, "state": "missing", "source": "moomoo", "words": "Moomoo skipped it (no permission, not offered or not a symbol it knows)", "src": src}));
            }
            let v = json!({"quotes": out, "source": "moomoo"});
            app.moomoo.keep(key, v.clone());
            v
        }
        Err(e) => json!({"quotes": {}, "source": "moomoo", "problem": e.words()}),
    };
    Ok(Json(not_ours(v)))
}

/// The chart's live quote, from the quote socket: one subscription slot while the chart shows it.
pub async fn live<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<One>,
) -> Answer {
    app.require(&headers)?;
    let list = tickers(&q.symbol, 1)?;
    let keys = app.moomoo_keys();
    let mut v = match keys {
        Ok(k) => {
            app.moomoo.feed.want(&list);
            app.moomoo.feed.ensure(k);
            app.moomoo.feed.snapshot(&list)
        }
        Err(e) => json!({"connected": false, "said": e.words(), "quotes": {}}),
    };
    v["quote"] = v["quotes"][&list[0]].clone();
    v["src"] = json!("Moomoo's quote socket (pushed as it trades)");
    Ok(Json(v))
}

fn push_tick_json(push: &QuotePush) -> Value {
    let (change, change_pct) = match (push.last, push.prev_close) {
        (Some(l), Some(c)) if c > 0.0 => (json!(l - c), json!((l - c) / c * 100.0)),
        _ => (Value::Null, Value::Null),
    };
    json!({
        "symbol": push.symbol,
        "last": push.last,
        "open": push.open,
        "high": push.high,
        "low": push.low,
        "prev_close": push.prev_close,
        "volume": push.volume,
        "change": change,
        "change_pct": change_pct,
        "data_time_ms": push.data_time_ms,
        "pre": push.pre,
        "after": push.after,
        "overnight": push.overnight,
    })
}

/// Real-time SSE push stream for Moomoo's quote socket updates.
pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<One>,
) -> Result<axum::response::Response, ApiError> {
    use crate::newsfeed::{sse_answer, sse_send};
    use tokio::sync::broadcast::error::RecvError;

    app.require(&headers)?;
    let list = tickers(&q.symbol, 1)?;
    let sym = list[0].clone();
    let mut rx = app.moomoo.subscribe();
    let snap = match app.moomoo_keys() {
        Ok(k) => {
            app.moomoo.feed.want(&list);
            app.moomoo.feed.ensure(k);
            app.moomoo.feed.snapshot(&list)
        }
        Err(e) => json!({"connected": false, "said": e.words(), "quotes": {}}),
    };
    let initial_quote = snap["quotes"][&sym].clone();
    let connected = snap["connected"].clone();
    let said = snap["said"].clone();
    let full_words = snap["full_words"].clone();

    let (tx, out_rx) = tokio::sync::mpsc::channel(64);
    let req_headers = headers.clone();
    tokio::spawn(async move {
        let ready = json!({
            "ok": true,
            "symbol": sym,
            "connected": connected,
            "said": said,
            "full_words": full_words,
            "quote": initial_quote,
            "src": "Moomoo's quote socket (pushed as it trades)",
        });
        if !sse_send(&tx, "ready", ready.to_string()).await {
            return;
        }
        let mut session_tick = tokio::time::interval(Duration::from_secs(15));
        session_tick.tick().await;
        loop {
            tokio::select! {
                _ = tx.closed() => break,
                _ = session_tick.tick() => {
                    if !app.logged_in(&req_headers) {
                        break;
                    }
                    app.moomoo.feed.want(std::slice::from_ref(&sym));
                }
                got = rx.recv() => {
                    match got {
                        Ok(push) if push.symbol == sym => {
                            if !sse_send(&tx, "tick", push_tick_json(&push).to_string()).await {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => {}
                        Err(RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Ok(sse_answer(out_rx))
}

/// Level 2: every venue's book Moomoo returns (TotalView and Arca on this account).
pub async fn book<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<One>,
) -> Answer {
    app.require(&headers)?;
    let sym = tickers(&q.symbol, 1)?.remove(0);
    let key = format!("book:{sym}");
    if let Some(v) = app.moomoo.kept.get(&key, BOOK_KEEP) {
        return Ok(Json(v));
    }
    let r = match app.moomoo_client() {
        Ok(c) => {
            let s = sym.clone();
            off_task(move || c.book(&s)).await
        }
        Err(e) => Err(e),
    };
    let at = read_at();
    let v = match r {
        Ok(b) => {
            let side = |l: &[moomoo::shapes::BookLevel]| -> Vec<Value> {
                l.iter()
                    .map(|x| json!({"price": x.price, "size": x.size, "count": x.count}))
                    .collect()
            };
            let v = json!({
                "symbol": sym,
                "venues": b.venues.iter().map(|ve| json!({
                    "exchange": ve.exchange, "bids": side(&ve.bids), "asks": side(&ve.asks), "time_ms": ve.time_ms,
                })).collect::<Vec<_>>(),
                "read_at": at,
                "src": format!("Moomoo's order book (every venue it returns, as deep as it gives), read at {at}"),
            });
            app.moomoo.keep(key, v.clone());
            v
        }
        Err(e) => json!({"symbol": sym, "venues": [], "problem": e.words()}),
    };
    Ok(Json(v))
}

/// Time and sales: the latest trades, newest first.
pub async fn ticks<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<One>,
) -> Answer {
    app.require(&headers)?;
    let sym = tickers(&q.symbol, 1)?.remove(0);
    let key = format!("ticks:{sym}");
    if let Some(v) = app.moomoo.kept.get(&key, BOOK_KEEP) {
        return Ok(Json(v));
    }
    let r = match app.moomoo_client() {
        Ok(c) => {
            let s = sym.clone();
            off_task(move || c.ticks(&s, TICKS_SHOWN)).await
        }
        Err(e) => Err(e),
    };
    let at = read_at();
    let v = match r {
        Ok(t) => {
            let v = json!({
                "symbol": sym,
                "ticks": t.iter().map(|x| json!({
                    "time": crate::ny_wall(x.time_ms.div_euclid(1000)), "time_ms": x.time_ms,
                    "price": x.price, "size": x.size, "side": x.side, "session": x.session,
                })).collect::<Vec<_>>(),
                "read_at": at,
                "src": format!("Moomoo's real-time ticker (latest {TICKS_SHOWN} trades), read at {at}"),
            });
            app.moomoo.keep(key, v.clone());
            v
        }
        Err(e) => json!({"symbol": sym, "ticks": [], "problem": e.words()}),
    };
    Ok(Json(v))
}

/// The quotas: history slots (Moomoo's count) and the socket's subscriptions (this program's).
pub async fn quota<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let feed = app.moomoo.feed.snapshot(&[]);
    let mut v = match app.moomoo_quota().await {
        Ok(v) => v,
        Err(e) => json!({"history": null, "problem": e}),
    };
    v["subscriptions"] = feed["slots"].clone();
    v["subscriptions_src"] = json!("this program's own count of its quote socket's subscriptions");
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_chart_pair_maps_to_a_moomoo_bar_code_within_five_pages() {
        for o in offers() {
            for ext in [false, true] {
                let (k, n) = ktype_count(
                    o["size"].as_str().unwrap(),
                    o["span"].as_str().unwrap(),
                    ext,
                )
                .unwrap();
                assert!([1, 2, 6, 7, 8].contains(&k));
                assert!(
                    n >= 1 && n.div_ceil(moomoo::shapes::PAGE_MOST) <= 5,
                    "{o} {n}"
                );
            }
        }
        assert_eq!(ktype_count("1m", "1 D", true), Some((1, 960)));
        assert_eq!(ktype_count("1d", "5 Y", false), Some((2, 1260)));
        assert!(ktype_count("10m", "1 D", false).is_none());
    }

    #[test]
    fn this_module_has_no_way_to_an_order() {
        let src = include_str!("moomoo_market.rs");
        let code = &src[..src.find("#[cfg(test)]").unwrap()];
        for banned in [
            "OrderSpec",
            "place_order",
            ".place(",
            ".cancel(",
            "trade:",
            "broker::",
            "_ticket",
        ] {
            assert!(!code.contains(banned), "moomoo_market.rs mentions {banned}");
        }
    }

    #[test]
    fn subscribe_forwards_quote_pushes_with_change() {
        let m = MState::default();
        let mut rx = m.subscribe();
        m.feed.hear_for_tests(&json!({
            "symbol": "US.AAPL",
            "data": {
                "last_price": 205.0,
                "prev_close_price": 200.0,
                "pre_market": {"price": 206.5},
                "data_time_ms": 1766066401000i64
            }
        }));
        let push = rx.try_recv().expect("quote push forwarded");
        let payload = push_tick_json(&push);
        assert_eq!(payload["symbol"], "AAPL");
        assert_eq!(payload["last"], 205.0);
        assert_eq!(payload["pre"], 206.5);
        assert_eq!(payload["change"], 5.0);
        assert_eq!(payload["change_pct"], 2.5);
    }
}
