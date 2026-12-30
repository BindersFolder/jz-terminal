use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Answer, ApiError, App, Inner, breaking, market_symbol_ok, symbol_ok};
use crate::vendors::{LiveEnd, LiveSaid};
use alerts::Messenger;
use engine::OrderPort;
use news::marketnews::Extras;
use news::{FEEDS, Feed, Headline};
use sha2::{Digest, Sha256};

pub const USER_AGENT: &str = "TradingStation/0.1 (personal news reader)";
const IBKR_EVERY: Duration = Duration::from_secs(600);
const IBKR_PROVIDERS_EVERY: Duration = Duration::from_secs(3600);
pub const IBKR_SYMBOLS_MAX: usize = 30;
pub(crate) const IBKR_PER_SYMBOL: u8 = 25;
pub(crate) const IBKR_DAYS: u16 = 5;
pub const IBKR_SOURCE: &str = "IBKR";
pub const ALPACA_SCANNER_NEWS_BATCH: usize = 25;

pub(crate) fn fill_round_symbols(mine: &[String], scanner: &[String], max: usize) -> Vec<String> {
    if scanner.is_empty() {
        return news::ibkr_ask(mine, max);
    }
    let mut out: Vec<String> = Vec::with_capacity(max);
    for s in mine
        .iter()
        .cloned()
        .chain(scanner.iter().cloned())
        .chain(news::MARKET_SYMBOLS.iter().map(|s| s.to_string()))
    {
        if out.len() >= max {
            break;
        }
        if !out.contains(&s) {
            out.push(s);
        }
    }
    out
}

fn stamp(h: &Headline) -> String {
    h.published_at
        .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub(crate) struct NewsRef {
    pub id: i64,
    pub k: String,
}

fn news_item_digest(key: &str, headline: &str, published_at: &str, link: Option<&str>) -> String {
    let mut hasher = Sha256::new();
    hasher.update(key.as_bytes());
    hasher.update(b"\0");
    hasher.update(headline.as_bytes());
    hasher.update(b"\0");
    hasher.update(published_at.as_bytes());
    hasher.update(b"\0");
    hasher.update(link.unwrap_or_default().as_bytes());
    let mut out = String::with_capacity(16);
    for b in hasher.finalize().into_iter().take(8) {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn symbols_contain(raw: &str, symbol: &str) -> bool {
    raw.split(',')
        .filter(|s| !s.is_empty())
        .any(|s| s.eq_ignore_ascii_case(symbol))
}

fn source_disabled(
    switches: &std::collections::BTreeMap<String, (bool, String, String)>,
    source: &str,
) -> bool {
    if source == BIGDATA_SOURCE {
        return !switches.get(BIGDATA_SOURCE).is_some_and(|x| x.0);
    }
    let key = source.strip_prefix("IBKR:").unwrap_or(source);
    switches.get(key).is_some_and(|x| !x.0)
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn replay_news_ids(
        &self,
        symbol: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<NewsRef>, String> {
        let widen = chrono::Duration::days(1);
        let q_from = crate::replays::stamp_utc(from - widen);
        let q_to = crate::replays::stamp_utc(to + widen);
        let rows = self
            .store()
            .query_json(
                "SELECT id,key,headline,published_at,link,source,symbols FROM news_items
 WHERE published_at BETWEEN ?1 AND ?2 AND instr(UPPER(symbols), ',' || UPPER(?3) || ',') > 0",
                &[&q_from, &q_to, &symbol],
            )
            .map_err(|e| format!("Replay news lookup failed: {e}"))?;
        let switches = self
            .store()
            .news_switches()
            .map_err(|e| format!("News switches lookup failed: {e}"))?;
        let mut items: Vec<(chrono::DateTime<chrono::Utc>, i64, NewsRef)> = Vec::new();
        for r in rows {
            let Some(id) = r["id"].as_i64() else {
                continue;
            };
            let source = r["source"].as_str().unwrap_or_default();
            if source_disabled(&switches, source) {
                continue;
            }
            if !symbols_contain(r["symbols"].as_str().unwrap_or_default(), symbol) {
                continue;
            }
            let Some(dt) = r["published_at"]
                .as_str()
                .and_then(crate::replays::parse_broker_time)
            else {
                continue;
            };
            if (from..=to).contains(&dt) {
                let key = r["key"].as_str().unwrap_or_default();
                let headline = r["headline"].as_str().unwrap_or_default();
                let published_at = r["published_at"].as_str().unwrap_or_default();
                let link = r["link"].as_str();
                items.push((
                    dt,
                    id,
                    NewsRef {
                        id,
                        k: news_item_digest(key, headline, published_at, link),
                    },
                ));
            }
        }
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        items.truncate(limit);
        Ok(items.into_iter().map(|(_, _, r)| r).collect())
    }

    pub(crate) fn replay_news_by_ids(
        &self,
        refs: &[NewsRef],
        symbol: &str,
        from: chrono::DateTime<chrono::Utc>,
        to: chrono::DateTime<chrono::Utc>,
        limit: usize,
    ) -> Result<Vec<Value>, String> {
        if refs.is_empty() || limit == 0 {
            return Ok(vec![]);
        }
        let switches = self
            .store()
            .news_switches()
            .map_err(|e| format!("News switches lookup failed: {e}"))?;
        let by_id: std::collections::HashMap<i64, &str> =
            refs.iter().map(|r| (r.id, r.k.as_str())).collect();
        let ids: Vec<i64> = refs.iter().map(|r| r.id).collect();
        let ids_json = json!(ids).to_string();
        let rows = self
            .store()
            .query_json(
                "SELECT id,key,published_at,source,headline,link,symbols FROM news_items
 WHERE id IN (SELECT value FROM json_each(?1))",
                &[&ids_json],
            )
            .map_err(|e| format!("Replay news load failed: {e}"))?;
        let mut items: Vec<(chrono::DateTime<chrono::Utc>, i64, Value)> = Vec::new();
        for mut n in rows {
            let Some(id) = n["id"].as_i64() else {
                continue;
            };
            let Some(&expected_k) = by_id.get(&id) else {
                continue;
            };
            let key = n.remove("key");
            let actual_k = news_item_digest(
                key.as_ref().and_then(Value::as_str).unwrap_or_default(),
                n["headline"].as_str().unwrap_or_default(),
                n["published_at"].as_str().unwrap_or_default(),
                n["link"].as_str(),
            );
            if actual_k != expected_k {
                continue;
            }
            let source = n["source"].as_str().unwrap_or_default();
            if source_disabled(&switches, source) {
                continue;
            }
            let syms_raw = n["symbols"].as_str().unwrap_or_default();
            if !symbols_contain(syms_raw, symbol) {
                continue;
            }
            let Some(dt) = n["published_at"]
                .as_str()
                .and_then(crate::replays::parse_broker_time)
            else {
                continue;
            };
            if !(from..=to).contains(&dt) {
                continue;
            }
            n["symbols"] = json!(
                syms_raw
                    .split(',')
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            );
            n["link"] = n["link"]
                .as_str()
                .and_then(|s| news::safe_link(s, None))
                .map(Value::String)
                .unwrap_or(Value::Null);
            items.push((dt, id, Value::Object(n)));
        }
        items.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
        items.truncate(limit);
        Ok(items.into_iter().map(|(_, _, v)| v).collect())
    }

    pub(crate) fn my_symbols(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        if let Ok(rows) = self.store().query_json(
            "SELECT DISTINCT symbol FROM positions WHERE mode = ?1 AND ABS(shares) > 1e-9 ORDER BY symbol",
            &[&self.mode.as_str()],
        ) {
            out.extend(rows.iter().filter_map(|r| r["symbol"].as_str().map(str::to_string)));
        }
        if let Ok(lists) = self.store().watchlists() {
            for l in lists {
                for i in l.items {
                    if !out.contains(&i.symbol) {
                        out.push(i.symbol);
                    }
                }
            }
        }
        out
    }

    pub(crate) fn keep(&self, items: &[Headline]) -> anyhow::Result<usize> {
        let stamps: Vec<String> = items.iter().map(stamp).collect();
        let rows: Vec<store::NewNews<'_>> = items
            .iter()
            .zip(&stamps)
            .map(|(h, t)| store::NewNews {
                key: &h.key,
                published_at: t,
                source: &h.source,
                headline: &h.headline,
                link: h.link.as_deref(),
                symbols: &h.symbols,
                topics: &h.topics,
            })
            .collect();
        let (fresh, screen_rows) = self
            .store()
            .add_news_pushed(&rows, self.host.engine.now())?;
        if !screen_rows.is_empty() {
            self.push_live_news(items, &screen_rows);
        }
        Ok(fresh)
    }

    fn push_live_news(&self, originals: &[Headline], rows: &[store::NewsRow]) {
        let mut rows: Vec<&store::NewsRow> = rows.iter().collect();
        if rows.len() > PUSHED_MOST {
            rows.sort_by(|a, b| b.published_at.cmp(&a.published_at));
        }
        let new: Vec<(&store::NewsRow, Option<&Headline>)> = rows
            .into_iter()
            .map(|r| {
                let same = |h: &&Headline| {
                    h.source == r.source && h.headline == r.headline && h.link == r.link
                };
                (r, originals.iter().find(same))
            })
            .collect();
        // A burst is cut to its newest, but breaking news is never what is cut.
        let breaking = self.breaking_of(&new);
        let mut room = PUSHED_MOST.saturating_sub(breaking.iter().flatten().count());
        let list: Vec<Value> = new
            .iter()
            .zip(breaking)
            .filter(|(_, breaking)| {
                let fits = breaking.is_some() || room > 0;
                room -= usize::from(breaking.is_none() && fits);
                fits
            })
            .take(PUSHED_MOST)
            .map(|((r, h), breaking)| {
                let key = h.map_or("", |h| h.key.as_str());
                let mut v = json!(r);
                v["src"] = json!(format!(
                    "table news_items, row id={} (source {})",
                    r.id, r.source
                ));
                v["reads"] = json!(reads_word(&r.source, key, r.link.as_deref()));
                v["release"] = json!(crate::no_news::press_release(r));
                if let Some(b) = breaking {
                    v["breaking"] = b;
                }
                v["story"] = json!(crate::no_news::is_story(r));
                v["card"] = json!(crate::no_news::card_stock(r));
                v
            })
            .collect();
        self.news_live.bump_pushed(list.len() as u64);
        let _ = self
            .news_live
            .tx
            .send(json!({"items": list, "at": self.host.now()}));
    }

    /// Says it to every open window at once, over the news connection.
    pub(crate) fn tell_screens(&self, v: Value) {
        let _ = self.news_live.tx.send(v);
    }

    /// What each new headline says as breaking news for this trader, if it is any. Holdings and
    /// the scanner are read only when a headline alone could be.
    fn breaking_of(&self, new: &[(&store::NewsRow, Option<&Headline>)]) -> Vec<Option<Value>> {
        let now = self.host.now();
        if !new
            .iter()
            .any(|(_, h)| h.is_some_and(|h| breaking::may_be(h, now)))
        {
            return vec![None; new.len()];
        }
        let (held, moving) = (self.held_anywhere(), self.scanner_moving(now));
        let picked = self.news_live.picked();
        let found: Vec<_> = {
            let marked = self.news_live.marked.lock();
            let mut marked = marked.unwrap_or_else(|p| p.into_inner());
            new.iter()
                .map(|(row, h)| {
                    let h = (*h)?;
                    let of = breaking::breaking(h, &held, &picked, &moving, &marked, now)?;
                    let earlier = self.headlines_before(row.id, of.0, now);
                    if earlier.iter().any(|e| breaking::told_before(h, e)) {
                        return None;
                    }
                    marked.add(h, now);
                    Some((h, of))
                })
                .collect()
        };
        found
            .into_iter()
            .map(|f| {
                let (h, (symbol, why)) = f?;
                let kind = crate::scanner::view::catalyst_kind(&h.headline);
                let mut v = json!({"symbol": symbol, "why": why, "kind": kind});
                if let Some(c) = self.scanner_change(symbol, now) {
                    v["change"] = json!(c);
                }
                Some(v)
            })
            .collect()
    }

    /// The headlines on `symbol` kept before row `id`, from any source, of the last six hours.
    fn headlines_before(
        &self,
        id: i64,
        symbol: &str,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Vec<String> {
        let since =
            (now - chrono::Duration::hours(6)).to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let named = format!(",{symbol},");
        self.store()
            .query_json(HEADLINES_BEFORE_SQL, &[&since, &id, &named])
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r["headline"].as_str().map(str::to_string))
            .collect()
    }

    pub fn take_feed(&self, feed: &Feed, body: Result<String, String>) {
        let known = self.known_and_scanner_symbols();
        let read = body.and_then(|b| read_feed(feed, &b, &known));
        if let Some(line) = self.take_feed_read(feed, read) {
            self.host.notify(&line);
        }
    }

    pub async fn take_feed_off(&self, feed: &'static Feed, body: Result<String, String>) {
        let known = self.known_and_scanner_symbols();
        let read = match body {
            Ok(b) => match sec_parse(move || Ok(read_feed(feed, &b, &known))).await {
                Ok(r) => r,
                Err(e) => Err(format!(
                    "{}: {}",
                    feed.code,
                    e.replace("the document", "the feed")
                )),
            },
            Err(e) => Err(e),
        };
        if let Some(line) = self.take_feed_read(feed, read) {
            let host = self.host.clone();
            let _ = tokio::task::spawn_blocking(move || host.notify(&line)).await;
        }
    }

    fn take_feed_read(&self, feed: &Feed, read: Result<FeedRead, String>) -> Option<String> {
        let (ok, detail, n) = match read {
            Ok(FeedRead {
                items: read,
                cut,
                halts,
            }) => {
                // First: a store that cannot keep the rows must not hold up the halts on screen.
                let told = halts
                    .and_then(|list| {
                        let now = self.host.now();
                        let mut held = self.halts.lock().expect("halts");
                        held.read(list, cut, now);
                        held.problem(now)
                    })
                    .unwrap_or_default();
                let items = remember_summaries(feed.code, read, &feed_summary_from(feed));
                match self.keep(&items) {
                    Ok(_) => {
                        if feed.code == "NASDAQ-HALTS" {
                            self.looks_for_halts(&items);
                        }
                        (true, told, items.len())
                    }
                    Err(e) => (false, format!("could not be stored: {e}"), 0),
                }
            }
            Err(e) => {
                if feed.kind == news::FeedKind::NasdaqHalts {
                    self.halts
                        .lock()
                        .expect("halts")
                        .failed(&e, self.host.now());
                }
                (false, e, 0)
            }
        };
        let _ = self.store().set_news_source(
            feed.code,
            feed.name,
            "feed",
            &format!("{} ({})", feed.terms, feed.terms_url),
            ok,
            &detail,
            n,
        );
        if feed.kind != news::FeedKind::NasdaqHalts {
            return None;
        }
        let down = self.store().mark(HALTS_DOWN_MARK).ok()?.is_some();
        let now = self.host.now();
        // Down is when the screen calls the list old, never one read that failed.
        let out = self.halts.lock().expect("halts").out_since(now);
        let at = |t| {
            let (_, t) = engine::calendar::ny(t);
            t.format("%-I:%M %p").to_string().to_lowercase()
        };
        let line = match (out, down) {
            (Some(since), false) => format!(
                "The Nasdaq trade-halts feed is down since {} New York: {detail}. Halts on your symbols are not looked for until it is back; it is read again every minute.",
                at(since)
            ),
            (None, true) if ok => {
                format!(
                    "The trade-halts feed is back: {n} halts read ({} New York).",
                    at(now)
                )
            }
            _ => return None,
        };
        let mark = out.map(|_| now.to_rfc3339());
        self.store()
            .set_mark(HALTS_DOWN_MARK, mark.as_deref())
            .ok()
            .map(|_| line)
    }

    pub async fn ibkr_round(
        &self,
        providers: Option<Vec<broker::NewsProvider>>,
    ) -> Option<Vec<broker::NewsProvider>> {
        let list = match providers.filter(|p| !p.is_empty()) {
            Some(p) => p,
            None => match self
                .read("news providers", self.host.engine.news_providers())
                .await
            {
                Ok(p) => p,
                Err(e) => {
                    let _ = self.store().set_news_source(
                        IBKR_SOURCE,
                        "Interactive Brokers news (through the Gateway)",
                        "ibkr",
                        "the account's API news providers",
                        false,
                        &format!("the Gateway cannot serve news now: {e}"),
                        0,
                    );
                    return None;
                }
            },
        };
        let off: Vec<String> = self
            .store()
            .news_switches()
            .unwrap_or_default()
            .into_iter()
            .filter(|(_, (on, _, _))| !on)
            .map(|(c, _)| c)
            .collect();
        let codes: Vec<String> = list
            .iter()
            .filter(|p| !off.contains(&p.code))
            .map(|p| p.code.clone())
            .collect();
        for p in list.iter().filter(|p| off.contains(&p.code)) {
            let _ = self.store().set_news_source(
                &format!("IBKR:{}", p.code),
                &news::clean_text(&p.name),
                "ibkr",
                "listed by the Gateway as one of the account's API news providers",
                false,
                "switched off on Setup; not read",
                0,
            );
        }
        if codes.is_empty() {
            let _ = self.store().set_news_source(
                IBKR_SOURCE,
                "Interactive Brokers news (through the Gateway)",
                "ibkr",
                "the account's API news providers",
                false,
                if list.is_empty() {
                    "the Gateway lists no news provider for this account"
                } else {
                    "every provider is switched off on Setup"
                },
                0,
            );
            return Some(list);
        }
        let known = self.my_symbols();
        let tag_known = self.known_and_scanner_symbols();
        let lists = self.store().watchlists().unwrap_or_default();
        let option_or_future = |s: &str| {
            lists
                .iter()
                .flat_map(|l| l.items.iter())
                .any(|i| i.symbol == s && (i.kind == "option" || i.kind == "future"))
        };
        let mine: Vec<String> = known
            .iter()
            .filter(|s| symbol_ok(s) && !option_or_future(s))
            .cloned()
            .collect();
        let scanner_syms: Vec<String> = self
            .scanner_visible_news_symbols(false)
            .into_iter()
            .filter(|s| symbol_ok(s) && !option_or_future(s))
            .collect();
        let symbols = fill_round_symbols(&mine, &scanner_syms, IBKR_SYMBOLS_MAX);
        let yours = symbols.iter().filter(|s| mine.contains(s)).count();
        let mut per: HashMap<String, usize> = HashMap::new();
        let (mut read, mut old) = (0, 0);
        let (mut asked, mut failed) = (0, 0);
        let mut problems = vec![];
        let oldest = self.host.now() - chrono::Duration::days(store::NEWS_KEEP_DAYS);
        for s in &symbols {
            if engine::calendar::gateway_quiet(self.host.now()) {
                break;
            }
            let ask = self.host.engine.news(s, &codes, IBKR_PER_SYMBOL, IBKR_DAYS);
            let r = self
                .read("news", async {
                    if engine::calendar::gateway_quiet(self.host.now()) {
                        anyhow::bail!("{QUIET_MARK}");
                    }
                    ask.await
                })
                .await;
            if r.as_ref().is_err_and(|e| e.contains(QUIET_MARK)) {
                break;
            }
            asked += 1;
            self.note_minute(IBKR_VENDOR);
            failed += usize::from(r.is_err());
            match r {
                Ok(hs) => {
                    self.note_scanner_news_checked(s, "IBKR", self.host.now());
                    let items: Vec<Headline> = hs
                        .iter()
                        .filter_map(|h| {
                            news::ibkr_headline(
                                &h.provider,
                                &h.article_id,
                                h.unix,
                                &h.headline,
                                s,
                                &tag_known,
                            )
                        })
                        .collect();
                    read += items.len();
                    let (items, too_old): (Vec<Headline>, Vec<Headline>) =
                        items.into_iter().partition(|h| h.published_at >= oldest);
                    old += too_old.len();
                    let mut sources: Vec<&str> = items.iter().map(|h| h.source.as_str()).collect();
                    sources.sort();
                    sources.dedup();
                    for src in sources {
                        let one: Vec<Headline> =
                            items.iter().filter(|h| h.source == src).cloned().collect();
                        match self.keep(&one) {
                            Ok(n) => *per.entry(src.to_string()).or_default() += n,
                            Err(e) => {
                                problems.push(format!("{s}: could not be stored: {e}"));
                                break;
                            }
                        }
                    }
                }
                Err(e) => problems.push(format!("{s}: {e}")),
            }
        }
        self.count_calls(IBKR_VENDOR, asked, failed);
        let quiet = asked < symbols.len();
        let all_failed = asked > 0 && problems.len() == asked;
        for p in list.iter().filter(|p| codes.contains(&p.code)) {
            let code = format!("IBKR:{}", p.code);
            let _ = self.store().set_news_source(
                &code,
                &news::clean_text(&p.name),
                "ibkr",
                "listed by the Gateway as one of the account's API news providers",
                !all_failed,
                if all_failed {
                    "no headline could be read"
                } else {
                    ""
                },
                per.get(&code).copied().unwrap_or(0),
            );
        }
        let _ = self.store().set_news_source(
            IBKR_SOURCE,
            "Interactive Brokers news (through the Gateway)",
            "ibkr",
            "the account's API news providers, every one the Gateway lists unless switched off on Setup",
            !all_failed,
            &if all_failed {
                format!("the Gateway cannot serve news now: {}", problems[0])
            } else {
                let mine_asked = yours.min(asked);
                let new: usize = per.values().sum();
                let mut d = format!(
                    "{asked} symbols asked ({mine_asked} yours, {} the market's) · {read} headlines read, {new} new, {old} older than 30 days",
                    asked - mine_asked
                );
                if !problems.is_empty() {
                    d += &format!(
                        " · {} of {asked} symbols could not be read (first: {})",
                        problems.len(),
                        problems[0]
                    );
                }
                if quiet {
                    d += &format!(
                        " · stopped after {asked} of {} symbols: the Gateway's quiet minutes",
                        symbols.len()
                    );
                }
                d
            },
            per.values().sum(),
        );
        (!all_failed).then_some(list)
    }
}

pub const BIGDATA_SOURCE: &str = "BIGDATA";
const BIGDATA_NAME: &str = "Bigdata.com news (the US market, and what is held or watched)";
const BIGDATA_TERMS: &str = "Your Bigdata.com subscription (api.bigdata.com)";
pub const BIGDATA_DAY_CREDITS: f64 = 150.0;
pub const BIGDATA_PRICES: &[(&str, f64)] = &[
    ("web", 0.0008),
    ("premium_news", 0.0096),
    ("corporate_communications", 0.0036),
    ("regulatory_filings", 0.001),
    ("podcasts", 0.0074),
    ("earnings_transcripts", 0.0066),
    ("expert_interviews", 0.0098),
    ("investment_research", 0.0098),
    ("knowledge_graph", 0.0022),
    ("corporate_fundamentals", 0.001),
];
const BIGDATA_MINE_DAYS: i64 = 3;
const BIGDATA_MARKET_DAYS: i64 = 1;
const BIGDATA_PER_SEARCH: usize = 10;
const BIGDATA_LOOK_CHUNKS: usize = 15;
pub const BIGDATA_KEEP_FEED: usize = 12;
pub const BIGDATA_KEEP_LOOK: usize = 20;
pub const BIGDATA_MARKET_ASK: &str =
    "US stock market news today: Wall Street, S&P 500, Nasdaq, Dow";
pub const BIGDATA_NAMES: &[(&str, &str)] = &[
    ("GLD", "Gold price"),
    ("GLDM", "Gold price"),
    ("QQQ", "Nasdaq 100 QQQ"),
    ("QQQM", "Nasdaq 100 QQQ"),
    ("XLC", "Communication services sector XLC"),
    ("XLY", "Consumer discretionary sector XLY"),
    ("BIL", "Treasury bills BIL"),
    ("SPY", "S&P 500 SPY"),
];

pub const BIGDATA_LOOK_CREDITS: f64 = 300.0;
pub const BIGDATA_LOOK_USUAL: f64 = 20.0;
const FEED_UNIT: &str = "credits";
pub(crate) const LOOK_UNIT: &str = "credits, look";
const LOOK_AGAIN_SECS: i64 = 60;
const NOT_NEWS: &[&str] = &[
    "FILING",
    "TRANSCRIPT",
    "TRANSCRIPT-PRESENTATION",
    "INVESTMENT-RESEARCH",
];

static BIGDATA_TURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static LOOKED: std::sync::Mutex<Vec<(String, chrono::DateTime<chrono::Utc>)>> =
    std::sync::Mutex::new(Vec::new());

pub fn bigdata_round_body(ask: &BigdataAsk, end: chrono::DateTime<chrono::Utc>) -> Value {
    let days = if ask.market {
        BIGDATA_MARKET_DAYS
    } else {
        BIGDATA_MINE_DAYS
    };
    crate::vendors::news_body(&ask.words, end, days, BIGDATA_PER_SEARCH, true)
}

pub fn bigdata_look_body(words: &str, end: chrono::DateTime<chrono::Utc>) -> Value {
    crate::vendors::news_body(words, end, BIGDATA_MINE_DAYS, BIGDATA_LOOK_CHUNKS, false)
}

pub fn bigdata_asks(symbols: &[String]) -> Vec<(String, Vec<String>)> {
    let mut out: Vec<(String, Vec<String>)> = vec![];
    for s in symbols {
        let name = BIGDATA_NAMES
            .iter()
            .find(|(k, _)| k == s)
            .map(|(_, n)| n.to_string())
            .unwrap_or_else(|| format!("{s} stock"));
        let q = format!("{name} news");
        match out.iter_mut().find(|(x, _)| *x == q) {
            Some((_, syms)) => syms.push(s.clone()),
            None => out.push((q, vec![s.clone()])),
        }
    }
    out
}

pub fn bigdata_price(kind: &str) -> f64 {
    let kind = kind.to_ascii_lowercase().replace('-', "_");
    BIGDATA_PRICES.iter().find(|p| p.0 == kind).map_or_else(
        || BIGDATA_PRICES.iter().map(|p| p.1).fold(0.0, f64::max),
        |p| p.1,
    )
}

pub fn bigdata_credits(usage: &Value) -> f64 {
    bigdata_token_credits(usage).unwrap_or(0.0)
}

pub fn bigdata_token_credits(usage: &Value) -> Option<f64> {
    let mut out = None;
    for (k, v) in usage.as_object().into_iter().flatten() {
        let k = k.to_ascii_lowercase();
        let kind = match k.strip_suffix("_tokens") {
            Some(kind) => kind,
            None if BIGDATA_PRICES.iter().any(|p| p.0 == k) => k.as_str(),
            None => continue,
        };
        if kind.is_empty() || kind.split('_').any(|w| w == "total" || w == "all") {
            continue;
        }
        if let Some(n) = v.as_f64().filter(|n| n.is_finite() && *n >= 0.0) {
            *out.get_or_insert(0.0) += n * bigdata_price(kind);
        }
    }
    out
}

pub fn bigdata_every(now: chrono::DateTime<chrono::Utc>) -> Duration {
    use chrono::Timelike;
    let (d, t) = engine::calendar::ny(now);
    let trading = engine::calendar::is_trading_day(d);
    if trading && (7..18).contains(&t.hour()) {
        return Duration::from_secs(3600);
    }
    let open_day = if trading && t.hour() < 7 {
        Some(d)
    } else {
        engine::calendar::next_trading_day(d)
    };
    let four = Duration::from_secs(4 * 3600);
    open_day
        .map(|o| engine::calendar::ny_time(o, 7, 0) - now)
        .and_then(|x| x.to_std().ok())
        .map_or(four, |x| x.clamp(Duration::from_secs(60), four))
}

#[derive(Debug, Clone)]
pub struct BigdataAsk {
    pub words: String,
    pub symbols: Vec<String>,
    pub market: bool,
}

pub fn bigdata_time(s: &str) -> Option<chrono::DateTime<chrono::Utc>> {
    let t = s.trim();
    if let Ok(d) = chrono::DateTime::parse_from_rfc3339(t) {
        return Some(d.with_timezone(&chrono::Utc));
    }
    chrono::NaiveDateTime::parse_from_str(t, "%Y-%m-%dT%H:%M:%S%.f")
        .ok()
        .map(|n| n.and_utc())
}

#[derive(Debug, Default)]
pub struct BigdataRead {
    pub items: Vec<Headline>,
    pub not_news: usize,
    pub unread: usize,
    pub past_most: usize,
    pub passages: Vec<(String, String)>,
}

pub fn bigdata_headlines(
    v: &Value,
    ask: &BigdataAsk,
    known: &[String],
    most: usize,
) -> BigdataRead {
    let topics: &[&str] = if ask.market { &[news::MARKETS] } else { &[] };
    let mut out = BigdataRead::default();
    for x in v["results"].as_array().into_iter().flatten() {
        let kind = x["document_type"]
            .as_str()
            .or(x["document_type"]["type"].as_str());
        if kind.is_some_and(|k| NOT_NEWS.iter().any(|n| k.eq_ignore_ascii_case(n))) {
            out.not_news += 1;
            continue;
        }
        let headline = news::clean_text(x["headline"].as_str().unwrap_or(""));
        let at = x["timestamp"].as_str().and_then(bigdata_time);
        let (false, Some(at)) = (headline.is_empty(), at) else {
            out.unread += 1;
            continue;
        };
        let passage = x["chunks"][0]["text"].as_str().unwrap_or("");
        let mut symbols = news::symbols_in(&format!("{headline} {passage}"), known);
        symbols.extend(ask.symbols.iter().cloned());
        symbols.sort();
        symbols.dedup();
        let key = format!(
            "BIGDATA|{}|{}",
            engine::calendar::ny(at).0,
            headline.to_lowercase()
        );
        if out.items.iter().any(|h| h.key == key) {
            continue;
        }
        if let Some(p) = news::summary_of(passage, &headline) {
            out.passages.push((key.clone(), p));
        }
        // An ask for several stocks does not say which of them a story is on.
        let listed = if ask.symbols.len() == 1 {
            &ask.symbols[..]
        } else {
            &[]
        };
        out.items.push(Headline {
            published_at: at,
            source: BIGDATA_SOURCE.into(),
            about: news::about(&headline, &symbols, listed),
            topics: news::topics_for(&headline, topics),
            link: x["url"].as_str().and_then(|u| news::safe_link(u, None)),
            symbols,
            key,
            headline,
        });
    }
    out.items.sort_by_key(|h| std::cmp::Reverse(h.published_at));
    out.past_most = out.items.len().saturating_sub(most);
    out.items.truncate(most);
    out.passages
        .retain(|(k, _)| out.items.iter().any(|h| &h.key == k));
    out
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub fn bigdata_spent_today(&self) -> f64 {
        self.spent_today(FEED_UNIT)
    }

    pub fn bigdata_looks_spent_today(&self) -> f64 {
        self.spent_today(LOOK_UNIT)
    }

    pub fn bigdata_looks_spent_checked(&self) -> Result<f64, String> {
        self.spent_checked(LOOK_UNIT)
    }

    fn spent_today(&self, unit: &str) -> f64 {
        self.spent_checked(unit).unwrap_or(0.0)
    }

    fn spent_checked(&self, unit: &str) -> Result<f64, String> {
        let day = engine::calendar::ny(self.host.now()).0.to_string();
        self.fault("usage read").map_err(|e| e.to_string())?;
        self.store()
            .query_json(
                "SELECT COALESCE(SUM(units), 0) AS c FROM vendor_usage WHERE vendor = 'bigdata' AND unit = ?1 AND message_id = 0 AND day = ?2",
                &[&unit, &day],
            )
            .map_err(|e| e.to_string())?
            .first()
            .and_then(|x| x["c"].as_f64())
            .ok_or_else(|| "no sum came back".to_string())
    }

    pub(crate) fn store_bigdata(
        &self,
        ask: &BigdataAsk,
        v: &Value,
        unit: &str,
    ) -> anyhow::Result<(BigdataRead, usize, f64)> {
        let day = engine::calendar::ny(self.host.now()).0.to_string();
        let credits = match bigdata_token_credits(&v["usage"]) {
            Some(c) => c,
            None if unit == LOOK_UNIT => BIGDATA_LOOK_USUAL,
            None => 0.0,
        };
        self.fault("usage write")?;
        self.store()
            .add_vendor_usage(&day, "bigdata", credits, unit, 0)?;
        let most = if unit == LOOK_UNIT {
            BIGDATA_KEEP_LOOK
        } else {
            BIGDATA_KEEP_FEED
        };
        let r = bigdata_headlines(v, ask, &self.my_symbols(), most);
        let fresh = self.keep(&r.items)?;
        remember(
            BIGDATA_SOURCE,
            r.passages
                .iter()
                .map(|(k, p)| (k.clone(), (p.clone(), BIGDATA_PASSAGE_FROM.to_string()))),
        );
        Ok((r, fresh, credits))
    }

    pub fn bigdata_look(
        &self,
        symbol: &str,
        search: impl FnOnce(Value) -> Result<Value, String>,
    ) -> (String, bool) {
        let now = self.host.now();
        {
            let mut looked = LOOKED.lock().unwrap_or_else(|p| p.into_inner());
            if let Some((_, at)) = looked.iter().find(|(s, _)| s == symbol)
                && (now - *at).num_seconds().abs() < LOOK_AGAIN_SECS
            {
                return (
                    format!("Looked at {symbol} under a minute ago: shown as it is."),
                    false,
                );
            }
            looked.retain(|(s, _)| s != symbol);
            looked.push((symbol.to_string(), now));
        }
        let d = self.look_once(symbol, search);
        if !d.searched {
            LOOKED
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .retain(|(s, _)| s != symbol);
        }
        let words = match (&d.held, &d.failed) {
            (Some(why), _) => {
                let mut x = why.clone();
                if let Some(c) = x.get_mut(0..1) {
                    c.make_ascii_uppercase();
                }
                format!("{x}; not asked.")
            }
            (None, Some(e)) if d.credits > 0.0 => format!(
                "Bigdata.com could not be read: {e} (counted as {:.0} credits: Bigdata may have billed it)",
                d.credits
            ),
            (None, Some(e)) => format!("Bigdata.com could not be read: {e}"),
            _ => format!(
                "{} headline{} · {:.0} credits",
                d.items,
                if d.items == 1 { "" } else { "s" },
                d.credits
            ),
        };
        (words, d.searched)
    }

    pub fn bigdata_held_back(&self) -> Option<String> {
        if let Some(why) = self.bigdata_broken() {
            return Some(why);
        }
        let spent = match self.spent_checked(FEED_UNIT) {
            Ok(s) => s,
            Err(e) => {
                return Some(format!(
                    "today's credits cannot be read from the store ({e}), so nothing is asked"
                ));
            }
        };
        (spent >= BIGDATA_DAY_CREDITS).then(|| {
            format!(
                "today's {BIGDATA_DAY_CREDITS:.0} credits are spent ({spent:.1}); asked again tomorrow"
            )
        })
    }

    pub fn take_bigdata_answer(
        &self,
        ask: &BigdataAsk,
        answer: Result<Value, String>,
    ) -> (bool, usize, String) {
        let what = if ask.market {
            "the market".to_string()
        } else {
            ask.words.trim_end_matches(" news").to_string()
        };
        let v = match answer {
            Err(e) => return (false, 0, format!("{what}: could not be read: {e}")),
            Ok(v) => v,
        };
        match self.store_bigdata(ask, &v, FEED_UNIT) {
            Err(e) => {
                self.usage_broke(&e.to_string());
                (false, 0, format!("{what}: could not be stored: {e}"))
            }
            Ok((r, fresh, _)) => {
                let mut p = format!("{what}: {} ({fresh} new)", r.items.len());
                if r.not_news > 0 {
                    p.push_str(&format!(", {} not news", r.not_news));
                }
                if r.unread > 0 {
                    p.push_str(&format!(", {} could not be read", r.unread));
                }
                if r.past_most > 0 {
                    p.push_str(&format!(", {} older not kept", r.past_most));
                }
                (true, r.items.len(), p)
            }
        }
    }

    pub fn set_bigdata_state(
        &self,
        answers: Vec<(bool, usize, String)>,
        held_back: Option<String>,
    ) {
        let ok = answers.is_empty() || answers.iter().any(|a| a.0);
        let stored = answers.iter().map(|a| a.1).sum();
        let mut parts: Vec<String> = answers.into_iter().map(|a| a.2).collect();
        parts.extend(held_back);
        let _ = self.store().set_news_source(
            BIGDATA_SOURCE,
            BIGDATA_NAME,
            "bigdata",
            BIGDATA_TERMS,
            ok,
            &parts.join(" · "),
            stored,
        );
    }

    pub async fn bigdata_round(&self) {
        let Ok(env) = station_core::Env::load(&self.root) else {
            return;
        };
        let Some(b) = crate::vendors::Bigdata::from_env(&env) else {
            return;
        };
        let off = !self
            .store()
            .news_switches()
            .unwrap_or_default()
            .get(BIGDATA_SOURCE)
            .is_some_and(|x| x.0);
        if off {
            let _ = self.store().set_news_source(
                BIGDATA_SOURCE,
                BIGDATA_NAME,
                "bigdata",
                BIGDATA_TERMS,
                false,
                "off until switched on on Setup; not read",
                0,
            );
            return;
        }
        let mut asks = vec![BigdataAsk {
            words: BIGDATA_MARKET_ASK.into(),
            symbols: vec![],
            market: true,
        }];
        let mine = bigdata_asks(&self.my_symbols());
        if !mine.is_empty() {
            let turn = BIGDATA_TURN.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let (words, symbols) = mine[turn % mine.len()].clone();
            asks.push(BigdataAsk {
                words,
                symbols,
                market: false,
            });
        }
        let b = Arc::new(b);
        let mut answers = vec![];
        let mut held_back = None;
        for ask in asks {
            if let Some(why) = self.bigdata_held_back() {
                held_back = Some(why);
                break;
            }
            let (b, body) = (Arc::clone(&b), bigdata_round_body(&ask, self.host.now()));
            let r = tokio::task::spawn_blocking(move || b.news_search(body))
                .await
                .unwrap_or_else(|_| Err("the search did not finish".into()));
            answers.push(self.take_bigdata_answer(&ask, r));
        }
        self.set_bigdata_state(answers, held_back);
    }
}

struct FeedRead {
    items: Vec<(Headline, Option<String>)>,
    cut: bool,
    halts: Option<news::HaltList>,
}

fn read_feed(feed: &Feed, b: &str, known: &[String]) -> Result<FeedRead, String> {
    let (fit, cut) = news::feed_fit(feed, b).map_err(|e| e.to_string())?;
    if feed.kind == news::FeedKind::NasdaqHalts {
        let list = news::parse_halts(feed, &fit, cut).map_err(|e| e.to_string())?;
        return Ok(FeedRead {
            items: list.rows.iter().map(|h| (h.headline(feed), None)).collect(),
            cut,
            halts: Some(list),
        });
    }
    let items = news::parse_feed_with_summaries(feed, &fit, known).map_err(|e| e.to_string())?;
    Ok(FeedRead {
        items,
        cut,
        halts: None,
    })
}

fn fetch(url: &str) -> Result<String, String> {
    let feed = FEEDS.iter().find(|f| f.url == url);
    let cap = feed.map_or(news::FEED_MAX_BYTES, news::feed_max_bytes);
    let partly = feed.is_some_and(|f| f.kind == news::FeedKind::NasdaqHalts);
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(20))
        .redirects(3)
        .build();
    let resp = agent
        .get(url)
        .set("user-agent", USER_AGENT)
        .set("accept", "application/rss+xml, application/xml, text/xml")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            ureq::Error::Transport(t) => format!("no connection ({})", t.kind()),
        })?;
    let fin = resp.get_url().to_string();
    if !fin.to_ascii_lowercase().starts_with("https://") || !news::same_site(&fin, url) {
        return Err("the feed redirected off its own site or to plain http; not read".into());
    }
    let mut buf = Vec::new();
    resp.into_reader()
        .take(cap as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|e| format!("reading the answer: {e}"))?;
    if buf.len() > cap && !partly {
        return Err("the answer was larger than a feed should be".into());
    }
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

pub type RoundRun = std::pin::Pin<Box<dyn std::future::Future<Output = Duration> + Send>>;
pub type Round<P, M> = Arc<dyn Fn(App<P, M>) -> RoundRun + Send + Sync>;

pub fn round<P, M, F, R>(f: F) -> Round<P, M>
where
    P: OrderPort,
    M: Messenger + Clone,
    F: Fn(App<P, M>) -> R + Send + Sync + 'static,
    R: std::future::Future<Output = Duration> + Send + 'static,
{
    Arc::new(move |a| -> RoundRun { Box::pin(f(a)) })
}

pub struct Parts<P: OrderPort, M: Messenger + Clone> {
    pub fetch: fn(&str) -> Result<String, String>,
    pub finnhub: Round<P, M>,
    pub sec: Round<P, M>,
    pub sec_feed: Round<P, M>,
    pub wirealpha: Round<P, M>,
    pub marketnews: Round<P, M>,
    pub alpaca: Round<P, M>,
    pub least: Duration,
    pub look: Duration,
}

pub const START_WAIT: Duration = Duration::from_secs(20);
const HALTS_DOWN_MARK: &str = "news_halts_down";
const DUE_MARK: &str = "news_due";
const DUE_MOST: Duration = Duration::from_secs(6 * 3600);
pub const FINNHUB_REFUSED_WAIT: Duration = DUE_MOST;
pub const DUE_LOOK: Duration = Duration::from_secs(30);
pub const USUAL_MOST: Duration = SEC_EVERY;

struct Ended(Vec<tokio::task::JoinHandle<()>>);

impl Drop for Ended {
    fn drop(&mut self) {
        for t in &self.0 {
            t.abort();
        }
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn due_mark(&self, vendor: &str) -> Option<Option<String>> {
        self.store().mark(&format!("{DUE_MARK}|{vendor}")).ok()
    }

    fn left_of(&self, kept: &str) -> Option<Duration> {
        let t = chrono::DateTime::parse_from_rfc3339(kept).ok()?;
        Some(
            (t.with_timezone(&chrono::Utc) - self.host.now())
                .to_std()
                .unwrap_or_default()
                .min(DUE_MOST),
        )
    }

    pub fn first_wait(&self, vendor: &str, least: Duration) -> Duration {
        match self.due_mark(vendor) {
            None => USUAL_MOST,
            Some(None) => Duration::ZERO,
            Some(Some(kept)) => self.left_of(&kept).unwrap_or(USUAL_MOST),
        }
        .max(least)
    }

    pub fn set_due(&self, vendor: &str, wait: Duration) -> Option<String> {
        let at =
            (self.host.now() + chrono::Duration::from_std(wait).unwrap_or_default()).to_rfc3339();
        self.store()
            .set_mark(&format!("{DUE_MARK}|{vendor}"), Some(&at))
            .ok()
            .map(|_| at)
    }

    fn due_not_kept(&self, vendor: &str, wait: Duration) {
        let d = format!(
            "the store could not keep when this source may next ask; it waits {} all the same",
            minutes_words(wait)
        );
        match vendor {
            FINNHUB_VENDOR => self.finnhub_state(false, &d, 0),
            SEC_VENDOR => self.sec_state(false, &d, 0),
            SEC_FEED_VENDOR => self.sec_feed_state(false, &d, 0),
            WIREALPHA_VENDOR => self.press_state(&WIREALPHA, false, &d, 0),
            MARKETNEWS_VENDOR => self.press_state(&MARKETNEWS, false, &d, 0),
            ALPACA_VENDOR => self.press_state(&ALPACA, false, &d, 0),
            _ => {}
        }
    }

    fn round_fault(&self, vendor: &str, every: Duration) {
        let d = format!(
            "the round stopped on a fault in this program; started again in {}",
            minutes_words(every)
        );
        match vendor {
            FINNHUB_VENDOR => self.finnhub_state(false, &d, 0),
            SEC_VENDOR => self.sec_state(false, &d, 0),
            SEC_FEED_VENDOR => self.sec_feed_state(false, &d, 0),
            WIREALPHA_VENDOR => self.press_state(&WIREALPHA, false, &d, 0),
            MARKETNEWS_VENDOR => self.press_state(&MARKETNEWS, false, &d, 0),
            ALPACA_VENDOR => self.press_state(&ALPACA, false, &d, 0),
            _ => {}
        }
    }

    pub fn finnhub_test_passed(&self) {
        if self.first_wait(FINNHUB_VENDOR, Duration::ZERO) > FINNHUB_EVERY {
            self.set_due(FINNHUB_VENDOR, START_WAIT);
        }
    }
}

fn ends<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    d: Duration,
) -> chrono::DateTime<chrono::Utc> {
    app.host.now() + chrono::Duration::from_std(d).unwrap_or_default()
}

async fn wait_due<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    vendor: &str,
    until: &mut chrono::DateTime<chrono::Utc>,
    known: &mut Option<String>,
    look: Duration,
) {
    loop {
        let mut kept_left = Duration::ZERO;
        if let Some(Some(kept)) = app.due_mark(vendor)
            && let Some(left) = app.left_of(&kept)
        {
            if known.as_deref() != Some(kept.as_str()) {
                *until = ends(app, left);
                *known = Some(kept);
            }
            kept_left = left;
        }
        let left = (*until - app.host.now())
            .to_std()
            .unwrap_or_default()
            .max(kept_left);
        if left.is_zero() {
            return;
        }
        tokio::time::sleep(left.min(look)).await;
    }
}

async fn rounds<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    vendor: &'static str,
    every: Duration,
    least: Duration,
    look: Duration,
    round: Round<P, M>,
) {
    let mut known = app.due_mark(vendor).flatten();
    let mut until = ends(&app, app.first_wait(vendor, least));
    let mut said = false;
    loop {
        wait_due(&app, vendor, &mut until, &mut known, look).await;
        if let Some(kept) = app.set_due(vendor, every) {
            known = Some(kept);
        }
        let wait = match Caught(round(Arc::clone(&app))).await {
            Some(wait) => wait,
            None => {
                app.round_fault(vendor, every);
                every
            }
        };
        until = ends(&app, wait);
        match app.set_due(vendor, wait) {
            Some(kept) => {
                known = Some(kept);
                said = false;
            }
            None if !said => {
                app.due_not_kept(vendor, wait);
                said = true;
            }
            None => {}
        }
    }
}

struct Caught(RoundRun);

impl std::future::Future for Caught {
    type Output = Option<Duration>;

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Duration>> {
        use std::task::Poll;
        let polled =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.0.as_mut().poll(cx)));
        match polled {
            Ok(Poll::Ready(wait)) => Poll::Ready(Some(wait)),
            Ok(Poll::Pending) => Poll::Pending,
            Err(_) => Poll::Ready(None),
        }
    }
}

pub async fn run<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: App<P, M>) {
    run_with(
        app,
        Parts {
            fetch,
            finnhub: round(|a: App<P, M>| async move { a.finnhub_round().await }),
            sec: round(|a: App<P, M>| async move { a.sec_round().await }),
            sec_feed: round(|a: App<P, M>| async move { a.sec_feed_round().await }),
            wirealpha: round(|a: App<P, M>| async move { a.wirealpha_round().await }),
            marketnews: round(|a: App<P, M>| async move { a.marketnews_round().await }),
            alpaca: round(|a: App<P, M>| async move { a.alpaca_round().await }),
            least: START_WAIT,
            look: DUE_LOOK,
        },
    )
    .await;
}

async fn read_and_take<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    f: &'static Feed,
    fetch: fn(&str) -> Result<String, String>,
) {
    let body = tokio::task::spawn_blocking(move || fetch(f.url))
        .await
        .unwrap_or_else(|_| Err("the read did not finish".into()));
    app.count_call(&format!("feed:{}", f.code), body.is_ok());
    app.take_feed_off(f, body).await;
}

/// The trade-halts list by itself, so no other source's round holds it up. Its terms allow one ask a
/// minute: the next time it may be asked is kept before each ask and after it, and a restart waits it out.
async fn halts_loop<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    f: &'static Feed,
    fetch: fn(&str) -> Result<String, String>,
) {
    let every = Duration::from_secs(f.every_secs);
    tokio::time::sleep(app.first_wait(f.code, Duration::ZERO).min(every)).await;
    loop {
        app.set_due(f.code, every);
        let one = Arc::clone(&app);
        let _ = Caught(Box::pin(async move {
            read_and_take(&one, f, fetch).await;
            every
        }))
        .await;
        // From the end of a read, good or failed: never two asks within the minute.
        app.set_due(f.code, every);
        tokio::time::sleep(every).await;
    }
}

pub async fn run_with<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    parts: Parts<P, M>,
) {
    let _ = app.store().news_cleanup();
    let halts = FEEDS
        .iter()
        .find(|f| f.kind == news::FeedKind::NasdaqHalts)
        .expect("the halts feed");
    let _outside = Ended(vec![
        tokio::spawn(halts_loop(Arc::clone(&app), halts, parts.fetch)),
        tokio::spawn(rounds(
            Arc::clone(&app),
            FINNHUB_VENDOR,
            FINNHUB_EVERY,
            parts.least,
            parts.look,
            parts.finnhub,
        )),
        tokio::spawn(rounds(
            Arc::clone(&app),
            SEC_VENDOR,
            SEC_EVERY,
            parts.least,
            parts.look,
            parts.sec,
        )),
        tokio::spawn(rounds(
            Arc::clone(&app),
            SEC_FEED_VENDOR,
            SEC_FEED_EVERY,
            parts.least,
            parts.look,
            parts.sec_feed,
        )),
        tokio::spawn(rounds(
            Arc::clone(&app),
            WIREALPHA_VENDOR,
            WIREALPHA_EVERY,
            parts.least,
            parts.look,
            parts.wirealpha,
        )),
        tokio::spawn(rounds(
            Arc::clone(&app),
            MARKETNEWS_VENDOR,
            WIREALPHA_EVERY,
            parts.least,
            parts.look,
            parts.marketnews,
        )),
        tokio::spawn(rounds(
            Arc::clone(&app),
            ALPACA_VENDOR,
            PRESS_EVERY,
            parts.least,
            parts.look,
            parts.alpaca,
        )),
        tokio::spawn(alpaca_stream_loop(Arc::clone(&app), parts.look)),
        tokio::spawn(marketnews_live_loop(Arc::clone(&app), parts.look)),
    ]);
    let fetch = parts.fetch;
    let mut feed_due: HashMap<&'static str, Instant> = HashMap::new();
    let mut ibkr_due = Instant::now();
    let mut providers_due = Instant::now();
    let mut providers: Option<Vec<broker::NewsProvider>> = None;
    let mut bigdata_due = Instant::now();
    let mut pruned: Option<chrono::NaiveDate> = None;
    loop {
        if pruned != Some(app.news_day()) {
            pruned = Some(app.news_day());
            app.prune_counts();
        }
        if Instant::now() >= bigdata_due {
            bigdata_due = Instant::now() + bigdata_every(app.host.now());
            app.bigdata_round().await;
        }
        for f in FEEDS
            .iter()
            .filter(|f| f.kind != news::FeedKind::NasdaqHalts)
        {
            if feed_due.get(f.code).is_some_and(|t| Instant::now() < *t) {
                continue;
            }
            feed_due.insert(f.code, Instant::now() + Duration::from_secs(f.every_secs));
            read_and_take(&app, f, fetch).await;
        }
        if Instant::now() >= ibkr_due && !engine::calendar::gateway_quiet(app.host.now()) {
            if Instant::now() >= providers_due {
                providers = None;
                providers_due = Instant::now() + IBKR_PROVIDERS_EVERY;
            }
            providers = app.ibkr_round(providers.take()).await;
            ibkr_due = Instant::now()
                + if providers.is_some() {
                    IBKR_EVERY
                } else {
                    Duration::from_secs(300)
                };
        }
        tokio::time::sleep(Duration::from_secs(30)).await;
    }
}

#[derive(Deserialize)]
pub struct NewsQ {
    #[serde(default)]
    filter: Option<String>,
    #[serde(default)]
    symbol: Option<String>,
    #[serde(default)]
    limit: Option<usize>,
}

pub const NEWS_TICKER_OFF_MARK: &str = "news_ticker_off";

type SseItem = Result<axum::response::sse::Event, std::convert::Infallible>;

pub(crate) struct SseRx(pub(crate) tokio::sync::mpsc::Receiver<SseItem>);

impl futures_core::Stream for SseRx {
    type Item = Result<axum::response::sse::Event, std::convert::Infallible>;

    fn poll_next(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Option<Self::Item>> {
        self.0.poll_recv(cx)
    }
}

/// Sends a window one event; false once the window is gone.
pub(crate) async fn sse_send(
    tx: &tokio::sync::mpsc::Sender<SseItem>,
    name: &str,
    data: impl AsRef<str>,
) -> bool {
    let ev = axum::response::sse::Event::default().event(name).data(data);
    tx.send(Ok(ev)).await.is_ok()
}

/// The answer that carries a window's events, never held back by a proxy.
pub(crate) fn sse_answer(rx: tokio::sync::mpsc::Receiver<SseItem>) -> axum::response::Response {
    use axum::http::HeaderValue;
    use axum::response::IntoResponse as _;
    use axum::response::sse::{KeepAlive, Sse};
    let keep = KeepAlive::new()
        .interval(Duration::from_secs(20))
        .text("keepalive");
    let mut res = Sse::new(SseRx(rx)).keep_alive(keep).into_response();
    res.headers_mut()
        .insert("x-accel-buffering", HeaderValue::from_static("no"));
    res
}

pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Result<axum::response::Response, ApiError> {
    use tokio::sync::broadcast::error::RecvError;

    app.require(&headers)?;
    let mut rx = app.news_live.subscribe();
    let mut scan = app.scanner.hod.lock().expect("hod").listen();
    let app_init = Arc::clone(&app);
    let (mine, connected, ticker_on) = tokio::task::spawn_blocking(move || {
        (
            app_init.my_symbols(),
            app_init.news_live.connected(),
            app_init.news_ticker_on(),
        )
    })
    .await
    .unwrap_or((Vec::new(), false, true));
    let (tx, out_rx) = tokio::sync::mpsc::channel(64);
    let req_headers = headers.clone();
    tokio::spawn(async move {
        let ready = json!({
            "ok": true,
            "my_symbols": mine,
            "stream_connected": connected,
            "news_ticker_on": ticker_on,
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
                }
                got = rx.recv() => {
                    match got {
                        Ok(v) => {
                            let kind = if v.get("ticker") == Some(&Value::Bool(true)) {
                                "ticker"
                            } else if v.get("list").is_some() {
                                "inplay"
                            } else if v.get("picks").is_some() {
                                "picks"
                            } else if v.get("five").is_some() {
                                "five"
                            } else if v.get("focus").is_some() {
                                "focus"
                            } else {
                                "news"
                            };
                            if !sse_send(&tx, kind, v.to_string()).await {
                                break;
                            }
                        }
                        Err(RecvError::Lagged(skipped)) => {
                            let missed = json!({"skipped": skipped});
                            if !sse_send(&tx, "resync", missed.to_string()).await {
                                break;
                            }
                        }
                        Err(RecvError::Closed) => break,
                    }
                }
                got = scan.recv() => {
                    let row = match got {
                        Ok(row) => row,
                        Err(RecvError::Lagged(_)) => r#"{"missed":true}"#.into(),
                        Err(RecvError::Closed) => break,
                    };
                    if !sse_send(&tx, "scanner", row).await {
                        break;
                    }
                }
            }
        }
    });
    Ok(sse_answer(out_rx))
}

pub async fn list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<NewsQ>,
) -> Answer {
    app.require(&headers)?;
    let limit = q.limit.unwrap_or(60).clamp(1, 200);
    let filter = q.filter.as_deref().unwrap_or("all").to_ascii_lowercase();
    if let Some(s) = q.symbol.as_deref()
        && !market_symbol_ok(&s.trim().to_ascii_uppercase())
    {
        return Err(ApiError::bad("not a symbol"));
    }
    if q.symbol.is_none() && !matches!(filter.as_str(), "mine" | "markets" | "fed" | "oil" | "all")
    {
        return Err(ApiError::bad("filter: mine, markets, fed, oil or all"));
    }
    let out = tokio::task::spawn_blocking(move || -> Result<Value, ApiError> {
        let mine = app.my_symbols();
        let (topic, symbols): (Option<&str>, Vec<String>) =
            match (q.symbol.as_deref(), filter.as_str()) {
                (Some(s), _) => (None, vec![s.trim().to_ascii_uppercase()]),
                (None, "mine") => (None, mine.clone()),
                (None, "markets") => (Some(news::MARKETS), vec![]),
                (None, "fed") => (Some(news::FED), vec![]),
                (None, "oil") => (Some(news::OIL), vec![]),
                _ => (None, vec![]),
            };
        let halts = (q.symbol.is_none()).then_some(mine.as_slice());
        let items = if filter == "mine" && q.symbol.is_none() && symbols.is_empty() {
            vec![]
        } else {
            app.store().news_screen(topic, &symbols, halts, limit)?
        };
        let now = app.host.now();
        let ms = |t: chrono::DateTime<chrono::Utc>| {
            t.to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let since = ms(now - chrono::Duration::hours(24));
        let midnight = ms(engine::calendar::ny_time(engine::calendar::ny(now).0, 0, 0));
        let kept = kept_by_source(app.store(), &since, &midnight)?;
        let credits = app.bigdata_spent_today();
        let sources: Vec<Value> = app
            .store()
            .news_sources_screen()?
            .into_iter()
            .map(|s| {
                let rows: Vec<_> = kept
                    .iter()
                    .filter(|r| {
                        let src = r["source"].as_str().unwrap_or("");
                        if s.code == IBKR_SOURCE {
                            src.starts_with("IBKR:")
                        } else {
                            src == s.code
                        }
                    })
                    .collect();
                let k = Kept {
                    newest: rows.iter().filter_map(|r| r["newest"].as_str()).max(),
                    day: rows.iter().filter_map(|r| r["day"].as_i64()).sum(),
                    today: rows.iter().filter_map(|r| r["today"].as_i64()).sum(),
                    credits: (s.code == BIGDATA_SOURCE).then_some(credits),
                };
                let mut v = json!(s);
                v["brought"] = json!(brought(&s, &k));
                v["brought_src"] = json!(format!(
                    "table news_sources, row code={}; table news_items, source {}{}",
                    s.code,
                    if s.code == IBKR_SOURCE {
                        "IBKR:*".to_string()
                    } else {
                        s.code.clone()
                    },
                    if s.code == BIGDATA_SOURCE {
                        "; table vendor_usage, vendor bigdata, unit credits, today"
                    } else {
                        ""
                    }
                ));
                v
            })
            .collect();
        let keys = keys_of(app.store(), items.iter().map(|i| i.id))?;
        Ok(json!({
            "items": items.iter().map(|i| {
                let mut v = json!(i);
                v["src"] = json!(format!("table news_items, row id={} (source {})", i.id, i.source));
                let key = keys.get(&i.id).map(String::as_str).unwrap_or("");
                v["reads"] = json!(reads_word(&i.source, key, i.link.as_deref()));
                v["release"] = json!(crate::no_news::press_release(i));
                v["card"] = json!(crate::no_news::card_stock(i));
                v
            }).collect::<Vec<Value>>(),
            "sources": sources,
            "my_symbols": mine,
            "bigdata": app.bigdata_state(),
            "archive": app.marketnews_on().is_some(),
            "filter": filter,
            "symbol": q.symbol.map(|s| s.to_ascii_uppercase()),
            "words": "Headlines are other people's text, shown as text. A click opens the reader: an Interactive Brokers story is read there through the Gateway (\"story\"); a linked headline offers its source's own page in a new tab (\"link\").",
            "sources_src": "table news_sources",
        }))
    })
    .await
    .map_err(|_| ApiError::bad("the news list did not finish"))??;
    Ok(Json(out))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookQ {
    symbol: String,
}

pub async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(q): Json<LookQ>,
) -> Answer {
    app.require(&headers)?;
    let s = q.symbol.trim().to_ascii_uppercase();
    if !symbol_ok(&s) {
        return Err(ApiError::bad("not a symbol"));
    }
    let env = station_core::Env::load(&app.root)
        .map_err(|_| ApiError::bad("the settings cannot be read"))?;
    let Some(b) = crate::vendors::Bigdata::from_env(&env) else {
        app.log("/api/news/look", peer, &format!("look at {s}: no key"));
        return Err(ApiError::bad("Bigdata.com has no key: set it on Setup"));
    };
    if !app.bigdata_on() {
        app.log(
            "/api/news/look",
            peer,
            &format!("look at {s}: off on Setup"),
        );
        return Err(ApiError::bad(
            "Bigdata is off on Setup: switch it on there to look",
        ));
    }
    let (a, sym) = (Arc::clone(&app), s.clone());
    let sent = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sent2 = sent.clone();
    let Ok((words, searched)) = tokio::task::spawn_blocking(move || {
        a.bigdata_look(&sym, |body| {
            sent2.store(true, std::sync::atomic::Ordering::SeqCst);
            b.news_search(body)
        })
    })
    .await
    else {
        let counted = sent.load(std::sync::atomic::Ordering::SeqCst);
        if counted {
            app.count_lost_search();
        }
        app.log(
            "/api/news/look",
            peer,
            &format!("look at {s}: did not finish"),
        );
        return Err(ApiError::bad(if counted {
            "the look did not finish (counted as 20 credits: Bigdata may have run it)"
        } else {
            "the look did not finish; nothing was asked"
        }));
    };
    app.log("/api/news/look", peer, &format!("look at {s}: {words}"));
    let items = app
        .store()
        .news_screen(None, std::slice::from_ref(&s), None, 60)?;
    Ok(Json(json!({
        "words": words,
        "searched": searched,
        "symbol": s,
        "spent_today": app.bigdata_looks_spent_today(),
        "allowance": BIGDATA_LOOK_CREDITS,
        "spent_src": "table vendor_usage, vendor bigdata, unit \"credits, look\", today",
        "items": items.iter().map(|i| {
            let mut v = json!(i);
            v["src"] = json!(format!("table news_items, row id={} (source {})", i.id, i.source));
            v
        }).collect::<Vec<Value>>(),
    })))
}

/// One stock's newest headlines for a page the user reads, those no AI may be given among them.
pub(crate) fn page_headlines<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    symbol: &str,
    most: usize,
) -> anyhow::Result<Vec<store::NewsRow>> {
    app.store()
        .news_screen(None, &[symbol.to_string()], None, most)
}

#[derive(Debug, Default, Clone)]
pub struct Kept<'a> {
    pub newest: Option<&'a str>,
    pub day: i64,
    pub today: i64,
    pub credits: Option<f64>,
}

pub fn brought(s: &store::NewsSource, k: &Kept) -> String {
    let label = match s.code.as_str() {
        "FRB" => "Fed".to_string(),
        "FRB-MP" => "Fed policy".to_string(),
        "NASDAQ-HALTS" => "Halts".to_string(),
        BIGDATA_SOURCE => "Bigdata".to_string(),
        c => c.to_string(),
    };
    let mut parts = vec![label];
    if s.code == IBKR_SOURCE && s.state == "ok" && s.detail.contains("symbols asked") {
        parts.push(s.detail.split(" (").next().unwrap_or(&s.detail).to_string());
    }
    if s.code == "NASDAQ-HALTS" {
        parts.push(format!("{} in the last day", k.day));
    }
    if let Some(c) = k.credits {
        parts.push(format!("{} today", k.today));
        parts.push(format!("{c:.0} of {BIGDATA_DAY_CREDITS:.0} credits"));
        if c >= BIGDATA_DAY_CREDITS {
            parts.push("spent for today".into());
        }
        if k.today > 0 {
            return parts.join(" · ");
        }
    }
    let date = k
        .newest
        .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|d| {
            engine::calendar::ny(d.with_timezone(&chrono::Utc))
                .0
                .format("%b %-d")
                .to_string()
        });
    parts.push(match (date, s.code == IBKR_SOURCE) {
        (Some(d), true) => format!("newest headline {d}"),
        (Some(d), false) => format!("newest {d}"),
        (None, _) => "nothing kept yet".into(),
    });
    parts.join(" · ")
}

pub const STORIES_MAX: usize = 200;
pub const STORY_KEEP_HOURS: i64 = 24;
const SUMMARIES_MAX: usize = 3400;
const EXTRAS_MOST: usize = 1000;
const SUMMARIES_EACH: &[(&str, usize)] = &[
    ("FINNHUB", 1200),
    (BIGDATA_SOURCE, 500),
    ("WIREALPHA", 400),
    ("MARKETNEWS", 400),
    ("ALPACA", 400),
    ("FRB", 100),
    ("FRB-MP", 100),
    ("ECB", 100),
    ("NASDAQ-HALTS", 100),
    ("", 100),
];
const _: () = {
    let (mut i, mut total) = (0, 0);
    while i < SUMMARIES_EACH.len() {
        total += SUMMARIES_EACH[i].1;
        i += 1;
    }
    assert!(total <= SUMMARIES_MAX);
};

fn summaries_of(source: &str) -> (&'static str, usize) {
    SUMMARIES_EACH
        .iter()
        .find(|x| x.0 == source)
        .or(SUMMARIES_EACH.last())
        .copied()
        .unwrap_or(("", 0))
}
const AI_SUMMARY_FROM: &str = "written by MarketNewsAPI's AI";
const MARKETNEWS_USED_UP: &str = "today's requests are used; it is asked again after midnight UTC";

/// Puts what MarketNewsAPI adds into a story the reader opens.
pub(crate) fn add_to_story(story: &mut Value, x: Extras) {
    if let Some(text) = x.summary {
        story["summary"] = json!({ "text": text, "from": AI_SUMMARY_FROM });
    }
    if let Some(p) = x.publisher {
        story["publisher"] = json!(p);
    }
    let [headline, body] = x.tone;
    if headline.or(body).is_some() {
        story["tone"] = json!({ "headline": headline, "body": body });
    }
}
const BIGDATA_PASSAGE_FROM: &str = "a passage from the article, as Bigdata.com gives it";
pub const STORY_QUIET: &str = "Interactive Brokers stories cannot be read between 8:20 and 9:35 am: the bots are using the connection";
pub const STORY_FILE: &str = "This story is a file, not text: open it in IBKR's own app.";

#[derive(Debug, Clone)]
struct StoryRead {
    text: Option<String>,
    read_at: chrono::DateTime<chrono::Utc>,
}

type Summary = (String, String);
static STORIES: std::sync::Mutex<Vec<(String, StoryRead)>> = std::sync::Mutex::new(Vec::new());
type Summaries = std::collections::BTreeMap<&'static str, Vec<(String, Summary)>>;
static SUMMARIES: std::sync::Mutex<Summaries> =
    std::sync::Mutex::new(std::collections::BTreeMap::new());
static ONE_STORY: std::sync::OnceLock<tokio::sync::Mutex<()>> = std::sync::OnceLock::new();

fn remember(source: &str, items: impl Iterator<Item = (String, Summary)>) {
    let (share, most) = summaries_of(source);
    remember_into(
        SUMMARIES
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .entry(share)
            .or_default(),
        items,
        most,
    );
}

pub fn remember_into<V>(
    s: &mut Vec<(String, V)>,
    items: impl Iterator<Item = (String, V)>,
    most: usize,
) {
    for (k, v) in items {
        s.retain(|x| x.0 != k);
        s.push((k, v));
    }
    let over = s.len().saturating_sub(most);
    s.drain(..over);
}

fn keep_story(s: &mut Vec<(String, StoryRead)>, key: &str, r: StoryRead, most: usize) {
    s.retain(|x| x.0 != key);
    if s.len() >= most {
        s.remove(0);
    }
    s.push((key.to_string(), r));
}

fn kept_story(
    s: &mut Vec<(String, StoryRead)>,
    key: &str,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<StoryRead> {
    s.retain(|x| now - x.1.read_at < chrono::Duration::hours(STORY_KEEP_HOURS));
    s.iter().find(|x| x.0 == key).map(|x| x.1.clone())
}

fn remember_summaries(
    source: &str,
    read: Vec<(Headline, Option<String>)>,
    from: &str,
) -> Vec<Headline> {
    remember(
        source,
        read.iter()
            .filter_map(|(h, s)| Some((h.key.clone(), (s.clone()?, from.to_string())))),
    );
    read.into_iter().map(|(h, _)| h).collect()
}

fn feed_summary_from(feed: &Feed) -> String {
    format!("the summary in the {} feed", feed.name)
}

pub fn summary_for(key: &str) -> Option<(String, String)> {
    SUMMARIES
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .values()
        .find_map(|s| s.iter().rev().find(|x| x.0 == key).map(|x| x.1.clone()))
}

pub fn reads_word(source: &str, key: &str, link: Option<&str>) -> &'static str {
    if news::ibkr_story_ref(source, key).is_some() {
        "story"
    } else if link.is_some() {
        "link"
    } else {
        ""
    }
}

fn kept_by_source(st: &store::Store, day: &str, today: &str) -> anyhow::Result<Vec<Value>> {
    Ok(st
        .news_kept_by_source(day, today)?
        .into_iter()
        .map(|(source, newest, d, t)| {
            json!({"source": source, "newest": newest, "day": d, "today": t})
        })
        .collect())
}

fn keys_of(
    st: &store::Store,
    ids: impl Iterator<Item = i64>,
) -> anyhow::Result<HashMap<i64, String>> {
    let ids: Vec<String> = ids.map(|i| i.to_string()).collect();
    if ids.is_empty() {
        return Ok(HashMap::new());
    }
    Ok(st
        .query_json(
            &format!(
                "SELECT id, key FROM news_items WHERE id IN ({})",
                ids.join(",")
            ),
            &[],
        )?
        .iter()
        .filter_map(|r| Some((r["id"].as_i64()?, r["key"].as_str()?.to_string())))
        .collect())
}

pub fn source_words(source: &str, provider_name: Option<&str>) -> String {
    if let Some(code) = source.strip_prefix("IBKR:") {
        let name = provider_name
            .map(news::clean_text)
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| code.to_string());
        return format!("{name}, through your Interactive Brokers account");
    }
    if source == BIGDATA_SOURCE {
        return "Bigdata.com, through your subscription".into();
    }
    if source == news::finnhub::SOURCE {
        return "Finnhub, through your free Finnhub key".into();
    }
    if source == news::wirealpha::SOURCE {
        return "WireAlpha's press releases, through your free WireAlpha key".into();
    }
    if source == news::marketnews::SOURCE {
        return "MarketNewsAPI's press releases, through your key".into();
    }
    if source == news::alpaca::SOURCE {
        return "Alpaca's news, through your paper key (your own screen only)".into();
    }
    if source == news::sec::SOURCE {
        return "The SEC's EDGAR filings (sec.gov), public".into();
    }
    match FEEDS.iter().find(|f| f.code == source) {
        Some(f) => format!(
            "{}, from its public feed at {}",
            f.name,
            site_of(f.url).unwrap_or_default()
        ),
        None => source.to_string(),
    }
}

pub fn site_of(link: &str) -> Option<String> {
    news::host_of(link).map(|h| h.trim_start_matches("www.").to_string())
}

pub fn story_failure(e: &str) -> String {
    let l = e.to_ascii_lowercase();
    if l.contains("10197") || l.contains("competing live session") {
        "Another Interactive Brokers login has the news now (your own IBKR app, or the live Gateway): the story cannot be read until it lets go.".into()
    } else if l.contains("no answer from the gateway in") || l.contains("timed out") {
        "Interactive Brokers did not answer in time. Try again.".into()
    } else if l.contains("not connected") || l.contains("link closed") {
        "The Gateway is not connected, so the story cannot be read now.".into()
    } else if l.contains("account mismatch") {
        "The Gateway's account does not fit this mode, so nothing was asked.".into()
    } else if l.contains("no story read on this port") {
        "Stories cannot be read on this connection.".into()
    } else {
        let mut w = e;
        for p in ["story: ", "broker: ", "news story: "] {
            w = w.strip_prefix(p).unwrap_or(w);
        }
        format!(
            "Interactive Brokers did not give the story (it may be gone, or the account may have no right to it). Its words: {}",
            news::clean_text(w)
        )
    }
}

fn split_list(v: &Value) -> Vec<String> {
    v.as_str()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub async fn story<F, Fut>(&self, id: i64, ask: F) -> Result<Value, ApiError>
    where
        F: FnOnce(String, String) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<broker::Story>>,
    {
        let row = self
            .store()
            .query_json(
                "SELECT id, key, source, headline, link, published_at, symbols, topics FROM news_items WHERE id = ?1",
                &[&id],
            )?
            .into_iter()
            .next()
            .ok_or_else(|| {
                ApiError::new(
                    axum::http::StatusCode::NOT_FOUND,
                    "that headline is not kept (older than 30 days, or never read)",
                )
            })?;
        let s = |k: &str| row[k].as_str().unwrap_or("").to_string();
        let (key, source, headline) = (s("key"), s("source"), s("headline"));
        self.bump(OPENS_COUNT, &source, 1);
        let link = row["link"].as_str().and_then(|l| news::safe_link(l, None));
        let provider_name = self
            .store()
            .news_sources_screen()
            .unwrap_or_default()
            .into_iter()
            .find(|x| x.code == source)
            .map(|x| x.name);
        let mut v = json!({
            "id": id,
            "headline": headline,
            "source": source,
            "from": source_words(&source, provider_name.as_deref()),
            "published_at": row["published_at"],
            "symbols": split_list(&row["symbols"]),
            "topics": split_list(&row["topics"]),
            "link": link,
            "site": link.as_deref().and_then(site_of),
            "reads": reads_word(&source, &key, link.as_deref()),
            "src": format!("table news_items, row id={id} (source {source})"),
        });
        if source == news::sec::SOURCE && link.is_some() {
            v["link_words"] = json!("Open the filing at sec.gov");
        }
        if let Some((text, from)) = summary_for(&key) {
            v["summary"] = json!({ "text": text, "from": from });
        }
        let Some((provider, article)) = news::ibkr_story_ref(&source, &key) else {
            return Ok(v);
        };
        let same_minute: Vec<(String, String)> = self
            .store()
            .query_json(
                "SELECT key, headline FROM news_items WHERE source = ?1 AND published_at = ?2",
                &[&source, &s("published_at")],
            )?
            .iter()
            .map(|r| {
                (
                    r["key"].as_str().unwrap_or("").to_string(),
                    r["headline"].as_str().unwrap_or("").to_string(),
                )
            })
            .collect();
        if let Some(next) = news::next_part(&key, &headline, &same_minute)
            && let Some(nid) = self
                .store()
                .query_json("SELECT id FROM news_items WHERE key = ?1", &[&next])?
                .first()
                .and_then(|r| r["id"].as_i64())
        {
            v["next_part"] = json!(nid);
        }
        v["story"] = self.story_body(&key, &source, provider, article, ask).await;
        Ok(v)
    }

    async fn story_body<F, Fut>(
        &self,
        key: &str,
        source: &str,
        provider: String,
        article: String,
        ask: F,
    ) -> Value
    where
        F: FnOnce(String, String) -> Fut,
        Fut: std::future::Future<Output = anyhow::Result<broker::Story>>,
    {
        let shown = |r: &StoryRead, again: bool| {
            let at = r.read_at.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
            match &r.text {
                Some(t) => json!({ "state": "read", "text": t, "read_at": at, "again": again }),
                None => {
                    json!({ "state": "file", "words": STORY_FILE, "read_at": at, "again": again })
                }
            }
        };
        let kept = |now: chrono::DateTime<chrono::Utc>| {
            kept_story(
                &mut STORIES.lock().unwrap_or_else(|p| p.into_inner()),
                key,
                now,
            )
        };
        if let Some(r) = kept(self.host.now()) {
            return shown(&r, true);
        }
        if engine::calendar::gateway_quiet(self.host.now()) {
            return json!({ "state": "quiet", "words": STORY_QUIET });
        }
        let _one = ONE_STORY
            .get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await;
        if let Some(r) = kept(self.host.now()) {
            return shown(&r, true);
        }
        if engine::calendar::gateway_quiet(self.host.now()) {
            return json!({ "state": "quiet", "words": STORY_QUIET });
        }
        let r = self
            .read("story", async {
                if engine::calendar::gateway_quiet(self.host.now()) {
                    anyhow::bail!("{QUIET_MARK}");
                }
                ask(provider, article).await
            })
            .await;
        match r {
            Err(e) if e.contains(QUIET_MARK) => json!({ "state": "quiet", "words": STORY_QUIET }),
            Err(e) => {
                self.count_call(IBKR_VENDOR, false);
                json!({ "state": "failed", "words": story_failure(&e) })
            }
            Ok(st) => {
                self.count_call(IBKR_VENDOR, true);
                let r = StoryRead {
                    text: match st.kind {
                        broker::StoryKind::Text => {
                            Some(news::plain_text(&st.body, news::STORY_MAX))
                        }
                        broker::StoryKind::File => None,
                    },
                    read_at: self.host.now(),
                };
                if r.text.as_deref() != Some("") {
                    keep_story(
                        &mut STORIES.lock().unwrap_or_else(|p| p.into_inner()),
                        key,
                        r.clone(),
                        STORIES_MAX,
                    );
                }
                if r.text.as_deref().is_some_and(|t| !t.is_empty()) {
                    self.bump(STORIES_COUNT, source, 1);
                }
                shown(&r, false)
            }
        }
    }
}

const QUIET_MARK: &str = "the quiet minutes began while it waited; nothing was asked";
pub const IBKR_VENDOR: &str = "ibkr-news";
pub const FINNHUB_VENDOR: &str = "finnhub";
pub const SEC_VENDOR: &str = "sec";
const CALLS: &str = "calls";
const ERRORS: &str = "errors";
const COUNT_MARK: &str = "news_count";
const OPENS_COUNT: &str = "opens";
const STORIES_COUNT: &str = "stories";
const SUMMARIES_COUNT: &str = "summaries";
const COUNT_KEEP_DAYS: i64 = 40;

type Minute = (String, String, String, u32, u32);
static MINUTES: std::sync::Mutex<Vec<Minute>> = std::sync::Mutex::new(Vec::new());

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn news_day(&self) -> chrono::NaiveDate {
        engine::calendar::ny(self.host.now()).0
    }

    pub(crate) fn count_call(&self, vendor: &str, ok: bool) {
        self.note_minute(vendor);
        self.count_calls(vendor, 1, usize::from(!ok));
    }

    pub(crate) fn count_calls(&self, vendor: &str, calls: usize, errors: usize) {
        let day = self.news_day().to_string();
        if calls > 0 {
            let _ = self
                .store()
                .add_vendor_usage(&day, vendor, calls as f64, CALLS, 0);
        }
        if errors > 0 {
            let _ = self
                .store()
                .add_vendor_usage(&day, vendor, errors as f64, ERRORS, 0);
        }
    }

    fn note_minute(&self, vendor: &str) {
        let now = self.host.now();
        let day = self.news_day().to_string();
        let minute = now.format("%H:%M").to_string();
        let mut m = MINUTES.lock().unwrap_or_else(|p| p.into_inner());
        match m.iter_mut().find(|x| x.0 == vendor) {
            Some(x) if x.1 == day && x.2 == minute => {
                x.3 += 1;
                x.4 = x.4.max(x.3);
            }
            Some(x) if x.1 == day => {
                x.2 = minute;
                x.3 = 1;
                x.4 = x.4.max(1);
            }
            Some(x) => *x = (vendor.into(), day, minute, 1, 1),
            None => m.push((vendor.into(), day, minute, 1, 1)),
        }
    }

    pub(crate) fn bump(&self, what: &str, source: &str, n: i64) {
        if n == 0 {
            return;
        }
        let key = format!("{COUNT_MARK}|{what}|{}|{source}", self.news_day());
        let had = self
            .store()
            .mark(&key)
            .ok()
            .flatten()
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(0);
        let _ = self.store().set_mark(&key, Some(&(had + n).to_string()));
    }

    fn counts(&self) -> Vec<(String, chrono::NaiveDate, String, i64)> {
        self.store()
            .query_json(
                "SELECT key, value FROM screen_marks WHERE key LIKE 'news_count|%'",
                &[],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|r| {
                let k = r["key"].as_str()?;
                let mut p = k.splitn(4, '|').skip(1);
                let what = p.next()?.to_string();
                let day = chrono::NaiveDate::parse_from_str(p.next()?, "%Y-%m-%d").ok()?;
                let source = p.next()?.to_string();
                let n = r["value"].as_str()?.parse().ok()?;
                Some((what, day, source, n))
            })
            .collect()
    }

    fn prune_counts(&self) {
        let oldest = self.news_day() - chrono::Duration::days(COUNT_KEEP_DAYS);
        for (what, day, source, _) in self.counts() {
            if day < oldest {
                let _ = self
                    .store()
                    .set_mark(&format!("{COUNT_MARK}|{what}|{day}|{source}"), None);
            }
        }
    }

    pub(crate) fn keep_summarised(
        &self,
        items: &[Headline],
        summaries: Vec<(String, String, String)>,
    ) -> anyhow::Result<usize> {
        let mut with_summary: HashMap<String, i64> = HashMap::new();
        let mut by_source: HashMap<String, Vec<(String, Summary)>> = HashMap::new();
        for (k, s, f) in &summaries {
            let Some(h) = items.iter().find(|h| &h.key == k) else {
                continue;
            };
            by_source
                .entry(h.source.clone())
                .or_default()
                .push((k.clone(), (s.clone(), f.clone())));
            let kept = !self
                .store()
                .query_json("SELECT id FROM news_items WHERE key = ?1", &[k])?
                .is_empty();
            if !kept {
                *with_summary.entry(h.source.clone()).or_default() += 1;
            }
        }
        for (source, s) in by_source {
            remember(&source, s.into_iter());
        }
        let n = self.keep(items)?;
        for (source, c) in with_summary {
            self.bump(SUMMARIES_COUNT, &source, c);
        }
        Ok(n)
    }

    pub(crate) fn switched_on(&self, code: &str) -> bool {
        self.store()
            .news_switches()
            .unwrap_or_default()
            .get(code)
            .is_some_and(|x| x.0)
    }

    fn stock_symbols(&self) -> (Vec<String>, Vec<String>) {
        let lists = self.store().watchlists().unwrap_or_default();
        let kind_is = |s: &str, k: &[&str]| {
            lists
                .iter()
                .flat_map(|l| l.items.iter())
                .any(|i| i.symbol == s && k.contains(&i.kind.as_str()))
        };
        let all: Vec<String> = self
            .my_symbols()
            .into_iter()
            .filter(|s| symbol_ok(s) && !kind_is(s, &["option", "future"]))
            .collect();
        let funds = all
            .iter()
            .filter(|s| kind_is(s, &["fund"]))
            .cloned()
            .collect();
        (all, funds)
    }
}

fn in_turn(all: &[String], turn: usize, most: usize) -> Vec<String> {
    if all.len() <= most {
        return all.to_vec();
    }
    (0..most)
        .map(|i| all[(turn * most + i) % all.len()].clone())
        .collect()
}

pub fn backoff(every: Duration, fails: u32, most: Duration) -> Duration {
    every
        .saturating_mul(2u32.saturating_pow(fails.min(8)))
        .min(most)
}

fn minutes_words(d: Duration) -> String {
    let m = d.as_secs().div_ceil(60);
    format!("{m} minute{}", if m == 1 { "" } else { "s" })
}

pub const FINNHUB_NAME: &str = "Finnhub (company news for your symbols, and the market's)";
pub const FINNHUB_TERMS: &str = "finnhub.io/terms-of-service, read Dec 2, 2026: \"All plan listed on Finnhub website is strictly for personal use unless explicitly stated otherwise\"; \"You hereby agree to not redistribute or share access to data\" (with anyone, without written approval)";
pub const FINNHUB_EVERY: Duration = Duration::from_secs(60);
pub const FINNHUB_SYMBOLS_MAX: usize = 20;
pub const FINNHUB_GAP: Duration = Duration::from_secs(2);
const FINNHUB_DAYS: i64 = 3;
const FINNHUB_MOST_WAIT: Duration = Duration::from_secs(2 * 3600);
static FINNHUB_TURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static FINNHUB_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[derive(Debug, Clone, PartialEq)]
pub enum FinnhubAsk {
    Market,
    Company(String, chrono::NaiveDate, chrono::NaiveDate),
}

pub const SEC_NAME: &str = "SEC filings (insider trades, Form 4; company events, 8-K; holders of more than 5%, 13D and 13G; of the single stocks you hold, watch or hold an option on)";
pub const SEC_TERMS: &str = "sec.gov/privacy, read Dec 2, 2026: \"Information presented on sec.gov is considered public information and may be copied or further distributed\" (by users without the SEC's permission, citing the SEC); sec.gov/os/accessing-edgar-data: \"Current max request rate: 10 requests/second\", with a contact in the User-Agent";
pub const SEC_EMAIL_MARK: &str = "news_sec_email";
pub const SEC_EVERY: Duration = Duration::from_secs(900);
pub const SEC_SYMBOLS_MAX: usize = 15;
pub const SEC_GAP: Duration = Duration::from_secs(12);
const SEC_MAP_HOURS: i64 = 24;
const SEC_MOST_WAIT: Duration = Duration::from_secs(4 * 3600);
static SEC_TURN: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
static SEC_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
type CikMap = (chrono::DateTime<chrono::Utc>, HashMap<String, u64>);
static SEC_MAP: std::sync::Mutex<Vec<(u64, CikMap)>> = std::sync::Mutex::new(Vec::new());
const SEC_MAP_OWNER_MARK: &str = "news_sec_map_owner";
static SEC_FUNDS: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

pub const SEC_BLOCKED_MARK: &str = "news_sec_blocked";
const SEC_LINE_MARK: &str = "news_sec_line";
const SEC_ROUND_PART: &str = "round";
const SEC_FEED_PART: &str = "feed";
pub const SEC_FEED_VENDOR: &str = "sec-feed";

#[derive(Debug, Clone, PartialEq)]
pub enum SecAsk {
    Tickers,
    Submissions(u64),
}

#[derive(Debug, Clone, PartialEq)]
pub enum SecRead {
    Tickers,
    Latest(u32),
    Record(u64),
    Headers(u64, String),
    Doc(u64, String, String),
}

pub const SEC_FEED_EVERY: Duration = Duration::from_secs(60);
pub const SEC_FEED_PAGES: u32 = 3;
pub const SEC_FEED_DETAILS: usize = 10;
pub const SEC_FEED_BACK_PAGES: u32 = 10;
const SEC_FEED_GAP_MARK: &str = "news_sec_feed_missed";

pub const SEC_FEED_TRIES: u32 = 4;
const SEC_DOC_TOO_LARGE: &str = "the document was larger than this program reads";
const SEC_KINDS_MARK: &str = "news_sec_kinds";
const SEC_KINDS_MOST: usize = 5_000;
const SEC_FEED_PENDING_MARK: &str = "news_sec_feed_pending";
const SEC_FEED_PENDING_MOST: usize = 20;
const SEC_FEED_OK_MARK: &str = "news_sec_feed_ok";
const SEC_FEED_WAIT_MOST: chrono::Duration = chrono::Duration::minutes(15);

fn pending_mark(p: &[(news::edgar::Listed, u32)]) -> Option<String> {
    (!p.is_empty()).then(|| {
        json!(
            p.iter()
                .map(|(l, n)| json!({
                    "acc": l.accession, "form": l.form, "name": l.name, "cik": l.cik,
                    "role": l.role, "updated": l.updated.to_rfc3339(), "items": l.items, "tries": n,
                }))
                .collect::<Vec<_>>()
        )
        .to_string()
    })
}

fn pending_read(v: &str) -> Vec<(news::edgar::Listed, u32)> {
    let Ok(Value::Array(a)) = serde_json::from_str::<Value>(v) else {
        return vec![];
    };
    a.iter()
        .filter_map(|e| {
            let s = |k: &str| e[k].as_str().map(str::to_string);
            let updated = chrono::DateTime::parse_from_rfc3339(e["updated"].as_str()?)
                .ok()?
                .with_timezone(&chrono::Utc);
            let accession = s("acc").filter(|a| news::edgar::acc_ok(a))?;
            Some((
                news::edgar::Listed {
                    accession,
                    form: s("form")?,
                    name: s("name")?,
                    cik: e["cik"].as_u64()?,
                    role: s("role")?,
                    updated,
                    items: vec![],
                },
                u32::try_from(e["tries"].as_u64()?).ok()?,
            ))
        })
        .take(SEC_FEED_PENDING_MOST)
        .collect()
}

enum Listing {
    Line(Box<Headline>, Option<String>),
    Later,
}

#[derive(Debug, Clone)]
struct FeedGap {
    since_acc: String,
    since: chrono::DateTime<chrono::Utc>,
    until: chrono::DateTime<chrono::Utc>,
    lost: Option<chrono::NaiveDate>,
}

impl FeedGap {
    fn mark(&self) -> String {
        format!(
            "{}|{}|{}|{}",
            self.since_acc,
            self.since.to_rfc3339(),
            self.until.to_rfc3339(),
            self.lost.map_or("-".into(), |d| d.to_string())
        )
    }

    fn read(v: &str) -> Option<FeedGap> {
        let mut p = v.split('|');
        let at = |s: &str| {
            chrono::DateTime::parse_from_rfc3339(s)
                .ok()
                .map(|t| t.with_timezone(&chrono::Utc))
        };
        let since_acc = p.next()?.to_string();
        let since = at(p.next()?)?;
        let until = at(p.next()?)?;
        let lost = match p.next()? {
            "-" => None,
            d => Some(d.parse().ok()?),
        };
        Some(FeedGap {
            since_acc,
            since,
            until,
            lost,
        })
    }

    fn words(&self, now: chrono::DateTime<chrono::Utc>) -> String {
        let (today, _) = engine::calendar::ny(now);
        let t = |at| {
            let (d, t) = engine::calendar::ny(at);
            let t = t.format("%-I:%M %p").to_string().to_lowercase();
            if d == today {
                t
            } else {
                format!("{} {t}", d.format("%b %-d"))
            }
        };
        format!("from {} to {} New York", t(self.since), t(self.until))
    }
}
pub const SEC_PARSE_MOST: Duration = Duration::from_secs(5);

pub async fn sec_parse<T, F>(f: F) -> Result<T, String>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, String> + Send + 'static,
{
    match tokio::time::timeout(SEC_PARSE_MOST, tokio::task::spawn_blocking(f)).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("the document could not be read".into()),
        Err(_) => Err(format!(
            "reading the document took more than {} seconds",
            SEC_PARSE_MOST.as_secs()
        )),
    }
}
const SEC_FEED_MOST_WAIT: Duration = Duration::from_secs(30 * 60);
static SEC_FEED_FAILS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
const SEC_FEED_SEEN_MARK: &str = "news_sec_feed_seen";
const SEC_FEED_COUNT_MARK: &str = "news_sec_feed_count";
const SEC_FEED_COUNT_EVERY: i64 = 15;

pub fn sec_blocking(e: &str) -> bool {
    e.starts_with("HTTP 403")
        || e.starts_with("HTTP 429")
        || e == crate::vendors::SEC_RATE_PAGE
        || e == crate::vendors::SEC_NOT_ASKED
}

fn went<T>(r: &Result<T, String>) -> bool {
    !r.as_ref().is_err_and(|e| {
        e == crate::vendors::SEC_NOT_ASKED
            || e == crate::vendors::SEC_PACE_FULL
            || e == crate::vendors::SEC_BAD_PATH
    })
}

fn ends_at(now: chrono::DateTime<chrono::Utc>, d: Duration) -> chrono::DateTime<chrono::Utc> {
    now + chrono::Duration::from_std(d).unwrap_or_default()
}

const KNOWN_FUNDS: &[&str] = &[
    "SCHX", "SCHB", "IVV", "VOO", "VTI", "IWM", "DIA", "TLT", "USO",
];

fn slow_down(e: &str) -> bool {
    e.starts_with("HTTP 429")
        || e.starts_with("HTTP 5")
        || e.starts_with("no connection")
        || e.starts_with("not JSON")
        || e == "the read did not finish"
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn finnhub_state(&self, ok: bool, detail: &str, n: usize) {
        let _ = self.store().set_news_source(
            news::finnhub::SOURCE,
            FINNHUB_NAME,
            "finnhub",
            FINNHUB_TERMS,
            ok,
            detail,
            n,
        );
    }

    pub async fn finnhub_round(&self) -> Duration {
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::Finnhub::from_env(&e));
        let Some(f) = key else {
            self.finnhub_state(true, "off: no Finnhub key is set; nothing asked", 0);
            return FINNHUB_EVERY;
        };
        if !self.switched_on(news::finnhub::SOURCE) {
            self.finnhub_state(true, "off until switched on on Setup; nothing asked", 0);
            return FINNHUB_EVERY;
        }
        let f = Arc::new(f);
        self.finnhub_round_with(
            move |a| match a {
                FinnhubAsk::Market => f.market_news(),
                FinnhubAsk::Company(s, from, to) => f.company_news(&s, from, to),
            },
            FINNHUB_GAP,
        )
        .await
    }

    pub async fn finnhub_round_with<A>(&self, ask: A, gap: Duration) -> Duration
    where
        A: Fn(FinnhubAsk) -> Result<Value, String> + Send + Sync + 'static,
    {
        use std::sync::atomic::Ordering::Relaxed;
        let ask = Arc::new(ask);
        let known = self.my_symbols();
        let tag_known = self.known_and_scanner_symbols();
        let (stocks, _) = self.stock_symbols();
        let (covered, others): (Vec<String>, Vec<String>) =
            stocks.into_iter().partition(|s| news::finnhub::covers(s));
        let scanner_covered: Vec<String> = self
            .scanner_visible_news_symbols(false)
            .into_iter()
            .filter(|s| news::finnhub::covers(s))
            .collect();
        let turn = FINNHUB_TURN.fetch_add(1, Relaxed);
        let to = self.news_day();
        let from = to - chrono::Duration::days(FINNHUB_DAYS);
        let symbols = if covered.len() >= FINNHUB_SYMBOLS_MAX {
            in_turn(&covered, turn, FINNHUB_SYMBOLS_MAX)
        } else {
            fill_round_symbols(&covered, &scanner_covered, FINNHUB_SYMBOLS_MAX)
                .into_iter()
                .filter(|s| news::finnhub::covers(s))
                .collect()
        };
        let mut asks = vec![FinnhubAsk::Market];
        asks.extend(
            symbols
                .into_iter()
                .map(|s| FinnhubAsk::Company(s, from, to)),
        );
        let (mut asked, mut read, mut new, mut unread, mut failed) = (0usize, 0, 0, 0, 0);
        let mut problems: Vec<String> = vec![];
        let mut stopped: Option<String> = None;
        let mut wait = FINNHUB_EVERY;
        for (i, a) in asks.into_iter().enumerate() {
            if i > 0 && !gap.is_zero() {
                tokio::time::sleep(gap).await;
            }
            let what = match &a {
                FinnhubAsk::Market => "the market".to_string(),
                FinnhubAsk::Company(s, _, _) => s.clone(),
            };
            let sym = match &a {
                FinnhubAsk::Company(s, _, _) => Some(s.clone()),
                FinnhubAsk::Market => None,
            };
            let ask = Arc::clone(&ask);
            let r = tokio::task::spawn_blocking(move || ask(a))
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
            asked += 1;
            self.note_minute(FINNHUB_VENDOR);
            failed += usize::from(r.is_err());
            match r {
                Ok(v) => {
                    if let Some(ref s) = sym {
                        self.note_scanner_news_checked(s, "Finnhub", self.host.now());
                    }
                    let (items, bad) = news::finnhub::headlines(&v, sym.as_deref(), &tag_known);
                    unread += bad;
                    read += items.len();
                    let summaries = items
                        .iter()
                        .filter_map(|(h, s, outlet)| {
                            let from = if outlet.is_empty() {
                                "the summary Finnhub gives".to_string()
                            } else {
                                format!("the summary Finnhub gives (from {outlet})")
                            };
                            Some((h.key.clone(), s.clone()?, from))
                        })
                        .collect();
                    let market = sym.as_ref().is_some_and(|s| !known.contains(s));
                    let hs: Vec<Headline> = items
                        .into_iter()
                        .map(|(mut h, _, _)| {
                            if market && !h.topics.iter().any(|t| t == news::MARKETS) {
                                h.topics.push(news::MARKETS.to_string());
                            }
                            h
                        })
                        .collect();
                    match self.keep_summarised(&hs, summaries) {
                        Ok(n) => new += n,
                        Err(e) => problems.push(format!("{what}: could not be stored: {e}")),
                    }
                }
                Err(e) if e.starts_with("HTTP 401") || e.starts_with("HTTP 403") => {
                    wait = FINNHUB_REFUSED_WAIT;
                    let at = self.host.now() + chrono::Duration::from_std(wait).unwrap_or_default();
                    let (_, t) = engine::calendar::ny(at);
                    stopped = Some(format!(
                        "Finnhub refused the key ({e}); asked again at {} New York, a new key too, unless its Test passes",
                        t.format("%-I:%M %p")
                    ));
                    break;
                }
                Err(e) if slow_down(&e) => {
                    let fails = FINNHUB_FAILS.fetch_add(1, Relaxed) + 1;
                    wait = backoff(FINNHUB_EVERY, fails, FINNHUB_MOST_WAIT);
                    stopped = Some(format!(
                        "{what}: {e}; Finnhub is asked again in {}",
                        minutes_words(wait)
                    ));
                    break;
                }
                Err(e) => problems.push(format!("{what}: {e}")),
            }
        }
        self.count_calls(FINNHUB_VENDOR, asked, failed);
        if stopped.is_none() {
            FINNHUB_FAILS.store(0, Relaxed);
            let _ = self.store().set_mark(FINNHUB_HOLD_MARK, None);
        } else {
            let until = self.host.now() + chrono::Duration::from_std(wait).unwrap_or_default();
            let _ = self
                .store()
                .set_mark(FINNHUB_HOLD_MARK, Some(&until.to_rfc3339()));
        }
        let mut d = format!(
            "{asked} asked (the market and {} symbol{}) · {read} headlines read, {new} new",
            asked.saturating_sub(1),
            if asked == 2 { "" } else { "s" }
        );
        if unread > 0 {
            d += &format!(", {unread} could not be read");
        }
        if !others.is_empty() {
            d += &format!(
                " · not asked (Finnhub's free plan covers North American companies only): {}",
                others.join(", ")
            );
        }
        if let Some(p) = problems.first() {
            d += &format!(" · {} could not be read (first: {p})", problems.len());
        }
        if let Some(s) = &stopped {
            d += &format!(" · {s}");
        }
        self.finnhub_state(stopped.is_none() || new > 0, &d, new);
        wait
    }

    fn sec_state(&self, ok: bool, detail: &str, n: usize) {
        self.sec_line(SEC_ROUND_PART, ok, detail, n);
    }

    fn sec_line(&self, part: &str, ok: bool, detail: &str, n: usize) {
        let detail = self.without_sec_email(detail);
        let _ = self.store().set_mark(
            &format!("{SEC_LINE_MARK}|{part}"),
            Some(&format!("{}\t{detail}", if ok { "ok" } else { "down" })),
        );
        let other = if part == SEC_ROUND_PART {
            SEC_FEED_PART
        } else {
            SEC_ROUND_PART
        };
        let kept = self
            .store()
            .mark(&format!("{SEC_LINE_MARK}|{other}"))
            .ok()
            .flatten()
            .and_then(|v| {
                let (state, words) = v.split_once('\t')?;
                Some((state == "ok", words.to_string()))
            });
        let (round, feed) = match (part == SEC_ROUND_PART, kept) {
            (true, k) => (Some((ok, detail.clone())), k),
            (false, k) => (k, Some((ok, detail.clone()))),
        };
        let all_ok = round.as_ref().is_none_or(|r| r.0) && feed.as_ref().is_none_or(|f| f.0);
        let line = match (round, feed) {
            (Some(r), Some(f)) if r.1 == f.1 => r.1,
            (Some(r), Some(f)) => format!("{} · latest filings: {}", r.1, f.1),
            (Some(r), None) => r.1,
            (None, Some(f)) => format!("latest filings: {}", f.1),
            (None, None) => String::new(),
        };
        let _ = self.store().set_news_source(
            news::sec::SOURCE,
            SEC_NAME,
            "sec",
            SEC_TERMS,
            all_ok,
            &line,
            n,
        );
    }

    pub fn sec_blocked_left(&self) -> Option<Duration> {
        let kept = self.store().mark(SEC_BLOCKED_MARK).ok().flatten()?;
        self.left_of(&kept).filter(|l| !l.is_zero())
    }

    fn sec_refused_now(&self) -> Duration {
        let wait = crate::vendors::SEC_BLOCK.max(self.sec_blocked_left().unwrap_or_default());
        let at = ends_at(self.host.now(), wait).to_rfc3339();
        let _ = self.store().set_mark(SEC_BLOCKED_MARK, Some(&at));
        for v in [SEC_VENDOR, SEC_FEED_VENDOR] {
            if self.first_wait(v, Duration::ZERO) < wait {
                self.set_due(v, wait);
            }
        }
        let words = self.sec_blocked_words(wait);
        self.sec_state(false, &words, 0);
        self.sec_feed_state(false, &words, 0);
        wait
    }

    fn sec_until_words(&self, left: Duration) -> String {
        let (_, t) = engine::calendar::ny(ends_at(self.host.now(), left));
        format!(
            "nothing is asked of the SEC until {} New York",
            t.format("%-I:%M %p").to_string().to_lowercase()
        )
    }

    fn sec_failed(&self, e: &str) -> Option<Duration> {
        sec_blocking(e).then(|| self.sec_refused_now())
    }

    pub fn sec_door(&self) -> Result<crate::vendors::Sec, (bool, String, Duration)> {
        let Some(email) = self.sec_email() else {
            return Err((
                true,
                "off: asks nothing until your contact email is set on Setup".into(),
                SEC_EVERY,
            ));
        };
        let Some(sec) = crate::vendors::Sec::new(&email) else {
            return Err((
                false,
                "the contact email set is not an email's shape; nothing asked".into(),
                SEC_EVERY,
            ));
        };
        if !self.switched_on(news::sec::SOURCE) {
            return Err((
                true,
                "off until switched on on Setup; nothing asked".into(),
                SEC_EVERY,
            ));
        }
        if let Some(left) = self.sec_blocked_left() {
            crate::vendors::SEC_GATE.block(std::time::Instant::now(), left);
            return Err((false, self.sec_blocked_words(left), left));
        }
        Ok(sec)
    }

    fn sec_blocked_words(&self, left: Duration) -> String {
        format!(
            "the SEC refused this program a short while ago; {} (15 minutes at least after a refusal)",
            self.sec_until_words(left)
        )
    }

    fn without_sec_email(&self, text: &str) -> String {
        match self.sec_email() {
            Some(e) => crate::vendors::hide(text, &e, crate::vendors::EMAIL_MARK),
            None => text.to_string(),
        }
    }

    pub fn sec_email(&self) -> Option<String> {
        self.store().mark(SEC_EMAIL_MARK).ok().flatten()
    }

    pub fn news_ticker_on(&self) -> bool {
        !self
            .store()
            .mark(NEWS_TICKER_OFF_MARK)
            .ok()
            .flatten()
            .is_some_and(|v| v == "1")
    }

    pub fn news_ticker_json(&self) -> Value {
        let on = self.news_ticker_on();
        let src = if on {
            format!("no row key={NEWS_TICKER_OFF_MARK} in table screen_marks (on by default)")
        } else {
            format!("table screen_marks, row key={NEWS_TICKER_OFF_MARK}")
        };
        json!({ "on": on, "src": src })
    }

    pub(crate) fn option_underlyings(&self) -> Vec<String> {
        self.store()
            .query_json(
                "SELECT DISTINCT underlying FROM option_positions WHERE contracts > 0 ORDER BY underlying",
                &[],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|r| r["underlying"].as_str().map(|s| s.trim().to_ascii_uppercase()))
            .filter(|s| symbol_ok(s))
            .collect()
    }

    fn sec_feed_waiting(&self) -> Vec<String> {
        let now = self.host.now();
        let fresh = self
            .store()
            .mark(SEC_FEED_OK_MARK)
            .ok()
            .flatten()
            .and_then(|v| chrono::DateTime::parse_from_rfc3339(&v).ok())
            .is_some_and(|t| now - t.with_timezone(&chrono::Utc) < SEC_FEED_WAIT_MOST);
        if !fresh {
            return vec![];
        }
        self.store()
            .mark(SEC_FEED_PENDING_MARK)
            .ok()
            .flatten()
            .map(|v| pending_read(&v))
            .unwrap_or_default()
            .into_iter()
            .map(|(l, _)| l.accession)
            .collect()
    }

    fn sec_kinds(&self) -> HashMap<String, bool> {
        self.store()
            .mark(SEC_KINDS_MARK)
            .ok()
            .flatten()
            .and_then(|v| serde_json::from_str(&v).ok())
            .unwrap_or_default()
    }

    fn sec_learn(&self, symbols: &[String], fund: bool) {
        let mut k = self.sec_kinds();
        if symbols.iter().all(|s| k.get(s) == Some(&fund)) {
            return;
        }
        for s in symbols {
            k.insert(s.clone(), fund);
        }
        if k.len() > SEC_KINDS_MOST {
            k.clear();
            for s in symbols {
                k.insert(s.clone(), fund);
            }
        }
        let _ = self
            .store()
            .set_mark(SEC_KINDS_MARK, Some(&json!(k).to_string()));
    }

    fn sec_companies(
        &self,
        map: &HashMap<String, u64>,
    ) -> (Vec<(String, u64)>, Vec<String>, Vec<String>) {
        let (mut stocks, listed_funds) = self.stock_symbols();
        for u in self.option_underlyings() {
            if !stocks.contains(&u) {
                stocks.push(u);
            }
        }
        let mut funds: Vec<String> = vec![];
        let mut missing: Vec<String> = vec![];
        let mut singles: Vec<(String, u64)> = vec![];
        let kinds = self.sec_kinds();
        for s in stocks {
            let known_fund = listed_funds.contains(&s)
                || kinds.get(&s) == Some(&true)
                || KNOWN_FUNDS.contains(&s.as_str())
                || BIGDATA_NAMES.iter().any(|(k, _)| *k == s)
                || SEC_FUNDS
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .contains(&s);
            if known_fund {
                funds.push(s);
            } else {
                match map.get(&s) {
                    Some(c) => singles.push((s, *c)),
                    None => missing.push(s),
                }
            }
        }
        (singles, funds, missing)
    }

    pub async fn sec_round(&self) -> Duration {
        let sec = match self.sec_door() {
            Ok(s) => s,
            Err((ok, words, wait)) => {
                self.sec_state(ok, &words, 0);
                return wait;
            }
        };
        let sec = Arc::new(sec);
        self.sec_round_with(
            move |a| match a {
                SecAsk::Tickers => sec.tickers(),
                SecAsk::Submissions(c) => sec.submissions(c),
            },
            SEC_GAP,
        )
        .await
    }

    pub async fn sec_round_with<A>(&self, ask: A, gap: Duration) -> Duration
    where
        A: Fn(SecAsk) -> Result<Value, String> + Send + Sync + 'static,
    {
        use std::sync::atomic::Ordering::Relaxed;
        let ask = Arc::new(ask);
        let call = |a: SecAsk| {
            let ask = Arc::clone(&ask);
            async move {
                tokio::task::spawn_blocking(move || ask(a))
                    .await
                    .unwrap_or_else(|_| Err("the read did not finish".into()))
                    .map_err(|e| self.without_sec_email(&e))
            }
        };
        let now = self.host.now();
        if let Some(left) = self.sec_blocked_left() {
            self.sec_state(false, &self.sec_blocked_words(left), 0);
            return left;
        }
        let fail = |e: String, what: &str| -> Duration {
            let refused = self.sec_failed(&e);
            let wait = if refused.is_some() || slow_down(&e) {
                backoff(
                    SEC_EVERY,
                    SEC_FAILS.fetch_add(1, Relaxed) + 1,
                    SEC_MOST_WAIT,
                )
                .max(refused.unwrap_or_default())
            } else {
                SEC_EVERY
            };
            let after = match refused {
                Some(r) => self.sec_until_words(r),
                None => format!("asked again in {}", minutes_words(wait)),
            };
            self.sec_state(false, &format!("{what}: {e}; {after}"), 0);
            wait
        };
        let stale = self.sec_map(now).is_none();
        let mut asked = 0;
        if stale {
            let r = call(SecAsk::Tickers).await;
            asked += 1;
            if went(&r) {
                self.count_call(SEC_VENDOR, r.is_ok());
            }
            match r.map(|v| news::sec::ciks(&v)) {
                Ok(m) if !m.is_empty() => self.sec_map_keep(now, m),
                Ok(_) => return fail("no tickers in it".into(), "the SEC's ticker list"),
                Err(e) => return fail(e, "the SEC's ticker list"),
            }
        }
        let map = self.sec_map(now).unwrap_or_default();
        let (singles, mut funds, missing) = self.sec_companies(&map);
        let turn = SEC_TURN.fetch_add(1, Relaxed);
        let names: Vec<String> = singles.iter().map(|x| x.0.clone()).collect();
        let mut pick = in_turn(&names, turn, SEC_SYMBOLS_MAX);
        let mut scanner_ciks: HashMap<String, u64> = HashMap::new();
        if pick.len() < SEC_SYMBOLS_MAX {
            let kinds = self.sec_kinds();
            let sec_funds = SEC_FUNDS.lock().unwrap_or_else(|p| p.into_inner()).clone();
            for s in self.scanner_visible_news_symbols(false) {
                if pick.len() >= SEC_SYMBOLS_MAX {
                    break;
                }
                if pick.contains(&s)
                    || funds.contains(&s)
                    || kinds.get(&s) == Some(&true)
                    || KNOWN_FUNDS.contains(&s.as_str())
                    || BIGDATA_NAMES.iter().any(|(k, _)| *k == s)
                    || sec_funds.contains(&s)
                {
                    continue;
                }
                if let Some(&cik) = map.get(&s) {
                    scanner_ciks.insert(s.clone(), cik);
                    pick.push(s);
                }
            }
        }
        let since = now - chrono::Duration::days(store::NEWS_KEEP_DAYS);
        let (mut read, mut new, mut companies, mut sent, mut failed) = (0, 0, 0, 0, 0);
        let mut problems: Vec<String> = vec![];
        let mut stopped: Option<String> = None;
        let mut wait = SEC_EVERY;
        for (i, s) in pick.iter().enumerate() {
            if (i > 0 || asked > 0) && !gap.is_zero() {
                tokio::time::sleep(gap).await;
            }
            let cik = singles
                .iter()
                .find(|x| &x.0 == s)
                .map(|x| x.1)
                .or_else(|| scanner_ciks.get(s).copied())
                .unwrap_or(0);
            let r = call(SecAsk::Submissions(cik)).await;
            asked += 1;
            companies += 1;
            if went(&r) {
                sent += 1;
                self.note_minute(SEC_VENDOR);
                failed += usize::from(r.is_err());
            }
            if let Ok(v) = &r {
                self.sec_learn(std::slice::from_ref(s), news::sec::is_fund(v));
            }
            match r {
                Ok(v) if news::sec::is_fund(&v) => {
                    SEC_FUNDS
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .push(s.clone());
                    funds.push(s.clone());
                }
                Ok(v) => {
                    let mut hs = news::sec::headlines(&v, s, cik, since, 20);
                    read += hs.len();
                    let waiting = self.sec_feed_waiting();
                    hs.retain(|h| {
                        !waiting
                            .iter()
                            .any(|a| h.key == format!("{}|{a}", news::sec::SOURCE))
                    });
                    match self.keep(&hs) {
                        Ok(n) => new += n,
                        Err(e) => problems.push(format!("{s}: could not be stored: {e}")),
                    }
                }
                Err(e) if sec_blocking(&e) || slow_down(&e) => {
                    let refused = self.sec_failed(&e);
                    wait = backoff(
                        SEC_EVERY,
                        SEC_FAILS.fetch_add(1, Relaxed) + 1,
                        SEC_MOST_WAIT,
                    )
                    .max(refused.unwrap_or_default());
                    stopped = Some(match refused {
                        Some(r) => format!("{s}: {e}; {}", self.sec_until_words(r)),
                        None => format!(
                            "{s}: {e}; the SEC is asked again in {}",
                            minutes_words(wait)
                        ),
                    });
                    break;
                }
                Err(e) => problems.push(format!("{s}: {e}")),
            }
        }
        self.count_calls(SEC_VENDOR, sent, failed);
        if stopped.is_none() {
            SEC_FAILS.store(0, Relaxed);
        }
        let mut d = format!(
            "{companies} compan{} asked · {read} filings of the last 30 days, {new} new",
            if companies == 1 { "y" } else { "ies" }
        );
        for f in &funds {
            d += &format!(" · {f} is a fund: it files no insider or event reports");
        }
        if !missing.is_empty() {
            d += &format!(
                " · not in the SEC's list of company tickers: {}",
                missing.join(", ")
            );
        }
        if let Some(p) = problems.first() {
            d += &format!(" · {} could not be read (first: {p})", problems.len());
        }
        if let Some(s) = &stopped {
            d += &format!(" · {s}");
        }
        self.sec_state(stopped.is_none() || new > 0, &d, new);
        wait
    }

    fn sec_feed_state(&self, ok: bool, detail: &str, n: usize) {
        self.sec_line(SEC_FEED_PART, ok, detail, n);
    }

    fn sec_feed_count(&self, tally: (usize, usize)) {
        let day = self.news_day().to_string();
        let now = self.host.now();
        let kept = self.store().mark(SEC_FEED_COUNT_MARK).ok().flatten();
        let parsed = kept.as_deref().and_then(|v| {
            let mut p = v.split('|');
            let d = p.next()?.to_string();
            let c: usize = p.next()?.parse().ok()?;
            let e: usize = p.next()?.parse().ok()?;
            let s = chrono::DateTime::parse_from_rfc3339(p.next()?).ok()?;
            Some((d, c, e, s.with_timezone(&chrono::Utc)))
        });
        let (mut d, mut c, mut e, mut since) = parsed.unwrap_or((day.clone(), 0, 0, now));
        let flush = |d: &str, c: usize, e: usize| {
            if c > 0 {
                let _ = self
                    .store()
                    .add_vendor_usage(d, SEC_VENDOR, c as f64, CALLS, 0);
            }
            if e > 0 {
                let _ = self
                    .store()
                    .add_vendor_usage(d, SEC_VENDOR, e as f64, ERRORS, 0);
            }
        };
        if d != day {
            flush(&d, c, e);
            (d, c, e, since) = (day, 0, 0, now);
        }
        c += tally.0;
        e += tally.1;
        if now - since >= chrono::Duration::minutes(SEC_FEED_COUNT_EVERY) {
            flush(&d, c, e);
            (c, e, since) = (0, 0, now);
        }
        let _ = self.store().set_mark(
            SEC_FEED_COUNT_MARK,
            Some(&format!("{d}|{c}|{e}|{}", since.to_rfc3339())),
        );
    }

    async fn sec_call<R>(
        &self,
        read: &Arc<R>,
        r: SecRead,
        tally: &mut (usize, usize),
    ) -> Result<SecText, String>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        let read = Arc::clone(read);
        let out = tokio::task::spawn_blocking(move || read(r))
            .await
            .unwrap_or_else(|_| Err("the read did not finish".into()))
            .map_err(|e| self.without_sec_email(&e));
        if went(&out) {
            tally.0 += 1;
            tally.1 += usize::from(out.is_err());
            self.note_minute(SEC_VENDOR);
        }
        out
    }

    async fn sec_map_with<R>(
        &self,
        read: &Arc<R>,
        tally: &mut (usize, usize),
    ) -> Result<HashMap<String, u64>, String>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        let now = self.host.now();
        if let Some(m) = self.sec_map(now) {
            return Ok(m);
        }
        let t = self.sec_call(read, SecRead::Tickers, tally).await?;
        let v: Value = serde_json::from_str(&t.text).map_err(|_| "not JSON".to_string())?;
        let m = news::sec::ciks(&v);
        if m.is_empty() {
            return Err("no tickers in it".into());
        }
        self.sec_map_keep(now, m.clone());
        Ok(m)
    }

    fn sec_map_owner(&self) -> u64 {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        if let Some(n) = self
            .store()
            .mark(SEC_MAP_OWNER_MARK)
            .ok()
            .flatten()
            .and_then(|v| v.parse().ok())
        {
            return n;
        }
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        match self
            .store()
            .set_mark(SEC_MAP_OWNER_MARK, Some(&n.to_string()))
        {
            Ok(_) => n,
            Err(_) => 0,
        }
    }

    pub(crate) fn sec_map(
        &self,
        now: chrono::DateTime<chrono::Utc>,
    ) -> Option<HashMap<String, u64>> {
        let me = self.sec_map_owner();
        SEC_MAP
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .iter()
            .find(|(k, (at, m))| *k == me && sec_map_fresh(*at, m, now))
            .map(|x| x.1.1.clone())
    }

    pub(crate) fn sec_map_keep(&self, now: chrono::DateTime<chrono::Utc>, m: HashMap<String, u64>) {
        let me = self.sec_map_owner();
        let mut all = SEC_MAP.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|(k, _)| *k != me);
        if all.len() >= 64 {
            all.remove(0);
        }
        all.push((me, (now, m)));
    }

    pub async fn sec_feed_round(&self) -> Duration {
        let sec = match self.sec_door() {
            Ok(s) => Arc::new(s),
            Err((ok, words, wait)) => {
                self.sec_feed_state(ok, &words, 0);
                return if self.sec_blocked_left().is_some() {
                    wait
                } else {
                    SEC_FEED_EVERY
                };
            }
        };
        self.sec_feed_round_with(move |r| sec_read(&sec, r)).await
    }

    pub async fn sec_feed_round_with<R>(&self, read: R) -> Duration
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        use news::edgar::{Kind, LATEST_COUNT, kind_of, role_fits};
        use std::sync::atomic::Ordering::Relaxed;
        if let Some(left) = self.sec_blocked_left() {
            self.sec_feed_state(false, &self.sec_blocked_words(left), 0);
            return left;
        }
        let read = Arc::new(read);
        let mut tally = (0usize, 0usize);
        let stop = |e: &str, what: &str, tally: (usize, usize)| -> Duration {
            self.sec_feed_count(tally);
            let refused = self.sec_failed(e);
            let wait = refused.unwrap_or_else(|| {
                backoff(
                    SEC_FEED_EVERY,
                    SEC_FEED_FAILS.fetch_add(1, Relaxed) + 1,
                    SEC_FEED_MOST_WAIT,
                )
            });
            let after = match refused {
                Some(r) => self.sec_until_words(r),
                None => format!("read again in {}", minutes_words(wait)),
            };
            self.sec_feed_state(false, &format!("{what}: {e}; {after}"), 0);
            wait
        };
        let map = match self.sec_map_with(&read, &mut tally).await {
            Ok(m) => m,
            Err(e) => return stop(&e, "the SEC's ticker list", tally),
        };
        let (singles, _, _) = self.sec_companies(&map);
        if singles.is_empty() {
            self.sec_feed_count(tally);
            self.sec_feed_state(
                true,
                "nothing to look for: no single stock is held, watched or under an option held; the feed is not read",
                0,
            );
            return SEC_FEED_EVERY;
        }
        let mut by_cik: HashMap<u64, Vec<String>> = HashMap::new();
        for (s, c) in &singles {
            by_cik.entry(*c).or_default().push(s.clone());
        }
        let seen = self
            .store()
            .mark(SEC_FEED_SEEN_MARK)
            .ok()
            .flatten()
            .and_then(|v| {
                let (a, t) = v.split_once('|')?;
                let t = chrono::DateTime::parse_from_rfc3339(t).ok()?;
                Some((a.to_string(), t.with_timezone(&chrono::Utc)))
            });
        let (today, _) = engine::calendar::ny(self.host.now());
        let gap = self
            .store()
            .mark(SEC_FEED_GAP_MARK)
            .ok()
            .flatten()
            .and_then(|v| FeedGap::read(&v))
            .filter(|g| g.lost.is_none_or(|d| d == today));
        let back = gap.clone().filter(|g| g.lost.is_none());
        let back_to = match &back {
            Some(g) => Some((g.since_acc.clone(), g.since)),
            None => seen.clone(),
        };
        let most = if back.is_some() {
            SEC_FEED_BACK_PAGES
        } else {
            SEC_FEED_PAGES
        };
        let mut listed: Vec<news::edgar::Listed> = vec![];
        let (mut pages, mut unread, mut capped) = (0u32, 0usize, false);
        let mut later: Option<String> = None;
        loop {
            let r = match self
                .sec_call(&read, SecRead::Latest(pages * LATEST_COUNT), &mut tally)
                .await
            {
                Ok(t) => sec_parse(move || news::edgar::parse_latest(&t.text)).await,
                Err(e) => Err(e),
            };
            let (page, bad) = match r {
                Ok(p) => p,
                Err(e) if pages == 0 || sec_blocking(&e) => {
                    return stop(&e, "the latest filings", tally);
                }
                Err(e) => {
                    later = Some(e);
                    break;
                }
            };
            pages += 1;
            unread += bad;
            let full = page.len() >= LATEST_COUNT as usize;
            let reached = back_to
                .as_ref()
                .is_some_and(|(a, t)| page.iter().any(|l| &l.accession == a || l.updated < *t));
            listed.extend(page);
            if reached || back_to.is_none() || !full {
                break;
            }
            if pages >= most {
                capped = true;
                break;
            }
        }
        let oldest = listed.last().map(|l| l.updated);
        let next_gap = match (capped || later.is_some(), &back_to, oldest) {
            (true, Some((acc, since)), Some(until)) => Some(FeedGap {
                since_acc: acc.clone(),
                since: *since,
                until,
                lost: back
                    .as_ref()
                    .is_some_and(|g| until >= g.until)
                    .then_some(today),
            }),
            _ => gap.clone().filter(|g| g.lost.is_some()),
        };
        let mut filed_by: HashMap<String, Vec<String>> = HashMap::new();
        for l in &listed {
            if kind_of(&l.form) == Some(Kind::Holder) && l.role == "Filed by" {
                filed_by
                    .entry(l.accession.clone())
                    .or_default()
                    .push(l.name.clone());
            }
        }
        let pending = self
            .store()
            .mark(SEC_FEED_PENDING_MARK)
            .ok()
            .flatten()
            .map(|v| pending_read(&v))
            .unwrap_or_default();
        let tries: HashMap<String, u32> = pending
            .iter()
            .map(|(l, n)| (l.accession.clone(), *n))
            .collect();
        let mut mine: Vec<&news::edgar::Listed> = vec![];
        for l in pending.iter().map(|p| &p.0).chain(&listed) {
            let fits = kind_of(&l.form).is_some_and(|k| role_fits(k, &l.role));
            if fits
                && by_cik.contains_key(&l.cik)
                && !mine.iter().any(|m| m.accession == l.accession)
            {
                mine.push(l);
            }
        }
        let read_at = self.host.now();
        let (mut lines, mut problems) = (vec![], vec![]);
        let mut details = 0usize;
        let mut waiting: Vec<(news::edgar::Listed, u32)> = vec![];
        let mut let_go = 0usize;
        let mut replaced = 0usize;
        let mut kinds = self.sec_kinds();
        let mut fund_filings = 0usize;
        for l in &mine {
            let key = format!("{}|{}", news::sec::SOURCE, l.accession);
            let kept = self
                .store()
                .query_json("SELECT id FROM news_items WHERE key = ?1", &[&key])
                .map(|r| !r.is_empty())
                .unwrap_or(false);
            let replace = kept && tries.contains_key(&l.accession);
            if kept && !replace {
                continue;
            }
            let tickers = by_cik.get(&l.cik).cloned().unwrap_or_default();
            let names = filed_by.get(&l.accession).cloned().unwrap_or_default();
            let tried = tries.get(&l.accession).copied().unwrap_or(0) + 1;
            if tickers.iter().any(|t| !kinds.contains_key(t)) {
                match self
                    .sec_call(&read, SecRead::Record(l.cik), &mut tally)
                    .await
                {
                    Ok(k) => {
                        let fund = k.text != "company";
                        self.sec_learn(&tickers, fund);
                        for t in &tickers {
                            kinds.insert(t.clone(), fund);
                        }
                    }
                    Err(e) if sec_blocking(&e) => {
                        return stop(&e, &format!("{}'s record", tickers.join("/")), tally);
                    }
                    Err(e) if tried >= SEC_FEED_TRIES => {
                        problems.push(format!(
                            "{}: not shown, as its record could not be read to tell a fund from a company ({e})",
                            tickers.join("/")
                        ));
                        continue;
                    }
                    Err(_) => {
                        waiting.push(((*l).clone(), tried));
                        continue;
                    }
                }
            }
            if tickers.iter().any(|t| kinds.get(t) == Some(&true)) {
                fund_filings += 1;
                continue;
            }
            match self
                .sec_listed_line(
                    l,
                    &tickers,
                    &names,
                    (read_at, tried >= SEC_FEED_TRIES),
                    &read,
                    &mut tally,
                    &mut details,
                )
                .await
            {
                Ok(Listing::Line(h, problem)) if replace => {
                    if tried < SEC_FEED_TRIES {
                        match self.store().set_news_headline(&h.key, &h.headline) {
                            Ok(true) => replaced += 1,
                            Ok(false) => {}
                            Err(e) => problems.push(format!("could not be stored: {e}")),
                        }
                    }
                    problems.extend(problem);
                }
                Ok(Listing::Line(h, problem)) => {
                    lines.push(*h);
                    problems.extend(problem);
                }
                Ok(Listing::Later) => waiting.push(((*l).clone(), tried)),
                Err(e) => return stop(&e, &format!("{}'s filing", tickers.join("/")), tally),
            }
        }
        let new = match self.keep(&lines) {
            Ok(n) => {
                if let Some(l) = listed.first() {
                    let _ = self.store().set_mark(
                        SEC_FEED_SEEN_MARK,
                        Some(&format!("{}|{}", l.accession, l.updated.to_rfc3339())),
                    );
                }
                let _ = self.store().set_mark(
                    SEC_FEED_GAP_MARK,
                    next_gap.as_ref().map(FeedGap::mark).as_deref(),
                );
                let_go = waiting.len().saturating_sub(SEC_FEED_PENDING_MOST);
                waiting.truncate(SEC_FEED_PENDING_MOST);
                let _ = self
                    .store()
                    .set_mark(SEC_FEED_PENDING_MARK, pending_mark(&waiting).as_deref());
                n
            }
            Err(e) => {
                problems.push(format!("could not be stored: {e}"));
                0
            }
        };
        self.sec_feed_count(tally);
        SEC_FEED_FAILS.store(0, Relaxed);
        let _ = self
            .store()
            .set_mark(SEC_FEED_OK_MARK, Some(&read_at.to_rfc3339()));
        let (_, t) = engine::calendar::ny(read_at);
        let mut d = format!(
            "read every minute, last at {} New York: {} filings listed ({} page{}), {} about your {} compan{}, {new} new",
            t.format("%-I:%M %p").to_string().to_lowercase(),
            listed.len(),
            pages,
            if pages == 1 { "" } else { "s" },
            mine.len(),
            by_cik.len(),
            if by_cik.len() == 1 { "y" } else { "ies" },
        );
        if unread > 0 {
            d += &format!(", {unread} entries could not be read");
        }
        if let Some(e) = later {
            d += &format!(" · a later page could not be read ({e})");
        }
        match &next_gap {
            Some(g) if g.lost.is_some() => {
                d += &format!(
                    " · filings listed {} were not all read (more than this program reads back): the companies' round brings them, every 15 minutes",
                    g.words(read_at)
                )
            }
            Some(g) => {
                d += &format!(
                    " · filings listed {} not all read yet: read back, up to {SEC_FEED_BACK_PAGES} pages a minute",
                    g.words(read_at)
                )
            }
            None => {
                if let Some(g) = &back {
                    d += &format!(" · the filings listed {} were read back", g.words(read_at));
                }
            }
        }
        if let Some(p) = problems.first() {
            d += &format!(" · {} not read in full (first: {p})", problems.len());
        }
        if fund_filings > 0 {
            d += &format!(
                " · {fund_filings} filing{} of a fund passed over",
                if fund_filings == 1 { "" } else { "s" }
            );
        }
        if !waiting.is_empty() {
            d += &format!(
                " · {} filing{} with documents not out yet: read again next minute",
                waiting.len(),
                if waiting.len() == 1 { "" } else { "s" }
            );
        }
        if let_go > 0 {
            d += &format!(
                " · {let_go} more waiting than this program keeps ({SEC_FEED_PENDING_MOST}): the feed does not wait on them; the companies' round brings them as plain lines"
            );
        }
        if replaced > 0 {
            d += &format!(
                " · {replaced} plain line{} given {} numbers",
                if replaced == 1 { "" } else { "s" },
                if replaced == 1 { "its" } else { "their" }
            );
        }
        self.sec_feed_state(true, &d, new);
        SEC_FEED_EVERY
    }

    #[allow(clippy::too_many_arguments)]
    async fn sec_listed_line<R>(
        &self,
        l: &news::edgar::Listed,
        tickers: &[String],
        filed_by: &[String],
        (read_at, last_try): (chrono::DateTime<chrono::Utc>, bool),
        read: &Arc<R>,
        tally: &mut (usize, usize),
        details: &mut usize,
    ) -> Result<Listing, String>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        use news::edgar::Kind;
        let t = tickers.join("/");
        let kind = news::edgar::kind_of(&l.form).unwrap_or(Kind::Event);
        let plain = |why: &str| match kind {
            Kind::Event => news::edgar::event_line(&t, &l.form, &l.items),
            Kind::Insider => news::edgar::insider_plain_line(&t, &l.form, why),
            Kind::Holder => news::edgar::schedule_headline(
                &t,
                &l.form,
                &news::edgar::Schedule::default(),
                filed_by,
            ),
        };
        if kind == Kind::Event {
            return Ok(Listing::Line(
                sec_headline(l, tickers, &plain(""), read_at),
                None,
            ));
        }
        if *details >= SEC_FEED_DETAILS {
            let why = "more filings than this program reads in a minute: open it for its details";
            return Ok(Listing::Line(
                sec_headline(l, tickers, &plain(why), read_at),
                None,
            ));
        }
        *details += 1;
        let read_doc = async |tally: &mut (usize, usize)| -> Result<String, String> {
            let h = self
                .sec_call(read, SecRead::Headers(l.cik, l.accession.clone()), tally)
                .await?;
            let h = news::edgar::parse_headers(&h.text);
            if let Some(why) = h.docs_unread() {
                return Err(why.to_string());
            }
            let name = news::edgar::form_xml(&h, &l.form)
                .ok_or_else(|| "no XML document in the filing".to_string())?;
            let d = self
                .sec_call(read, SecRead::Doc(l.cik, l.accession.clone(), name), tally)
                .await?;
            if d.cut {
                return Err(SEC_DOC_TOO_LARGE.into());
            }
            Ok(d.text)
        };
        let line = match read_doc(tally).await {
            Err(e) if sec_blocking(&e) => return Err(e),
            Err(e) if !last_try && e != SEC_DOC_TOO_LARGE => return Ok(Listing::Later),
            Err(e) => {
                let why = "its details could not be read: open it at sec.gov";
                return Ok(Listing::Line(
                    sec_headline(l, tickers, &plain(why), read_at),
                    Some(format!("{t}: {e}")),
                ));
            }
            Ok(xml) => {
                let (t, form, by) = (t.clone(), l.form.clone(), filed_by.to_vec());
                sec_parse(move || match kind {
                    Kind::Insider => {
                        news::edgar::parse_form4(&xml).map(|f| news::edgar::form4_headline(&t, &f))
                    }
                    _ => news::edgar::parse_schedule13(&xml)
                        .map(|s| news::edgar::schedule_headline(&t, &form, &s, &by)),
                })
                .await
            }
        };
        Ok(match line {
            Ok(line) => Listing::Line(sec_headline(l, tickers, &line, read_at), None),
            Err(e) => {
                let why = "its details could not be read: open it at sec.gov";
                Listing::Line(
                    sec_headline(l, tickers, &plain(why), read_at),
                    Some(format!("{t}: {e}")),
                )
            }
        })
    }

    fn sec_row(&self, id: i64) -> Result<(String, u64, Vec<String>, String), ApiError> {
        let row = self
            .store()
            .query_json(
                "SELECT key, source, headline, link, symbols FROM news_items WHERE id = ?1",
                &[&id],
            )?
            .into_iter()
            .next()
            .filter(|r| r["source"] == news::sec::SOURCE)
            .ok_or_else(|| {
                ApiError::new(
                    axum::http::StatusCode::NOT_FOUND,
                    "that is not a kept SEC filing",
                )
            })?;
        let acc = row["key"]
            .as_str()
            .and_then(|k| k.strip_prefix("SEC|"))
            .filter(|a| news::edgar::acc_ok(a))
            .map(str::to_string);
        let cik = row["link"].as_str().and_then(news::edgar::cik_in_link);
        let (Some(acc), Some(cik)) = (acc, cik) else {
            return Err(ApiError::new(
                axum::http::StatusCode::NOT_FOUND,
                "this filing's number or company could not be read from its row",
            ));
        };
        Ok((
            acc,
            cik,
            split_list(&row["symbols"]),
            row["headline"].as_str().unwrap_or("").to_string(),
        ))
    }

    pub async fn sec_filing_with<R>(&self, id: i64, read: R) -> Result<Value, ApiError>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        let (acc, cik, tickers, headline) = self.sec_row(id)?;
        let link = news::sec::filing_link(cik, &acc);
        let mut v = json!({
            "id": id,
            "accession": acc,
            "link": link,
            "link_words": "Open the filing at sec.gov",
            "src": format!("SEC EDGAR, filing {acc} (row id={id} of news_items); read when opened, kept in memory only"),
        });
        if let Some(kept) = sec_filing_kept(&acc) {
            return Ok(merge(v, kept));
        }
        if let Some(left) = self.sec_blocked_left() {
            v["unread"] = json!(self.sec_blocked_words(left));
            return Ok(v);
        }
        let read = Arc::new(read);
        let mut tally = (0, 0);
        let out = self
            .sec_filing_read(cik, &acc, &tickers, &headline, &read, &mut tally)
            .await;
        self.count_calls(SEC_VENDOR, tally.0, tally.1);
        match out {
            Ok(f) => {
                if f.get("unread").is_none() {
                    sec_filing_keep(&acc, &f);
                }
                Ok(merge(v, f))
            }
            Err(e) => {
                let words = match self.sec_failed(&e) {
                    Some(r) => format!("{e}; {}", self.sec_until_words(r)),
                    None => e,
                };
                v["unread"] = json!(format!("The filing could not be read: {words}."));
                Ok(v)
            }
        }
    }

    async fn sec_filing_read<R>(
        &self,
        cik: u64,
        acc: &str,
        tickers: &[String],
        headline: &str,
        read: &Arc<R>,
        tally: &mut (usize, usize),
    ) -> Result<Value, String>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        use news::edgar::Kind;
        let h = self
            .sec_call(read, SecRead::Headers(cik, acc.to_string()), tally)
            .await?;
        let h = news::edgar::parse_headers(&h.text);
        let form = h.form.clone().unwrap_or_default();
        let t = if tickers.is_empty() {
            "The company".to_string()
        } else {
            tickers.join("/")
        };
        let docs: Vec<Value> = h
            .docs
            .iter()
            .map(|d| {
                json!({
                    "seq": d.seq,
                    "type": d.kind,
                    "name": d.name,
                    "description": d.description,
                    "press": d.is_ex99(),
                    "reads": d.is_ex99() && d.readable(),
                    "link": news::edgar::doc_link(cik, acc, &d.name),
                })
            })
            .collect();
        let mut f = json!({
            "form": form,
            "docs": docs,
            "docs_list": h.docs.iter().map(|d| (d.seq, d.kind.clone(), d.name.clone())).collect::<Vec<_>>(),
        });
        if let Some(why) = h.unread() {
            f["kind"] = json!("other");
            f["unread"] = json!(format!(
                "The filing's details could not be read ({why}): see the filing."
            ));
            return Ok(f);
        }
        let xml = async |tally: &mut (usize, usize)| -> Result<String, String> {
            let name = news::edgar::form_xml(&h, &form)
                .ok_or_else(|| "no XML document in the filing".to_string())?;
            let d = self
                .sec_call(read, SecRead::Doc(cik, acc.to_string(), name), tally)
                .await?;
            if d.cut {
                return Err(SEC_DOC_TOO_LARGE.into());
            }
            Ok(d.text)
        };
        match news::edgar::kind_of(&form) {
            Some(Kind::Insider) => {
                f["kind"] = json!("insider");
                let read = match xml(tally).await {
                    Ok(x) => {
                        let t = t.clone();
                        sec_parse(move || {
                            news::edgar::parse_form4(&x).map(|p| {
                                (
                                    news::edgar::form4_headline(&t, &p),
                                    news::edgar::form4_table(&p),
                                )
                            })
                        })
                        .await
                    }
                    Err(e) => Err(e),
                };
                match read {
                    Ok((line, table)) => {
                        f["line"] = json!(line);
                        f["table"] = table;
                    }
                    Err(e) if sec_blocking(&e) => return Err(e),
                    Err(e) => {
                        f["unread"] = json!(format!(
                            "The Form 4's details could not be read ({e}): see the filing."
                        ))
                    }
                }
            }
            Some(Kind::Holder) => {
                f["kind"] = json!("holder");
                let old = form.starts_with("SC ");
                let s = if old {
                    Err("filed before structured data (Dec 18, 2024)".to_string())
                } else {
                    match xml(tally).await {
                        Ok(x) => sec_parse(move || news::edgar::parse_schedule13(&x)).await,
                        Err(e) => Err(e),
                    }
                };
                match s {
                    Ok(s) => {
                        f["line"] = json!(news::edgar::schedule_headline(&t, &form, &s, &[]));
                        f["holders"] = json!(s.holders.iter().map(|x| json!({
                            "name": x.name.clone().unwrap_or_else(|| news::edgar::NOT_GIVEN.into()),
                            "percent": x.percent.map(|p| format!("{p}%")).unwrap_or_else(|| news::edgar::NOT_GIVEN.into()),
                            "shares": x.shares.map(news::edgar::shares_words).unwrap_or_else(|| news::edgar::NOT_GIVEN.into()),
                        })).collect::<Vec<_>>());
                        f["event"] = json!(s.event);
                    }
                    Err(e) if sec_blocking(&e) => return Err(e),
                    Err(e) => {
                        f["unread"] = json!(format!("No numbers read ({e}): see the filing."))
                    }
                }
            }
            Some(Kind::Event) => {
                f["kind"] = json!("event");
                let items: Vec<String> = if h.items.is_empty() {
                    h.item_names.clone()
                } else {
                    h.items.iter().map(|i| news::sec::items_words(i)).collect()
                };
                f["items"] = json!(items);
                f["line"] = json!(headline);
            }
            None => f["kind"] = json!("other"),
        }
        Ok(f)
    }

    pub async fn sec_exhibit_with<R>(&self, id: i64, seq: u32, read: R) -> Result<Value, ApiError>
    where
        R: Fn(SecRead) -> Result<SecText, String> + Send + Sync + 'static,
    {
        let (acc, cik, _, _) = self.sec_row(id)?;
        let not = |w: &str| ApiError::new(axum::http::StatusCode::NOT_FOUND, w);
        let read = Arc::new(read);
        let mut tally = (0, 0);
        let mut v = json!({
            "id": id,
            "seq": seq,
            "label": SEC_PRESS_LABEL,
            "src": format!("SEC EDGAR, filing {acc}, document {seq}; read when opened, kept in memory only"),
        });
        let docs = match sec_filing_kept(&acc) {
            Some(f) => f["docs_list"].clone(),
            None => {
                if let Some(left) = self.sec_blocked_left() {
                    v["unread"] = json!(self.sec_blocked_words(left));
                    return Ok(v);
                }
                let h = self
                    .sec_call(&read, SecRead::Headers(cik, acc.clone()), &mut tally)
                    .await;
                self.count_calls(SEC_VENDOR, tally.0, tally.1);
                tally = (0, 0);
                match h {
                    Ok(h) => json!(
                        news::edgar::parse_headers(&h.text)
                            .docs
                            .iter()
                            .map(|d| (d.seq, d.kind.clone(), d.name.clone()))
                            .collect::<Vec<_>>()
                    ),
                    Err(e) => {
                        let _ = self.sec_failed(&e);
                        v["unread"] =
                            json!(format!("The filing's documents could not be read: {e}."));
                        return Ok(v);
                    }
                }
            }
        };
        let doc: Option<(u32, String, String)> = docs
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|d| serde_json::from_value(d.clone()).ok())
            .find(|d: &(u32, String, String)| d.0 == seq);
        let Some((_, kind, name)) = doc else {
            return Err(not("no document by that number in this filing"));
        };
        let d = news::edgar::Doc {
            seq,
            kind,
            name: name.clone(),
            description: String::new(),
        };
        v["link"] = json!(news::edgar::doc_link(cik, &acc, &name));
        if !d.is_ex99() {
            return Err(not(
                "only an exhibit 99 is read here; open the others at sec.gov",
            ));
        }
        if !d.readable() {
            v["unread"] =
                json!("This exhibit is not text (a pdf or an image): open it at sec.gov.");
            return Ok(v);
        }
        let key = format!("{acc}|{seq}");
        if let Some((text, cut)) = sec_exhibit_kept(&key) {
            v["text"] = json!(text);
            v["cut"] = json!(cut.then_some(SEC_CUT_WORDS));
            return Ok(v);
        }
        if let Some(left) = self.sec_blocked_left() {
            v["unread"] = json!(self.sec_blocked_words(left));
            return Ok(v);
        }
        let r = self
            .sec_call(&read, SecRead::Doc(cik, acc.clone(), name), &mut tally)
            .await;
        self.count_calls(SEC_VENDOR, tally.0, tally.1);
        match r {
            Ok(t) => {
                let text = news::plain_text(&t.text, SEC_EXHIBIT_CHARS);
                let cut = t.cut || text.chars().count() >= SEC_EXHIBIT_CHARS;
                sec_exhibit_keep(&key, &text, cut);
                v["text"] = json!(text);
                v["cut"] = json!(cut.then_some(SEC_CUT_WORDS));
            }
            Err(e) => {
                let words = match self.sec_failed(&e) {
                    Some(r) => format!("{e}; {}", self.sec_until_words(r)),
                    None => e,
                };
                v["unread"] = json!(format!("The exhibit could not be read: {words}."));
            }
        }
        Ok(v)
    }
}

pub const SEC_PRESS_LABEL: &str = "the company's own press release, from the SEC filing";
pub const SEC_CUT_WORDS: &str = "cut: open it at sec.gov";
const SEC_EXHIBIT_CHARS: usize = 512 * 1024;
const SEC_FILINGS_KEPT: usize = 40;
const SEC_EXHIBITS_BYTES: usize = 4 * 1024 * 1024;

type MemList<T> = std::sync::Mutex<std::collections::VecDeque<(String, T)>>;
static SEC_FILINGS: MemList<Value> = std::sync::Mutex::new(std::collections::VecDeque::new());
static SEC_EXHIBITS: MemList<(String, bool)> =
    std::sync::Mutex::new(std::collections::VecDeque::new());

fn sec_filing_kept(acc: &str) -> Option<Value> {
    SEC_FILINGS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|x| x.0 == acc)
        .map(|x| x.1.clone())
}

fn sec_filing_keep(acc: &str, f: &Value) {
    let mut k = SEC_FILINGS.lock().unwrap_or_else(|p| p.into_inner());
    k.retain(|x| x.0 != acc);
    k.push_back((acc.to_string(), f.clone()));
    while k.len() > SEC_FILINGS_KEPT {
        k.pop_front();
    }
}

fn sec_exhibit_kept(key: &str) -> Option<(String, bool)> {
    SEC_EXHIBITS
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .iter()
        .find(|x| x.0 == key)
        .map(|x| x.1.clone())
}

fn sec_exhibit_keep(key: &str, text: &str, cut: bool) {
    let mut k = SEC_EXHIBITS.lock().unwrap_or_else(|p| p.into_inner());
    k.retain(|x| x.0 != key);
    k.push_back((key.to_string(), (text.to_string(), cut)));
    while k.iter().map(|x| x.1.0.len()).sum::<usize>() > SEC_EXHIBITS_BYTES && k.len() > 1 {
        k.pop_front();
    }
}

fn merge(mut a: Value, b: Value) -> Value {
    if let (Some(a), Value::Object(b)) = (a.as_object_mut(), b) {
        for (k, v) in b {
            if k != "docs_list" {
                a.insert(k, v);
            }
        }
    }
    a
}

fn sec_map_fresh(
    at: chrono::DateTime<chrono::Utc>,
    m: &HashMap<String, u64>,
    now: chrono::DateTime<chrono::Utc>,
) -> bool {
    !m.is_empty() && now >= at && now - at <= chrono::Duration::hours(SEC_MAP_HOURS)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct SecText {
    pub text: String,
    pub cut: bool,
}

impl SecText {
    pub fn whole(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            cut: false,
        }
    }
}

pub fn sec_read(sec: &crate::vendors::Sec, r: SecRead) -> Result<SecText, String> {
    use crate::vendors as v;
    match r {
        SecRead::Tickers => sec.tickers().map(|j| SecText::whole(j.to_string())),
        SecRead::Latest(s) => sec.latest(s).map(SecText::whole),
        SecRead::Record(c) => sec.submissions(c).map(|v| {
            let kind = if news::sec::is_fund(&v) {
                "fund"
            } else {
                "company"
            };
            SecText::whole(kind.to_string())
        }),
        SecRead::Headers(c, a) => sec.filing_headers(c, &a).map(SecText::whole),
        SecRead::Doc(c, a, n) => {
            let most = if n.to_ascii_lowercase().ends_with(".xml") {
                v::SEC_XML_MAX
            } else {
                v::SEC_EXHIBIT_MAX
            };
            sec.document(c, &a, &n, most)
                .map(|(text, cut)| SecText { text, cut })
        }
    }
}

fn sec_headline(
    l: &news::edgar::Listed,
    tickers: &[String],
    line: &str,
    read_at: chrono::DateTime<chrono::Utc>,
) -> Box<Headline> {
    Box::new(Headline {
        published_at: l.updated,
        source: news::sec::SOURCE.into(),
        headline: news::edgar::with_age(line, &news::edgar::age_words(l.updated, read_at)),
        link: news::sec::filing_link(l.cik, &l.accession),
        symbols: tickers.to_vec(),
        about: tickers.to_vec(),
        topics: vec![],
        key: format!("{}|{}", news::sec::SOURCE, l.accession),
    })
}

pub const SCORE_HOW: &[(&str, &str)] = &[
    (
        "same_story",
        "Two headlines are the same story when their first 10 words match, after lowercasing, dropping punctuation, a Dow Jones part mark (-2-) and a leading word like Update. Headlines under 5 words are never matched. It is rough: two outlets wording one event differently count as two stories.",
    ),
    (
        "first",
        "A headline is first when no other source had the same story in the hour before it.",
    ),
    (
        "lead",
        "Against Dow Jones (IBKR's DJ providers): on stories both had within 6 hours, the average minutes this source was earlier (above 0) or later (below 0).",
    ),
    ("mine", "About a symbol you hold or watch now."),
    (
        "summaries",
        "New headlines that came with a summary saying more than the headline, counted when they arrived.",
    ),
    (
        "stories",
        "Interactive Brokers stories read as text in the reader. No other source here gives the story itself.",
    ),
    (
        "opens",
        "Headlines you opened in the reader: a count per source per New York day, nothing about which.",
    ),
    (
        "calls",
        "Requests this program made to the source, and those that failed, per New York day; the busiest minute is since the service started.",
    ),
    (
        "capped",
        "Headline counts (brought) are exact across every kept row. Yours, First and Vs Dow Jones inspect at most the newest 50,000 headlines; when *_capped is true, Yours, First and lead_stories are lower bounds (\"at least\").",
    ),
];

fn limit_words(code: &str) -> &'static str {
    match code {
        "FINNHUB" => {
            "Finnhub's free plan: 60 calls a minute (its terms add 30 a second). This program: waits 1 minute after each round of at most 21 calls spaced 2 seconds apart (at most 21 in any minute, about 13 a minute averaged)."
        }
        "SEC" => {
            "The SEC: 10 requests a second. This program: at most 2 a second and 60 a minute for every SEC request together (the latest filings once a minute, a company's own list every 15 minutes, the reader on a click); nothing for 15 minutes after a refusal."
        }
        "WIREALPHA" => {
            "WireAlpha's free key: 500 requests a minute. This program: one every 15 seconds from 4 AM to 8 PM New York on trading days, one a minute otherwise, at most 4 at once when a full page is all new."
        }
        "MARKETNEWS" => {
            "MarketNewsAPI: 250 requests a day on the trial, 50 on Free, no daily limit on Pro. This program: one every 15 seconds from 4 AM to 8 PM New York on trading days and one a minute otherwise, or as many as the day's limit allows, spread until it starts again at midnight UTC."
        }
        "ALPACA" => {
            "Alpaca says its limit in each answer's X-RateLimit headers and answers 429 past it (Basic allows 200 REST requests a minute and 1 WebSocket connection). This program: one shared real-time news WebSocket connection, plus a REST catch-up every 10 minutes (or 1 minute if the plan limits the stream)."
        }
        BIGDATA_SOURCE => {
            "This program's own: 150 credits a day for the rounds, 300 for the looks."
        }
        "FRB" | "FRB-MP" => "Read every 10 minutes.",
        "ECB" => "Read every 15 minutes (its robots.txt asks 5 seconds between requests).",
        "NASDAQ-HALTS" => "Read once a minute (its terms: at most once a minute).",
        c if c.starts_with("IBKR:") => {
            "IBKR documents no limit for news. This program: 30 symbols every 10 minutes, two requests each, never 8:20 to 9:35 am on a trading day; counted for all IBKR providers together."
        }
        _ => "",
    }
}

fn vendor_of(code: &str) -> Option<String> {
    match code {
        "FINNHUB" => Some(FINNHUB_VENDOR.into()),
        "WIREALPHA" => Some(WIREALPHA_VENDOR.into()),
        "MARKETNEWS" => Some(MARKETNEWS_VENDOR.into()),
        "ALPACA" => Some(ALPACA_VENDOR.into()),
        "SEC" => Some(SEC_VENDOR.into()),
        c if c.starts_with("IBKR:") => Some(IBKR_VENDOR.into()),
        c if FEEDS.iter().any(|f| f.code == c) => Some(format!("feed:{c}")),
        _ => None,
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub fn scoreboard(&self) -> anyhow::Result<Value> {
        self.scoreboard_for(false)
    }

    fn scoreboard_for(&self, screen: bool) -> anyhow::Result<Value> {
        let now = self.host.now();
        let today = self.news_day();
        let mine = self.my_symbols();
        let cutoffs: Vec<chrono::DateTime<chrono::Utc>> = news::score::WINDOWS
            .iter()
            .map(|d| now - chrono::Duration::days(*d))
            .collect();
        let exact = self.store().news_counts_since(screen, &cutoffs)?;
        let total_eligible: usize = exact.values().map(|(t, _)| *t).sum();
        let mut timed: Vec<(i64, news::score::Entry)> = vec![];
        let mut walked_by_source: HashMap<String, usize> = HashMap::new();
        let mut walked_eligible = 0usize;
        let mut oldest_walked: Option<chrono::DateTime<chrono::Utc>> = None;
        self.store()
            .news_newest_in_pieces(store::NEWS_COUNT_MOST, |piece| {
                for r in piece {
                    let parsed = chrono::DateTime::parse_from_rfc3339(&r.published_at)
                        .ok()
                        .map(|dt| dt.with_timezone(&chrono::Utc));
                    if let Some(dt) = parsed {
                        oldest_walked = Some(oldest_walked.map_or(dt, |prev| prev.min(dt)));
                    }
                    if !screen && store::is_screen_only_source(&r.source) {
                        continue;
                    }
                    walked_eligible += 1;
                    *walked_by_source.entry(r.source.clone()).or_default() += 1;
                    let Some(published_at) = parsed else {
                        continue;
                    };
                    timed.push((
                        r.id,
                        news::score::Entry {
                            published_at,
                            mine: r
                                .symbols
                                .split(',')
                                .any(|s| !s.is_empty() && mine.iter().any(|m| m == s)),
                            key: news::score::story_key(&r.headline),
                            source: r.source,
                            summary: false,
                        },
                    ));
                }
                true
            })?;
        let walked_capped = walked_eligible < total_eligible;
        let capped_at = walked_capped.then(|| oldest_walked.unwrap_or(now));
        let any_dj_total = exact
            .iter()
            .any(|(src, (t, _))| news::score::dow_jones(src) && *t > 0);
        let dj_missing = exact.iter().any(|(src, (t, _))| {
            news::score::dow_jones(src) && walked_by_source.get(src).copied().unwrap_or(0) < *t
        });
        timed.sort_by_key(|(id, _)| *id);
        let entries: Vec<news::score::Entry> = timed.into_iter().map(|(_, e)| e).collect();
        let mut scores = news::score::score_entries_capped(&entries, now, capped_at, dj_missing);
        let sources = if screen {
            self.store().news_sources_screen()?
        } else {
            self.store().news_sources()?
        };
        let empty_capped = |code: String| news::score::CappedScore {
            score: news::score::Score {
                source: code,
                windows: news::score::WINDOWS
                    .iter()
                    .map(|d| news::score::Count {
                        days: *d,
                        ..Default::default()
                    })
                    .collect(),
                lead_minutes: None,
                lead_stories: 0,
            },
            first_uncertain: vec![false; news::score::WINDOWS.len()],
            lead_uncertain: false,
        };
        for s in &sources {
            if s.code != IBKR_SOURCE && !scores.iter().any(|x| x.score.source == s.code) {
                scores.push(empty_capped(s.code.clone()));
            }
        }
        for code in exact.keys() {
            if code != IBKR_SOURCE && !scores.iter().any(|x| &x.score.source == code) {
                scores.push(empty_capped(code.clone()));
            }
        }
        scores.sort_by(|a, b| a.score.source.cmp(&b.score.source));
        let counts = self.counts();
        let since = |days: i64| today - chrono::Duration::days(days - 1);
        let counted = |what: &str, code: &str, days: i64| -> i64 {
            counts
                .iter()
                .filter(|c| c.0 == what && c.2 == code && c.1 >= since(days))
                .map(|c| c.3)
                .sum()
        };
        let oldest = since(30).to_string();
        let usage = self.store().query_json(
            "SELECT vendor, unit, day, SUM(units) AS u FROM vendor_usage WHERE day >= ?1 GROUP BY vendor, unit, day",
            &[&oldest],
        )?;
        let used = |vendor: &str, unit: &str, days: i64| -> f64 {
            let from = since(days).to_string();
            usage
                .iter()
                .filter(|r| {
                    r["vendor"] == vendor
                        && r["unit"].as_str().is_some_and(|u| u.starts_with(unit))
                        && r["day"].as_str().is_some_and(|d| d >= from.as_str())
                })
                .filter_map(|r| r["u"].as_f64())
                .sum()
        };
        let busiest = MINUTES.lock().unwrap_or_else(|p| p.into_inner()).clone();
        let today_s = today.to_string();
        let out: Vec<Value> = scores
            .iter()
            .map(|cs| {
                let s = &cs.score;
                let (exact_total, exact_wins) = exact
                    .get(&s.source)
                    .cloned()
                    .unwrap_or_else(|| (0, vec![0; news::score::WINDOWS.len()]));
                let name = sources
                    .iter()
                    .find(|x| x.code == s.source)
                    .map(|x| news::clean_text(&x.name))
                    .unwrap_or_else(|| s.source.clone());
                let label = match s.source.as_str() {
                    "FINNHUB" => "Finnhub".to_string(),
                    "WIREALPHA" => "WireAlpha".to_string(),
                    "MARKETNEWS" => "MarketNewsAPI".to_string(),
                    "ALPACA" => "Alpaca".to_string(),
                    "SEC" => "SEC filings".to_string(),
                    BIGDATA_SOURCE => "Bigdata.com".to_string(),
                    c if c.starts_with("IBKR:") => name.clone(),
                    _ => name.clone(),
                };
                let vendor = vendor_of(&s.source);
                let windows: Vec<Value> = s
                    .windows
                    .iter()
                    .enumerate()
                    .map(|(wi, c)| {
                        let brought = exact_wins.get(wi).copied().unwrap_or(0);
                        let missing = c.brought < brought;
                        let mine_capped = missing && !mine.is_empty();
                        let first_capped =
                            missing || cs.first_uncertain.get(wi).copied().unwrap_or(false);
                        let mut w = json!({
                            "days": c.days,
                            "brought": brought,
                            "mine": c.mine,
                            "first": c.first,
                            "summaries": counted(SUMMARIES_COUNT, &s.source, c.days),
                            "stories": counted(STORIES_COUNT, &s.source, c.days),
                            "opens": counted(OPENS_COUNT, &s.source, c.days),
                            "capped": mine_capped || first_capped,
                            "mine_capped": mine_capped,
                            "first_capped": first_capped,
                        });
                        if let Some(v) = &vendor {
                            w["calls"] = json!(used(v, CALLS, c.days));
                            w["errors"] = json!(used(v, ERRORS, c.days));
                        }
                        if s.source == BIGDATA_SOURCE {
                            w["credits"] = json!((used("bigdata", "credits", c.days) * 10.0).round() / 10.0);
                        }
                        w
                    })
                    .collect();
                let week = &s.windows[1];
                let week_brought = exact_wins.get(1).copied().unwrap_or(0);
                let week_missing = week.brought < week_brought;
                let week_mine_capped = week_missing && !mine.is_empty();
                let week_first_capped =
                    week_missing || cs.first_uncertain.get(1).copied().unwrap_or(false);
                let mine_words = if week_mine_capped {
                    format!("at least {} on your symbols", week.mine)
                } else {
                    format!("{} on your symbols", week.mine)
                };
                let first_words = if week_first_capped {
                    format!("at least {} that nobody else had", week.first)
                } else {
                    format!("{} that nobody else had", week.first)
                };
                let line = format!(
                    "{label}: {} headline{} this week, {mine_words}, {first_words}, {} you opened.",
                    week_brought,
                    if week_brought == 1 { "" } else { "s" },
                    counted(OPENS_COUNT, &s.source, 7),
                );
                let s_missing = walked_by_source.get(&s.source).copied().unwrap_or(0) < exact_total;
                let lead_capped = !news::score::dow_jones(&s.source)
                    && any_dj_total
                    && (s_missing || cs.lead_uncertain);
                json!({
                    "code": s.source,
                    "name": name,
                    "line": line,
                    "windows": windows,
                    "lead_minutes": s.lead_minutes,
                    "lead_stories": s.lead_stories,
                    "lead_capped": lead_capped,
                    "busiest_minute_today": vendor.as_ref().and_then(|v| busiest.iter().find(|m| &m.0 == v && m.1 == today_s).map(|m| m.4)),
                    "limit": limit_words(&s.source),
                    "src": format!(
                        "table news_items, source {} (headlines, symbols, first, lead); screen marks news_count|*|<day>|{} (summaries, stories, opens){}",
                        s.source,
                        s.source,
                        vendor.as_ref().map(|v| format!("; table vendor_usage, vendor {v} (calls, errors)")).unwrap_or_default()
                    ),
                })
            })
            .collect();
        let mut board = json!({
            "sources": out,
            "how": SCORE_HOW.iter().map(|(k, v)| (k.to_string(), json!(v))).collect::<serde_json::Map<_, _>>(),
            "mine": mine,
            "capped": walked_capped,
            "at": now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        });
        if walked_capped {
            board["capped_at"] = json!(store::NEWS_COUNT_MOST);
        }
        Ok(board)
    }
}

pub async fn scoreboard<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let v = tokio::task::spawn_blocking(move || app.scoreboard_for(true))
        .await
        .map_err(|_| ApiError::bad("the scoreboard did not finish"))??;
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewsTickerBody {
    on: bool,
}

pub async fn set_news_ticker<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<NewsTickerBody>,
) -> Answer {
    app.require(&headers)?;
    let before = if app.news_ticker_on() { "on" } else { "off" };
    let after = if b.on { "on" } else { "off" };
    if before != after {
        app.change(
            "news_ticker",
            before,
            &format!("scrolling news ticker strip under the top bar switched {after}"),
        )?;
        app.store()
            .set_mark(NEWS_TICKER_OFF_MARK, (!b.on).then_some("1"))?;
        let _ = app.news_live.tx.send(json!({ "ticker": true, "on": b.on }));
    }
    app.log(
        "/api/setup/news-ticker",
        peer,
        &format!("news ticker {after}"),
    );
    Ok(Json(json!({
        "saved": true,
        "news_ticker": app.news_ticker_json(),
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SecEmailBody {
    email: String,
}

pub async fn set_sec_email<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<SecEmailBody>,
) -> Answer {
    app.require(&headers)?;
    app.secret_peer(peer)?;
    let e = b.email.trim();
    if !crate::vendors::email_ok(e) {
        app.log(
            "/api/setup/sec-email",
            peer,
            "refused: not an email's shape",
        );
        return Err(ApiError::bad(
            "that is not an email's shape (one @, a dot after it, letters, digits and . _ + - only); nothing was kept",
        ));
    }
    let before = if app.sec_email().is_some() {
        "set"
    } else {
        "not set"
    };
    app.change(
        "sec_email",
        before,
        "the SEC contact email set on Setup (sent to sec.gov only; Setup shows it masked, not here)",
    )?;
    app.store().set_mark(SEC_EMAIL_MARK, Some(e))?;
    app.log("/api/setup/sec-email", peer, "the SEC contact email set");
    Ok(Json(json!({
        "saved": true,
        "sec_email": crate::vendors::email_masked(e),
        "offering_alerts": app.offering_status_json(),
    })))
}

pub async fn remove_sec_email<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(_): Json<crate::kalshi_page::Nothing>,
) -> Answer {
    app.require(&headers)?;
    if app.sec_email().is_none() {
        return Ok(Json(json!({"saved": false, "detail": "not set"})));
    }
    app.change(
        "sec_email",
        "set",
        "the SEC contact email taken out on Setup: the SEC source asks nothing",
    )?;
    app.store().set_mark(SEC_EMAIL_MARK, None)?;
    app.log(
        "/api/setup/sec-email/remove",
        peer,
        "the SEC contact email taken out",
    );
    Ok(Json(
        json!({"saved": true, "offering_alerts": app.offering_status_json()}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StoryQ {
    id: i64,
}

pub async fn story<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<StoryQ>,
) -> Answer {
    app.require(&headers)?;
    let a = Arc::clone(&app);
    let mut v = app
        .story(q.id, move |p, i| async move {
            a.host.engine.news_article(&p, &i).await
        })
        .await?;
    let ask = app.marketnews_open().map(|m| move |id: &str| m.article(id));
    app.add_extras_with(q.id, &mut v, ask).await;
    Ok(Json(v))
}

#[derive(serde::Deserialize)]
pub struct ExhibitQ {
    id: i64,
    seq: u32,
}

pub async fn filing<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<StoryQ>,
) -> Answer {
    app.require(&headers)?;
    let v = match app.sec_door() {
        Ok(sec) => {
            let sec = Arc::new(sec);
            app.sec_filing_with(q.id, move |r| sec_read(&sec, r))
                .await?
        }
        Err((_, words, _)) => sec_closed(&app, q.id, &words)?,
    };
    Ok(Json(v))
}

pub async fn exhibit<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ExhibitQ>,
) -> Answer {
    app.require(&headers)?;
    let v = match app.sec_door() {
        Ok(sec) => {
            let sec = Arc::new(sec);
            app.sec_exhibit_with(q.id, q.seq, move |r| sec_read(&sec, r))
                .await?
        }
        Err((_, words, _)) => sec_closed(&app, q.id, &words)?,
    };
    Ok(Json(v))
}

fn sec_closed<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    id: i64,
    words: &str,
) -> Result<Value, ApiError> {
    let (acc, cik, _, _) = app.sec_row(id)?;
    Ok(json!({
        "id": id,
        "accession": acc,
        "link": news::sec::filing_link(cik, &acc),
        "link_words": "Open the filing at sec.gov",
        "unread": format!("Nothing is read from the SEC now: {words}."),
    }))
}

pub const WIREALPHA_VENDOR: &str = "wirealpha";
pub const WIREALPHA_NAME: &str =
    "WireAlpha press releases (PR Newswire, GlobeNewswire, Business Wire, Accesswire)";
pub const WIREALPHA_TERMS: &str = "wirealpha.com terms of service, \"Last updated: April 7, 2026\", operator Trieflow LLC: not to \"Resell, redistribute, or sublicense the Service or API access\" without its written consent; news content \"is provided for informational use only\". For your own use.";
/// Between two of Alpaca's catch-ups, and how long a press that is not asked rests.
pub const PRESS_EVERY: Duration = Duration::from_secs(600);
/// WireAlpha while stocks trade, before and after hours included.
pub const WIREALPHA_TRADING_EVERY: Duration = Duration::from_secs(15);
/// WireAlpha at any other time, and after its first failed ask.
pub const WIREALPHA_EVERY: Duration = Duration::from_secs(60);
pub const PRESS_MORE_PAGES: u32 = 3;
const PRESS_MOST_WAIT: Duration = Duration::from_secs(2 * 3600);
const SEEN_MARK: &str = "news_seen";
pub const REFUSED_MARK: &str = "news_refused";
pub const FINNHUB_HOLD_MARK: &str = "finnhub_hold_until";

/// 4 AM to 8 PM New York on a trading day, or any other time.
pub fn wirealpha_every(now: chrono::DateTime<chrono::Utc>) -> Duration {
    use chrono::Timelike as _;
    let (day, time) = engine::calendar::ny(now);
    if engine::calendar::is_trading_day(day) && (4..20).contains(&time.hour()) {
        WIREALPHA_TRADING_EVERY
    } else {
        WIREALPHA_EVERY
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum PageAt {
    Offset(u32),
    Token(String),
}

/// A headline, its summary and the words that say whose summary it is.
pub type PressItem = (Headline, Option<String>, String);

#[derive(Debug, Default)]
pub struct PressPage {
    pub items: Vec<PressItem>,
    pub listed: usize,
    pub unread: usize,
    pub dropped: std::collections::BTreeMap<String, usize>,
    pub oldest: Option<chrono::DateTime<chrono::Utc>>,
    pub newest: Option<chrono::DateTime<chrono::Utc>>,
    pub next: Option<PageAt>,
    /// Releases whose text is still to come, each with when the source had it.
    pub waiting: Vec<(PressItem, chrono::DateTime<chrono::Utc>)>,
    /// How late the plan gives its news.
    pub late_minutes: u64,
    /// What MarketNewsAPI adds to its stories, by their keys.
    pub extras: Vec<(String, Extras)>,
}

pub struct Press {
    pub code: &'static str,
    pub vendor: &'static str,
    pub label: &'static str,
    pub name: &'static str,
    pub terms: &'static str,
    /// From a good answer to the next ask.
    pub every: fn(chrono::DateTime<chrono::Utc>) -> Duration,
    /// From the first failed ask to the next; each more doubles it.
    pub after_fail: Duration,
    /// The most items of one answer.
    pub page: u32,
    /// Its asks say from when: every page is read, not only while all of it is new.
    pub whole: bool,
    pub list: &'static str,
    pub read: fn(&Value, &[String]) -> PressPage,
}

/// How a press answered last.
#[derive(Default)]
struct PressMemory {
    fails: u32,
    /// The digest of the last answer, when all of it was read and kept.
    same: Option<[u8; 32]>,
    /// The shortest wait its daily limit leaves room for.
    least: Duration,
    /// When the last good round began.
    good: Option<chrono::DateTime<chrono::Utc>>,
    /// When a good round last looked an hour back.
    far: Option<chrono::DateTime<chrono::Utc>>,
    /// The oldest release waiting for its text.
    waiting: Option<chrono::DateTime<chrono::Utc>>,
    /// What is left of the day's requests, none where there is no limit, and when that was read.
    left: Option<(Option<u64>, chrono::DateTime<chrono::Utc>)>,
    /// The plan's live stream, and how many tickers, phrases and publishers are followed on it.
    live: LivePlan,
    following: Option<usize>,
}

pub fn press_over_asked(v: &Value, list: &str, asked: u32) -> Result<(), String> {
    let n = v[list].as_array().map_or(0, Vec::len);
    let asked = asked as usize;
    if n > asked {
        return Err(format!(
            "it listed {n} items, more than the {asked} asked for; none was read"
        ));
    }
    Ok(())
}

pub static WIREALPHA: Press = Press {
    code: news::wirealpha::SOURCE,
    vendor: WIREALPHA_VENDOR,
    label: "WireAlpha",
    name: WIREALPHA_NAME,
    terms: WIREALPHA_TERMS,
    every: wirealpha_every,
    after_fail: WIREALPHA_EVERY,
    page: crate::vendors::PRESS_PAGE,
    whole: false,
    list: "data",
    read: wirealpha_page,
};

pub const MARKETNEWS_VENDOR: &str = "marketnews";
pub const MARKETNEWS_NAME: &str = "MarketNewsAPI press releases (GlobeNewswire, Business Wire, PR Newswire, ACCESS Newswire, Newsfile)";
pub const MARKETNEWS_TERMS: &str =
    "MarketNewsAPI's plans, read Dec 27, 2026: no commercial use and no redistribution.";
/// How far back each ask looks past the last good one, for a release that came to it late.
const MARKETNEWS_BACK: chrono::Duration = chrono::Duration::minutes(5);
/// How far back it looks every `MARKETNEWS_FAR_EVERY`: one in fifty comes over 10 minutes late.
const MARKETNEWS_FAR: chrono::Duration = chrono::Duration::minutes(60);
const MARKETNEWS_FAR_EVERY: chrono::Duration = chrono::Duration::minutes(10);
const MARKETNEWS_FIRST: chrono::Duration = chrono::Duration::days(3);
/// How long a release that gives no ticker yet is held for its text.
const MARKETNEWS_TEXT_WAIT: chrono::Duration = chrono::Duration::minutes(10);
const MARKETNEWS_LIMIT_READ: chrono::Duration = chrono::Duration::minutes(10);
const MARKETNEWS_NIGHT_EVERY: Duration = Duration::from_secs(30 * 60);
/// The trial's requests a day, taken when its answer cannot be read.
const MARKETNEWS_TRIAL: u64 = 250;

pub static MARKETNEWS: Press = Press {
    code: news::marketnews::SOURCE,
    vendor: MARKETNEWS_VENDOR,
    label: "MarketNewsAPI",
    name: MARKETNEWS_NAME,
    terms: MARKETNEWS_TERMS,
    every: wirealpha_every,
    after_fail: WIREALPHA_EVERY,
    page: crate::vendors::MARKETNEWS_PAGE,
    whole: true,
    list: "data",
    read: marketnews_page,
};

/// The wait that makes the requests `left` last until the limit starts again, at midnight UTC.
/// From then until 4 AM New York, one every half hour.
pub fn marketnews_spread(now: chrono::DateTime<chrono::Utc>, left: u64) -> Duration {
    use chrono::Timelike as _;
    let day_left = 24 * 3600 - u64::from(now.num_seconds_from_midnight());
    if engine::calendar::ny(now).1.hour() < 4 || day_left > 20 * 3600 {
        return MARKETNEWS_NIGHT_EVERY;
    }
    // One in ten is kept back for the asks that need a second page.
    Duration::from_secs((day_left * 10).div_ceil(9 * left.max(1)))
}

/// What the plan's live stream allows, by MarketNewsAPI's own count.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum LivePlan {
    #[default]
    None,
    /// So many messages a day.
    Counted,
    Unlimited,
}

pub fn marketnews_live(body: &[u8]) -> LivePlan {
    let v: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let ws = &v["data"]["websocket"];
    if ws["allowed"] != true {
        LivePlan::None
    } else if ws["messages_limit"].is_u64() {
        LivePlan::Counted
    } else {
        LivePlan::Unlimited
    }
}

/// What is left of a day's requests, by MarketNewsAPI's own count: none where there is no limit.
pub fn marketnews_left(body: &[u8]) -> Result<Option<u64>, String> {
    let v: Value = serde_json::from_slice(body).map_err(|_| "the answer was not JSON")?;
    let d = &v["data"];
    if !d["plan"].is_string() {
        return Err("the answer gives no plan".into());
    }
    Ok(d["daily_limit"]
        .as_u64()
        .map(|_| d["remaining_today"].as_u64().unwrap_or(0)))
}

/// From when the next ask looks, and whether that is far back.
fn marketnews_from(
    m: &PressMemory,
    seen: Option<chrono::DateTime<chrono::Utc>>,
    now: chrono::DateTime<chrono::Utc>,
) -> (chrono::DateTime<chrono::Utc>, bool) {
    let most = now - MARKETNEWS_FIRST;
    let Some(good) = m.good else {
        return (seen.map_or(most, |s| most.max(s - MARKETNEWS_FAR)), true);
    };
    let far = m.far.is_none_or(|t| now - t >= MARKETNEWS_FAR_EVERY);
    let from = good - if far { MARKETNEWS_FAR } else { MARKETNEWS_BACK };
    (most.max(m.waiting.map_or(from, |w| from.min(w))), far)
}

pub const ALPACA_VENDOR: &str = "alpaca";
pub const ALPACA_NAME: &str = "Alpaca news";
pub const ALPACA_TERMS: &str =
    "Alpaca's terms: market data for personal, non-commercial use, shown on your own screen only.";
pub const ALPACA_FALLBACK_EVERY: Duration = Duration::from_secs(60);
pub const ALPACA_STREAM_BASE_WAIT: Duration = Duration::from_secs(2);
pub const ALPACA_STREAM_LIMIT_WAIT: Duration = Duration::from_secs(30);
pub const ALPACA_STREAM_MOST_WAIT: Duration = Duration::from_secs(300);
const LIVE_TURNED_DOWN_WAIT: Duration = Duration::from_secs(3600);
const LIVE_BROADCAST_CAP: usize = 256;
/// The most headlines one push takes to the open windows, the newest first.
pub const PUSHED_MOST: usize = 40;
/// By the time index: at the busiest hour of a day it passes under 2,000 rows.
const HEADLINES_BEFORE_SQL: &str = "SELECT headline FROM news_items WHERE published_at >= ?1 AND +id < ?2 AND instr(symbols, ?3) > 0 ORDER BY published_at DESC LIMIT 200";

#[derive(Default)]
struct LiveStreamState {
    connected: bool,
    all_symbols: bool,
    plan_not_included_stamp: Option<String>,
    bounded_symbols_stamp: Option<String>,
    pushed: u64,
}

#[derive(Default)]
pub(crate) struct LinkSeen {
    set: std::collections::HashSet<String>,
    order: std::collections::VecDeque<String>,
}

const LINKS_SEEN_CAP: usize = 4096;

impl LinkSeen {
    fn insert(&mut self, link: String) -> bool {
        if self.set.contains(&link) {
            return false;
        }
        if self.order.len() >= LINKS_SEEN_CAP
            && let Some(old) = self.order.pop_front()
        {
            self.set.remove(&old);
        }
        self.set.insert(link.clone());
        self.order.push_back(link);
        true
    }
}

const STREAM_EVENTS_CAP: usize = 64;

/// True for as long as it lives.
struct Alive(Arc<std::sync::atomic::AtomicBool>);

impl Alive {
    fn new(flag: &Arc<std::sync::atomic::AtomicBool>) -> Self {
        flag.store(true, std::sync::atomic::Ordering::SeqCst);
        Self(Arc::clone(flag))
    }
}

impl Drop for Alive {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::SeqCst);
    }
}

pub struct NewsLive {
    stop: std::sync::atomic::AtomicBool,
    stop_note: tokio::sync::Notify,
    pub(crate) tx: tokio::sync::broadcast::Sender<Value>,
    running: std::sync::atomic::AtomicBool,
    session_alive: Arc<std::sync::atomic::AtomicBool>,
    /// MarketNewsAPI's live stream is connected or connecting.
    following: Arc<std::sync::atomic::AtomicBool>,
    state: std::sync::Mutex<LiveStreamState>,
    press: std::sync::Mutex<HashMap<&'static str, PressMemory>>,
    marked: std::sync::Mutex<breaking::Marked>,
    picked: std::sync::Mutex<HashSet<String>>,
    /// MarketNewsAPI's extras by the key of its own copy, and whether that one was asked for alone.
    extras: std::sync::Mutex<Vec<(String, (Extras, bool))>>,
    pub(crate) trending: crate::news_archive::Trending,
    pub(crate) logos: crate::logos::Logos,
}

impl Default for NewsLive {
    fn default() -> Self {
        let (tx, _) = tokio::sync::broadcast::channel(LIVE_BROADCAST_CAP);
        Self {
            tx,
            stop: std::sync::atomic::AtomicBool::new(false),
            stop_note: tokio::sync::Notify::new(),
            running: std::sync::atomic::AtomicBool::new(false),
            session_alive: Arc::default(),
            following: Arc::default(),
            state: std::sync::Mutex::new(LiveStreamState::default()),
            press: Default::default(),
            marked: Default::default(),
            picked: Default::default(),
            extras: Default::default(),
            trending: Default::default(),
            logos: Default::default(),
        }
    }
}

impl NewsLive {
    fn press<T>(&self, p: &Press, with: impl FnOnce(&mut PressMemory) -> T) -> T {
        let mut all = self.press.lock().unwrap_or_else(|e| e.into_inner());
        with(all.entry(p.vendor).or_default())
    }

    fn extras(&self, key: &str) -> Option<(Extras, bool)> {
        let kept = self.extras.lock().unwrap_or_else(|e| e.into_inner());
        kept.iter().find(|x| x.0 == key).map(|x| x.1.clone())
    }

    fn keep_extras(&self, new: Vec<(String, Extras)>, asked: bool) {
        for (key, x) in new {
            let (was, before) = self.extras(&key).unwrap_or_default();
            let it = (key, (x.over(was), asked || before));
            let mut kept = self.extras.lock().unwrap_or_else(|e| e.into_inner());
            remember_into(&mut kept, std::iter::once(it), EXTRAS_MOST);
        }
    }

    /// One more failed ask of `p` in a row: how many now.
    fn press_failed(&self, p: &Press) -> u32 {
        self.press(p, |m| {
            m.same = None;
            m.fails += 1;
            m.fails
        })
    }

    pub fn shutdown(&self) {
        self.stop.store(true, std::sync::atomic::Ordering::SeqCst);
        self.stop_note.notify_waiters();
        self.stop_note.notify_one();
    }

    pub async fn stop_and_wait(&self, wait: Duration) -> bool {
        self.shutdown();
        let end = Instant::now() + wait;
        while self.stream_running() && Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let gone = !self.stream_running();
        if !gone {
            eprintln!("news: the live stream's thread was still alive after {wait:?}");
        }
        gone
    }

    /// The stocks the user picked to be watched, from the page that keeps them.
    pub(crate) fn follow(&self, picked: HashSet<String>) {
        *self.picked.lock().unwrap_or_else(|p| p.into_inner()) = picked;
    }

    fn picked(&self) -> HashSet<String> {
        let picked = self.picked.lock();
        picked.unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn listeners(&self) -> usize {
        self.tx.receiver_count()
    }

    pub fn stopping(&self) -> bool {
        self.stop.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn stream_running(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
            || self.session_alive.load(std::sync::atomic::Ordering::SeqCst)
            || self.following.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub fn subscribe(&self) -> tokio::sync::broadcast::Receiver<Value> {
        self.tx.subscribe()
    }

    pub fn connected(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .connected
    }

    pub fn pushed(&self) -> u64 {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).pushed
    }

    pub fn is_running(&self) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn bump_pushed(&self, n: u64) {
        self.state.lock().unwrap_or_else(|p| p.into_inner()).pushed += n;
    }

    fn set_connected(&self, connected: bool, all_symbols: bool, bounded_stamp: Option<String>) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.connected = connected;
        s.all_symbols = all_symbols;
        if connected {
            s.bounded_symbols_stamp = if all_symbols { None } else { bounded_stamp };
        }
    }

    fn mark_plan_not_included(&self, stamp: Option<String>) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.connected = false;
        s.all_symbols = false;
        s.plan_not_included_stamp = stamp;
    }

    pub fn reset_plan_marks(&self) {
        let mut s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.plan_not_included_stamp = None;
        s.bounded_symbols_stamp = None;
    }

    pub fn plan_not_included_for(&self, root: &std::path::Path) -> bool {
        let Some(cur) = crate::logins::env_stamp(root, ALPACA_VENDOR) else {
            return false;
        };
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .plan_not_included_stamp
            .as_deref()
            == Some(cur.as_str())
    }

    pub fn needs_fast_alpaca_poll(&self, root: &std::path::Path) -> bool {
        let Some(cur) = crate::logins::env_stamp(root, ALPACA_VENDOR) else {
            return false;
        };
        let s = self.state.lock().unwrap_or_else(|p| p.into_inner());
        s.plan_not_included_stamp.as_deref() == Some(cur.as_str())
            || s.bounded_symbols_stamp.as_deref() == Some(cur.as_str())
    }
}

pub static ALPACA: Press = Press {
    code: news::alpaca::SOURCE,
    vendor: ALPACA_VENDOR,
    label: "Alpaca",
    name: ALPACA_NAME,
    terms: ALPACA_TERMS,
    every: |_| PRESS_EVERY,
    after_fail: Duration::from_secs(2 * PRESS_EVERY.as_secs()),
    page: crate::vendors::PRESS_PAGE,
    whole: false,
    list: "news",
    read: alpaca_page,
};

pub fn alpaca_page(v: &Value, known: &[String]) -> PressPage {
    let r = news::alpaca::read(v, known);
    PressPage {
        items: r
            .items
            .into_iter()
            .map(|i| {
                let from = format!("the summary Alpaca gives (from {})", i.outlet);
                (i.headline, i.summary, from)
            })
            .collect(),
        listed: r.listed,
        unread: r.unread,
        dropped: Default::default(),
        oldest: r.oldest,
        newest: r.newest,
        next: r.next.map(PageAt::Token),
        ..Default::default()
    }
}

/// Whose words a story's own summary is.
fn marketnews_words(i: &news::marketnews::Item) -> String {
    let what = if i.release { "release" } else { "article" };
    let mut from = format!("the {what}, as MarketNewsAPI gives it ({}", i.outlet);
    if let Some(w) = news::wirealpha::received_words(i.received_minutes) {
        from += &format!("; {w}");
    }
    from.push(')');
    from
}

pub fn marketnews_page(v: &Value, _known: &[String]) -> PressPage {
    let r = news::marketnews::read(v);
    let (mut items, mut waiting, mut extras) = (vec![], vec![], vec![]);
    for i in r.items {
        let from = marketnews_words(&i);
        extras.push((i.headline.key.clone(), i.extras));
        let had = i.headline.published_at
            + chrono::Duration::minutes(i.received_minutes.unwrap_or_default());
        let item = (i.headline, i.summary, from);
        if i.waits {
            waiting.push((item, had));
        } else {
            items.push(item);
        }
    }
    let mut dropped = std::collections::BTreeMap::new();
    if r.other_wires > 0 {
        dropped.insert("other".into(), r.other_wires);
    }
    PressPage {
        items,
        listed: r.listed,
        unread: r.unread,
        dropped,
        oldest: r.oldest,
        newest: r.newest,
        next: r.next.map(PageAt::Token),
        waiting,
        late_minutes: r.delayed_minutes,
        extras,
    }
}

pub fn wirealpha_page(v: &Value, known: &[String]) -> PressPage {
    let r = news::wirealpha::read(v, known);
    let offset = v["offset"].as_u64().unwrap_or(0) as u32;
    PressPage {
        items: r
            .items
            .into_iter()
            .map(|i| {
                let mut from = format!("the snippet WireAlpha gives ({}", i.outlet);
                if let Some(w) = news::wirealpha::received_words(i.received_minutes) {
                    from += &format!("; {w}");
                }
                from.push(')');
                (i.headline, i.summary, from)
            })
            .collect(),
        listed: r.listed,
        unread: r.unread,
        dropped: r.dropped,
        oldest: r.oldest,
        newest: r.newest,
        next: Some(PageAt::Offset(
            offset.saturating_add(crate::vendors::PRESS_PAGE),
        )),
        ..Default::default()
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn press_state(&self, p: &Press, ok: bool, detail: &str, n: usize) {
        let mut detail = detail.to_string();
        if let Some(n) = self.news_live.press(p, |m| m.following) {
            detail += &format!(" · {n} followed live");
        }
        let _ = self
            .store()
            .set_news_source(p.code, p.name, p.vendor, p.terms, ok, &detail, n);
    }

    /// True while the Finnhub round waits out a refusal or a "slow down".
    pub(crate) fn finnhub_held(&self, now: chrono::DateTime<chrono::Utc>) -> bool {
        self.store()
            .mark(FINNHUB_HOLD_MARK)
            .ok()
            .flatten()
            .and_then(|t| chrono::DateTime::parse_from_rfc3339(&t).ok())
            .is_some_and(|t| t.with_timezone(&chrono::Utc) > now)
    }

    pub(crate) fn refused_now(&self, vendor: &str) -> bool {
        let key = format!("{REFUSED_MARK}|{vendor}");
        let Ok(Some(kept)) = self.store().mark(&key) else {
            return false;
        };
        if crate::logins::env_stamp(&self.root, vendor).as_deref() == Some(kept.as_str()) {
            return true;
        }
        let _ = self.store().set_mark(&key, None);
        false
    }

    pub fn refusal_ends(&self, vendor: &str) {
        let _ = self
            .store()
            .set_mark(&format!("{REFUSED_MARK}|{vendor}"), None);
        if vendor == ALPACA_VENDOR {
            self.news_live.reset_plan_marks();
        }
    }

    pub fn press_test_passed(&self, vendor: &str) {
        self.refusal_ends(vendor);
        let every = if vendor == ALPACA_VENDOR {
            PRESS_EVERY
        } else {
            wirealpha_every(self.host.now())
        };
        if self.first_wait(vendor, Duration::ZERO) > every {
            self.set_due(vendor, START_WAIT);
        }
    }

    pub async fn wirealpha_round(&self) -> Duration {
        let p = &WIREALPHA;
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::WireAlpha::from_env(&e));
        let Some(w) = key else {
            self.press_state(p, true, "off: no WireAlpha key is set; nothing asked", 0);
            return PRESS_EVERY;
        };
        if !self.switched_on(p.code) {
            self.press_state(p, true, "off until switched on on Setup; nothing asked", 0);
            return PRESS_EVERY;
        }
        if self.refused_now(p.vendor) {
            self.press_state(p, false, &refused_words(p), 0);
            return PRESS_EVERY;
        }
        let w = Arc::new(w);
        self.press_round_with(p, move |at| match at {
            None => w.articles(0),
            Some(PageAt::Offset(o)) => w.articles(o),
            Some(PageAt::Token(_)) => Err("not a page WireAlpha gives".into()),
        })
        .await
    }

    fn marketnews_on(&self) -> Option<crate::vendors::MarketNews> {
        let env = station_core::Env::load(&self.root).ok()?;
        crate::vendors::MarketNews::from_env(&env).filter(|_| self.switched_on(MARKETNEWS.code))
    }

    /// MarketNewsAPI for something looked up in it, or why it is not asked.
    pub(crate) fn marketnews_asked(&self) -> Result<crate::vendors::MarketNews, String> {
        let p = &MARKETNEWS;
        let m = self
            .marketnews_on()
            .ok_or("MarketNewsAPI is off on Setup")?;
        if self.refused_now(p.vendor) {
            return Err(refused_words(p));
        }
        if self
            .news_live
            .press(p, |m| m.left.is_some_and(|l| l.0 == Some(0)))
        {
            return Err(MARKETNEWS_USED_UP.into());
        }
        Ok(m)
    }

    /// MarketNewsAPI for a story that opens without it too: only while its rounds go well.
    fn marketnews_open(&self) -> Option<crate::vendors::MarketNews> {
        let well = self.news_live.press(&MARKETNEWS, |m| m.fails == 0);
        self.marketnews_asked().ok().filter(|_| well)
    }

    /// Counts a request made outside the rounds, which share the same day's limit.
    pub(crate) fn marketnews_called(&self, failed: bool) {
        self.count_calls(MARKETNEWS_VENDOR, 1, usize::from(failed));
        self.news_live.press(&MARKETNEWS, |m| {
            if let Some((Some(left), _)) = &mut m.left {
                *left = left.saturating_sub(1);
            }
        });
    }

    /// Adds what MarketNewsAPI has of an opened story, whichever source told it first. It is asked
    /// for a story once, and only when the rounds have not read its summary.
    pub async fn add_extras_with<A>(&self, id: i64, story: &mut Value, ask: Option<A>)
    where
        A: FnOnce(&str) -> Result<Vec<u8>, String> + Send + 'static,
    {
        let Ok(Some(key)) = self.store().news_retold(id) else {
            return;
        };
        let kept = self.news_live.extras(&key);
        if !kept.is_some_and(|(x, asked)| asked || x.summary.is_some())
            && let Some(ask) = ask
            && let Some((_, article)) = key.split_once('|')
        {
            let article = article.to_string();
            let read = tokio::task::spawn_blocking(move || ask(&article))
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
            self.marketnews_called(read.is_err());
            let x = match read {
                Ok(b) => serde_json::from_slice::<Value>(&b)
                    .ok()
                    .filter(|v| v["data"].is_object())
                    .map(|v| Extras::read(&v["data"])),
                Err(e) => e.starts_with("HTTP 404").then(Extras::default),
            };
            if let Some(x) = x {
                self.news_live.keep_extras(vec![(key.clone(), x)], true);
            }
        }
        if let Some((x, _)) = self.news_live.extras(&key) {
            add_to_story(story, x);
        }
    }

    pub async fn marketnews_round(&self) -> Duration {
        let p = &MARKETNEWS;
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::MarketNews::from_env(&e));
        let Some(m) = key else {
            self.press_state(
                p,
                true,
                "off: no MarketNewsAPI key is set; nothing asked",
                0,
            );
            return PRESS_EVERY;
        };
        if !self.switched_on(p.code) {
            self.press_state(p, true, "off until switched on on Setup; nothing asked", 0);
            return PRESS_EVERY;
        }
        if self.refused_now(p.vendor) {
            self.press_state(p, false, &refused_words(p), 0);
            return PRESS_EVERY;
        }
        let m = Arc::new(m);
        let limit = Arc::clone(&m);
        self.marketnews_round_with(
            move || limit.usage(),
            move |from, at| match at {
                None => m.releases(from, None),
                Some(PageAt::Token(t)) => m.releases(from, Some(&t)),
                Some(PageAt::Offset(_)) => Err("not a page MarketNewsAPI gives".into()),
            },
        )
        .await
    }

    pub async fn marketnews_round_with<L, A>(&self, limit: L, ask: A) -> Duration
    where
        L: FnOnce() -> Result<Vec<u8>, String> + Send + 'static,
        A: Fn(chrono::DateTime<chrono::Utc>, Option<PageAt>) -> Result<Vec<u8>, String>
            + Send
            + Sync
            + 'static,
    {
        let p = &MARKETNEWS;
        let now = self.host.now();
        let known = self.news_live.press(p, |m| {
            m.left.filter(|(left, at)| {
                left.is_none() && m.fails == 0 && now - *at < MARKETNEWS_LIMIT_READ
            })
        });
        let left = match known {
            Some((left, _)) => left,
            None => {
                let read = tokio::task::spawn_blocking(move || {
                    limit().and_then(|b| Ok((marketnews_left(&b)?, marketnews_live(&b))))
                })
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
                self.news_live.press(p, |m| {
                    if let Ok((left, live)) = read {
                        m.left = Some((left, now));
                        m.live = live;
                    }
                    m.left.map_or(Some(MARKETNEWS_TRIAL), |l| l.0)
                })
            }
        };
        if left == Some(0) {
            self.press_state(p, false, MARKETNEWS_USED_UP, 0);
            return PRESS_EVERY;
        }
        let seen = self.press_seen(p);
        let (from, far) = self.news_live.press(p, |m| {
            m.least = left.map_or(Duration::ZERO, |n| marketnews_spread(now, n));
            marketnews_from(m, seen, now)
        });
        let wait = self.press_round_with(p, move |at| ask(from, at)).await;
        self.news_live.press(p, |m| {
            if far && m.good.is_some_and(|g| g >= now) {
                m.far = Some(now);
            }
        });
        wait
    }

    /// What its live stream follows: the words the news watches wait for, then each stock and fund
    /// held or watched. Where messages are not counted, the five wires too, whose releases the
    /// rounds bring otherwise.
    fn marketnews_channels(&self) -> Vec<String> {
        let watches = self.store().watches().unwrap_or_default();
        let words = crate::watches::news_words(&watches);
        let mut out: Vec<String> = words.iter().map(|w| format!("keyword:{w}")).collect();
        if self.news_live.press(&MARKETNEWS, |m| m.live) == LivePlan::Unlimited {
            let wires = news::marketnews::WIRES.iter();
            out.extend(wires.map(|w| format!("source:{}", w.0)));
        }
        let symbols = self.stock_symbols().0;
        out.extend(symbols.iter().map(|s| format!("ticker:{s}")));
        out.truncate(crate::vendors::MARKETNEWS_CHANNELS);
        out
    }

    /// Keeps a story of the live stream that is on a stock held or watched, that has the words of a
    /// news watch in its headline, or that is a release of the five wires. The words may have
    /// matched only its summary, which no watch reads.
    fn marketnews_streamed(&self, article: &Value) {
        let mine = self.stock_symbols().0;
        let Some(i) = news::marketnews::streamed(article, &news::sec::name_of) else {
            return;
        };
        let wanted = || {
            let watches = self.store().watches().unwrap_or_default();
            crate::watches::headline_hits(
                &i.headline.headline,
                &crate::watches::news_words(&watches),
            )
        };
        let on_mine = i.headline.symbols.iter().any(|s| mine.contains(s));
        // A release without its text yet is left to the rounds, which wait for it.
        if i.waits || !(i.release || on_mine || wanted()) {
            return;
        }
        let from = marketnews_words(&i);
        let key = i.headline.key.clone();
        let item = [(i.headline, i.summary, from)];
        let kept = self.links_kept_of_new(MARKETNEWS.code, &item);
        let [(headline, summary, from)] = item;
        if (kept.iter()).any(|(link, k)| headline.link.as_ref() == Some(link) && *k != key) {
            return;
        }
        self.news_live
            .keep_extras(vec![(key.clone(), i.extras)], false);
        let summaries = summary.map(|s| (key, s, from)).into_iter().collect();
        if let Err(e) = self.keep_summarised(&[headline], summaries) {
            eprintln!("news: a live story of MarketNewsAPI could not be stored: {e}");
        }
    }

    /// One connection to MarketNewsAPI's live stream, from its start to its end, and how long to
    /// wait before the next. None while there is nothing to connect with or to follow.
    pub async fn marketnews_follow_with<F>(
        self: &Arc<Self>,
        fails: &mut u32,
        follow: F,
    ) -> Option<Duration>
    where
        F: FnOnce(
                crate::vendors::MarketNews,
                &dyn Fn() -> Vec<String>,
                &dyn Fn() -> bool,
                &mut dyn FnMut(LiveSaid),
            ) -> LiveEnd
            + Send
            + 'static,
    {
        let p = &MARKETNEWS;
        let client = self.marketnews_on()?;
        if self.refused_now(p.vendor)
            || self.news_live.press(p, |m| m.live) == LivePlan::None
            || self.marketnews_channels().is_empty()
        {
            return None;
        }
        let stamp = crate::logins::env_stamp(&self.root, p.vendor);
        let alive = Alive::new(&self.news_live.following);
        let me = Arc::clone(self);
        let started = Instant::now();
        let end = tokio::task::spawn_blocking(move || {
            let _alive = alive;
            let keep = || {
                !me.news_live.stopping()
                    && me.switched_on(p.code)
                    && !me.refused_now(p.vendor)
                    && crate::logins::env_stamp(&me.root, p.vendor) == stamp
            };
            let mut said = |s| match s {
                LiveSaid::Following(n) => me.news_live.press(p, |m| m.following = Some(n)),
                LiveSaid::Article(a) => me.marketnews_streamed(&a),
                LiveSaid::UsedUp => {
                    eprintln!("news: MarketNewsAPI's live messages for today are used");
                }
            };
            follow(client, &|| me.marketnews_channels(), &keep, &mut said)
        })
        .await
        .unwrap_or_else(|_| LiveEnd::Closed("the thread ended".into()));
        self.news_live.press(p, |m| m.following = None);
        let words = match end {
            LiveEnd::Stopped => {
                *fails = 0;
                return Some(Duration::from_secs(1));
            }
            // The same key fails again: the rounds see a refused one, and the plan's limits, too.
            LiveEnd::Refused | LiveEnd::NotIncluded => {
                eprintln!("news: MarketNewsAPI's live stream: {end:?}");
                return Some(LIVE_TURNED_DOWN_WAIT);
            }
            LiveEnd::Taken => "its connections are all in use".to_string(),
            LiveEnd::Closed(words) => words,
        };
        *fails = if started.elapsed() >= Duration::from_secs(60) {
            1
        } else {
            fails.saturating_add(1)
        };
        let wait = backoff(ALPACA_STREAM_BASE_WAIT, *fails, ALPACA_STREAM_MOST_WAIT);
        eprintln!(
            "news: MarketNewsAPI's live stream: {words}; again in {}s",
            wait.as_secs()
        );
        Some(wait)
    }

    /// The newest item `p` gave so far.
    fn press_seen(&self, p: &Press) -> Option<chrono::DateTime<chrono::Utc>> {
        let kept = self.store().mark(&format!("{SEEN_MARK}|{}", p.vendor));
        let t = chrono::DateTime::parse_from_rfc3339(&kept.ok()??).ok()?;
        Some(t.with_timezone(&chrono::Utc))
    }

    pub fn alpaca_delete_failed(&self) -> Option<String> {
        self.alpaca_delete_failed
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
    }

    pub fn alpaca_rows_go_if_unused(&self) -> Result<usize, String> {
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::Alpaca::from_env(&e));
        if key.is_some() || self.switched_on(ALPACA.code) {
            *self
                .alpaca_delete_failed
                .lock()
                .unwrap_or_else(|p| p.into_inner()) = None;
            return Ok(0);
        }
        let prefix = format!("{}|", ALPACA.code);
        let mut kept = SUMMARIES.lock().unwrap_or_else(|p| p.into_inner());
        kept.remove(summaries_of(ALPACA.code).0);
        for s in kept.values_mut() {
            s.retain(|x| !x.0.starts_with(&prefix));
        }
        drop(kept);
        let gone = self
            .fault("news delete")
            .and_then(|()| self.store().delete_news_of(ALPACA.code));
        let mut failed = self
            .alpaca_delete_failed
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        match gone {
            Ok(n) => {
                *failed = None;
                Ok(n)
            }
            Err(e) => {
                let words = format!(
                    "its stored headlines could not be deleted ({e}); tried again at the next round"
                );
                eprintln!("news: Alpaca: {words}");
                *failed = Some(words.clone());
                drop(failed);
                self.press_state(
                    &ALPACA,
                    false,
                    &format!("off: no Alpaca key is set; nothing asked · {words}"),
                    0,
                );
                Err(words)
            }
        }
    }

    pub async fn alpaca_round(&self) -> Duration {
        let p = &ALPACA;
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::Alpaca::from_env(&e));
        let Some(a) = key else {
            if self.alpaca_rows_go_if_unused().is_ok() {
                self.press_state(p, true, "off: no Alpaca key is set; nothing asked", 0);
            }
            return PRESS_EVERY;
        };
        if !self.switched_on(p.code) {
            self.press_state(p, true, "off until switched on on Setup; nothing asked", 0);
            return PRESS_EVERY;
        }
        if self.refused_now(p.vendor) {
            self.press_state(p, false, &refused_words(p), 0);
            return PRESS_EVERY;
        }
        let start = self.host.now() - chrono::Duration::days(crate::vendors::ALPACA_DAYS);
        let a = Arc::new(a);
        let a_scan = Arc::clone(&a);
        let wait = self
            .press_round_with(p, move |at| match at {
                None => a.news(start, None),
                Some(PageAt::Token(t)) => a.news(start, Some(&t)),
                Some(PageAt::Offset(_)) => Err("not a page Alpaca gives".into()),
            })
            .await;
        if wait == PRESS_EVERY {
            let batch: Vec<String> = self
                .scanner_visible_news_symbols(true)
                .into_iter()
                .filter(|s| crate::vendors::alpaca_symbol_ok(s))
                .take(ALPACA_SCANNER_NEWS_BATCH)
                .collect();
            if !batch.is_empty() {
                self.alpaca_scanner_news_with(&batch, move |syms, since| {
                    a_scan.news_for_symbols(since, &syms, None)
                })
                .await;
            }
        }
        if wait == PRESS_EVERY && self.news_live.needs_fast_alpaca_poll(&self.root) {
            ALPACA_FALLBACK_EVERY
        } else {
            wait
        }
    }

    pub async fn alpaca_scanner_news_with<A>(&self, batch: &[String], ask: A)
    where
        A: Fn(Vec<String>, chrono::DateTime<chrono::Utc>) -> Result<Vec<u8>, String>
            + Send
            + Sync
            + 'static,
    {
        let _ = self.alpaca_scanner_news_read(batch, ask).await;
    }

    /// Headlines read and newly kept.
    pub(crate) async fn alpaca_scanner_news_read<A>(
        &self,
        batch: &[String],
        ask: A,
    ) -> Result<(usize, usize), String>
    where
        A: Fn(Vec<String>, chrono::DateTime<chrono::Utc>) -> Result<Vec<u8>, String>
            + Send
            + Sync
            + 'static,
    {
        let syms: Vec<String> = batch
            .iter()
            .filter(|s| crate::vendors::alpaca_symbol_ok(s))
            .take(ALPACA_SCANNER_NEWS_BATCH)
            .cloned()
            .collect();
        if syms.is_empty() {
            return Ok((0, 0));
        }
        let now = self.host.now();
        let since = crate::scanner::sources::since_close(now);
        let syms_ask = syms.clone();
        let r = tokio::task::spawn_blocking(move || ask(syms_ask, since))
            .await
            .unwrap_or_else(|_| Err("the read did not finish".into()));
        self.note_minute(ALPACA_VENDOR);
        let bytes = match r {
            Ok(b) => {
                self.count_calls(ALPACA_VENDOR, 1, 0);
                b
            }
            Err(e) => {
                self.count_calls(ALPACA_VENDOR, 1, 1);
                return Err(e);
            }
        };
        let mut known = self.known_and_scanner_symbols();
        for s in &syms {
            if !known.contains(s) {
                known.push(s.clone());
            }
        }
        let parsed = sec_parse(move || {
            let v: Value = serde_json::from_slice(&bytes)
                .map_err(|e| format!("not JSON ({:?})", e.classify()))?;
            press_over_asked(&v, ALPACA.list, ALPACA.page)?;
            Ok(alpaca_page(&v, &known))
        })
        .await;
        let pg = parsed.map_err(|_| "Alpaca's answer could not be read".to_string())?;
        let mut hs = Vec::new();
        let mut summaries = Vec::new();
        let mut kept_links: Option<HashMap<String, Vec<String>>> = None;
        let mut links: LinkSeen = Default::default();
        for (h, s, from) in pg.items {
            if let Some(l) = &h.link
                && (!links.insert(l.clone())
                    || kept_links
                        .get_or_insert_with(|| self.links_kept(ALPACA.code))
                        .get(l)
                        .is_some_and(|keys| keys.iter().any(|k| k != &h.key)))
            {
                continue;
            }
            if let Some(text) = s {
                summaries.push((h.key.clone(), text, from));
            }
            hs.push(h);
        }
        let new = if hs.is_empty() {
            0
        } else {
            self.keep_summarised(&hs, summaries)
                .map_err(|e| format!("could not be stored: {e}"))?
        };
        let complete = pg.next.is_none() && pg.listed < crate::vendors::PRESS_PAGE as usize;
        for sym in &syms {
            let mentioned = hs.iter().any(|h| h.symbols.iter().any(|x| x == sym));
            if complete || mentioned {
                self.note_scanner_news_checked(sym, "Alpaca", now);
            }
        }
        Ok((hs.len(), new))
    }

    fn alpaca_stream_take_batch(
        &self,
        items: Vec<news::alpaca::Item>,
        unread: usize,
        links: &mut LinkSeen,
        kept_links: &mut Option<HashMap<String, Vec<String>>>,
        session_new: &mut usize,
    ) {
        let seen_key = format!("{SEEN_MARK}|{ALPACA_VENDOR}");
        let seen_before = self
            .store()
            .mark(&seen_key)
            .ok()
            .flatten()
            .and_then(|s| chrono::DateTime::parse_from_rfc3339(&s).ok())
            .map(|t| t.with_timezone(&chrono::Utc));
        let mut newest = seen_before;
        let mut hs = Vec::new();
        let mut summaries = Vec::new();
        let mut read = 0usize;
        for i in items {
            read += 1;
            let t = i.headline.published_at;
            newest = Some(newest.map_or(t, |n| n.max(t)));
            if let Some(l) = &i.headline.link
                && (!links.insert(l.clone())
                    || kept_links
                        .get_or_insert_with(|| self.links_kept(ALPACA.code))
                        .get(l)
                        .is_some_and(|keys| keys.iter().any(|k| k != &i.headline.key)))
            {
                continue;
            }
            if let Some(s) = i.summary {
                let from = format!("the summary Alpaca gives (from {})", i.outlet);
                summaries.push((i.headline.key.clone(), s, from));
            }
            hs.push(i.headline);
        }
        let added = match self.keep_summarised(&hs, summaries) {
            Ok(n) => n,
            Err(e) => {
                self.press_state(
                    &ALPACA,
                    false,
                    &format!("stream story could not be stored: {e}"),
                    *session_new,
                );
                return;
            }
        };
        *session_new += added;
        if newest > seen_before
            && let Some(t) = newest
        {
            let _ = self.store().set_mark(&seen_key, Some(&t.to_rfc3339()));
        }
        let mut d = format!("live stream · {read} read, {added} new ({session_new} this session)");
        if unread > 0 {
            d += &format!(", {unread} could not be read");
        }
        self.press_state(&ALPACA, true, &d, *session_new);
    }

    pub async fn alpaca_stream_step_with<F>(
        self: &Arc<Self>,
        fails: &mut u32,
        run_session: F,
    ) -> Option<Duration>
    where
        F: FnOnce(
                crate::vendors::Alpaca,
                Vec<String>,
                Box<dyn Fn() -> Vec<String> + Send + Sync>,
                Box<dyn Fn() -> bool + Send + Sync>,
                Box<dyn FnMut(crate::vendors::AlpacaStreamEvent) + Send>,
            ) -> crate::vendors::AlpacaStreamEnd
            + Send
            + 'static,
    {
        let key = station_core::Env::load(&self.root)
            .ok()
            .and_then(|e| crate::vendors::Alpaca::from_env(&e));
        let Some(client) = key else {
            self.news_live.set_connected(false, false, None);
            let _ = self.alpaca_rows_go_if_unused();
            return None;
        };
        if !self.switched_on(ALPACA.code)
            || self.refused_now(ALPACA_VENDOR)
            || self.news_live.plan_not_included_for(&self.root)
        {
            self.news_live.set_connected(false, false, None);
            return None;
        }
        let fallback = fill_round_symbols(
            &self.my_symbols(),
            &self.scanner_visible_news_symbols(false),
            news::alpaca::STREAM_SYMBOLS_MOST,
        );
        let stamp_now = crate::logins::env_stamp(&self.root, ALPACA_VENDOR);
        if self.news_live.stopping() {
            return None;
        }
        let (ev_tx, mut ev_rx) =
            tokio::sync::mpsc::channel::<crate::vendors::AlpacaStreamEvent>(STREAM_EVENTS_CAP);
        let a_known = Arc::clone(self);
        let a_keep = Arc::clone(self);
        let a_send = Arc::clone(self);
        let started = Instant::now();
        let alive = Alive::new(&self.news_live.session_alive);
        let mut session_task = tokio::task::spawn_blocking(move || {
            let _alive = alive;
            run_session(
                client,
                fallback,
                Box::new(move || a_known.known_and_scanner_symbols()),
                Box::new(move || {
                    !a_keep.news_live.stopping()
                        && a_keep.switched_on(ALPACA.code)
                        && !a_keep.refused_now(ALPACA_VENDOR)
                        && station_core::Env::load(&a_keep.root)
                            .ok()
                            .and_then(|e| crate::vendors::Alpaca::from_env(&e))
                            .is_some()
                }),
                Box::new(move |ev| {
                    let mut ev = ev;
                    let mut said = false;
                    loop {
                        match ev_tx.try_send(ev) {
                            Ok(()) => break,
                            Err(tokio::sync::mpsc::error::TrySendError::Closed(_)) => break,
                            Err(tokio::sync::mpsc::error::TrySendError::Full(back)) => {
                                if a_send.news_live.stopping() {
                                    break;
                                }
                                if !said {
                                    said = true;
                                    eprintln!(
                                        "news: the Alpaca stream is ahead of the screen's reader; waiting for it (nothing is dropped)"
                                    );
                                }
                                ev = back;
                                std::thread::sleep(Duration::from_millis(25));
                            }
                        }
                    }
                }),
            )
        });
        let mut links = LinkSeen::default();
        let mut kept_links: Option<HashMap<String, Vec<String>>> = None;
        let mut session_new = 0usize;
        let mut subscribed_at: Option<Instant> = None;
        let end = loop {
            tokio::select! {
                _ = self.news_live.stop_note.notified() => {
                    break (&mut session_task)
                        .await
                        .unwrap_or(crate::vendors::AlpacaStreamEnd::Stopped);
                }
                maybe_ev = ev_rx.recv() => {
                    match maybe_ev {
                        Some(crate::vendors::AlpacaStreamEvent::Subscribed { all, symbols }) => {
                            subscribed_at = Some(Instant::now());
                            self.note_minute(ALPACA_VENDOR);
                            self.news_live.set_connected(true, all, stamp_now.clone());
                            if !all {
                                self.set_due(ALPACA_VENDOR, ALPACA_FALLBACK_EVERY);
                            }
                            let detail = if all {
                                "live stream connected (all symbols)".to_string()
                            } else {
                                format!(
                                    "live stream connected ({} symbols; 1-minute REST poll fills the rest)",
                                    symbols.len()
                                )
                            };
                            self.press_state(&ALPACA, true, &detail, session_new);
                        }
                        Some(crate::vendors::AlpacaStreamEvent::News { items, unread }) => {
                            let me = Arc::clone(self);
                            let mut l = std::mem::take(&mut links);
                            let mut kl = kept_links.take();
                            let mut sn = session_new;
                            let res = tokio::task::spawn_blocking(move || {
                                me.alpaca_stream_take_batch(items, unread, &mut l, &mut kl, &mut sn);
                                (l, kl, sn)
                            })
                            .await;
                            if let Ok((l, kl, sn)) = res {
                                links = l;
                                kept_links = kl;
                                session_new = sn;
                            }
                        }
                        None => {
                            break (&mut session_task)
                                .await
                                .unwrap_or(crate::vendors::AlpacaStreamEnd::Closed(
                                    "stream task ended".into(),
                                ));
                        }
                    }
                }
                joined = &mut session_task => {
                    while let Ok(ev) = ev_rx.try_recv() {
                        if let crate::vendors::AlpacaStreamEvent::News { items, unread } = ev {
                            let me = Arc::clone(self);
                            let mut l = std::mem::take(&mut links);
                            let mut kl = kept_links.take();
                            let mut sn = session_new;
                            if let Ok((l2, kl2, sn2)) = tokio::task::spawn_blocking(move || {
                                me.alpaca_stream_take_batch(items, unread, &mut l, &mut kl, &mut sn);
                                (l, kl, sn)
                            })
                            .await
                            {
                                links = l2;
                                kept_links = kl2;
                                session_new = sn2;
                            }
                        }
                    }
                    break joined.unwrap_or(crate::vendors::AlpacaStreamEnd::Closed(
                        "stream task ended".into(),
                    ));
                }
            }
        };
        self.news_live
            .set_connected(false, false, stamp_now.clone());
        let healthy = subscribed_at
            .map(|t| t.elapsed() >= Duration::from_secs(60))
            .unwrap_or_else(|| started.elapsed() >= Duration::from_secs(60));
        match end {
            crate::vendors::AlpacaStreamEnd::Stopped => {
                *fails = 0;
                Some(Duration::from_secs(1))
            }
            crate::vendors::AlpacaStreamEnd::Refused(words) => {
                *fails = 0;
                self.count_calls(ALPACA_VENDOR, 1, 1);
                if let Some(s) = stamp_now {
                    let _ = self
                        .store()
                        .set_mark(&format!("{REFUSED_MARK}|{ALPACA_VENDOR}"), Some(&s));
                }
                self.press_state(
                    &ALPACA,
                    false,
                    &format!("{words}: {}", refused_words(&ALPACA)),
                    session_new,
                );
                Some(Duration::from_secs(2))
            }
            crate::vendors::AlpacaStreamEnd::NotIncluded(words) => {
                *fails = 0;
                self.count_calls(ALPACA_VENDOR, 1, 0);
                self.news_live.mark_plan_not_included(stamp_now);
                self.set_due(ALPACA_VENDOR, ALPACA_FALLBACK_EVERY);
                self.press_state(
                    &ALPACA,
                    true,
                    &format!(
                        "stream not included on this plan ({words}); polling REST every 1 minute"
                    ),
                    session_new,
                );
                Some(Duration::from_secs(2))
            }
            crate::vendors::AlpacaStreamEnd::LimitExceeded(words) => {
                *fails = if healthy { 1 } else { fails.saturating_add(1) };
                let wait = backoff(ALPACA_STREAM_LIMIT_WAIT, *fails, ALPACA_STREAM_MOST_WAIT);
                self.count_calls(ALPACA_VENDOR, 1, 1);
                self.press_state(
                    &ALPACA,
                    false,
                    &format!("{words}; reconnecting stream in {}s", wait.as_secs()),
                    session_new,
                );
                Some(wait)
            }
            crate::vendors::AlpacaStreamEnd::Closed(words) => {
                *fails = if healthy { 1 } else { fails.saturating_add(1) };
                let wait = backoff(ALPACA_STREAM_BASE_WAIT, *fails, ALPACA_STREAM_MOST_WAIT);
                self.count_calls(ALPACA_VENDOR, 1, usize::from(subscribed_at.is_none()));
                self.press_state(
                    &ALPACA,
                    subscribed_at.is_some(),
                    &format!("{words}; reconnecting stream in {}s", wait.as_secs()),
                    session_new,
                );
                Some(wait)
            }
        }
    }

    pub async fn press_round_with<A>(&self, p: &'static Press, ask: A) -> Duration
    where
        A: Fn(Option<PageAt>) -> Result<Vec<u8>, String> + Send + Sync + 'static,
    {
        let ask = Arc::new(ask);
        let began = self.host.now();
        let least = self.news_live.press(p, |m| m.least);
        let mut known: Vec<String> = vec![];
        let mut seen_before: Option<chrono::DateTime<chrono::Utc>> = None;
        let mut same: Option<[u8; 32]> = None;
        let mut hs = vec![];
        let mut summaries = vec![];
        let (mut asked, mut failed, mut listed, mut read, mut new, mut unread, mut twice) =
            (0usize, 0usize, 0usize, 0usize, 0usize, 0usize, 0usize);
        let mut dropped: std::collections::BTreeMap<String, usize> = Default::default();
        let mut links: std::collections::HashSet<String> = Default::default();
        let mut newest = None;
        let mut at: Option<PageAt> = None;
        let mut stopped: Option<String> = None;
        let mut problem: Option<String> = None;
        let mut more_left = false;
        let mut wait = (p.every)(began).max(least);
        let mut waiting: Option<chrono::DateTime<chrono::Utc>> = None;
        let (mut held, mut late) = (0usize, 0u64);
        for page in 0..=PRESS_MORE_PAGES {
            let a = Arc::clone(&ask);
            let this = at.clone();
            let r = tokio::task::spawn_blocking(move || a(this))
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
            asked += 1;
            self.note_minute(p.vendor);
            let bytes = match r {
                Ok(b) => b,
                Err(e) => {
                    failed += 1;
                    if e.starts_with("HTTP 401") || e.starts_with("HTTP 403") {
                        if let Some(s) = crate::logins::env_stamp(&self.root, p.vendor) {
                            let _ = self
                                .store()
                                .set_mark(&format!("{REFUSED_MARK}|{}", p.vendor), Some(&s));
                        }
                        wait = PRESS_EVERY;
                        stopped = Some(format!("{e}: {}", refused_words(p)));
                    } else {
                        let fails = self.news_live.press_failed(p);
                        let why = if e.starts_with("HTTP 429") {
                            wait = backoff(PRESS_EVERY, fails, PRESS_MOST_WAIT).max(least);
                            format!("{} asked this program to slow down ({e})", p.label)
                        } else {
                            wait = backoff(p.after_fail, fails - 1, PRESS_MOST_WAIT).max(least);
                            e
                        };
                        stopped = Some(format!(
                            "{why}; {} is asked again in {}",
                            p.label,
                            minutes_words(wait)
                        ));
                    }
                    break;
                }
            };
            if page == 0 {
                // Alpaca's rows go when its key does, and must come back with it.
                if p.vendor != ALPACA_VENDOR {
                    same = Some(Sha256::digest(&bytes).into());
                    if self.news_live.press(p, |m| {
                        let nothing_new = m.same == same;
                        if nothing_new {
                            m.good = Some(began);
                        }
                        nothing_new
                    }) {
                        self.count_calls(p.vendor, 1, 0);
                        self.press_state(p, true, "1 asked · nothing new", 0);
                        return wait;
                    }
                }
                known = self.known_and_scanner_symbols();
                seen_before = self.press_seen(p);
                newest = seen_before;
            }
            let (read_fn, list, known2) = (p.read, p.list, known.clone());
            let parsed = sec_parse(move || {
                let v: Value = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("not JSON ({:?})", e.classify()))?;
                press_over_asked(&v, list, p.page)?;
                Ok(read_fn(&v, &known2))
            })
            .await
            .map_err(|e| e.replace("the document", "the answer"));
            let mut pg = match parsed {
                Ok(pg) => pg,
                Err(e) => {
                    failed += 1;
                    let fails = self.news_live.press_failed(p);
                    wait = backoff(p.after_fail, fails - 1, PRESS_MOST_WAIT).max(least);
                    stopped = Some(format!(
                        "the answer was refused: {e}; {} is asked again in {}",
                        p.label,
                        minutes_words(wait)
                    ));
                    break;
                }
            };
            self.news_live
                .keep_extras(std::mem::take(&mut pg.extras), false);
            listed += pg.listed;
            unread += pg.unread;
            for (k, n) in &pg.dropped {
                *dropped.entry(k.clone()).or_default() += n;
            }
            if let Some(t) = pg.newest {
                newest = Some(newest.map_or(t, |n| n.max(t)));
            }
            late = pg.late_minutes;
            for (item, had) in std::mem::take(&mut pg.waiting) {
                if began - had >= MARKETNEWS_TEXT_WAIT {
                    pg.items.push(item);
                } else {
                    held += 1;
                    let at = item.0.published_at;
                    waiting = Some(waiting.map_or(at, |w| w.min(at)));
                }
            }
            let kept_links = self.links_kept_of_new(p.code, &pg.items);
            for (h, s, from) in pg.items {
                read += 1;
                if let Some(l) = &h.link
                    && (!links.insert(l.clone())
                        || (kept_links.iter()).any(|(kept, key)| kept == l && *key != h.key))
                {
                    twice += 1;
                    continue;
                }
                if let Some(s) = s {
                    summaries.push((h.key.clone(), s, from));
                }
                hs.push(h);
            }
            let full = pg.listed as u32 >= p.page;
            let all_new = seen_before.is_some_and(|s| pg.oldest.is_some_and(|o| o > s));
            if !(full && (p.whole || all_new) && pg.next.is_some()) {
                break;
            }
            if page == PRESS_MORE_PAGES {
                more_left = true;
                break;
            }
            at = pg.next;
        }
        // Every page at once: one push, however many pages a catch-up took.
        let most = store::NEWS_PER_READ;
        for n in 0..hs.len().div_ceil(most).max(1) {
            let part = &hs[n * most..hs.len().min((n + 1) * most)];
            match self.keep_summarised(part, summaries.clone()) {
                Ok(n) => new += n,
                Err(e) => {
                    problem = Some(format!("could not be stored: {e}"));
                    break;
                }
            }
        }
        self.count_calls(p.vendor, asked, failed);
        if stopped.is_none() {
            let whole = problem.is_none();
            self.news_live.press(p, |m| {
                m.fails = 0;
                m.same = same.filter(|_| whole && held == 0);
                m.waiting = waiting;
                if whole {
                    m.good = Some(began);
                }
            });
        }
        if newest > seen_before
            && let Some(t) = newest
        {
            let key = format!("{SEEN_MARK}|{}", p.vendor);
            let _ = self.store().set_mark(&key, Some(&t.to_rfc3339()));
        }
        let mut d = format!("{asked} asked · {listed} listed, {read} read, {new} new");
        if twice > 0 {
            d += &format!(", {twice} already kept under another id");
        }
        if unread > 0 {
            d += &format!(", {unread} could not be read");
        }
        if held > 0 {
            d += &format!(", {held} waiting for the text");
        }
        if late > 0 {
            d += &format!(" · this plan gives news {late} minutes late");
        }
        if !dropped.is_empty() {
            let n: usize = dropped.values().sum();
            let by: Vec<String> = dropped.iter().map(|(k, v)| format!("{k} {v}")).collect();
            d += &format!(" · {n} dropped, not a press wire ({})", by.join(", "));
        }
        if more_left {
            d += &format!(
                " · more than {} pages new since the last round: the older ones were not read",
                PRESS_MORE_PAGES + 1
            );
        }
        if let Some(e) = &problem {
            d += &format!(" · {e}");
        }
        if let Some(s) = &stopped {
            d += &format!(" · {s}");
        }
        self.press_state(p, stopped.is_none() || new > 0, &d, new);
        wait
    }

    /// The links of a page's new items that `source` gave before, each with its row's key. Reads
    /// only the rows of those days: a press is asked too often to read all of its rows.
    fn links_kept_of_new(
        &self,
        source: &str,
        items: &[(Headline, Option<String>, String)],
    ) -> Vec<(String, String)> {
        let keys = json!(items.iter().map(|i| &i.0.key).collect::<Vec<_>>()).to_string();
        let kept = self
            .store()
            .query_json(
                "SELECT key FROM news_items WHERE key IN (SELECT value FROM json_each(?1))",
                &[&keys],
            )
            .unwrap_or_default();
        let new: Vec<&Headline> = items
            .iter()
            .map(|i| &i.0)
            .filter(|h| h.link.is_some() && !kept.iter().any(|k| k["key"] == h.key.as_str()))
            .collect();
        let Some(oldest) = new.iter().map(|h| h.published_at).min() else {
            return vec![];
        };
        let since = (oldest - chrono::Duration::days(3))
            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let links = json!(new.iter().map(|h| &h.link).collect::<Vec<_>>()).to_string();
        self.store()
            .query_json(
                "SELECT link, key FROM news_items WHERE source = ?1 AND published_at >= ?2 AND link IN (SELECT value FROM json_each(?3))",
                &[&source, &since, &links],
            )
            .unwrap_or_default()
            .iter()
            .filter_map(|r| Some((r["link"].as_str()?.into(), r["key"].as_str()?.into())))
            .collect()
    }

    fn links_kept(&self, source: &str) -> HashMap<String, Vec<String>> {
        let mut by: HashMap<String, Vec<String>> = HashMap::new();
        let _ = self.store().news_of_in_pieces(source, |piece| {
            for r in piece {
                if let Some(l) = r.link {
                    by.entry(l).or_default().push(r.key);
                }
            }
            true
        });
        by
    }
}

async fn alpaca_stream_loop<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    look: Duration,
) {
    use std::sync::atomic::Ordering::SeqCst;
    if app.news_live.running.swap(true, SeqCst) {
        return;
    }
    struct Guard<P: OrderPort, M: Messenger + Clone>(App<P, M>);
    impl<P: OrderPort, M: Messenger + Clone> Drop for Guard<P, M> {
        fn drop(&mut self) {
            self.0.news_live.running.store(false, SeqCst);
            self.0.news_live.set_connected(false, false, None);
        }
    }
    let _guard = Guard(Arc::clone(&app));
    let idle = look
        .min(Duration::from_secs(2))
        .max(Duration::from_millis(50));
    let mut fails = 0u32;
    while !app.news_live.stopping() {
        let wait = app
            .alpaca_stream_step_with(&mut fails, |client, fallback, known, keep, mut on_ev| {
                client.stream(&fallback, &*known, &*keep, &mut *on_ev)
            })
            .await;
        match wait {
            None => tokio::time::sleep(idle).await,
            Some(w) => stream_wait(&app, &ALPACA, w).await,
        }
    }
}

/// Waits `wait`, or until the source is switched off, its key is refused or changed, or the
/// program stops.
async fn stream_wait<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    p: &'static Press,
    wait: Duration,
) {
    let stamp = || crate::logins::env_stamp(&app.root, p.vendor);
    let (end, was) = (Instant::now() + wait, stamp());
    while Instant::now() < end
        && app.switched_on(p.code)
        && !app.refused_now(p.vendor)
        && !app.news_live.stopping()
        && stamp() == was
    {
        let left = end.saturating_duration_since(Instant::now());
        tokio::time::sleep(left.min(Duration::from_secs(1))).await;
    }
}

async fn marketnews_live_loop<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: App<P, M>,
    look: Duration,
) {
    let idle = look
        .min(Duration::from_secs(5))
        .max(Duration::from_millis(50));
    let mut fails = 0u32;
    while !app.news_live.stopping() {
        let wait = app
            .marketnews_follow_with(&mut fails, |m, wanted, keep, said| {
                m.follow(wanted, keep, said)
            })
            .await;
        match wait {
            None => tokio::time::sleep(idle).await,
            Some(w) => stream_wait(&app, &MARKETNEWS, w).await,
        }
    }
}

pub async fn stop<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    wait: Duration,
) -> bool {
    app.news_live.stop_and_wait(wait).await
}

fn refused_words(p: &Press) -> String {
    format!(
        "{} refused the key; nothing is asked until the key changes, its switch is turned, or its Test passes",
        p.label
    )
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    tokio::spawn(run(Arc::clone(app)));
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn read(h: u32) -> StoryRead {
        StoryRead {
            text: Some(format!("story at {h}")),
            read_at: chrono::Utc.with_ymd_and_hms(2026, 12, 2, h, 0, 0).unwrap(),
        }
    }

    #[test]
    fn the_stream_link_cache_forgets_the_oldest_past_its_cap() {
        let mut l = LinkSeen::default();
        assert!(l.insert("first".into()));
        assert!(!l.insert("first".into()));
        for i in 0..LINKS_SEEN_CAP {
            l.insert(format!("link{i}"));
        }
        assert!(l.set.len() <= LINKS_SEEN_CAP && l.order.len() <= LINKS_SEEN_CAP);
        assert!(l.insert("first".into()), "the oldest was forgotten");
        assert!(!l.insert(format!("link{}", LINKS_SEEN_CAP - 1)));
    }

    #[test]
    fn the_story_memory_keeps_at_most_its_cap_and_forgets_after_a_day() {
        let mut s = vec![];
        for i in 0..5 {
            keep_story(&mut s, &format!("k{i}"), read(1), 3);
        }
        let keys: Vec<&str> = s.iter().map(|x| x.0.as_str()).collect();
        assert_eq!(keys, ["k2", "k3", "k4"]);
        keep_story(&mut s, "k3", read(2), 3);
        assert_eq!(s.len(), 3);
        assert_eq!(s.last().unwrap().0, "k3");
        let at = |d: u32, h: u32| chrono::Utc.with_ymd_and_hms(2026, 12, d, h, 0, 0).unwrap();
        assert!(kept_story(&mut s, "k3", at(3, 1)).is_some());
        assert!(kept_story(&mut s, "k2", at(3, 1)).is_none());
        assert_eq!(s.len(), 1);
        assert!(kept_story(&mut s, "k3", at(3, 2)).is_none());
        assert!(s.is_empty());
    }

    #[test]
    fn the_summary_memory_keeps_the_newest_up_to_its_cap() {
        let mut s: Vec<(String, u32)> = vec![];
        remember_into(&mut s, (0..5).map(|i| (format!("k{i}"), i)), 3);
        assert_eq!(s, [("k2".into(), 2), ("k3".into(), 3), ("k4".into(), 4)]);
        remember_into(&mut s, std::iter::once(("k2".to_string(), 9)), 3);
        assert_eq!(s, [("k3".into(), 3), ("k4".into(), 4), ("k2".into(), 9)]);
        assert_eq!(
            (STORIES_MAX, SUMMARIES_MAX, STORY_KEEP_HOURS),
            (200, 3400, 24)
        );
    }

    #[test]
    fn a_busy_source_cannot_push_out_another_s_summaries() {
        assert_eq!(
            SUMMARIES_EACH.iter().map(|x| x.1).sum::<usize>(),
            SUMMARIES_MAX
        );
        for f in news::FEEDS {
            assert_eq!(summaries_of(f.code).0, f.code);
        }
        assert_eq!(summaries_of("IBKR:BRFG"), ("", 100));
        let one = |k: &str| std::iter::once((k.to_string(), ("s".to_string(), "f".to_string())));
        remember("FINNHUB", one("FINNHUB|busy-test"));
        remember("FRB", one("FRB|busy-test"));
        remember(BIGDATA_SOURCE, one("BIGDATA|busy-test"));
        remember(
            "WIREALPHA",
            (0..5000).map(|i| (format!("WIREALPHA|busy-{i}"), ("s".into(), "f".into()))),
        );
        for k in ["FINNHUB|busy-test", "FRB|busy-test", "BIGDATA|busy-test"] {
            assert!(summary_for(k).is_some(), "{k}");
        }
        assert!(summary_for("WIREALPHA|busy-4999").is_some());
        assert!(summary_for("WIREALPHA|busy-4599").is_none());
        let kept = SUMMARIES.lock().unwrap();
        assert_eq!(kept["WIREALPHA"].len(), 400);
        assert!(kept.values().map(Vec::len).sum::<usize>() <= SUMMARIES_MAX);
    }

    #[tokio::test]
    async fn an_sec_parse_runs_off_the_news_task_and_ends_in_words() {
        let on = std::thread::current().id();
        let off = sec_parse(|| Ok(std::thread::current().id())).await.unwrap();
        assert_ne!(on, off);
        let r: Result<(), String> = sec_parse(|| panic!("a stand-in parse that panics")).await;
        assert_eq!(r.unwrap_err(), "the document could not be read");
        let t = std::time::Instant::now();
        let r: Result<(), String> = sec_parse(|| {
            std::thread::sleep(SEC_PARSE_MOST + Duration::from_secs(1));
            Ok(())
        })
        .await;
        assert_eq!(
            r.unwrap_err(),
            "reading the document took more than 5 seconds"
        );
        assert!(t.elapsed() < SEC_PARSE_MOST + Duration::from_millis(900));
    }

    #[test]
    fn a_failed_source_waits_longer_each_time_up_to_its_most() {
        let ten = Duration::from_secs(600);
        let most = Duration::from_secs(7200);
        assert_eq!(backoff(ten, 1, most), Duration::from_secs(1200));
        assert_eq!(backoff(ten, 2, most), Duration::from_secs(2400));
        assert_eq!(backoff(ten, 9, most), most);
        assert_eq!(minutes_words(Duration::from_secs(60)), "1 minute");
        assert_eq!(
            in_turn(&["a".into(), "b".into(), "c".into()], 1, 2),
            ["c", "a"]
        );
    }

    #[test]
    fn wirealpha_is_asked_every_15_seconds_while_stocks_trade_and_every_minute_otherwise() {
        let every = |day: u32, h, m| {
            let day = chrono::NaiveDate::from_ymd_opt(2026, 11, day).unwrap();
            let now = engine::calendar::ny_time(day, h, m);
            assert_eq!((ALPACA.every)(now), PRESS_EVERY);
            (WIREALPHA.every)(now).as_secs()
        };
        assert_eq!((every(30, 3, 59), every(30, 4, 0)), (60, 15));
        assert_eq!((every(30, 19, 59), every(30, 20, 0)), (15, 60));
        assert_eq!(every(26, 12, 0), 60, "Thanksgiving");
        assert_eq!(every(27, 18, 0), 15, "after an early close");
        assert_eq!(every(28, 12, 0), 60, "a Saturday");
        assert!(limit_words("WIREALPHA").contains("one every 15 seconds from 4 AM to 8 PM"));
    }

    #[test]
    fn finnhub_one_minute_poll_stays_well_under_free_tier_limits() {
        const FREE_PER_MINUTE: usize = 60;
        const FREE_PER_SECOND: usize = 30;
        assert_eq!(FINNHUB_EVERY, Duration::from_secs(60));
        assert_eq!(PRESS_EVERY, Duration::from_secs(600));
        let max_calls_per_round = 1 + FINNHUB_SYMBOLS_MAX;
        assert_eq!(max_calls_per_round, 21);
        assert!(FINNHUB_EVERY >= Duration::from_secs(60));
        let gap_cap = (60 / FINNHUB_GAP.as_secs()) as usize;
        let max_in_any_minute = max_calls_per_round.min(gap_cap);
        assert_eq!(max_in_any_minute, 21);
        assert!(max_in_any_minute * 2 <= FREE_PER_MINUTE);
        assert!(FINNHUB_GAP >= Duration::from_secs(1));
        let max_per_second = 1usize;
        assert!(max_per_second < FREE_PER_SECOND);
        assert!(limit_words("FINNHUB").contains("1 minute"));
    }
}
