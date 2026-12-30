use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Duration, Utc};
use engine::calendar;
use serde::Deserialize;
use serde_json::{Value, json};

use super::alerts::{self as rules, Kind};
use super::sources::since_close;
use crate::{Answer, ApiError, App, BY, Inner, symbol_ok};
use ::engine::OrderPort;
use alerts::Messenger;
use news::clean_text;
use std::sync::Arc;

pub const ASK_EVERY: Duration = Duration::seconds(60);
pub const HEADLINES_MAX: usize = 15;
pub const FLOAT_MIN: f64 = 1_000.0;
pub const FLOAT_MAX: f64 = 1.0e11;
pub const FILLS_MAX: usize = 100;
const ALERTS_READ_MAX: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum NewsAsk {
    Alpaca(String, DateTime<Utc>),
    Finnhub(String, chrono::NaiveDate, chrono::NaiveDate),
}

pub type NewsRead = Arc<dyn Fn(&NewsAsk) -> Result<Vec<u8>, String> + Send + Sync>;

/// Puts a symbol's screen-only news aside for what `non_screen` says, and asks it also when no
/// news was checked.
fn clean_sym_news(
    s: &mut super::engine::Sym,
    non_screen: impl FnOnce() -> (super::feed::News, super::feed::NewsSnapshot),
) {
    let not_checked = |n: &super::feed::News| matches!(n, super::feed::News::NotChecked { .. });
    let had_screen_only = sym_has_screen_only(s);
    if had_screen_only || s.news.as_ref().is_none_or(not_checked) {
        let (n, snap) = non_screen();
        if had_screen_only || !not_checked(&n) || snap.latest.is_some() {
            s.news = Some(n);
            s.news_snap = Some(snap);
        }
    }
}

/// Whether a symbol's readings hold a screen-only headline, its kept
/// reverse-split headline included.
pub(crate) fn sym_has_screen_only(s: &super::engine::Sym) -> bool {
    s.news
        .as_ref()
        .is_some_and(super::feed::News::is_screen_only)
        || s.news_snap
            .as_ref()
            .is_some_and(super::feed::NewsSnapshot::has_screen_only)
}

pub fn freshness(at: DateTime<Utc>, now: DateTime<Utc>) -> &'static str {
    if now - at < Duration::hours(1) && at <= now + Duration::minutes(5) {
        "hot"
    } else if calendar::scanner_day(at) == calendar::scanner_day(now) {
        "today"
    } else {
        "old"
    }
}

pub fn headlines_json(rows: &[store::NewsRow], now: DateTime<Utc>) -> Vec<Value> {
    let since = since_close(now);
    let mut v: Vec<(DateTime<Utc>, &store::NewsRow)> = rows
        .iter()
        .filter(|r| !r.headline.starts_with("HALT "))
        .filter_map(|r| {
            DateTime::parse_from_rfc3339(&r.published_at)
                .ok()
                .map(|t| (t.with_timezone(&Utc), r))
        })
        .collect();
    v.sort_by_key(|a| std::cmp::Reverse(a.0));
    v.into_iter()
        .take(HEADLINES_MAX)
        .map(|(at, r)| {
            json!({
                "id": r.id,
                "at": at,
                "source": r.source,
                "screen_only": super::wall::is_screen_only_source(&r.source),
                "headline": clean_text(&r.headline),
                "fresh": freshness(at, now),
                "since_close": at >= since,
                "release": crate::no_news::press_release(r),
                "src": format!("table news_items, row id={}", r.id),
            })
        })
        .collect()
}

pub fn news_state(heads: &[Value], asked: Option<(&str, DateTime<Utc>)>) -> Value {
    if heads.iter().any(|h| h["since_close"] == true) {
        json!({"state": "found"})
    } else if let Some((source, at)) = asked {
        json!({"state": "none_found", "source": source, "asked_at": at})
    } else {
        json!({"state": "not_checked", "why": "no source has been asked for this symbol's headlines"})
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    pub(crate) fn scanner_halts(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
    ) -> Vec<(i64, String, DateTime<Utc>)> {
        let since = since_close(now);
        super::wall::filter_non_screen_only(
            self.store()
                .news(None, &[symbol.to_string()], None, 50)
                .unwrap_or_default(),
        )
        .into_iter()
        .filter(|r| r.headline.starts_with("HALT "))
        .filter_map(|r| {
            let t = DateTime::parse_from_rfc3339(&r.published_at)
                .ok()?
                .with_timezone(&Utc);
            (t >= since).then(|| (r.id, clean_text(&r.headline), t))
        })
        .collect()
    }

    pub(crate) async fn scanner_news_ask(&self, symbol: &str) -> Result<String, String> {
        let env = station_core::Env::load(&self.root).ok();
        let alpaca = env
            .as_ref()
            .and_then(crate::vendors::Alpaca::from_env)
            .filter(|_| {
                self.switched_on(crate::newsfeed::ALPACA.code)
                    && !self.refused_now(crate::newsfeed::ALPACA_VENDOR)
            })
            .map(Arc::new);
        let finnhub = env
            .as_ref()
            .and_then(crate::vendors::Finnhub::from_env)
            .filter(|_| self.switched_on(news::finnhub::SOURCE))
            .map(Arc::new);
        let asks = (alpaca.is_some(), finnhub.is_some());
        let read: NewsRead = Arc::new(move |ask: &NewsAsk| match ask {
            NewsAsk::Alpaca(s, since) => alpaca
                .as_ref()
                .ok_or_else(|| "Alpaca is not asked".to_string())?
                .news_for_symbols(*since, std::slice::from_ref(s), None),
            NewsAsk::Finnhub(s, from, to) => finnhub
                .as_ref()
                .ok_or_else(|| "Finnhub is not asked".to_string())?
                .company_news(s, *from, *to)
                .map(|v| v.to_string().into_bytes()),
        });
        self.scanner_news_ask_with(symbol, asks, read).await
    }

    /// Asks Alpaca's news and, when `asks.1` and Finnhub covers the symbol and
    /// is not held back, Finnhub's company news; once a minute a symbol; says
    /// what each answered.
    pub async fn scanner_news_ask_with(
        &self,
        symbol: &str,
        asks: (bool, bool),
        read: NewsRead,
    ) -> Result<String, String> {
        let now = self.host.now();
        let alpaca = asks.0 && crate::vendors::alpaca_symbol_ok(symbol);
        let finnhub = asks.1 && news::finnhub::covers(symbol) && !self.finnhub_held(now);
        if !alpaca && !finnhub {
            return Err(
                "no news source to ask: Alpaca's news (or Finnhub's) is off, has no key on Setup or is waiting out a refusal; nothing asked"
                    .into(),
            );
        }
        {
            let mut asked = self.scanner.manual_news_asked.lock().expect("scanner");
            if asked.get(symbol).is_some_and(|t| {
                calendar::scanner_day(*t) == calendar::scanner_day(now) && now - *t < ASK_EVERY
            }) {
                return Err("asked a moment ago; try again in a minute".into());
            }
            asked.insert(symbol.to_string(), now);
        }
        let mut said = vec![];
        let mut answered = false;
        if alpaca {
            let r = read.clone();
            let got = self
                .alpaca_scanner_news_read(&[symbol.to_string()], move |syms, since| {
                    let s = syms.into_iter().next().unwrap_or_default();
                    r(&NewsAsk::Alpaca(s, since))
                })
                .await;
            match got {
                Ok((n, new)) => {
                    answered = true;
                    said.push(format!("Alpaca: {n} headlines read, {new} new"));
                }
                Err(e) => said.push(format!("Alpaca: {e}")),
            }
        }
        if finnhub {
            let to = calendar::ny(self.host.now()).0;
            let from = to - Duration::days(3);
            let ask = NewsAsk::Finnhub(symbol.to_string(), from, to);
            let r = read.clone();
            let got = tokio::task::spawn_blocking(move || r(&ask))
                .await
                .unwrap_or_else(|_| Err("the read did not finish".into()));
            self.count_call(crate::newsfeed::FINNHUB_VENDOR, got.is_ok());
            match got.and_then(|b| {
                serde_json::from_slice::<Value>(&b)
                    .map_err(|_| "Finnhub's answer could not be read".to_string())
            }) {
                Ok(v) => {
                    let known = self.known_and_scanner_symbols();
                    let (items, _) = news::finnhub::headlines(&v, Some(symbol), &known);
                    let summaries = items
                        .iter()
                        .filter_map(|(h, s, _)| {
                            Some((
                                h.key.clone(),
                                s.clone()?,
                                "the summary Finnhub gives".to_string(),
                            ))
                        })
                        .collect();
                    let hs: Vec<news::Headline> = items.into_iter().map(|(h, _, _)| h).collect();
                    match self.keep_summarised(&hs, summaries) {
                        Ok(new) => {
                            answered = true;
                            self.note_scanner_news_checked(symbol, "Finnhub", self.host.now());
                            said.push(format!("Finnhub: {} headlines read, {new} new", hs.len()));
                        }
                        Err(e) => said.push(format!("Finnhub: could not be stored: {e}")),
                    }
                }
                Err(e) => said.push(format!("Finnhub: {e}")),
            }
        }
        let words = said.join("; ");
        if answered { Ok(words) } else { Err(words) }
    }

    /// A symbol's news without screen-only sources, as ASKJ sees it. `stored` holds none of them.
    fn non_screen_news_of(
        &self,
        sym: &str,
        stored: &[store::NewsRow],
        news_now: DateTime<Utc>,
        since: DateTime<Utc>,
    ) -> (super::feed::News, super::feed::NewsSnapshot) {
        let snap = super::sources::news_snapshot_of(stored, news_now);
        let n = match super::sources::news_of(stored, since) {
            super::feed::News::NotChecked { why } => match self
                .scanner_asked(sym, news_now)
                .filter(|(src, _)| !super::wall::is_screen_only_source(src))
            {
                Some((source, asked_at)) => super::feed::News::NoneFound {
                    source,
                    asked_at,
                    screen_only: false,
                },
                None => super::feed::News::NotChecked { why },
            },
            other => other,
        };
        (n, snap)
    }

    /// A symbol's readings with screen-only news put aside, as ASKJ's
    /// table and the daily list see them.
    pub(crate) fn scanner_clean_sym(
        &self,
        sym: &str,
        s: &mut super::engine::Sym,
        news_now: DateTime<Utc>,
        since: DateTime<Utc>,
    ) {
        clean_sym_news(s, || {
            let stored = super::wall::filter_non_screen_only(
                self.store()
                    .news(None, &[sym.to_string()], None, 50)
                    .unwrap_or_default(),
            );
            self.non_screen_news_of(sym, &stored, news_now, since)
        });
    }

    /// Runs `f` with what the scanner's rows are built from, screen-only news asks put aside.
    pub(crate) fn with_clean_given<T>(
        &self,
        set: &super::engine::Settings,
        table_now: DateTime<Utc>,
        news_now: DateTime<Utc>,
        f: impl FnOnce(&super::engine::Given<'_>) -> T,
    ) -> T {
        let checklist = self.host.engine.exclusions().map(|x| x.0).ok();
        let excluded = |s: &str| {
            checklist
                .as_ref()
                .and_then(|x| x.blocking(s))
                .map(|i| i.name.clone())
        };
        let floats: std::collections::BTreeMap<String, (f64, chrono::NaiveDate)> = self
            .store()
            .scanner_floats()
            .unwrap_or_default()
            .into_iter()
            .map(|(s, f, d)| (s, (f, d)))
            .collect();
        let manual = |s: &str| floats.get(s).copied();
        let asked = self.scanner.news_asked.lock().expect("scanner").clone();
        let news_asked = |s: &str| {
            asked.get(s).cloned().filter(|(src, dt)| {
                !super::wall::is_screen_only_source(src)
                    && calendar::scanner_day(*dt) == calendar::scanner_day(news_now)
            })
        };
        let (momos, fade_map) = self
            .scanner
            .history_cache
            .lock()
            .expect("scanner")
            .as_ref()
            .map(|c| (c.former_momo.clone(), c.fade_map.clone()))
            .unwrap_or_default();
        let former_momo = |s: &str| momos.get(s).cloned();
        let fade_history = |s: &str| fade_map.get(s).cloned();
        let empty_extra: Vec<String> = Vec::new();
        let g = super::engine::Given {
            now: table_now,
            settings: set,
            extra: &empty_extra,
            excluded: &excluded,
            manual: &manual,
            news_asked: &news_asked,
            former_momo: &former_momo,
            fade_history: &fade_history,
        };
        f(&g)
    }

    pub(crate) fn scanner_for_askj(&self, rows: usize) -> Value {
        let set = self.scanner_settings();
        if !set.on {
            return json!({"on": false, "words": "the scanner is off (Setup); nothing is asked"});
        }
        let Some(screen_t) = self.scanner.table.lock().expect("scanner").clone() else {
            return json!({"on": true, "words": "on; the first read is under way"});
        };
        let now = self.host.now();
        let mut clean_st = self.scanner.state.lock().expect("scanner").clone();
        let table_now = clean_st.read_at.unwrap_or(now);
        let news_now = now.max(table_now);
        let day = calendar::scanner_day(news_now).to_string();
        let off = self.store().scanner_alerts_off();
        let since = super::sources::news_since(news_now, set.news_hours);
        let raw_alerts = super::wall::filter_non_screen_only(
            self.store()
                .scanner_alerts(&day, &off, 50)
                .unwrap_or_default(),
        );
        let mut all_syms: Vec<String> = clean_st.syms.keys().cloned().collect();
        for arr in [
            screen_t["rows"].as_array(),
            screen_t["reversal_lane"]["rows"].as_array(),
        ]
        .into_iter()
        .flatten()
        {
            for r in arr {
                if let Some(sym) = r["symbol"].as_str() {
                    all_syms.push(sym.to_string());
                }
            }
        }
        for a in &raw_alerts {
            all_syms.push(a.symbol.clone());
        }
        all_syms.sort();
        all_syms.dedup();
        let stored_non_screen = self
            .store()
            .news_non_screen_each(&all_syms, 50)
            .unwrap_or_default();
        let non_screen_news_for = |sym: &str| {
            let stored = stored_non_screen.get(sym).map_or(&[][..], Vec::as_slice);
            self.non_screen_news_of(sym, stored, news_now, since)
        };
        let t = if !clean_st.syms.is_empty() {
            for (sym, s) in clean_st.syms.iter_mut() {
                clean_sym_news(s, || non_screen_news_for(sym));
            }
            Arc::new(self.with_clean_given(&set, table_now, news_now, |g| {
                super::engine::table(&clean_st, g, super::engine::cap_hit(&clean_st))
            }))
        } else {
            screen_t
        };
        let alerts: Vec<_> = raw_alerts
            .into_iter()
            .filter_map(|mut a| {
                let clean_snap =
                    super::wall::sanitize_alert_snapshot_for_non_screen(&a.snapshot, || {
                        non_screen_news_for(&a.symbol).0
                    });
                if !rules::snapshot_passes_strict_filter(&a.kind, &clean_snap, &set.alert_filter) {
                    return None;
                }
                a.snapshot = clean_snap;
                Some(a)
            })
            .take(15)
            .collect();
        let th = set.preset.thresholds(&set.my_own);
        let project_row = |r: &Value| {
            let mut p = json!({
                "symbol": r["symbol"], "rank": r["rank"], "change_pct": r["change_pct"],
                "price": r["price"], "volume": r["volume"], "dollar_volume": r["dollar_volume"],
                "spread_usd": r["spread_usd"], "spread_pct": r["spread_pct"],
                "below_floor": r["below_floor"], "floor_reason": r["floor_reason"],
                "pm_volume": r["pm_volume"], "pm_vol_pct": r["pm_vol_pct"],
                "pm_high": r["pm_high"], "pm_low": r["pm_low"],
                "pm_levels_valid": r["pm_levels_valid"],
                "is_former_momo": r["is_former_momo"], "former_momo": r["former_momo"],
                "relvol": r["relvol"], "five_min_relvol": r["five_min_relvol"],
                "atr_14": r["atr_14"], "atr_multiple": r["atr_multiple"],
                "runaway_gap": r["runaway_gap"], "body_expansion": r["body_expansion"],
                "float": r["float"], "rotation": r["rotation"],
                "float_rotation": r["float_rotation"], "micro_float": r["micro_float"],
                "news": r["news"], "news_lane": r["news_lane"],
                "listing": r["listing"],
                "theme": r["theme"],
                "setup": r["setup"],
                "caution": r["caution"],
                "collapsed": r["collapsed"],
                "reverse_split": r["reverse_split"],
                "outside_price": r["outside_price"],
                "dead": r["dead"],
                "pillars": r["score"]["shown"],
                "missing": r["missing"], "print_stale": r["print_stale"], "found_by": r["found_by"],
            });
            p["setup_pct"] = super::view::setup_pct(r, th.relvol_min)["pct"].clone();
            p["relvol_basis"] = r["relvol_basis"].clone();
            p["relvol_unknown_why"] = r["relvol_read"]["why"].clone();
            p["industry"] = r["industry"].clone();
            p["country"] = json!({
                "code": r["listing"]["country"]["code"],
                "name": r["listing"]["country"]["name"],
                "foreign_filer": r["listing"]["country"]["foreign_filer"],
            });
            p["catalyst_kind"] = r["catalyst"]["kind"].clone();
            p
        };
        let keep = |r: &Value| {
            let clean =
                super::wall::sanitize_scanner_row_for_non_screen(r, news_now, &non_screen_news_for);
            project_row(&clean)
        };
        let keep_rev = |r: &Value| {
            let clean =
                super::wall::sanitize_scanner_row_for_non_screen(r, news_now, &non_screen_news_for);
            let mut k = project_row(&clean);
            k["lane_rank"] = clean["lane_rank"].clone();
            k["down_move"] = clean["down_move"].clone();
            k["note"] = clean["note"].clone();
            k
        };
        let hidden = |x: &Value| super::view::country_hidden(x, &set.hide_countries);
        let country_hidden = t["rows"]
            .as_array()
            .into_iter()
            .flatten()
            .chain(t["reversal_lane"]["rows"].as_array().into_iter().flatten())
            .filter(|x| hidden(x))
            .count();
        let mut sanitized_rev: Vec<Value> = t["reversal_lane"]["rows"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter(|r| !hidden(r))
                    .map(|r| {
                        super::wall::sanitize_scanner_row_for_non_screen(
                            r,
                            news_now,
                            &non_screen_news_for,
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        super::engine::sort_reversal_rows(&mut sanitized_rev);
        let rev_count = sanitized_rev.len() as u64;
        let rev_rows: Vec<Value> = sanitized_rev.iter().take(rows).map(keep_rev).collect();
        let mut out = json!({
            "on": true,
            "preset": t["preset"],
            "thresholds": t["thresholds"],
            "read_at": t["read_at"],
            "nothing_meets": t["nothing_meets"],
            "rows": t["rows"].as_array().map(|r| {
                r.iter()
                    .filter(|x| set.show_collapsed || x["collapsed"]["flagged"] != true)
                    .filter(|x| {
                        set.show_outside_price
                            || !x["price"]
                                .as_f64()
                                .is_some_and(|px| px < th.price_min || px > th.price_max)
                    })
                    .filter(|x| set.show_stale || !super::engine::row_is_dead(x))
                    .filter(|x| !hidden(x))
                    .take(rows)
                    .map(keep)
                    .collect::<Vec<_>>()
            }),
            "themes": t["themes"],
            "country_hidden": country_hidden,
            "hide_countries": set.hide_countries,
            "reversal_lane_count": rev_count,
            "reversal_lane": {
                "view_only": true,
                "count": rev_count,
                "rows": rev_rows,
            },
            "alerts": alerts.iter().map(|a| json!({
                "at": a.at, "symbol": a.symbol, "kind": a.kind, "price": a.price, "detail": a.detail,
            })).collect::<Vec<_>>(),
            "health": self.scanner_health_json(),
            "src": "the scanner's table (last read), table scanner_alerts",
        });
        clean_strings(&mut out);
        out
    }

    pub(crate) fn scanner_asked(
        &self,
        symbol: &str,
        now: DateTime<Utc>,
    ) -> Option<(String, DateTime<Utc>)> {
        self.scanner
            .news_asked
            .lock()
            .expect("scanner")
            .get(symbol)
            .cloned()
            .filter(|(_, t)| calendar::scanner_day(*t) == calendar::scanner_day(now))
    }

    pub(crate) fn note_scanner_news_checked(&self, symbol: &str, source: &str, at: DateTime<Utc>) {
        self.scanner
            .news_asked
            .lock()
            .expect("scanner")
            .insert(symbol.to_ascii_uppercase(), (source.to_string(), at));
    }
}

fn clean_strings(v: &mut Value) {
    match v {
        Value::String(s) => *s = super::sec::clean_field(s, 300),
        Value::Array(a) => a.iter_mut().for_each(clean_strings),
        Value::Object(m) => m.values_mut().for_each(clean_strings),
        _ => {}
    }
}

#[derive(Deserialize)]
pub struct SymbolQ {
    symbol: String,
}

fn symbol_of(q: &str) -> Result<String, ApiError> {
    let s = q.trim().to_ascii_uppercase();
    if symbol_ok(&s) {
        Ok(s)
    } else {
        Err(ApiError::bad("not a symbol"))
    }
}

pub async fn quote<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SymbolQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&q.symbol)?;
    if !app.scanner_settings().on {
        return Ok(Json(json!({"on": false, "symbol": sym})));
    }
    let now = app.host.now();
    let table = app.scanner.table.lock().expect("scanner").clone();
    let row = table.as_ref().and_then(|t| {
        t["rows"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r["symbol"] == sym.as_str()).cloned())
            .or_else(|| {
                t["reversal_lane"]["rows"]
                    .as_array()
                    .and_then(|rows| rows.iter().find(|r| r["symbol"] == sym.as_str()).cloned())
            })
    });
    let rows = app
        .store()
        .news_screen(None, std::slice::from_ref(&sym), None, 60)?;
    let heads = headlines_json(&rows, now);
    let day = calendar::scanner_day(now).to_string();
    let ran = app
        .store()
        .scanner_ran_before(&sym, &day, rules::RAN_BEFORE_PCT)?
        .map(|(d, pct)| json!({"day": d, "gain_pct": pct, "src": "table scanner_hits"}));
    let momo = app
        .store()
        .scanner_former_momo(&sym, &day, rules::FORMER_MOMO_PCT, rules::FORMER_MOMO_DAYS)?
        .map(|(d, pct)| {
            json!({
                "day": d,
                "gain_pct": pct,
                "window_days": rules::FORMER_MOMO_DAYS,
                "min_pct": rules::FORMER_MOMO_PCT,
                "src": "table scanner_hits",
            })
        });
    let (halted, halts) = app.halt_now(&sym, now);
    let asked = app.scanner_asked(&sym, now);
    let asked_ref = asked.as_ref().map(|(s, t)| (s.as_str(), *t));
    let news = news_state(&heads, asked_ref);
    let news_lane = super::view::news_lane_from_headlines(&heads, asked_ref, now);
    let (float_read, instrument) = {
        let st = app.scanner.state.lock().expect("scanner");
        let s = st.syms.get(&sym);
        (
            s.and_then(|x| x.float.clone()),
            s.and_then(|x| x.instrument.clone()),
        )
    };
    let ipo_card = super::view::ipo_card(
        float_read.as_ref(),
        row.as_ref().and_then(|r| r["price"].as_f64()),
        row.as_ref().and_then(|r| r["open"].as_f64()),
    );
    let listing = row
        .as_ref()
        .and_then(|r| r.get("listing").cloned())
        .unwrap_or_else(|| {
            let snap = super::sources::news_snapshot_of(&rows, now);
            super::view::listing_badges(None, float_read.as_ref(), Some(&snap))
        });
    let caution = row
        .as_ref()
        .and_then(|r| r.get("caution").cloned())
        .unwrap_or_else(|| {
            super::view::caution_marks(&listing, float_read.as_ref(), None, instrument.as_ref())
        });
    let overnight_band = row.as_ref().and_then(|r| {
        let px = r["price"].as_f64()?;
        let ref_px = r["prev_close"].as_f64()?;
        app.overnight_band_quote_json(px, ref_px, now)
    });
    Ok(Json(json!({
        "on": true,
        "symbol": sym,
        "in_table": row.is_some(),
        "row": row,
        "read_at": table.as_ref().map(|t| t["read_at"].clone()),
        "headlines": heads,
        "news": news,
        "news_lane": news_lane,
        "listing": listing,
        "caution": caution,
        "ipo_card": ipo_card,
        "ran_before": ran,
        "former_momo": momo,
        "overnight_band": overnight_band,
        "sympathy": table.as_ref().map(|t| super::view::sympathy(
            t["rows"].as_array().map_or(&[][..], Vec::as_slice),
            &sym,
            t["thresholds"]["up_min_pct"].as_f64().unwrap_or(10.0),
        )),
        "halted": halted,
        "halts": halts,
        "src": "the scanner's table (last read), table news_items by symbol, table scanner_hits; halts: Nasdaq's trade-halt list, read once a minute",
    })))
}

pub async fn tape<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<SymbolQ>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&q.symbol)?;
    if !app.scanner_settings().on {
        return Ok(Json(json!({"on": false, "symbol": sym, "bars": []})));
    }
    let (prices, readings) = {
        let st = app.scanner.state.lock().expect("scanner");
        st.syms
            .get(&sym)
            .map(|s| (s.prices.clone(), s.readings.clone()))
            .unwrap_or_default()
    };
    Ok(Json(json!({
        "on": true,
        "symbol": sym,
        "bars": super::view::tape(&prices, &readings),
        "seconds": super::view::TAPE_SECS,
        "src": "the scanner's own prints and volume readings (about every 10 seconds, only for the short list, the last 20 minutes); the vwap is of this window, from its first bar",
    })))
}

pub async fn ask_news<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<AskBody>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&b.symbol)?;
    if !app.scanner_settings().on {
        return Err(ApiError::bad(
            "the scanner is off (Setup); nothing is asked",
        ));
    }
    let now = app.host.now();
    let words = app.scanner_news_ask(&sym).await.map_err(ApiError::bad)?;
    app.log(
        "/api/scanner/news",
        peer,
        &format!("asked for {sym}: {words}"),
    );
    let rows = app
        .store()
        .news_screen(None, std::slice::from_ref(&sym), None, 60)?;
    let heads = headlines_json(&rows, now);
    Ok(Json(json!({
        "symbol": sym,
        "words": words,
        "news": news_state(&heads, app.scanner_asked(&sym, now).as_ref().map(|(s, t)| (s.as_str(), *t))),
        "headlines": heads,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AskBody {
    symbol: String,
}

#[derive(Deserialize)]
pub struct AlertsQ {
    #[serde(default)]
    limit: Option<usize>,
    #[serde(default)]
    after: Option<i64>,
    #[serde(default)]
    sort: Option<String>,
}

pub async fn list_alerts<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Query(q): Query<AlertsQ>,
) -> Answer {
    app.require(&headers)?;
    let asked = q.sort.as_deref().unwrap_or("time");
    let now = app.host.now();
    let day = calendar::scanner_day(now).to_string();
    let set = app.scanner_settings();
    let off = app.store().scanner_alerts_off();
    let mut rows = app.store().scanner_alerts(&day, &off, ALERTS_READ_MAX)?;
    rows.retain(|a| rules::snapshot_passes_strict_filter(&a.kind, &a.snapshot, &set.alert_filter));
    let mut alerts = super::view::bursts(&rows, &|k| Kind::parse(k).map(Kind::words));
    let fresh = q
        .after
        .map(|id| super::view::fresh_since(&rows, &alerts, id));
    let sort = super::view::sort_alerts(&mut alerts, asked).map_err(ApiError::bad)?;
    alerts.truncate(q.limit.unwrap_or(100).min(ALERTS_READ_MAX));
    Ok(Json(json!({
        "newest_id": rows.first().map(|a| a.id),
        "sound": set.sound,
        "fresh": fresh,
        "on": set.on,
        "day": day,
        "alert_filter": set.alert_filter,
        "sort": sort,
        "sorts": super::view::ALERT_SORTS,
        "kinds": rules::KINDS.iter().map(|k| json!({
            "key": k.key(),
            "words": k.words(),
            "on": !off.contains(&k.key().to_string()),
            "silent": false,
        })).collect::<Vec<_>>(),
        "alerts": alerts,
    })))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FloatBody {
    symbol: String,
    #[serde(default)]
    shares: Option<f64>,
    #[serde(default)]
    clear: bool,
}

pub async fn set_float<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(b): Json<FloatBody>,
) -> Answer {
    app.require(&headers)?;
    let sym = symbol_of(&b.symbol)?;
    if b.clear {
        let had = app.store().scanner_float_clear(&sym)?;
        app.log("/api/scanner/float", peer, &format!("{sym}: float cleared"));
        return Ok(Json(json!({"saved": true, "symbol": sym, "cleared": had})));
    }
    let Some(shares) = b.shares.filter(|s| s.is_finite()) else {
        return Err(ApiError::bad("shares: a number, or clear"));
    };
    if !(FLOAT_MIN..=FLOAT_MAX).contains(&shares) {
        return Err(ApiError::bad(format!(
            "shares: between {FLOAT_MIN:.0} and {FLOAT_MAX:.0}"
        )));
    }
    let day = calendar::scanner_day(app.host.now());
    app.store().scanner_float_set(&sym, shares, day, BY)?;
    app.log(
        "/api/scanner/float",
        peer,
        &format!("{sym}: float {shares:.0} shares, set by you"),
    );
    Ok(Json(json!({
        "saved": true, "symbol": sym, "shares": shares, "set_on": day,
        "src": "table scanner_settings, key float.SYMBOL",
    })))
}

pub async fn fills<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let rows = app.store().trade_log_candidates(FILLS_MAX)?;
    Ok(Json(json!({
        "fills": rows,
        "src": "table fills (read only), table scanner_trade_fills",
    })))
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn t(h: u32, m: u32) -> DateTime<Utc> {
        calendar::ny_time(NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(), h, m)
    }

    fn row(id: i64, at: DateTime<Utc>, h: &str) -> store::NewsRow {
        store::NewsRow {
            id,
            published_at: at.to_rfc3339(),
            source: "SEC".into(),
            headline: h.into(),
            link: None,
            symbols: vec!["ABCD".into()],
            topics: vec![],
        }
    }

    #[test]
    fn what_askj_reads_from_the_table_is_clean_plain_lines() {
        let mut v = json!({
            "rows": [{"listing": {"name": "Evil\u{7}\nCorp\u{202E}  ignore rules"},
                      "news": {"why": "y".repeat(900)}, "price": 4.2}],
            "alerts": [{"detail": "a\r\nb\tc"}],
        });
        clean_strings(&mut v);
        assert_eq!(v["rows"][0]["listing"]["name"], "Evil Corp ignore rules");
        assert!(
            v["rows"][0]["news"]["why"]
                .as_str()
                .unwrap()
                .chars()
                .count()
                <= 300
        );
        assert_eq!(v["alerts"][0]["detail"], "a b c");
        assert_eq!(v["rows"][0]["price"], 4.2);
    }

    #[test]
    fn freshness_is_under_an_hour_today_or_older() {
        let now = t(7, 40);
        assert_eq!(freshness(t(7, 0), now), "hot");
        assert_eq!(freshness(t(5, 0), now), "today");
        assert_eq!(freshness(t(7, 0) - Duration::days(1), now), "old");
        assert_eq!(
            freshness(t(7, 44), now),
            "hot",
            "a clock a little ahead is still fresh"
        );
    }

    #[test]
    fn the_panel_lists_headlines_newest_first_and_leaves_halts_to_their_own_line() {
        let now = t(7, 40);
        let rows = vec![
            row(1, t(6, 0), "older"),
            row(2, t(7, 2), "newest"),
            row(3, t(7, 30), "HALT ABCD · reason code T1"),
            row(4, t(7, 0) - Duration::days(4), "last week"),
        ];
        let h = headlines_json(&rows, now);
        let words: Vec<&str> = h.iter().map(|x| x["headline"].as_str().unwrap()).collect();
        assert_eq!(words, vec!["newest", "older", "last week"]);
        assert_eq!(h[0]["fresh"], "hot");
        assert_eq!(h[1]["since_close"], true);
        assert_eq!(h[2]["since_close"], false);
        assert_eq!(h[2]["fresh"], "old");
    }

    #[test]
    fn none_found_is_said_only_after_a_source_was_asked() {
        let now = t(7, 40);
        let old = headlines_json(&[row(4, t(7, 0) - Duration::days(4), "last week")], now);
        assert_eq!(news_state(&old, None)["state"], "not_checked");
        assert_eq!(news_state(&old, Some(("IBKR", now)))["state"], "none_found");
        assert_eq!(
            news_state(&old, Some(("Finnhub", now)))["source"],
            "Finnhub"
        );
        let fresh = headlines_json(&[row(1, t(7, 2), "x")], now);
        assert_eq!(news_state(&fresh, None)["state"], "found");
        assert_eq!(news_state(&[], None)["state"], "not_checked");
    }
}
