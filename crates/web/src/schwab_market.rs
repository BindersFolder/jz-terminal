use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use alerts::Messenger;
use axum::Json;
use axum::extract::{Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::{OrderPort, calendar};
use schwab::market::{self, Lane, Market, Problem};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::kept::Kept;
use crate::scanner::relvol;
use crate::{Answer, ApiError, App, Inner};

const HOT_FOR: Duration = Duration::from_secs(5);
const CLOSED_KEEP: Duration = Duration::from_secs(15);
const INTRADAY_KEEP: Duration = Duration::from_secs(5);
const DAY_KEEP: Duration = Duration::from_secs(600);
const CHAIN_KEEP: Duration = Duration::from_secs(3);
const EXPIRATIONS_KEEP: Duration = Duration::from_secs(600);
const OFFERS_KEEP: Duration = Duration::from_secs(60);
const KEPT_MAX: usize = 200;

impl MState {
    pub(crate) fn lanes(&self) -> std::sync::Arc<market::Lanes> {
        self.lanes.clone()
    }
}

type DayVols = Mutex<HashMap<String, (Instant, Vec<(chrono::NaiveDate, f64)>)>>;

#[derive(Default)]
pub struct MState {
    lanes: std::sync::Arc<market::Lanes>,
    pub(crate) stream: std::sync::Arc<crate::schwab_stream::SchwabStream>,
    exps: Mutex<HashMap<String, (Instant, Vec<market::Expiry>)>>,
    quotes: Mutex<HashMap<String, (Instant, Value)>>,
    hot: Mutex<HashMap<String, Instant>>,
    chart_sent: Mutex<Option<Instant>>,
    /// One quotes read at a time for the charts, one for the stops, and one for all others: a turn
    /// can take as long as Schwab does, and the stops cannot wait for another's.
    quote_gate: tokio::sync::Mutex<()>,
    stop_gate: tokio::sync::Mutex<()>,
    rest_gate: tokio::sync::Mutex<()>,
    kept: Kept,
    day_vols: DayVols,
    offers: Mutex<Option<(Instant, market::Offers)>>,
    hours: Mutex<Option<(chrono::NaiveDate, Instant, Option<market::Hours>)>>,
}

const HOURS_RETRY: Duration = Duration::from_secs(600);

pub fn session_with_hours(mut base: Value, h: Option<&market::Hours>) -> Value {
    let day = base["day"].as_str().unwrap_or_default().to_string();
    let schwab = |v: &mut Value| v["close_src"] = json!("Schwab's market hours");
    match h {
        Some(market::Hours {
            regular: Some((start, end)),
            ..
        }) if start.get(..10) == Some(day.as_str()) && end.get(11..16).is_some() => {
            base["close"] = json!(&end[11..16]);
            base["trading"] = json!(true);
            schwab(&mut base);
        }
        Some(market::Hours {
            open: Some(false),
            regular: None,
            ..
        }) => {
            base["trading"] = json!(false);
            schwab(&mut base);
        }
        _ => base["close_src"] = json!("the program's calendar"),
    }
    base
}

pub fn phase(now: DateTime<Utc>) -> &'static str {
    calendar::session_phase(now).word()
}

pub fn expirations_ahead(list: &[market::Expiry], now: DateTime<Utc>) -> Vec<&market::Expiry> {
    let (d, t) = calendar::ny(now);
    let today = d.to_string();
    let today_open = t < calendar::close_time(d);
    list.iter()
        .filter(|e| e.date > today || (e.date == today && today_open))
        .collect()
}

pub fn age_s(now: DateTime<Utc>, quote_ms: i64) -> i64 {
    (now.timestamp_millis() - quote_ms).div_euclid(1000)
}

fn problem_json(p: &Problem) -> Value {
    json!({"problem": p.words(), "signed_out": p.signed_out()})
}

fn ms_iso(ms: Option<i64>) -> Value {
    ms.and_then(DateTime::<Utc>::from_timestamp_millis)
        .map_or(Value::Null, |t| json!(t.to_rfc3339()))
}

fn quote_json(q: &market::Quote, read_at: &str) -> Value {
    let mut v = serde_json::to_value(q).unwrap_or_default();
    v["read_at"] = json!(read_at);
    v["quote_at"] = ms_iso(q.quote_time);
    v["src"] = json!(format!(
        "Schwab's quotes (market data), {}, read at {read_at}; shown only, never kept",
        match q.realtime {
            Some(true) => "real-time by Schwab's word",
            Some(false) => "delayed by Schwab's word",
            None => "Schwab did not say real-time or delayed",
        }
    ));
    v
}

pub fn day_of(at_ms: i64) -> Option<chrono::NaiveDate> {
    let t = DateTime::<Utc>::from_timestamp_millis(at_ms)?;
    let (d, tm) = calendar::ny(t);
    let six = chrono::NaiveTime::from_hms_opt(18, 0, 0).expect("time");
    Some(if tm >= six { d.succ_opt()? } else { d })
}

/// How lately this server heard a price that a press goes by with nothing asked.
const PRESS_HEARD: Duration = Duration::from_secs(4);
/// How long a press waits for a price that has to be asked for.
const PRESS_PRICE_WITHIN: Duration = Duration::from_millis(1500);
/// A quote this old or younger is of now. A quiet stock's, asked for now, may have stood unchanged
/// for up to PRESS_OLD_S; the order is a limit at it all the same.
const PRESS_NEW_S: i64 = 6;
const PRESS_OLD_S: i64 = 300;

/// A buy: the last trade, held between the bid and the ask where it is from before them, and
/// `over` more. A sale: the bid, or a tenth under the last trade where the bid is lower still, as
/// a halted stock's can be. To the cent, or to four places under a dollar.
fn press_price(q: &Value, buy: bool, over: f64) -> Option<String> {
    let pos = |k: &str| q[k].as_f64().filter(|x| x.is_finite() && *x > 0.0);
    let (bid, ask, last) = (pos("bid"), pos("ask"), pos("last"));
    let base = if buy {
        let mut p = last.or(ask)?;
        if let Some(b) = bid {
            p = p.max(b);
        }
        if let Some(a) = ask {
            p = p.min(a);
        }
        p + over
    } else {
        bid.or(last)?.max(last.unwrap_or(0.0) * 0.9)
    };
    let places = if base >= 1.0 { 2 } else { 4 };
    let k = 10f64.powi(places);
    // A buy is never rounded under its price, nor a sale over it.
    let whole = if buy {
        (base * k - 1e-6).ceil()
    } else {
        (base * k + 1e-6).floor()
    };
    (whole > 0.0).then(|| format!("{:.*}", places as usize, whole / k))
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    fn ms(&self) -> &MState {
        &self.schwab.market
    }

    pub(crate) fn schwab_offers(&self) -> market::Offers {
        let mut o = self.ms().offers.lock().expect("schwab");
        if let Some((at, v)) = o.as_ref()
            && at.elapsed() < OFFERS_KEEP
        {
            return v.clone();
        }
        let v = market::offers(&self.root);
        *o = Some((Instant::now(), v.clone()));
        v
    }

    pub(crate) fn helper_room(&self, tool: &str, input: &Value) -> Result<(), String> {
        let n = tool
            .strip_prefix(crate::schwab_tools::PREFIX)
            .map_or(1, |t| crate::schwab_tools::requests(t, input));
        let l = &self.ms().lanes;
        l.set_others(self.schwab.helper.recent());
        l.set_probe(market::probe_running(&self.root));
        l.helper_room(n, Instant::now())
    }

    pub(crate) async fn schwab_session(&self, now: DateTime<Utc>, ask: bool) -> Value {
        let day = calendar::ny(now).0;
        let held = {
            let h = self.ms().hours.lock().expect("schwab");
            match h.as_ref() {
                Some((d, at, got))
                    if *d == day && (got.is_some() || at.elapsed() < HOURS_RETRY) =>
                {
                    Some(got.clone())
                }
                _ => None,
            }
        };
        let got = match held {
            Some(g) => g,
            None if ask && market::signed_in(&self.root, Utc::now()) => {
                let date = day.to_string();
                let g = self
                    .schwab_read(move |m| m.hours(&date, Utc::now()))
                    .await
                    .ok()
                    .flatten();
                *self.ms().hours.lock().expect("schwab") = Some((day, Instant::now(), g.clone()));
                g
            }
            None => None,
        };
        session_with_hours(crate::session_json(now), got.as_ref())
    }

    fn schwab_keep(&self, key: String, v: Value) {
        self.ms().kept.put(key, v, DAY_KEEP, Some(KEPT_MAX));
    }

    async fn schwab_read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Market) -> Result<T, Problem> + Send + 'static,
    ) -> Result<T, Problem> {
        crate::schwab_page::before_read(self).await;
        let root = self.root.clone();
        let client = self.schwab.client();
        let lanes = self.ms().lanes.clone();
        lanes.set_others(self.schwab.helper.recent());
        lanes.set_probe(market::probe_running(&root));
        tokio::task::spawn_blocking(move || {
            let m = Market {
                root: &root,
                client: &client,
                lanes: &lanes,
            };
            f(&m)
        })
        .await
        .map_err(|_| Problem::Failed("the read did not finish".into()))?
    }

    pub(crate) fn cached_quote(&self, sym: &str, age: Duration) -> Option<Value> {
        self.ms()
            .quotes
            .lock()
            .expect("schwab")
            .get(sym)
            .filter(|(at, _)| at.elapsed() < age)
            .map(|(_, v)| v.clone())
    }

    pub(crate) async fn schwab_named(&self, sym: &str) -> Option<market::Named> {
        if !market::signed_in(&self.root, Utc::now()) || !market::symbol_ok(sym) {
            return None;
        }
        let s = sym.to_string();
        self.schwab_read(move |m| m.named(&s, Lane::Quote, Utc::now()))
            .await
            .ok()
            .filter(|n| n.known)
    }

    pub fn clear_schwab_quotes(&self) {
        self.ms().quotes.lock().expect("schwab").clear();
    }

    pub fn age_schwab_quotes(&self, by: Duration) {
        for (at, _) in self.ms().quotes.lock().expect("schwab").values_mut() {
            *at = at.checked_sub(by).expect("uptime exceeds quote age");
        }
    }

    fn keep_quotes(&self, list: &[market::Quote], read_at: &str) {
        let mut q = self.ms().quotes.lock().expect("schwab");
        q.retain(|_, (at, _)| at.elapsed() < Duration::from_secs(3600));
        for x in list {
            q.insert(x.symbol.clone(), (Instant::now(), quote_json(x, read_at)));
        }
    }

    pub(crate) fn schwab_want_stream(&self, sym: &str, book: bool) {
        self.ms().stream.want(sym, book);
        self.schwab_stream_on();
    }

    /// The stocks of AskJ's list are kept coming too, after those on a screen.
    pub(crate) fn schwab_want_listed(&self, syms: &[String]) {
        self.ms().stream.want_listed(syms);
        if !syms.is_empty() {
            self.schwab_stream_on();
        }
    }

    /// A frame of Schwab's stream, made up by a test or the practice server.
    #[doc(hidden)]
    pub fn schwab_stream_feed(&self, frame: &Value) {
        self.ms().stream.feed(frame);
    }

    fn schwab_stream_on(&self) {
        if market::signed_in(&self.root, Utc::now()) {
            self.ms().stream.ensure_running(
                &self.root,
                self.schwab.client(),
                self.ms().lanes.clone(),
            );
        }
    }

    pub(crate) async fn chart_quote(&self, sym: &str) -> Value {
        let now = self.host.now();
        if market::signed_in(&self.root, Utc::now()) {
            self.schwab_want_stream(sym, false);
            if let Some(v) = self.ms().stream.live_quote(sym, Duration::from_secs(5))
                && v["last"].as_f64().is_some_and(|p| p > 0.0)
                && !(phase(now) == "night" && v["age_s"].as_i64().is_some_and(|a| a > 60))
            {
                return v;
            }
        }
        let every = self.ms().lanes.quote_every(Instant::now());
        let age = if phase(now) == "closed" {
            CLOSED_KEEP.max(every)
        } else {
            every
        };
        {
            let mut hot = self.ms().hot.lock().expect("schwab");
            hot.retain(|_, at| at.elapsed() < HOT_FOR);
            hot.insert(sym.to_string(), Instant::now());
        }
        if let Some(v) = self.cached_quote(sym, age) {
            return v;
        }
        let _one = self.ms().quote_gate.lock().await;
        if let Some(v) = self.cached_quote(sym, age) {
            return v;
        }
        let since = self
            .ms()
            .chart_sent
            .lock()
            .expect("schwab")
            .map(|t| t.elapsed());
        if let Some(s) = since
            && s < every
        {
            tokio::time::sleep(every - s).await;
            if let Some(v) = self.cached_quote(sym, age) {
                return v;
            }
        }
        let mut batch: Vec<String> = vec![sym.to_string()];
        for s in self.ms().hot.lock().expect("schwab").keys() {
            let fresh = self.cached_quote(s, age).is_some();
            if !fresh && !batch.contains(s) && batch.len() < market::QUOTES_MAX {
                batch.push(s.clone());
            }
        }
        *self.ms().chart_sent.lock().expect("schwab") = Some(Instant::now());
        let read_at = Utc::now().to_rfc3339();
        let r = self
            .schwab_read(move |m| m.quotes(&batch, Lane::Quote, Utc::now()))
            .await;
        match r {
            Ok(list) => {
                self.keep_quotes(&list, &read_at);
                match list.iter().find(|q| q.symbol == sym) {
                    Some(q) => quote_json(q, &read_at),
                    None => {
                        json!({"problem": format!("Schwab sent no quote for {sym}"), "signed_out": false})
                    }
                }
            }
            Err(p) => problem_json(&p),
        }
    }

    /// The limit of a pad key's order, from the newest price heard here: a buy a little over the
    /// last trade, a sale at the bid (press_price), with that last trade. A price is asked for, which takes
    /// a moment, only where neither this server nor the page has one of now.
    pub(crate) async fn press_limit(
        &self,
        b: &crate::broker::PressBody,
        any_source: bool,
    ) -> Result<(String, Option<f64>), String> {
        let sym = b.symbol.trim().to_ascii_uppercase();
        let buy = match b.side.as_str() {
            "buy" => true,
            "sell" => false,
            _ => return Err("A press buys or sells.".into()),
        };
        let over = b.over.unwrap_or(0.0);
        if !crate::symbol_ok(&sym) || !(0.0..=1.0).contains(&over) {
            return Err("This press could not be read.".into());
        }
        let page = b.limit_price.clone().filter(|p| !p.trim().is_empty());
        // Overnight Schwab hears nothing: the page read who does.
        if let Some(p) = page.as_ref().filter(|_| phase(self.host.now()) == "night") {
            return Ok((p.clone(), None));
        }
        let at = |q: &Value| {
            let limit =
                press_price(q, buy, over).ok_or(format!("{sym} has no price to go at now."));
            limit.map(|p| (p, q["last"].as_f64()))
        };
        let heard = [
            self.ms().stream.live_quote(&sym, PRESS_HEARD),
            self.cached_quote(&sym, PRESS_HEARD),
        ];
        let heard = heard.iter().flatten().filter_map(|v| self.press_quote(v));
        if let Some((q, _)) = heard
            .min_by_key(|(_, age)| *age)
            .filter(|(_, age)| *age <= PRESS_NEW_S)
        {
            return at(&q);
        }
        if let Some(p) = page {
            return Ok((p, None));
        }
        let asked = tokio::time::timeout(PRESS_PRICE_WITHIN, self.chart_quote(&sym)).await;
        let mut seen = asked.ok().and_then(|v| self.press_quote(&v));
        if any_source && seen.as_ref().is_none_or(|(_, age)| *age > PRESS_NEW_S) {
            let more = tokio::time::timeout(PRESS_PRICE_WITHIN, self.track_price_now(&sym)).await;
            let more = more.ok().flatten().and_then(|v| self.press_quote(&v));
            if let Some(m) = more
                && seen.as_ref().is_none_or(|(_, age)| m.1 < *age)
            {
                seen = Some(m);
            }
        }
        let (q, _) = seen.ok_or(format!("No live price for {sym} right now."))?;
        at(&q)
    }

    /// A quote young enough to price a press from, and its age in seconds.
    fn press_quote(&self, v: &Value) -> Option<(Value, i64)> {
        if v.get("problem").is_some() || v["realtime"].as_bool() != Some(true) {
            return None;
        }
        let age = age_s(self.host.now(), v["quote_time"].as_i64()?);
        (-5..=PRESS_OLD_S).contains(&age).then(|| (v.clone(), age))
    }

    pub(crate) async fn session_quote(
        &self,
        sym: &str,
    ) -> Result<engine::sessions::QuoteSeen, String> {
        let src = format!("Schwab's quote for {sym}");
        if !market::signed_in(&self.root, Utc::now()) {
            return Err(format!("no {src}: Schwab is not signed in"));
        }
        let map = self
            .rest_quotes(&[sym.to_string()], Duration::from_secs(5))
            .await
            .map_err(|p| format!("{src} could not be read ({})", p.words()))?;
        let v = map
            .get(sym)
            .ok_or_else(|| format!("Schwab gave no quote for {sym}"))?;
        let at_ms = [v["quote_time"].as_i64(), v["trade_time"].as_i64()]
            .into_iter()
            .flatten()
            .max();
        Ok(engine::sessions::QuoteSeen {
            last: v["last"].as_f64(),
            bid: v["bid"].as_f64(),
            ask: v["ask"].as_f64(),
            at_ms,
            src,
        })
    }

    pub(crate) async fn rest_quotes(
        &self,
        syms: &[String],
        keep: Duration,
    ) -> Result<HashMap<String, Value>, Problem> {
        self.quotes_in_turn(&self.ms().rest_gate, syms, keep).await
    }

    /// The quotes the stops kept here are watched by.
    pub async fn stop_quotes(&self, syms: &[String]) -> Result<HashMap<String, Value>, Problem> {
        self.quotes_in_turn(&self.ms().stop_gate, syms, Duration::from_secs(1))
            .await
    }

    /// Those kept, for as long as they may be, and the others still missing.
    fn kept_quotes(
        &self,
        syms: &[String],
        keep: Duration,
    ) -> (HashMap<String, Value>, Vec<String>) {
        let mut out = HashMap::new();
        let mut missing = Vec::new();
        for s in syms {
            match self.cached_quote(s, keep) {
                Some(v) => {
                    out.insert(s.clone(), v);
                }
                None => missing.push(s.clone()),
            }
        }
        (out, missing)
    }

    async fn quotes_in_turn(
        &self,
        gate: &tokio::sync::Mutex<()>,
        syms: &[String],
        keep: Duration,
    ) -> Result<HashMap<String, Value>, Problem> {
        let (out, missing) = self.kept_quotes(syms, keep);
        if missing.is_empty() {
            return Ok(out);
        }
        let _one = gate.lock().await;
        // Another's read may have brought them while this one waited.
        let (mut out, mut missing) = self.kept_quotes(syms, keep);
        if missing.is_empty() {
            return Ok(out);
        }
        missing.truncate(market::QUOTES_MAX);
        let read_at = Utc::now().to_rfc3339();
        let asked = missing.clone();
        let list = self
            .schwab_read(move |m| m.quotes(&asked, Lane::Rest, Utc::now()))
            .await?;
        self.keep_quotes(&list, &read_at);
        for q in list {
            if missing.contains(&q.symbol) {
                out.insert(q.symbol.clone(), quote_json(&q, &read_at));
            }
        }
        Ok(out)
    }

    pub(crate) async fn schwab_bars_json(
        &self,
        sym: &str,
        size: &str,
        span: &str,
        ext: bool,
    ) -> Result<Value, ApiError> {
        let pr = market::pair(size, span)
            .ok_or_else(|| ApiError::bad("not a bar size and span the chart asks Schwab"))?;
        let offers = self.schwab_offers();
        if !offers.pairs.contains(&pr) {
            return Err(ApiError::bad(format!(
                "{size} over {span}: not offered on Schwab until a probe shows it answered"
            )));
        }
        let intra = market::intraday(size);
        let ext = ext && intra && offers.ext;
        let key = format!("bars:{sym}:{size}:{span}:{ext}");
        let keep = if intra { INTRADAY_KEEP } else { DAY_KEEP };
        if let Some(mut v) = self.ms().kept.get(&key, keep) {
            self.attach_pm_levels(sym, &mut v);
            self.attach_volume_stats(sym, &mut v);
            return Ok(v);
        }
        let now = self.host.now();
        let read_at = Utc::now().to_rfc3339();
        let s = sym.to_string();
        let r = self
            .schwab_read(move |m| m.bars(&s, pr, ext, Lane::Chart, Utc::now()))
            .await;
        let base = json!({
            "symbol": sym, "size": size, "span": span, "intraday": intra,
            "source": "schwab", "ext": ext, "read_at_utc": now.to_rfc3339(),
            "session": self.schwab_session(now, false).await, "phase": phase(now),
        });
        let mut v = base;
        match r {
            Ok(c) => {
                let bars: Vec<Value> = c
                    .iter()
                    .filter_map(|b| {
                        let time = if intra {
                            json!(crate::ny_wall(b.at_ms / 1000))
                        } else {
                            json!(day_of(b.at_ms)?.to_string())
                        };
                        let utc = if intra { json!(b.at_ms / 1000) } else { Value::Null };
                        Some(json!({"time": time, "utc": utc, "open": b.open, "high": b.high, "low": b.low, "close": b.close, "volume": b.volume}))
                    })
                    .collect();
                v["bars"] = json!(bars);
                v["src"] = json!(format!(
                    "Schwab's price history (market data), {size} over {span}{}, read at {read_at}{}; shown only, never kept",
                    if ext {
                        ", with the hours outside the session"
                    } else if intra {
                        ", regular hours"
                    } else {
                        ""
                    },
                    if intra {
                        "; times are New York's; adjusted or as traded not stated by Schwab"
                    } else {
                        "; today's bar is made from the quote; adjusted or as traded not stated by Schwab"
                    }
                ));
                crate::scanner::view::add_session_marks(&mut v);
                if !intra {
                    let days: Vec<(chrono::NaiveDate, f64)> = c
                        .iter()
                        .filter_map(|b| day_of(b.at_ms).map(|d| (d, b.volume)))
                        .collect();
                    self.record_day_vols(sym, days);
                }
                self.schwab_keep(key, v.clone());
                self.attach_pm_levels(sym, &mut v);
                self.attach_volume_stats(sym, &mut v);
            }
            Err(p) => {
                v["bars"] = json!([]);
                v["problem"] = json!(p.words());
                v["signed_out"] = json!(p.signed_out());
            }
        }
        Ok(v)
    }

    pub(crate) fn record_day_vols(&self, sym: &str, days: Vec<(chrono::NaiveDate, f64)>) {
        if days.is_empty() {
            return;
        }
        let mut dv = self.schwab.market.day_vols.lock().expect("day_vols");
        dv.retain(|_, (at, _)| at.elapsed() < DAY_KEEP);
        dv.insert(sym.to_string(), (Instant::now(), days));
    }

    fn scanner_vol_context(
        &self,
        sym: &str,
        now: DateTime<Utc>,
        vol_override: Option<f64>,
    ) -> (Option<f64>, Option<f64>, Option<f64>) {
        let today = calendar::scanner_day(now);
        let days_n = self.scanner_settings().relvol_days;
        let st = self.scanner.state.lock().expect("scanner");
        if st.day != Some(today) {
            return (vol_override, None, None);
        }
        let Some(s) = st.syms.get(sym) else {
            return (vol_override, None, None);
        };
        let read = vol_override
            .map(|v| (v, now))
            .or_else(|| relvol::volume_now(s, now));
        let by_time = crate::scanner::pillars::relvol_by_time(
            read.map(|r| r.0),
            relvol::normal_day(s, today).as_ref(),
            read.map_or(now, |r| r.1),
            crate::scanner::pillars::MIN_NORMAL_SHARES,
        );
        (
            read.map(|r| r.0),
            relvol::average(s, today, days_n),
            by_time,
        )
    }

    pub(crate) fn attach_volume_stats(&self, sym: &str, v: &mut Value) {
        if v.get("problem").is_some() {
            return;
        }
        let now = self.host.now();
        let today = calendar::scanner_day(now);
        let (scanner_vol, scanner_avg, by_time) = self.scanner_vol_context(sym, now, None);
        let fallback_avg20 = scanner_avg.or_else(|| self.avg20_volume(sym, today));
        v["volume_stats"] = compute_volume_stats(v, scanner_vol, fallback_avg20, by_time);
    }

    fn avg20_volume(&self, sym: &str, day: chrono::NaiveDate) -> Option<f64> {
        let n = crate::scanner::pillars::PM_AVG_DAYS;
        {
            let st = self.scanner.state.lock().expect("scanner");
            if let Some(avg) = st.syms.get(sym).and_then(|s| relvol::average(s, day, n)) {
                return Some(avg);
            }
        }
        {
            let dv = self.schwab.market.day_vols.lock().expect("day_vols");
            if let Some((at, days)) = dv.get(sym)
                && at.elapsed() < DAY_KEEP
                && let Some(avg) = crate::scanner::pillars::average_daily(days, day, n)
            {
                return Some(avg);
            }
        }
        {
            let charts = self.charts.lock().expect("charts");
            let prefix = format!("{sym}:");
            for (k, (at, v)) in charts.iter() {
                if !k.starts_with(&prefix) || at.elapsed() >= DAY_KEEP || one_exchange(v) {
                    continue;
                }
                let Some(arr) = v["bars"].as_array() else {
                    continue;
                };
                let days: Vec<(chrono::NaiveDate, f64)> = arr
                    .iter()
                    .filter_map(|b| {
                        let s = b["time"].as_str()?;
                        let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
                        let vol = b["volume"].as_f64()?;
                        Some((d, vol))
                    })
                    .collect();
                if let Some(avg) = crate::scanner::pillars::average_daily(&days, day, n) {
                    return Some(avg);
                }
            }
        }
        if let Ok(bars) = self.store().bars(sym) {
            let days: Vec<(chrono::NaiveDate, f64)> =
                bars.into_iter().map(|b| (b.date, b.volume)).collect();
            if let Some(avg) = crate::scanner::pillars::average_daily(&days, day, n) {
                return Some(avg);
            }
        }
        None
    }

    pub(crate) fn attach_pm_levels(&self, sym: &str, v: &mut Value) {
        if v["intraday"] == false || v.get("problem").is_some() {
            return;
        }
        let latest_day = v["bars"].as_array().and_then(|arr| {
            arr.iter()
                .filter_map(|b| DateTime::from_timestamp(b["utc"].as_i64()?, 0))
                .map(|at| calendar::ny(at).0)
                .max()
        });
        let Some(day) = latest_day else {
            return;
        };
        let avg = self.avg20_volume(sym, day);
        let min_pct = self.scanner_settings().pm_vol_min_pct;
        let fallback = {
            let st = self.scanner.state.lock().expect("scanner");
            if st.day == Some(day) {
                st.syms
                    .get(sym)
                    .map(|s| crate::scanner::engine::pm_for_sym(s, day))
            } else {
                None
            }
        };
        crate::scanner::view::add_pm_levels(v, avg, min_pct, fallback);
    }

    pub(crate) async fn schwab_expirations(
        &self,
        sym: &str,
    ) -> Result<Vec<market::Expiry>, Problem> {
        if let Some((_, l)) = self
            .ms()
            .exps
            .lock()
            .expect("schwab")
            .get(sym)
            .filter(|(at, _)| at.elapsed() < EXPIRATIONS_KEEP)
        {
            return Ok(l.clone());
        }
        let s = sym.to_string();
        let list = self
            .schwab_read(move |m| m.expirations(&s, Utc::now()))
            .await?;
        let mut e = self.ms().exps.lock().expect("schwab");
        e.retain(|_, (at, _)| at.elapsed() < EXPIRATIONS_KEEP);
        e.insert(sym.to_string(), (Instant::now(), list.clone()));
        Ok(list)
    }

    pub(crate) async fn schwab_chain_json(
        &self,
        sym: &str,
        exp: Option<&str>,
        strikes: usize,
    ) -> Value {
        let now = self.host.now();
        let list = match self.schwab_expirations(sym).await {
            Ok(l) => l,
            Err(p) => {
                let mut v = problem_json(&p);
                v["words"] = json!(format!("Expirations not read: {}", p.words()));
                return v;
            }
        };
        let ahead = expirations_ahead(&list, now);
        let date = match exp {
            Some(d) if ahead.iter().any(|e| e.date == d) => d.to_string(),
            Some(d) => {
                return json!({"problem": format!("{d} is not one of {sym}'s expirations from today on"), "signed_out": false, "expirations": ahead});
            }
            None => match ahead.first() {
                Some(e) => e.date.clone(),
                None => {
                    return json!({"problem": format!("Schwab lists no expiration for {sym} from today on"), "signed_out": false, "expirations": []});
                }
            },
        };
        let strikes = strikes.clamp(4, market::STRIKES_MAX);
        let key = format!("chain:{sym}:{date}:{strikes}");
        let mut v = match self.ms().kept.get(&key, CHAIN_KEEP) {
            Some(v) => v,
            None => {
                let read_at = Utc::now().to_rfc3339();
                let (s, d) = (sym.to_string(), date.clone());
                match self
                    .schwab_read(move |m| m.chain(&s, &d, strikes, Lane::Rest, Utc::now()))
                    .await
                {
                    Ok(c) => {
                        let v = json!({
                            "chain": c, "read_at": read_at,
                            "quote_at": ms_iso(c.underlying_time),
                            "src": format!("Schwab's option chain (market data), {sym} {date}, the {strikes} strikes nearest the money, read at {read_at}; shown only, never kept"),
                        });
                        self.schwab_keep(key, v.clone());
                        v
                    }
                    Err(p) => problem_json(&p),
                }
            }
        };
        v["symbol"] = json!(sym);
        v["expiration"] = json!(date);
        v["strikes"] = json!(strikes);
        v["expirations"] = json!(ahead);
        v["phase"] = json!(phase(now));
        v["session"] = self.schwab_session(now, false).await;
        if let Some(t) = v["chain"]["underlying_time"].as_i64() {
            v["age_s"] = json!(age_s(now, t));
        }
        v
    }
}

pub fn chart_status<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
) -> Value {
    let now = app.host.now();
    let o = app.schwab_offers();
    let signed_in = market::signed_in(&app.root, Utc::now());
    json!({
        "signed_in": signed_in,
        "stream_connected": app.schwab.market.stream.connected(),
        "words": if signed_in { Value::Null } else { json!(Problem::NotSignedIn.words()) },
        "offers": o.pairs.iter().map(|p| [p.size, p.span]).collect::<Vec<_>>(),
        "ext": o.ext,
        "offers_src": format!("{}{}", o.file.clone().map_or_else(
            || format!("the safe set ({}): a month of day bars, as Setup's Test reads them", o.why_safe.clone().unwrap_or_default()),
            |f| format!("{f}: the pairs Schwab answered sanely in the newest probe with such an answer"),
        ), if o.passed_over.is_empty() { String::new() } else { format!("; passed over: {}", o.passed_over.join(", ")) }),
        "safe": o.file.is_none(),
        "phase": phase(now),
        "session": crate::session_json(now),
    })
}

pub async fn chart<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let mut v = chart_status(app.as_ref());
    v["session"] = app.schwab_session(app.host.now(), true).await;
    Ok(Json(v))
}

fn sym_of(s: &str) -> Result<String, ApiError> {
    let s = s.trim().to_ascii_uppercase();
    if crate::symbol_ok(&s) {
        Ok(s)
    } else {
        Err(ApiError::bad("not a symbol"))
    }
}

/// Whether a chart's candles count one exchange's trades only.
pub(crate) fn one_exchange(v: &Value) -> bool {
    v["feed"] == "iex"
}

pub(crate) fn compute_volume_stats(
    v: &Value,
    scanner_vol: Option<f64>,
    cached_avg_20d: Option<f64>,
    by_time: Option<f64>,
) -> Value {
    let intra = v["intraday"] != false;
    let whole = !one_exchange(v);
    let daily_bars = (!intra && whole).then(|| parse_daily_vols(v));
    let avg_vol_20d = cached_avg_20d.or_else(|| {
        let days = daily_bars.as_ref()?;
        let max_day = days.iter().map(|(d, _)| *d).max()?;
        crate::scanner::pillars::average_daily(days, max_day, crate::scanner::pillars::PM_AVG_DAYS)
    });
    let bar_vol = v["bars"].as_array().filter(|_| whole).and_then(|arr| {
        if intra {
            let latest_day = arr
                .iter()
                .filter_map(|b| DateTime::from_timestamp(b["utc"].as_i64()?, 0))
                .map(|at| calendar::ny(at).0)
                .max()?;
            let sum: f64 = arr
                .iter()
                .filter(|b| {
                    b["utc"]
                        .as_i64()
                        .and_then(|u| DateTime::from_timestamp(u, 0))
                        .is_some_and(|at| calendar::ny(at).0 == latest_day)
                })
                .filter_map(|b| b["volume"].as_f64())
                .filter(|x| x.is_finite() && *x >= 0.0)
                .sum();
            (sum > 0.0).then_some(sum)
        } else {
            arr.last()
                .and_then(|b| b["volume"].as_f64())
                .filter(|x| x.is_finite() && *x >= 0.0)
        }
    });
    let current_vol = scanner_vol.or(bar_vol);
    let (rel_vol, basis) = match (
        by_time,
        crate::scanner::pillars::ratio(current_vol, avg_vol_20d),
    ) {
        (Some(r), _) => (Some(r), Some("by_time")),
        (None, Some(r)) => (Some(r), Some("day")),
        _ => (None, None),
    };
    json!({
        "current_vol": current_vol,
        "avg_vol_20d": avg_vol_20d,
        "rel_vol": rel_vol,
        "basis": basis,
    })
}

pub(crate) fn parse_daily_vols(v: &Value) -> Vec<(chrono::NaiveDate, f64)> {
    v["bars"]
        .as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|b| {
                    let s = b["time"].as_str()?;
                    let d = chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d").ok()?;
                    let vol = b["volume"].as_f64()?;
                    (vol.is_finite() && vol >= 0.0).then_some((d, vol))
                })
                .collect()
        })
        .unwrap_or_default()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QuoteQ {
    symbol: String,
    /// The broker whose ticket asks. alpaca: where Schwab has no price a ticket can use, a
    /// newer one of the sources a stop is watched by.
    #[serde(default, rename = "for")]
    ticket: Option<String>,
}

/// The oldest a ticket prices from, in whole seconds (`QUOTE_FRESH_MS` in the screen's
/// freshquote.ts, which counts one more for the part of a second not said).
const TICKET_FRESH_S: i64 = 4;

/// Schwab's own answer is a real-time price with a time.
fn track_ok(v: &Value) -> bool {
    v.get("problem").is_none()
        && v["realtime"] == json!(true)
        && v["age_s"].as_i64().is_some_and(|a| a >= -5)
}

/// Too old for an Alpaca ticket, or no price at all: another source is asked.
fn track_old(v: &Value) -> bool {
    !track_ok(v) || v["age_s"].as_i64().is_none_or(|a| a > TICKET_FRESH_S)
}

/// The other source's price is the one to answer with: newer than Schwab's, where Schwab has one.
fn track_newer(other: &Value, schwab: &Value) -> bool {
    !track_ok(schwab) || other["quote_time"].as_i64() > schwab["quote_time"].as_i64()
}

pub async fn quote<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<QuoteQ>,
) -> Answer {
    app.require(&headers)?;
    let s = sym_of(&q.symbol)?;
    let mut v = app.chart_quote(&s).await;
    let now = app.host.now();
    if let Some(t) = v["quote_time"].as_i64() {
        v["age_s"] = json!(age_s(now, t));
    }
    if q.ticket.as_deref() == Some("alpaca")
        && track_old(&v)
        && let Some(mut t) = app.track_price_now(&s).await
        && track_newer(&t, &v)
    {
        let now = app.host.now();
        t["age_s"] = json!(t["quote_time"].as_i64().map(|t| age_s(now, t)));
        t["phase"] = json!(phase(now));
        t["session"] = app.schwab_session(now, false).await;
        return Ok(Json(t));
    }
    v["phase"] = json!(phase(now));
    v["session"] = app.schwab_session(now, false).await;
    if v.get("problem").is_none() {
        let q_vol = v["volume"].as_f64();
        let (_, scanner_avg, by_time) = app.scanner_vol_context(&s, now, q_vol);
        let today = calendar::scanner_day(now);
        let avg_vol_20d = scanner_avg.or_else(|| app.avg20_volume(&s, today));
        let rel_vol = by_time.or_else(|| crate::scanner::pillars::ratio(q_vol, avg_vol_20d));
        if let Some(a) = avg_vol_20d {
            v["avg_vol_20d"] = json!(a);
        }
        if let Some(r) = rel_vol {
            v["rel_vol"] = json!(r);
        }
    }
    if let Some(w) = app.schwab.market.lanes.cooling(Instant::now()) {
        v["slowed"] = json!(w);
    }
    Ok(Json(v))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamQ {
    symbol: String,
    #[serde(default)]
    book: Option<u8>,
}

pub async fn stream<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<StreamQ>,
) -> Result<axum::response::Response, ApiError> {
    use crate::newsfeed::{sse_answer, sse_send};
    use tokio::sync::broadcast::error::RecvError;

    use crate::schwab_stream::SchwabEvent;

    app.require(&headers)?;
    let sym = sym_of(&q.symbol)?;
    let want_book = q.book.unwrap_or(0) != 0;
    crate::schwab_page::before_read(app.as_ref()).await;

    let mut rx = app.schwab.market.stream.subscribe();
    let signed_in = market::signed_in(&app.root, Utc::now());
    if signed_in {
        app.schwab_want_stream(&sym, want_book);
    }

    let initial_quote = app
        .schwab
        .market
        .stream
        .live_quote(&sym, Duration::from_secs(30));
    let initial_book = if want_book {
        app.schwab
            .market
            .stream
            .live_book(&sym)
            .map(|(venues, time_ms, src)| {
                json!({
                    "symbol": sym,
                    "venues": venues,
                    "time_ms": time_ms,
                    "src": src,
                })
            })
    } else {
        None
    };
    let recent_trades = app.schwab.market.stream.recent_ticks(&sym);
    let stream_connected = app.schwab.market.stream.connected();
    let (err_msg, signed_out) = match app.schwab.market.stream.last_error() {
        Some((e, so)) => (Some(e), so),
        None if !signed_in => (Some(Problem::NotSignedIn.words()), true),
        None => (None, false),
    };

    let (tx, out_rx) = tokio::sync::mpsc::channel(128);
    let req_headers = headers.clone();
    tokio::spawn(async move {
        let ready = json!({
            "ok": true,
            "symbol": sym,
            "signed_in": signed_in,
            "stream_connected": stream_connected,
            "book_enabled": want_book,
            "quote": initial_quote,
            "book": initial_book,
            "recent_trades": recent_trades,
            "error": err_msg,
            "signed_out": signed_out,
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
                    if market::signed_in(&app.root, Utc::now()) {
                        app.schwab_want_stream(&sym, want_book);
                    }
                }
                got = rx.recv() => {
                    match got {
                        Ok(SchwabEvent::Quote { symbol, payload }) if symbol == sym => {
                            if !sse_send(&tx, "quote", payload.to_string()).await {
                                break;
                            }
                        }
                        Ok(SchwabEvent::Book { symbol, venues, time_ms, src }) if want_book && symbol == sym => {
                            let payload = json!({
                                "symbol": symbol,
                                "venues": venues,
                                "time_ms": time_ms,
                                "src": src,
                            });
                            if !sse_send(&tx, "book", payload.to_string()).await {
                                break;
                            }
                        }
                        Ok(SchwabEvent::Tick { symbol, tick }) if symbol == sym => {
                            if !sse_send(&tx, "tick", tick.to_string()).await {
                                break;
                            }
                        }
                        Ok(SchwabEvent::Status { connected, error, signed_out }) => {
                            let payload = json!({
                                "stream_connected": connected,
                                "error": error,
                                "signed_out": signed_out,
                            });
                            if !sse_send(&tx, "status", payload.to_string()).await {
                                break;
                            }
                        }
                        Ok(_) => {}
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    }
                }
            }
        }
    });

    Ok(sse_answer(out_rx))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChainQ {
    symbol: String,
    #[serde(default)]
    exp: Option<String>,
    #[serde(default)]
    strikes: Option<usize>,
}

pub async fn chain<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<ChainQ>,
) -> Answer {
    app.require(&headers)?;
    let s = sym_of(&q.symbol)?;
    if let Some(d) = &q.exp
        && !market::date_ok(d)
    {
        return Err(ApiError::bad("exp: a date, YYYY-MM-DD"));
    }
    Ok(Json(
        app.schwab_chain_json(&s, q.exp.as_deref(), q.strikes.unwrap_or(12))
            .await,
    ))
}

pub(crate) async fn overlay<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    out: &mut serde_json::Map<String, Value>,
    keep: Duration,
) -> Option<Value> {
    if out.is_empty() {
        return None;
    }
    if !market::signed_in(&app.root, Utc::now()) {
        return Some(json!({"source": "ibkr", "problem": Problem::NotSignedIn.words()}));
    }
    let now = app.host.now();
    let regular = phase(now) == "regular";
    let syms: Vec<String> = out.keys().cloned().collect();
    match app.rest_quotes(&syms, keep).await {
        Ok(q) => {
            for (s, v) in out.iter_mut() {
                let Some(x) = q.get(s) else { continue };
                let Some(last) = x["last"].as_f64().filter(|p| *p > 0.0) else {
                    *v = json!({
                        "shown": null, "state": "no_price", "stale": false, "source": "schwab",
                        "words": format!("No price: Schwab's quote for {s} has no last trade."),
                        "src": x["src"].clone(),
                    });
                    continue;
                };
                let realtime = x["realtime"].as_bool();
                v["shown"] = json!(last);
                v["change"] = x["net_change"].clone();
                v["change_pct"] = x["net_pct"].clone();
                v["regular_last"] = x["regular_last"].clone();
                v["trade_time"] = x["trade_time"].clone();
                v["src"] = x["src"].clone();
                v["state"] = json!(match realtime {
                    Some(true) => "live",
                    Some(false) => "delayed",
                    None => "not_said",
                });
                v["words"] = json!(match realtime {
                    Some(true) => "From Schwab, real-time.".to_string(),
                    Some(false) =>
                        format!("Delayed: Schwab says this quote for {s} is not real-time."),
                    None => format!(
                        "Schwab did not say whether this quote for {s} is real-time or delayed."
                    ),
                });
                let old = x["quote_time"].as_i64().is_none_or(|t| age_s(now, t) > 60);
                v["stale"] = json!(regular && old);
                v["source"] = json!("schwab");
            }
            Some(json!({"source": "schwab"}))
        }
        Err(p) => Some(json!({"source": "ibkr", "problem": p.words()})),
    }
}

pub const DIRECT_TOOLS: &[&str] = &["schwab_direct_quote", "schwab_direct_chain"];
const DIRECT_QUOTES_MAX: usize = 10;
const DIRECT_STRIKES_MAX: usize = 20;

pub fn direct_definitions() -> Vec<Value> {
    let obj = |props: Value, required: &[&str]| json!({"type": "object", "properties": props, "required": required, "additionalProperties": false});
    let sym = json!({"type": "string", "description": "A stock or fund symbol, e.g. SPY"});
    vec![
        json!({"name": "schwab_direct_quote", "description": "Schwab's quote now for up to 10 stocks or funds, read by the terminal itself (works even when the Schwab helper does not run): last, bid and ask with sizes, open, high, low, the previous close, volume, the change, the quote's time, and whether Schwab says it is real-time. Read only; it needs the user's Schwab sign-in (Setup).", "input_schema": obj(json!({"symbols": {"type": "array", "minItems": 1, "maxItems": 10, "items": sym}}), &["symbols"])}),
        json!({"name": "schwab_direct_chain", "description": "Schwab's option chain for one expiration of a stock or fund, read by the terminal itself (works even when the Schwab helper does not run), the strikes nearest the money (4 to 20, default 10): for each strike the call and the put with bid, ask, last, volume, open interest, implied volatility in percent, delta, gamma, theta, vega, and any other contract at that strike and date (an adjusted or a weekly one) told apart by its root, non-standard flag, multiplier and settlement; the underlying's price; and the expirations from today on. The nearest expiration when none is named. Read only, never a trade; it needs the user's Schwab sign-in (Setup).", "input_schema": obj(json!({"symbol": sym, "expiration": {"type": "string", "description": "YYYY-MM-DD, one of the expirations"}, "strikes": {"type": "integer", "minimum": 4, "maximum": 20}, "side": {"type": "string", "enum": ["calls", "puts", "both"]}}), &["symbol"])}),
    ]
}

pub const PREPARE_TOOL: &str = "schwab_prepare_ticket";

pub fn prepare_definition() -> Value {
    json!({
        "name": PREPARE_TOOL,
        "description": "Prepare a ticket for the user's own Schwab account (real money): stocks and funds (BUY or SELL, MARKET or LIMIT) or one option contract kind (option true, the option's symbol, BUY to open or SELL to close, LIMIT only), DAY or GTC. It only fills the Schwab ticket's form for the user to check; you cannot preview, send or cancel anything at Schwab, and nothing is sent until the user confirms it themself on the screen.",
        "input_schema": {"type": "object", "properties": {
            "symbol": {"type": "string", "description": "A stock or fund symbol, or with option true an option symbol as the chain gives it"},
            "option": {"type": "boolean"},
            "side": {"type": "string", "enum": ["BUY", "SELL"]},
            "quantity": {"type": "integer", "minimum": 1, "maximum": 100000},
            "order_type": {"type": "string", "enum": ["MARKET", "LIMIT"]},
            "limit_price": {"type": "string", "description": "e.g. 12.34; LIMIT only"},
            "duration": {"type": "string", "enum": ["DAY", "GTC"]},
            "note": {"type": "string", "description": "Why, in a sentence"}
        }, "required": ["symbol", "side", "quantity", "order_type", "duration"], "additionalProperties": false}
    })
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PrepareIn {
    symbol: String,
    #[serde(default)]
    option: bool,
    side: schwab::trade::Side,
    quantity: u32,
    order_type: schwab::trade::Kind,
    #[serde(default)]
    limit_price: Option<String>,
    duration: schwab::trade::Tif,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct QuoteIn {
    symbols: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChainIn {
    symbol: String,
    #[serde(default)]
    expiration: Option<String>,
    #[serde(default)]
    strikes: Option<usize>,
    #[serde(default)]
    side: Option<String>,
}

fn parse<T: serde::de::DeserializeOwned>(input: &Value) -> Result<T, String> {
    serde_json::from_value(input.clone())
        .map_err(|e| format!("the input does not fit this tool: {e}; nothing was done"))
}

fn tool_sym(s: &str) -> Result<String, String> {
    let s = s.trim().to_ascii_uppercase();
    if crate::symbol_ok(&s) {
        Ok(s)
    } else {
        Err("not a symbol: letters, digits, . or -, up to 12".into())
    }
}

pub fn quote_for_claude(q: &Value) -> Value {
    let mut o = serde_json::Map::new();
    for k in [
        "last",
        "bid",
        "ask",
        "bid_size",
        "ask_size",
        "open",
        "high",
        "low",
        "prev_close",
        "volume",
        "net_change",
        "net_pct",
        "quote_at",
        "realtime",
    ] {
        o.insert(k.into(), q[k].clone());
    }
    Value::Object(o)
}

pub fn chain_for_claude(v: &Value, side: &str) -> Value {
    let leg = |c: &Value| {
        if c.is_null() {
            return Value::Null;
        }
        json!({
            "symbol": c["symbol"], "bid": c["bid"], "ask": c["ask"], "last": c["last"],
            "volume": c["volume"], "open_interest": c["open_interest"], "iv_pct": c["iv"],
            "delta": c["delta"], "gamma": c["gamma"], "theta": c["theta"], "vega": c["vega"],
            "in_the_money": c["in_the_money"], "root": c["root"], "non_standard": c["non_standard"],
            "multiplier": c["multiplier"], "settlement": c["settlement"],
        })
    };
    let others = |a: &Value| -> Value {
        a.as_array()
            .map(|l| l.iter().map(&leg).collect::<Vec<_>>())
            .filter(|l| !l.is_empty())
            .map_or(Value::Null, Value::from)
    };
    let rows: Vec<Value> = v["chain"]["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| {
                    let mut o = json!({"strike": r["strike"]});
                    if side != "puts" {
                        o["call"] = leg(&r["call"]);
                        let x = others(&r["call_others"]);
                        if !x.is_null() {
                            o["other_calls"] = x;
                        }
                    }
                    if side != "calls" {
                        o["put"] = leg(&r["put"]);
                        let x = others(&r["put_others"]);
                        if !x.is_null() {
                            o["other_puts"] = x;
                        }
                    }
                    o
                })
                .collect()
        })
        .unwrap_or_default();
    let exps: Vec<Value> = v["expirations"]
        .as_array()
        .map(|a| a.iter().take(16).map(|e| e["date"].clone()).collect())
        .unwrap_or_default();
    json!({
        "symbol": v["symbol"], "expiration": v["expiration"],
        "underlying_price": v["chain"]["underlying_price"], "delayed": v["chain"]["delayed"],
        "quote_at": v["quote_at"], "rows": rows, "expirations": exps, "src": v["src"],
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn direct_definitions(&self) -> Vec<Value> {
        if self.schwab.helper.seen().dark().is_some() {
            return Vec::new();
        }
        direct_definitions()
    }

    pub(crate) fn schwab_prepare(&self, input: &Value) -> Result<Value, String> {
        let i: PrepareIn = parse(input)?;
        let t = schwab::trade::Ticket {
            symbol: i.symbol.trim().to_ascii_uppercase(),
            option: i.option,
            side: i.side,
            quantity: schwab::trade::Quantity::Whole(i.quantity),
            order_type: i.order_type,
            limit: i.limit_price.clone(),
            duration: i.duration,
        };
        let b = schwab::trade::build(&t)?;
        let note: String = i.note.unwrap_or_default().chars().take(300).collect();
        let id = self
            .store()
            .add_schwab_draft(
                &b.symbol,
                t.option,
                if t.side == schwab::trade::Side::Buy {
                    "BUY"
                } else {
                    "SELL"
                },
                i64::from(i.quantity),
                if t.order_type == schwab::trade::Kind::Market {
                    "MARKET"
                } else {
                    "LIMIT"
                },
                b.price.map(schwab::trade::price_text).as_deref(),
                if t.duration == schwab::trade::Tif::Day {
                    "DAY"
                } else {
                    "GTC"
                },
                &note,
                "ASKJ",
            )
            .map_err(|e| format!("not kept: {e:#}"))?;
        Ok(json!({
            "prepared": id,
            "what": b.what,
            "words": "It waits on the Schwab ticket for the user to check, preview and confirm. Nothing was sent to Schwab.",
        }))
    }

    pub(crate) async fn direct_tool(&self, name: &str, input: &Value) -> Result<Value, String> {
        if self.schwab.helper.seen().dark().is_some() {
            return Err(
                "Schwab is taken from ASKJ for now (Setup's Schwab box says why); nothing was read"
                    .into(),
            );
        }
        match name {
            "schwab_direct_quote" => {
                let i: QuoteIn = parse(input)?;
                if i.symbols.is_empty() || i.symbols.len() > DIRECT_QUOTES_MAX {
                    return Err(format!("symbols: 1 to {DIRECT_QUOTES_MAX}"));
                }
                let syms = i
                    .symbols
                    .iter()
                    .map(|s| tool_sym(s))
                    .collect::<Result<Vec<_>, _>>()?;
                let got = self
                    .rest_quotes(&syms, Duration::from_secs(1))
                    .await
                    .map_err(|p| p.words())?;
                let mut quotes = serde_json::Map::new();
                let mut src = Value::Null;
                for s in &syms {
                    match got.get(s) {
                        Some(q) => {
                            src = q["src"].clone();
                            let mut c = quote_for_claude(q);
                            if let Some(t) = q["quote_time"].as_i64() {
                                c["age_s"] = json!(age_s(self.host.now(), t));
                            }
                            quotes.insert(s.clone(), c);
                        }
                        None => {
                            quotes.insert(
                                s.clone(),
                                json!({"problem": "Schwab sent no quote for it"}),
                            );
                        }
                    }
                }
                Ok(json!({"quotes": quotes, "src": src}))
            }
            "schwab_direct_chain" => {
                let i: ChainIn = parse(input)?;
                let s = tool_sym(&i.symbol)?;
                if let Some(d) = &i.expiration
                    && !market::date_ok(d)
                {
                    return Err("expiration: YYYY-MM-DD".into());
                }
                let side = i.side.as_deref().unwrap_or("both");
                if !["calls", "puts", "both"].contains(&side) {
                    return Err("side: calls, puts or both".into());
                }
                let strikes = i.strikes.unwrap_or(10).clamp(4, DIRECT_STRIKES_MAX);
                let v = self
                    .schwab_chain_json(&s, i.expiration.as_deref(), strikes)
                    .await;
                if let Some(p) = v["problem"].as_str() {
                    return Err(p.to_string());
                }
                Ok(chain_for_claude(&v, side))
            }
            other => Err(format!(
                "there is no tool {:?}",
                other.chars().take(40).collect::<String>()
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ticket_for_alpaca_gets_the_newer_price_once_schwabs_is_too_old_for_it() {
        let schwab = |age: i64, real: bool| json!({"realtime": real, "age_s": age, "quote_time": 100_000 - age * 1000});
        let other = |age: i64| json!({"quote_time": 100_000 - age * 1000});
        // (Schwab's age, real time, the other's age) -> asked, taken
        for (age, real, o, asked, taken) in [
            (0, true, 1, false, false),
            (4, true, 1, false, true),
            (5, true, 1, true, true),
            (5, true, 9, true, false),
            (45, true, 5, true, true),
            (3, false, 9, true, true),
        ] {
            let v = schwab(age, real);
            assert_eq!(track_old(&v), asked, "{age} {real}");
            assert_eq!(track_newer(&other(o), &v), taken, "{age} {real} {o}");
        }
        let none = json!({"problem": "Schwab is signed out"});
        assert!(track_old(&none) && track_newer(&other(14), &none));
    }

    #[test]
    fn a_press_buys_a_little_over_the_last_trade_and_sells_at_the_bid() {
        let q = |bid: f64, ask: f64, last: f64| json!({"bid": bid, "ask": ask, "last": last});
        for (bid, ask, last, buy, over, limit) in [
            (100.0, 100.2, 100.1, true, 0.05, Some("100.15")),
            // A last trade from before the bid or the ask of now.
            (100.0, 100.2, 99.0, true, 0.05, Some("100.05")),
            (100.0, 100.2, 104.0, true, 0.05, Some("100.25")),
            (0.0, 0.0, 5.0, true, 0.02, Some("5.02")),
            (0.0, 5.1, 0.0, true, 0.02, Some("5.12")),
            // Never rounded under its price, nor a sale over it.
            (3.001, 3.02, 3.001, true, 0.0, Some("3.01")),
            (3.009, 3.02, 3.01, false, 0.0, Some("3.00")),
            (0.51234, 0.52, 0.515, false, 0.0, Some("0.5123")),
            (100.0, 100.2, 100.1, false, 0.0, Some("100.00")),
            // A halted stock's bid can be far away.
            (1.0, 200.0, 100.0, false, 0.0, Some("90.00")),
            (0.0, 0.0, 5.0, false, 0.0, Some("5.00")),
            (0.0, 0.0, 0.0, true, 0.05, None),
            (0.0, 0.0, 0.0, false, 0.0, None),
        ] {
            let got = press_price(&q(bid, ask, last), buy, over);
            assert_eq!(got.as_deref(), limit, "{bid} {ask} {last} {buy} {over}");
        }
    }

    #[test]
    fn a_prepared_ticket_cannot_carry_a_stop_or_a_target() {
        let d = super::prepare_definition();
        assert_eq!(d["input_schema"]["additionalProperties"], false, "{d}");
        for f in d["input_schema"]["properties"].as_object().unwrap().keys() {
            for w in ["stop", "target", "exit", "trail", "floor"] {
                assert!(!f.contains(w), "{f}");
            }
        }
        let ok = serde_json::json!({"symbol": "AMD", "side": "BUY", "quantity": 1,
            "order_type": "MARKET", "duration": "DAY"});
        assert!(super::parse::<super::PrepareIn>(&ok).is_ok());
        for w in ["exit", "stop", "stop_price", "target"] {
            let mut b = ok.clone();
            b[w] = serde_json::json!("9.80");
            assert!(super::parse::<super::PrepareIn>(&b).is_err(), "{w}");
        }
    }

    #[test]
    fn askj_s_direct_tools_read_only() {
        let defs = direct_definitions();
        let names: Vec<&str> = defs.iter().filter_map(|d| d["name"].as_str()).collect();
        assert_eq!(names, DIRECT_TOOLS);
        for d in &defs {
            let text = d.to_string().to_lowercase();
            assert!(text.contains("read only"), "{text}");
            for w in ["place", "send an", "buy ", "sell "] {
                assert!(!text.contains(w), "{w} in {text}");
            }
        }
        let shared = crate::claude_tools::definitions_with(true, true).to_string();
        for t in DIRECT_TOOLS {
            assert!(!shared.contains(t), "{t} is in the shared list");
        }
    }

    #[test]
    fn a_chain_slice_for_askj_keeps_the_side_asked_and_no_more() {
        let v = json!({
            "symbol": "SPY", "expiration": "2026-12-18", "src": "made-up",
            "expirations": [{"date": "2026-12-18", "days": 18}],
            "chain": {"underlying_price": 601.3, "delayed": false, "rows": [
                {"strike": 600.0, "call": {"symbol": "C600", "bid": 6.0, "delta": 0.52, "description": "x"}, "put": {"symbol": "P600", "bid": 5.0},
                 "call_others": [{"symbol": "C600A", "root": "SPY1", "non_standard": true}], "put_others": []}
            ]}
        });
        let c = chain_for_claude(&v, "calls");
        assert_eq!(c["rows"][0]["call"]["delta"], 0.52);
        assert_eq!(c["rows"][0]["other_calls"][0]["root"], "SPY1");
        assert_eq!(c["rows"][0]["other_calls"][0]["non_standard"], true);
        assert!(c["rows"][0].get("put").is_none());
        assert!(c["rows"][0]["call"].get("description").is_none());
        assert_eq!(c["expirations"], json!(["2026-12-18"]));
        let q = quote_for_claude(&json!({"last": 1.0, "realtime": true, "quote_type": "NBBO"}));
        assert_eq!(q["last"], 1.0);
        assert!(q.get("quote_type").is_none());
    }

    #[test]
    fn a_day_bar_stamped_at_midnight_in_chicago_or_utc_is_its_own_day() {
        assert_eq!(day_of(1698814800000).unwrap().to_string(), "2023-11-01");
        assert_eq!(day_of(1698796800000).unwrap().to_string(), "2023-11-01");
    }

    #[test]
    fn schwab_s_hours_set_the_close_of_a_half_day_and_say_so() {
        let base = || json!({"day": "2026-11-27", "trading": true, "close": "16:00"});
        let half = market::Hours {
            open: Some(true),
            regular: Some((
                "2026-11-27T09:30:00-05:00".into(),
                "2026-11-27T13:00:00-05:00".into(),
            )),
            ..Default::default()
        };
        let s = session_with_hours(base(), Some(&half));
        assert_eq!(s["close"], "13:00");
        assert_eq!(s["close_src"], "Schwab's market hours");
        let other_day = market::Hours {
            regular: Some((
                "2026-11-30T09:30:00-05:00".into(),
                "2026-11-30T16:00:00-05:00".into(),
            )),
            ..half.clone()
        };
        let s = session_with_hours(base(), Some(&other_day));
        assert_eq!(s["close"], "16:00", "hours for another date are not used");
        assert_eq!(s["close_src"], "the program's calendar");
        let shut = market::Hours {
            open: Some(false),
            ..Default::default()
        };
        assert_eq!(session_with_hours(base(), Some(&shut))["trading"], false);
        assert_eq!(
            session_with_hours(base(), None)["close_src"],
            "the program's calendar"
        );
    }

    #[test]
    fn an_expiration_day_s_contracts_are_let_go_at_its_close() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        let e = |d: &str| market::Expiry {
            date: d.into(),
            days: None,
            kind: None,
            standard: None,
        };
        let list = vec![e("2026-11-30"), e("2026-12-01"), e("2026-12-04")];
        let dates = |now| {
            expirations_ahead(&list, now)
                .iter()
                .map(|x| x.date.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            dates(at("2026-12-01T14:00:00Z")),
            vec!["2026-12-01", "2026-12-04"]
        );
        assert_eq!(dates(at("2026-12-01T21:05:00Z")), vec!["2026-12-04"]);
        let fri = vec![e("2026-11-27"), e("2026-12-04")];
        assert_eq!(expirations_ahead(&fri, at("2026-11-27T18:30:00Z")).len(), 1);
    }

    #[test]
    fn the_phase_follows_new_york() {
        let at = |s: &str| DateTime::parse_from_rfc3339(s).unwrap().with_timezone(&Utc);
        assert_eq!(phase(at("2026-12-01T15:00:00Z")), "regular");
        assert_eq!(phase(at("2026-12-01T13:00:00Z")), "pre");
        assert_eq!(phase(at("2026-12-01T22:00:00Z")), "post");
        assert_eq!(phase(at("2026-12-02T02:00:00Z")), "night");
        assert_eq!(phase(at("2026-12-01T10:00:00Z")), "pre");
        assert_eq!(phase(at("2026-12-05T15:00:00Z")), "closed");
        assert_eq!(phase(at("2026-12-05T02:00:00Z")), "closed");
        assert_eq!(phase(at("2026-12-07T00:59:00Z")), "closed");
        assert_eq!(phase(at("2026-12-07T01:00:00Z")), "night");
    }

    #[test]
    fn volume_stats_uses_daily_fallback_cached_avg_and_by_time_precedence() {
        let mut bars = Vec::new();
        for i in 0..20 {
            bars.push(json!({"time": format!("2026-11-{:02}", i + 1), "volume": 1_000_000.0}));
        }
        bars.push(json!({"time": "2026-11-21", "volume": 3_500_000.0}));
        let daily = json!({"intraday": false, "bars": bars});
        let s = compute_volume_stats(&daily, None, None, None);
        assert_eq!(s["current_vol"], 3_500_000.0);
        assert_eq!(s["avg_vol_20d"], 1_000_000.0);
        assert_eq!(s["rel_vol"], 3.5);
        assert_eq!(s["basis"], "day");

        let intra = json!({
            "intraday": true,
            "bars": [
                {"utc": 1764340200, "volume": 100.0},
                {"utc": 1764600000, "volume": 200_000.0},
                {"utc": 1764600060, "volume": 300_000.0},
            ],
        });
        let s2 = compute_volume_stats(&intra, None, Some(250_000.0), None);
        assert_eq!(s2["current_vol"], 500_000.0);
        assert_eq!(s2["avg_vol_20d"], 250_000.0);
        assert_eq!(s2["rel_vol"], 2.0);
        assert_eq!(s2["basis"], "day");

        let s3 = compute_volume_stats(&intra, Some(600_000.0), Some(250_000.0), Some(4.2));
        assert_eq!(s3["current_vol"], 600_000.0);
        assert_eq!(s3["rel_vol"], 4.2);
        assert_eq!(s3["basis"], "by_time");

        let mut one = daily.clone();
        one["feed"] = json!("iex");
        let s4 = compute_volume_stats(&one, None, None, None);
        assert_eq!(s4["rel_vol"], Value::Null, "one exchange's candles");
        let s5 = compute_volume_stats(&one, Some(8_000_000.0), Some(1_000_000.0), None);
        assert_eq!(s5["rel_vol"], 8.0);
    }
}
