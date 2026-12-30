//! The Bots page: each bot in words, and the user's own moves of them.

use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, Path, State};
use axum::http::{HeaderMap, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};
use std::net::SocketAddr;
use store::bots::BotDraft;
use strategies::typed::Shares;

use super::*;
use crate::bot_rule::{Card, Made, ONLY_WATCHES, Question};
use crate::{Answer, ApiError, Said};

/// How long an ended bot stays on the page.
const SHOWN_DAYS: i64 = 30;
/// How much of it AskJ reads.
const TOLD_BOTS: usize = 20;
const TOLD_SIGNALS: usize = 5;
const NEED: [&str; 4] = ["money", "risk", "day_loss", "at_once"];
const CHANGED: &str = "This bot has changed since. Look at it again.";
const NO_RULE: &str = "That is not a rule for a bot. Say what to watch and what to do, like: watch ABCD, if it trades over $5.00 buy with a stop at $4.80.";

/// What is the same for every bot at one reading of the page.
struct Now {
    at: DateTime<Utc>,
    numbers: Option<Numbers>,
    books: Books,
    /// The day's result as the loop holds it against the day's loss.
    sure: i128,
    hit: bool,
    paused: bool,
    seen: HashMap<String, Seen>,
    says: HashMap<i64, String>,
}

/// A bot's rule as it runs, or as a Start now would run it.
struct Running {
    rule: Rule,
    filled: Vec<String>,
    date: NaiveDate,
    day: Day,
}

fn running(b: &Bot, now: DateTime<Utc>) -> Option<Running> {
    let (rule, filled) = (rule_of(b)?, filled_of(b));
    let date: NaiveDate = b.day.parse().ok()?;
    if b.state != "draft" {
        let day = day_on(date);
        return Some(Running {
            rule,
            filled,
            date,
            day,
        });
    }
    let (to, day) = day_for(now)?;
    let (rule, filled) = rule.at_start(&filled, to == date, &day, now.timestamp_millis());
    Some(Running {
        rule,
        filled,
        date: to,
        day,
    })
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> crate::Inner<P, M> {
    fn bots_now(&self) -> anyhow::Result<Now> {
        let at = self.host.now();
        let st = self.store();
        let (day_now, from) = (day_text(at), day_from(at));
        let today = Today {
            day: &day_now,
            from: &from,
        };
        let trades = st.bot_trades_since(&from)?;
        let (mut seen, says, day) = {
            let p = self.bots.page();
            (p.seen.clone(), p.says.clone(), p.day)
        };
        if day != calendar::limit_day(at) {
            seen.values_mut().for_each(|s| s.prev_close = None);
        }
        Ok(Now {
            at,
            numbers: st.bot_numbers()?.as_ref().and_then(numbers_of),
            books: books(&trades, today, &seen, bid),
            sure: books(&trades, today, &seen, |s| s.twice).result,
            hit: st.bot_day_hit(&day_now)?.is_some(),
            paused: self.root.join("PAUSE").exists(),
            seen,
            says,
        })
    }

    fn bot_json(&self, b: &Bot, n: &Now) -> anyhow::Result<Value> {
        let st = self.store();
        let trades = st.bot_trades(b.id)?;
        let last = (st.bot_signals(b.id)?.into_iter()).find(|s| s.did.is_some());
        let questions: Vec<Question> = serde_json::from_str(&b.asked).unwrap_or_default();
        let r = running(b, n.at);
        let seen = (r.as_ref().and_then(|r| n.seen.get(&r.rule.watch.stock))).cloned();
        let seen = seen.unwrap_or_default();
        // Not known while an open trade has no price.
        let all: Option<i128> = trades.iter().map(|t| made(t, bid(&seen))).sum();
        let result = all.filter(|_| !trades.is_empty());
        let mut v = json!({
            "id": b.id, "name": b.name, "said": b.said, "state": b.state, "mode": b.mode,
            "message_id": b.message_id, "version": b.version, "day": b.day,
            "rule": null, "filled_in": [], "lines": [], "notes": [ONLY_WATCHES],
            "questions": questions, "runs": "", "now_words": now_words(b, &trades, &seen, n),
            "result": result.map(dec_text), "need": [], "trades": trades.len(),
            "last": last.map(|s| json!({"at": s.at, "words": s.words})),
        });
        let Some(r) = r else { return Ok(v) };
        let shares = shares_now(&r.rule, &trades, &seen, n);
        let card = Card {
            filled: &r.filled,
            day: &r.day,
            numbers: n.numbers.as_ref(),
            shares,
            // A started bot says the price in its own words.
            now: seen
                .price
                .filter(|_| b.state == "draft")
                .map(|p| seen_words(p, n.at)),
        };
        let mut notes = bot_rule::notes(&r.rule, &card);
        if b.state == "draft" {
            let kept: Vec<String> = serde_json::from_str(&b.left_out).unwrap_or_default();
            notes.extend(bot_rule::left_out_note(&kept, &r.rule, r.date));
        }
        if matches!(b.state.as_str(), "draft" | "on" | "paused") && trades.is_empty() {
            notes.extend(notes_now(b, &r.rule, &seen, shares, n));
        }
        notes.push(ONLY_WATCHES.into());
        let need = r.rule.buys() && n.numbers.is_none();
        v["day"] = json!(r.date.to_string());
        v["rule"] = r.rule.json();
        v["filled_in"] = json!(r.filled);
        v["lines"] = json!(bot_rule::lines(&r.rule, &card));
        v["notes"] = json!(notes);
        v["runs"] = json!(runs_words(b, &r, n.at));
        v["need"] = json!(if need { NEED.to_vec() } else { vec![] });
        Ok(v)
    }

    /// The bots in words, for AskJ to read.
    pub(crate) fn bots_told(&self) -> anyhow::Result<Value> {
        let n = self.bots_now()?;
        let since = store::stamp(n.at - chrono::Duration::days(SHOWN_DAYS));
        let mut out = vec![];
        for b in self.store().bots(&since)?.iter().take(TOLD_BOTS) {
            let v = self.bot_json(b, &n)?;
            let rule: Vec<String> = (v["lines"].as_array().into_iter().flatten())
                .map(|l| {
                    let parts = l["parts"].as_array().into_iter().flatten();
                    let t: String = parts.filter_map(|p| p["t"].as_str()).collect();
                    format!("{}: {t}", l["label"].as_str().unwrap_or(""))
                })
                .collect();
            let mut signals = self.signals_json(b.id, &n)?;
            signals.truncate(TOLD_SIGNALS);
            out.push(json!({
                "name": v["name"], "said": v["said"], "rule": rule, "notes": v["notes"],
                "state": v["state"], "runs": v["runs"], "now": v["now_words"],
                "result": v["result"], "signals": signals,
            }));
        }
        Ok(json!({"bots": out, "src": "the Bots page: rules that watch, and pretend trades"}))
    }

    /// What set a bot off, the newest first, each with the pretend trade it led to.
    fn signals_json(&self, id: i64, n: &Now) -> anyhow::Result<Vec<Value>> {
        let trades = self.store().bot_trades(id)?;
        let signals = self.store().bot_signals(id)?;
        Ok((signals.iter().filter(|s| s.did.is_some()))
            .map(|s| {
                let bid = n.seen.get(&s.symbol).and_then(|s| s.bid);
                let trade = trades.iter().find(|t| t.signal_id == s.id);
                // A buy has the time it was made at, not the one its rule went off at.
                json!({
                    "at": trade.map_or(&s.at, |t| &t.in_at), "symbol": s.symbol, "did": s.did, "words": s.words,
                    "trade": trade.map(|t| trade_json(t, bid, n.at)),
                })
            })
            .collect())
    }

    fn one_bot(&self, id: i64) -> Result<Value, ApiError> {
        Ok(self.bot_json(&self.bot_row(id)?, &self.bots_now()?)?)
    }

    fn bot_row(&self, id: i64) -> Result<Bot, ApiError> {
        (self.store().bot(id)?).ok_or_else(|| ApiError::new(StatusCode::NOT_FOUND, "no such bot"))
    }

    /// One look at a stock for its card, while a session is on. The loop looks at those that run.
    async fn glance(&self, stock: &str) {
        let one = [stock.to_string()];
        let got = tokio::time::timeout(EVERY, self.stock_looks(&one)).await;
        if let Some(l) = got.ok().and_then(|mut g| g.remove(stock)) {
            let now = self.host.now();
            self.bots.page().keep(now, stock, &seen_of(&l, now));
        }
    }
}

fn runs_words(b: &Bot, r: &Running, now: DateTime<Utc>) -> String {
    let today = calendar::ny(now).0;
    let day = if today == r.date {
        "today".to_string()
    } else {
        r.date.format("%a %b %-d").to_string()
    };
    if b.state == "ended" {
        // One ended before its day never ran.
        return if r.date > today {
            String::new()
        } else {
            format!("Ran {day}")
        };
    }
    let end = r.rule.ends_at().unwrap_or(r.day.last());
    format!("Runs {day}, until {}", typed::clock_words(end))
}

/// The shares it bought, or would buy now, and the most it pays for one. Not known for a clock
/// time, or while yesterday's close is not known.
fn shares_now(r: &Rule, trades: &[BotTrade], seen: &Seen, n: &Now) -> Option<(Shares, i128)> {
    if !r.buys() {
        return None;
    }
    let own: i128 = (trades.iter().filter(|t| t.out_price.is_none()))
        .map(|t| amount(t, &t.in_price))
        .sum();
    let in_use = n.books.in_use - own;
    let (mut s, limit) = bot_rule::rule_shares(r, n.numbers.as_ref(), seen.prev_close, in_use)?;
    if let Some(t) = trades.last() {
        let (each, had) = (s.risk / i128::from(s.n.max(1)), i128::from(t.shares));
        (s.n, s.cost, s.risk) = (t.shares, limit * had, each * had);
    }
    Some((s, limit))
}

fn notes_now(
    b: &Bot,
    r: &Rule,
    seen: &Seen,
    shares: Option<(Shares, i128)>,
    n: &Now,
) -> Vec<String> {
    let mut out = vec![];
    let line = r.line(seen.prev_close);
    if line.is_none() && !matches!(r.watch.when, When::Clock(_)) {
        out.push(format!("{NO_CLOSE}."));
    }
    if let Some((line, (p, at))) = line.zip(seen.price).filter(|_| b.state == "draft") {
        let (past, side) = if line.over {
            (p > line.level, "over")
        } else {
            (p < line.level, "under")
        };
        if past {
            let level = price_words(line.level);
            let already = if recent(at, n.at) {
                format!("is already {side} {level}")
            } else {
                format!("was already {side} {level} at {}", when(at))
            };
            let next = "It waits for the next time it crosses.";
            out.push(format!("The price {already}. {next}"));
        }
    }
    if !r.buys() {
        return out;
    }
    if n.paused {
        out.push("PAUSE is on, so it buys nothing.".into());
    }
    let Some(numbers) = &n.numbers else {
        return out;
    };
    if let Some((s, limit)) = &shares {
        let why = if s.n == 0 {
            Some(format!(
                "Your numbers leave no whole share at {}",
                price_words(*limit)
            ))
        } else if s.cost > numbers.money {
            let (needs, money) = (money_words(s.cost), money_words(numbers.money));
            Some(format!("It needs {needs}, more than your {money} for bots"))
        } else {
            None
        };
        out.extend(why.map(|w| format!("{w}, so it would buy nothing.")));
    }
    let left = (numbers.day_loss + n.sure).max(0);
    if n.hit {
        let loss = money_words(numbers.day_loss);
        out.push(format!(
            "The day's loss of {loss} is reached: no new buy today."
        ));
    } else if let Some((s, _)) = shares.filter(|(s, _)| s.risk > left) {
        out.push(format!(
            "{} left today, this trade risks {}.",
            money_words(left),
            money_words(s.risk)
        ));
    }
    out
}

fn now_words(b: &Bot, trades: &[BotTrade], seen: &Seen, n: &Now) -> String {
    let price = seen.price.map(|p| seen_words(p, n.at));
    if let Some(t) = trades.iter().find(|t| t.out_price.is_none()) {
        let bought = format!(
            "Would have bought {} at {}",
            t.shares,
            dec(&t.in_price).map_or(String::new(), price_words)
        );
        let now = match made(t, bid(seen)).zip(seen.bid) {
            Some((r, p)) => format!(", {}, {}", seen_words(p, n.at), result_words(r)),
            None => ", no price now".into(),
        };
        let more = match b.state.as_str() {
            _ if t.wish_at.is_some() => ". It goes out at the next price",
            "paused" => ". Paused, and this trade is still followed",
            "ended" => ". Over, and this trade is still followed",
            _ => "",
        };
        return format!("{bought}{now}{more}");
    }
    match b.state.as_str() {
        "asking" => "Waits for your answer".into(),
        "draft" => "Not started".into(),
        "paused" => "Paused".into(),
        "ended" => b.end_words.clone(),
        _ if b.day != day_text(n.at) || session_phase(n.at) == Phase::Closed => {
            "On, waits for the market to open".into()
        }
        _ => match n.says.get(&b.id).filter(|s| !s.is_empty()) {
            Some(s) => match price {
                Some(p) if !s.contains('$') && !s.starts_with(UNCLEAR) => {
                    format!("{s}. {}", p.replacen("now", "Now", 1))
                }
                _ => s.clone(),
            },
            None => price.map_or("Waiting, no price yet".into(), |p| format!("Waiting, {p}")),
        },
    }
}

fn trade_json(t: &BotTrade, bid: Option<Known>, now: DateTime<Utc>) -> Value {
    let result = made(t, bid.map(|(p, _)| p));
    let mut words = match (&t.out_price, &t.out_at) {
        (Some(p), Some(at)) => {
            let at = DateTime::parse_from_rfc3339(at).map(|t| when(t.with_timezone(&Utc)));
            format!(
                "Out at {} at {}: {}.",
                dec(p).map_or(p.clone(), price_words),
                at.unwrap_or_default(),
                t.out_why.as_deref().unwrap_or("")
            )
        }
        _ => match bid {
            Some(b) => format!("Open, {}.", seen_words(b, now)),
            None => "Open, no price now.".into(),
        },
    };
    if t.kept_at.is_some() {
        words.push_str(" Its rule is over, its stop is kept.");
    }
    if !t.words.is_empty() {
        words = format!("{words} {}", t.words);
    }
    json!({
        "shares": t.shares, "in_price": t.in_price, "in_at": t.in_at, "out_price": t.out_price,
        "out_at": t.out_at, "stop": t.stop, "target": t.target,
        "state": if t.out_price.is_some() { "over" } else { "open" },
        "result": result.map(dec_text), "words": words,
    })
}

/// The Bots page.
pub async fn bots_list<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    app.require(&headers)?;
    let st = app.store();
    let n = app.bots_now()?;
    let since = store::stamp(n.at - chrono::Duration::days(SHOWN_DAYS));
    let bots = (st.bots(&since)?.iter())
        .map(|b| app.bot_json(b, &n))
        .collect::<anyhow::Result<Vec<_>>>()?;
    let kept = st.bot_numbers()?;
    let of = |f: fn(&BotNumbers) -> &String| kept.as_ref().map(f);
    let (looked, due) = {
        let p = app.bots.page();
        (p.looked, p.due)
    };
    let long = |t: DateTime<Utc>| (n.at - t).num_seconds() > QUIET_FOR;
    let problem = due
        .filter(|d| long(*d) && looked.is_none_or(long))
        .map(|d| {
            let since = when(looked.unwrap_or(d));
            format!("Nothing has looked at a price since {since}. The bots are not watching.")
        });
    let suggested = json!({
        "risk": st.ticket_guards()?.and_then(|g| g.default_risk_dollars),
        "day_loss": st.ticket_guard_risk()?.and_then(|g| g.daily_loss_dollars).filter(|d| !d.ends_with('%')),
    });
    Ok(Json(json!({
        "now": store::stamp(n.at), "last_look": looked.map(store::stamp), "problem": problem,
        "numbers": {
            "money": of(|k| &k.money), "risk": of(|k| &k.risk), "day_loss": of(|k| &k.day_loss),
            "at_once": kept.as_ref().map(|k| k.at_once), "set": n.numbers.is_some(),
            "suggested": suggested,
        },
        "today": {
            "in_use": dec_text(n.books.in_use), "planned_risk": dec_text(n.books.planned),
            "result": dec_text(n.books.result), "limit_hit": n.hit,
        },
        "bots": bots,
    })))
}

/// One bot, with all that set it off, the newest first.
pub async fn bot_one<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    Path(id): Path<i64>,
) -> Answer {
    app.require(&headers)?;
    let n = app.bots_now()?;
    let b = app.bot_row(id)?;
    let signals = app.signals_json(id, &n)?;
    Ok(Json(
        json!({"bot": app.bot_json(&b, &n)?, "signals": signals}),
    ))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WordsBody {
    text: String,
    #[serde(default)]
    bot_id: Option<i64>,
}

fn body<T>(b: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    b.map(|Json(b)| b).map_err(|e| ApiError::bad(e.body_text()))
}

/// The user's own words, typed on the Bots page.
pub async fn bot_words<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<WordsBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let asking = match b.bot_id {
        None => None,
        Some(id) => {
            let bot = app.bot_row(id)?;
            if bot.state != "asking" {
                return Err(ApiError::new(StatusCode::CONFLICT, CHANGED));
            }
            Some(bot)
        }
    };
    let m = made_of(&app, &b.text, asking.as_ref(), None).await?;
    app.log("/api/bots/words", peer, m.kind);
    let bot = m.bot.map(|id| app.one_bot(id)).transpose()?;
    let words = if m.kind == "none" { NO_RULE } else { &m.words };
    Ok(Json(json!({"kind": m.kind, "bot": bot, "words": words})))
}

/// Typed words as a bot, and one look at its stock for the card.
pub(crate) async fn made_of<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    text: &str,
    asking: Option<&Bot>,
    message_id: Option<i64>,
) -> Result<Made, ApiError> {
    let m = bot_rule::typed_words(app, text, asking, message_id).await?;
    if let Some(r) = m.bot.and_then(|id| rule_of(&app.bot_row(id).ok()?)) {
        app.glance(&r.watch.stock).await;
    }
    Ok(m)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuleBody {
    version: i64,
    rule: Value,
}

/// A draft's rule, changed by hand.
pub async fn bot_rule_set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    b: Result<Json<RuleBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let bot = app.bot_row(id)?;
    if bot.state != "draft" {
        let words = "Only a rule not started yet can be changed. Copy it as a new rule.";
        return Err(ApiError::new(StatusCode::CONFLICT, words));
    }
    let new: Rule = serde_json::from_value(b.rule)
        .map_err(|e| ApiError::bad(format!("That is not a rule: {e}")))?;
    let now = app.host.now();
    let changed = || ApiError::new(StatusCode::CONFLICT, CHANGED);
    let old = running(&bot, now).ok_or_else(changed)?;
    let at = now.timestamp_millis();
    let (rule, filled) = new.from_hand(&old.rule, &old.filled, &old.day, at);
    rule.check(&old.day, at).map_err(ApiError::bad)?;
    if !redraft(&app, &bot, b.version, &rule, &filled, old.date)? {
        return Err(changed());
    }
    app.log("/api/bots/rule", peer, &format!("bot {id}"));
    if rule.watch.stock != old.rule.watch.stock {
        app.glance(&rule.watch.stock).await;
    }
    Ok(Json(json!({"bot": app.one_bot(id)?})))
}

fn redraft<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    b: &Bot,
    version: i64,
    rule: &Rule,
    filled: &[String],
    date: NaiveDate,
) -> anyhow::Result<bool> {
    let (json, filled) = (rule.json().to_string(), json!(filled).to_string());
    let d = BotDraft {
        name: &bot_rule::name_of(rule),
        said: &b.said,
        day: &date.to_string(),
        message_id: None,
        rule: Some((&json, &filled)),
        asked: "[]",
        left_out: &b.left_out,
    };
    let at = store::stamp(app.host.now());
    app.store().bot_redraft(b.id, version, &d, &at)
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum To {
    On,
    Paused,
    Ended,
    Copy,
    Gone,
}

#[derive(Clone, Copy, Default, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum OpenTrade {
    /// It runs on to its stop or its other end.
    #[default]
    Run,
    /// It goes out at the next price.
    Now,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveBody {
    to: To,
    version: i64,
    /// With "ended": what becomes of a trade that is open.
    #[serde(default)]
    trade: OpenTrade,
}

/// The user's move of one bot.
pub async fn bot_move<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Path(id): Path<i64>,
    b: Result<Json<MoveBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let m = body(b)?;
    let bot = app.bot_row(id)?;
    let st = app.store();
    let at = store::stamp(app.host.now());
    let state = bot.state.as_str();
    let no = |w: &str| Err(ApiError::new(StatusCode::CONFLICT, w));
    let to = match m.to {
        To::On => "on",
        To::Paused => "paused",
        To::Ended => "ended",
        To::Copy | To::Gone => "",
    };
    if state == to && m.trade == OpenTrade::Run {
        return Ok(Json(json!({"bot": app.one_bot(id)?})));
    }
    if m.version != bot.version {
        return no(CHANGED);
    }
    let mut show = Some(id);
    let done = match (m.to, state) {
        (To::On, "draft") => start_draft(&app, &bot).await?,
        (To::On, "paused") => {
            if let Some(r) = rule_of(&bot) {
                has_numbers(&app, &r)?;
            }
            st.bot_pause(id, m.version, false)?
        }
        (To::On, "asking") => return no("It waits for your answer first."),
        (To::On, _) => return no("It is over. Copy it as a new rule to run it again."),
        (To::Paused, "on") => st.bot_pause(id, m.version, true)?,
        (To::Paused, _) => return no("It is not on."),
        (To::Ended, "on" | "paused" | "ended") => {
            let sell = m.trade == OpenTrade::Now;
            st.bot_end(id, "Ended by you", sell, &at)? || state == "ended"
        }
        (To::Ended, _) => return no("It has not started. Throw it away instead."),
        (To::Copy, _) => {
            show = Some(copy_of(&app, &bot)?);
            true
        }
        (To::Gone, _) => {
            show = None;
            if !st.bot_gone(id)? {
                return no("It has started, so it stays in the list. End it instead.");
            }
            true
        }
    };
    // The other of two taps may have done it.
    if !done && app.bot_row(id)?.state != to {
        return no(CHANGED);
    }
    app.log("/api/bots/move", peer, &format!("bot {id}"));
    let bot = show.map(|id| app.one_bot(id)).transpose()?;
    Ok(Json(json!({"bot": bot})))
}

/// A buy needs the user's four numbers; the page opens them on this answer.
fn has_numbers<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    r: &Rule,
) -> Result<(), ApiError> {
    if !r.buys() || (app.store().bot_numbers()?.as_ref().and_then(numbers_of)).is_some() {
        return Ok(());
    }
    let need = NEED.iter().map(|s| s.to_string()).collect();
    let words = "Set your four numbers first.".to_string();
    Err(ApiError(StatusCode::CONFLICT, words, Said::Need(need)))
}

/// Starts a draft on the day going on or the next one. An end the program filled in for another
/// day is worked out again, as the card showed it.
async fn start_draft<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    b: &Bot,
) -> Result<bool, ApiError> {
    let now = app.host.now();
    let no = |w: String| ApiError::new(StatusCode::CONFLICT, w);
    let r = running(b, now).ok_or_else(|| no("Its rule cannot be read.".into()))?;
    has_numbers(app, &r.rule)?;
    r.rule.check(&r.day, now.timestamp_millis()).map_err(no)?;
    let mut version = b.version;
    if Some(&r.rule) != rule_of(b).as_ref() || r.date.to_string() != b.day {
        if !redraft(app, b, version, &r.rule, &r.filled, r.date)? {
            return Ok(false);
        }
        version += 1;
    }
    let on = app.store().bot_start(b.id, version, &store::stamp(now))?;
    if on {
        app.glance(&r.rule.watch.stock).await;
    }
    Ok(on)
}

fn copy_of<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    b: &Bot,
) -> Result<i64, ApiError> {
    let now = app.host.now();
    let words = "There is no rule to copy yet.";
    let none = || ApiError::new(StatusCode::CONFLICT, words);
    let (rule, (date, day)) = rule_of(b).zip(day_for(now)).ok_or_else(none)?;
    let (rule, filled) = rule.at_start(&filled_of(b), false, &day, now.timestamp_millis());
    let (json, filled) = (rule.json().to_string(), json!(filled).to_string());
    Ok(app.store().bot_add(
        &BotDraft {
            name: &b.name,
            said: &b.said,
            day: &date.to_string(),
            message_id: None,
            rule: Some((&json, &filled)),
            asked: "[]",
            left_out: &b.left_out,
        },
        &store::stamp(now),
    )?)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NumbersBody {
    money: String,
    risk: String,
    day_loss: String,
    at_once: i64,
}

/// The user's four numbers for all bots together.
pub async fn bot_numbers_set<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<NumbersBody>, JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let b = body(b)?;
    let dollars = |name: &str, t: &str| {
        let v = dec(t.trim().trim_start_matches('$'));
        let v = v.ok_or_else(|| ApiError::bad(format!("{name}: dollars over zero, like 2000")))?;
        let t = dec_text(v);
        Ok::<_, ApiError>(t.strip_suffix(".00").unwrap_or(&t).to_string())
    };
    let n = BotNumbers {
        money: dollars("Money", &b.money)?,
        risk: dollars("Risk per trade", &b.risk)?,
        day_loss: dollars("Loss per day", &b.day_loss)?,
        at_once: b.at_once,
    };
    if n.at_once < 1 {
        return Err(ApiError::bad("Trades at once: 1 or more"));
    }
    let now = app.host.now();
    let st = app.store();
    let was = st.bot_numbers()?;
    st.set_bot_numbers(&n, &store::stamp(now))?;
    // A higher loss for the day is the user's way past a limit already reached.
    let higher = was.is_some_and(|w| dec(&w.day_loss) < dec(&n.day_loss));
    if higher {
        st.clear_bot_day_hit(&day_text(now))?;
    }
    app.log("/api/bots/numbers", peer, "saved");
    Ok(Json(json!({
        "numbers": {
            "money": n.money, "risk": n.risk, "day_loss": n.day_loss, "at_once": n.at_once,
            "set": true,
        }
    })))
}
