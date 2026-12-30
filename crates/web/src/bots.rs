//! The bots typed in words. A look every three seconds while one is on; what a rule sets off is a
//! pretend buy, written down at the ask seen and followed to its end. No order goes from here.

use std::collections::{BTreeSet, HashMap};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use alerts::Messenger;
use chrono::{DateTime, NaiveDate, Utc};
use engine::OrderPort;
use engine::calendar::{self, Phase, session_phase};
use store::bots::{Bot, BotBought, BotBuy, BotNumbers, BotSignal, BotTrade};
use strategies::typed::{
    self, Again, Day, End, Ends, Eye, Held, Hour, Line, Look, Low, Numbers, Out, Rule, View, When,
    Why, dec, dec_text, money_words, price_words, result_words,
};

use super::App;
use super::bot_rule::{self, day_for, day_on, minutes_of, numbers_of};
use super::stock_look::StockLook;

mod page;
pub use page::*;

const EVERY: Duration = Duration::from_secs(3);
/// Without a look for this long while one is due, the page says so.
const QUIET_FOR: i64 = 60;
/// A price older than this is told with its time.
const NOW_FOR: i64 = 15;
/// When the last look was, written each minute a pretend trade is open.
const LOOKED: &str = "bots_looked";
const NO_CLOSE: &str = "Yesterday's close is not known, so it cannot watch a percent yet";
const UNCLEAR: &str = "No clear price";
const MISSED: &str = "Missed, the program restarted.";

/// What the page shows of the loop: its last look, and what each bot waits for.
#[derive(Default)]
pub struct Bots(Mutex<Page>);

#[derive(Default)]
struct Page {
    looked: Option<DateTime<Utc>>,
    /// Since when a look is due.
    due: Option<DateTime<Utc>>,
    /// The trading day `seen` is of.
    day: Option<NaiveDate>,
    seen: HashMap<String, Seen>,
    says: HashMap<i64, String>,
}

/// A price and when it was seen.
type Known = (i128, DateTime<Utc>);

/// The last prices seen of a stock.
#[derive(Debug, Clone, Default)]
struct Seen {
    /// One that can be trusted alone.
    price: Option<Known>,
    bid: Option<Known>,
    /// What a stop goes by.
    low: Option<Low>,
    /// What the day's loss goes by: the better of the last two that are not one trade.
    twice: Option<i128>,
    prev_close: Option<i128>,
}

impl Page {
    /// Keeps the newest of each price. Yesterday's close is another one on the next day.
    fn keep(&mut self, now: DateTime<Utc>, stock: &str, l: &Seen) {
        let day = calendar::limit_day(now);
        if self.day != day {
            self.day = day;
            self.seen.values_mut().for_each(|s| s.prev_close = None);
        }
        let k = self.seen.entry(stock.to_string()).or_default();
        k.price = l.price.or(k.price);
        k.bid = l.bid.or(k.bid);
        if let Some(new) = l.low.filter(|n| k.low.is_none_or(|o| !n.same(&o))) {
            k.twice = k.low.map(|o| o.price.max(new.price));
            k.low = Some(new);
        }
        k.prev_close = l.prev_close.or(k.prev_close);
    }
}

impl Bots {
    fn page(&self) -> MutexGuard<'_, Page> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn when(t: DateTime<Utc>) -> String {
    typed::clock_words(minutes_of(calendar::ny(t).1))
}

fn recent(at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    (now - at).num_seconds() <= NOW_FOR
}

/// "now $4.91", or an older one with its time.
fn seen_words((p, at): Known, now: DateTime<Utc>) -> String {
    let p = price_words(p);
    let day = calendar::ny(at).0;
    if recent(at, now) {
        format!("now {p}")
    } else if day == calendar::ny(now).0 {
        format!("{p} at {}", when(at))
    } else {
        format!("{p} on {}", day.format("%a %b %-d"))
    }
}

fn seen_of(l: &StockLook, now: DateTime<Utc>) -> Seen {
    let all = look_of(l, now.timestamp_millis());
    let sure = |p: Option<i128>| p.filter(|_| all.sure);
    Seen {
        price: sure(all.last.or(all.bid).or(all.ask)).map(|p| (p, now)),
        bid: all.bid.map(|p| (p, now)),
        low: all.low().filter(|_| all.sure),
        twice: None,
        prev_close: l.prev_close.as_deref().and_then(dec),
    }
}

fn look_of(l: &StockLook, at: i64) -> Look {
    let d = |t: &Option<String>| t.as_deref().and_then(dec);
    Look {
        at,
        ask: d(&l.ask),
        bid: d(&l.bid),
        last: d(&l.last),
        last_ms: l.last_ms,
        src: l.src,
        sure: l.sure && l.at_ms > 0,
        wide: l.wide,
        offer: d(&l.offer),
        halted: l.halted.is_some(),
        halts_read: l.halts_unread.is_none(),
    }
}

fn rule_of(b: &Bot) -> Option<Rule> {
    serde_json::from_str(b.rule.as_deref()?).ok()
}

fn filled_of(b: &Bot) -> Vec<String> {
    let t = b.filled_in.as_deref().unwrap_or("[]");
    serde_json::from_str(t).unwrap_or_default()
}

fn amount(t: &BotTrade, p: &str) -> i128 {
    dec(p).unwrap_or(0) * i128::from(t.shares)
}

/// What a trade has made at `bid`, or made when it is over; none without a price.
fn made(t: &BotTrade, bid: Option<i128>) -> Option<i128> {
    let out = t.out_price.as_deref().and_then(dec).or(bid)?;
    Some(out * i128::from(t.shares) - amount(t, &t.in_price))
}

/// The pretend trades as they stand: the money in them, what they plan to lose at most, and the
/// day's result.
struct Books {
    open: i64,
    in_use: i128,
    planned: i128,
    result: i128,
    /// A stock held whose price is not known now, so neither is the result.
    unknown: Option<String>,
}

fn bid(s: &Seen) -> Option<i128> {
    s.bid.map(|(p, _)| p)
}

/// `at`: the price each open trade is worth.
fn books(
    trades: &[BotTrade],
    today: Today,
    seen: &HashMap<String, Seen>,
    at: fn(&Seen) -> Option<i128>,
) -> Books {
    let mut b = Books {
        open: 0,
        in_use: 0,
        planned: 0,
        result: 0,
        unknown: None,
    };
    for t in trades {
        let s = seen.get(&t.symbol).cloned().unwrap_or_default();
        if t.out_price.is_none() {
            let cost = amount(t, &t.in_price);
            let stop = t.stop.as_deref().map_or(0, |p| amount(t, p));
            b.open += 1;
            b.in_use += cost;
            b.planned += (cost - stop).max(0);
        }
        let from = counts_from(t, today, &s, s.prev_close);
        let all = made(t, at(&s)).zip(from.map(|p| (p - in_price(t)) * i128::from(t.shares)));
        match all {
            Some((all, before)) => b.result += all - before,
            None => b.unknown = b.unknown.or_else(|| Some(t.symbol.clone())),
        }
    }
    b
}

fn in_price(t: &BotTrade) -> i128 {
    dec(&t.in_price).unwrap_or(0)
}

/// A trading day and when it began: the evening before, at the turn of the bots' day.
#[derive(Clone, Copy)]
struct Today<'a> {
    day: &'a str,
    from: &'a str,
}

/// The price a trade counts from today: its buy, or for one kept overnight the last bid of the day
/// before. Where nobody saw that, yesterday's close.
fn counts_from(t: &BotTrade, today: Today, was: &Seen, close: Option<i128>) -> Option<i128> {
    if t.day == today.day {
        return dec(&t.day_from);
    }
    let next = |d: NaiveDate| calendar::next_trading_day(d).map(|d| d.to_string());
    let yesterdays = t.day.parse().ok().and_then(next).as_deref() == Some(today.day);
    let seen = was.bid.filter(|(_, at)| {
        let at = store::stamp(*at);
        at >= t.in_at && at.as_str() < today.from
    });
    seen.map(|(p, _)| p)
        .or(t.last_bid.as_deref().and_then(dec))
        .filter(|_| yesterdays)
        .or(close)
}

fn day_from(now: DateTime<Utc>) -> String {
    calendar::limit_day_start(now).map_or_else(String::new, store::stamp)
}

fn day_text(now: DateTime<Utc>) -> String {
    calendar::limit_day(now).map_or_else(String::new, |d| d.to_string())
}

/// A signal that waits for a clear price.
struct Waiting {
    signal: i64,
    line: Option<Line>,
    /// When the rule went off, or the clock time it names.
    since: i64,
}

struct Watched {
    eye: Eye,
    ends: Ends,
    waiting: Option<Waiting>,
    /// Yesterday's close as first read, so that one rule has one line all day.
    prev_close: Option<i128>,
}

/// What the loop knows between its looks. All of it can be lost: a crossing is then seen from its
/// beginning again.
#[derive(Default)]
pub struct Watcher {
    begun: Option<DateTime<Utc>>,
    bots: HashMap<i64, Watched>,
    held: HashMap<i64, Held>,
    marked: Option<DateTime<Utc>>,
}

pub fn start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(app: &App<P, M>) {
    let app = app.clone();
    tokio::spawn(async move {
        let mut w = Watcher::default();
        let mut told = String::new();
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            // Each look is a task of its own: a panic ends that look and nothing else.
            let a = app.clone();
            let one = tokio::spawn(async move {
                let r = look(&a, &mut w).await;
                (w, r)
            });
            let trouble = match one.await {
                Ok((back, r)) => {
                    w = back;
                    r.err().map(|e| format!("{e:#}"))
                }
                Err(e) => {
                    w = Watcher::default();
                    Some(e.to_string())
                }
            };
            if let Some(t) = trouble.filter(|t| *t != told) {
                eprintln!("bots: a look failed: {t}");
                told = t;
            }
        }
    });
}

/// One look: the trades first, then the rules.
pub async fn look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    w: &mut Watcher,
) -> anyhow::Result<()> {
    let st = app.store();
    let now = app.host.now();
    if w.begun.is_none() {
        st.bot_signals_missed(MISSED)?;
    }
    let begun = *w.begun.get_or_insert(now);
    let bots = st.bots_watched()?;
    // The stocks of AskJ's list are priced in the same read.
    let listed = crate::inplay::turn(app);
    crate::picks::turn(app);
    if bots.is_empty() && listed.is_empty() {
        app.bots.page().due = None;
        return Ok(());
    }
    let due = |b: &Bot, now| b.state == "on" && b.day == day_text(now);
    let trades = st.bot_trades_since(&day_from(now))?;
    let is_open = |t: &&BotTrade| t.out_price.is_none();
    let mut syms: BTreeSet<String> =
        (trades.iter().filter(is_open).map(|t| t.symbol.clone())).collect();
    for b in bots.iter().filter(|b| due(b, now)) {
        syms.extend(rule_of(b).map(|r| r.watch.stock));
    }
    if session_phase(now) == Phase::Closed {
        syms.clear();
    }
    if syms.is_empty() {
        app.bots.page().due = None;
        time_up(app, &bots, now)?;
        if listed.is_empty() {
            return Ok(());
        }
    } else {
        app.bots.page().due.get_or_insert(now);
    }
    let all: BTreeSet<String> = syms.iter().chain(&listed).cloned().collect();
    let mut looks = app.stock_looks(&Vec::from_iter(all)).await;
    crate::inplay::saw(app, &listed, &looks);
    // The bots go by the prices of their own stocks only.
    looks.retain(|s, _| syms.contains(s));
    // All of a look is of the day the read ended in.
    let now = app.host.now();
    let at = now.timestamp_millis();
    let (day, from) = (day_text(now), day_from(now));
    let today = Today {
        day: &day,
        from: &from,
    };
    if !looks.values().any(|l| l.answered) {
        return Ok(());
    }
    let seen: HashMap<String, Seen> = (looks.iter())
        .map(|(s, l)| (s.clone(), seen_of(l, now)))
        .collect();
    let trades = st.bot_trades_since(&from)?;
    let open: Vec<&BotTrade> = trades.iter().filter(is_open).collect();
    let (looked, was) = {
        let mut p = app.bots.page();
        let was = p.seen.clone();
        for (s, l) in &seen {
            p.keep(now, s, l);
        }
        (p.looked.replace(now), was)
    };
    if looked.is_none_or(|t| (now - t).num_seconds() > 2 * QUIET_FOR) {
        not_watched(app, &open, looked, now)?;
    }
    for t in open.iter().filter(|t| t.day != day) {
        let close = seen.get(&t.symbol).and_then(|s| s.prev_close);
        let before = was.get(&t.symbol).cloned().unwrap_or_default();
        if let Some(p) = counts_from(t, today, &before, close) {
            st.bot_trade_day(t.id, &day, &dec_text(p))?;
        }
    }
    if !open.is_empty() && w.marked.is_none_or(|t| (now - t).num_seconds() >= 60) {
        st.set_mark(LOOKED, Some(&store::stamp(now)))?;
        for t in &open {
            if let Some(p) = seen.get(&t.symbol).and_then(bid) {
                st.bot_trade_bid(t.id, &dec_text(p))?;
            }
        }
        w.marked = Some(now);
    }
    in_a_halt(app, &trades, &looks)?;
    let none = StockLook::default();
    let look_at = |s: &str| look_of(looks.get(s).unwrap_or(&none), at);
    // Read once more: a tap on Pause or End during the read counts.
    let bots = st.bots_watched()?;
    for t in &open {
        if let Some(b) = bots.iter().find(|b| b.id == t.bot_id) {
            follow(app, w, b, t, &look_at(&t.symbol), now)?;
        }
    }
    let numbers = st.bot_numbers()?.as_ref().and_then(numbers_of);
    let trades = st.bot_trades_since(&from)?;
    if let Some(n) = &numbers {
        let known = app.bots.page().seen.clone();
        let lost = books(&trades, today, &known, |s| s.twice).result <= -n.day_loss;
        if lost && st.bot_day_hit(&day)?.is_none() {
            st.set_bot_day_hit(&day, &store::stamp(now))?;
        }
    }
    // One whose trade has just ended it is over.
    let bots = st.bots_watched()?;
    let on: Vec<&Bot> = bots.iter().filter(|b| due(b, now)).collect();
    w.bots.retain(|id, _| on.iter().any(|b| b.id == *id));
    for b in on {
        // One started during the read waits for the next look.
        let Some(rule) = rule_of(b).filter(|r| looks.contains_key(&r.watch.stock)) else {
            continue;
        };
        let why = match b.started_at.as_deref() {
            Some(t) if t < store::stamp(begun).as_str() => Again::Restart,
            _ => Again::Start,
        };
        let l = look_at(&rule.watch.stock);
        let one = Turn {
            app,
            b,
            rule: &rule,
            l: &l,
            look: looks.get(&rule.watch.stock).unwrap_or(&none),
            now,
            numbers: numbers.as_ref(),
            seen: &seen,
            today,
        };
        let watched = w.bots.entry(b.id).or_insert_with(|| Watched {
            eye: Eye::new(why),
            ends: Ends::default(),
            waiting: None,
            prev_close: None,
        });
        let says = one.take(watched)?;
        app.bots.page().says.insert(b.id, says);
    }
    time_up(app, &st.bots_watched()?, now)
}

/// After a start, and when no source answered for a while: the open trades say from when to when
/// nobody watched them. `looked`: the last look of this run.
fn not_watched<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    open: &[&BotTrade],
    looked: Option<DateTime<Utc>>,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    let step = chrono::Duration::minutes(5);
    let last = match looked {
        Some(t) => store::stamp(t),
        None => app.store().mark(LOOKED)?.unwrap_or_default(),
    };
    for o in open {
        let last = DateTime::parse_from_rfc3339(last.as_str().max(&o.in_at))?.with_timezone(&Utc);
        let mut t = last + chrono::Duration::seconds(2 * QUIET_FOR);
        while t < now && session_phase(t) == Phase::Closed {
            t += step;
        }
        if t >= now {
            continue;
        }
        let gap = format!("Not watched from {} to {}.", when(last), when(now));
        add_words(app, o.id, &gap)?;
    }
    Ok(())
}

/// Adds a line to what a trade says of itself, once.
fn add_words<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    id: i64,
    line: &str,
) -> anyhow::Result<()> {
    let st = app.store();
    let Some(t) = st.bot_trade(id)?.filter(|t| !t.words.contains(line)) else {
        return Ok(());
    };
    st.bot_trade_words(id, format!("{} {line}", t.words).trim())
}

/// Says of a buy or a sale that it was inside a halt: the list tells of one only after it began.
fn in_a_halt<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    trades: &[BotTrade],
    looks: &HashMap<String, StockLook>,
) -> anyhow::Result<()> {
    for t in trades {
        let since = looks.get(&t.symbol).and_then(|l| l.halted_ms);
        let Some(since) = since.and_then(DateTime::from_timestamp_millis) else {
            continue;
        };
        let from = store::stamp(since);
        for (at, what) in [(Some(&t.in_at), "buy"), (t.out_at.as_ref(), "sale")] {
            if at.is_some_and(|at| *at >= from) {
                let words = format!(
                    "The {what} was inside a halt that began at {}: no real order fills then.",
                    when(since)
                );
                add_words(app, t.id, &words)?;
            }
        }
    }
    Ok(())
}

fn follow<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    w: &mut Watcher,
    b: &Bot,
    t: &BotTrade,
    l: &Look,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    let st = app.store();
    let (Some(rule), Some(d)) = (rule_of(b), b.day.parse().ok()) else {
        return Ok(());
    };
    let (Some(in_price), Some(high)) = (dec(&t.in_price), dec(&t.high)) else {
        return Ok(());
    };
    let held = (w.held.entry(t.id)).or_insert_with(|| Held::new(in_price, t.shares, high));
    let before = held.high;
    let out = held.follow(
        &rule,
        t.kept_at.is_some(),
        t.wish_at.is_some(),
        &day_on(d),
        l,
    );
    if held.high != before {
        let stop = held.stop_at(&rule).map(dec_text);
        st.bot_trade_high(t.id, &dec_text(held.high), stop.as_deref())?;
    }
    let at = store::stamp(now);
    match out {
        None => {}
        Some(Out::Keep(_)) => st.bot_trade_kept(t.id, &at)?,
        Some(Out::NoBid(stop)) => {
            let words = format!(
                "It reached its stop of {} at {} with no price to go out at.",
                price_words(stop),
                when(now)
            );
            add_words(app, t.id, &words)?;
        }
        Some(Out::Sell { price, why }) => {
            // What ends the rule ends the bot with its trade, also one that may buy again.
            let ends = matches!(why, Why::End(_));
            let why = match why {
                Why::User => "ended by you".to_string(),
                Why::Stop(p) => format!("stop {}", price_words(p)),
                Why::End(e) => bot_rule::end_words(&e),
            };
            st.bot_trade_over(t.id, &dec_text(price), &why, &at)?;
            w.held.remove(&t.id);
            let trades = st.bot_trades(b.id)?;
            let full = trades.len() as i64 >= rule.act.times.unwrap_or(1);
            if b.state == "ended" {
                let words = format!("{}, {why}", result_line(&trades, &[]));
                st.bot_end_words(b.id, &words)?;
            } else if ends || full {
                end_bot(app, b, Some(why), now)?;
            }
        }
    }
    Ok(())
}

/// One line for a bot that is over.
fn result_line(trades: &[BotTrade], signals: &[BotSignal]) -> String {
    if trades.is_empty() {
        let did = |d: &str| signals.iter().any(|s| s.did.as_deref() == Some(d));
        return if did("told") {
            "Told you".into()
        } else if did("no_buy") {
            "Went off, bought nothing".into()
        } else if did("missed") {
            "Missed".into()
        } else {
            "Did not fire".into()
        };
    }
    let total: i128 = trades.iter().filter_map(|t| made(t, None)).sum();
    if trades.iter().any(|t| t.out_price.is_none()) {
        return "Over. Its trade goes on to its end".into();
    }
    if total < 0 {
        return format!("Would have lost {}", money_words(-total));
    }
    format!("Would have made {}", result_words(total))
}

fn end_bot<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    b: &Bot,
    why: Option<String>,
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    let st = app.store();
    let line = result_line(&st.bot_trades(b.id)?, &st.bot_signals(b.id)?);
    let words = why.map_or(line.clone(), |w| format!("{line}, {w}"));
    st.bot_end(b.id, &words, false, &store::stamp(now))?;
    Ok(())
}

/// When a rule's time is up.
fn over_at(b: &Bot, rule: &Rule) -> Option<i64> {
    let day = day_on(b.day.parse().ok()?);
    Some(day.ms(rule.ends_at().unwrap_or(day.last())))
}

/// Ends the bots whose time is up. One with an open trade waits for the price it goes out at.
fn time_up<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    bots: &[Bot],
    now: DateTime<Utc>,
) -> anyhow::Result<()> {
    for b in bots.iter().filter(|b| b.state != "ended") {
        let Some(end) = rule_of(b).and_then(|r| over_at(b, &r)) else {
            continue;
        };
        if now.timestamp_millis() < end {
            continue;
        }
        let trades = app.store().bot_trades(b.id)?;
        let waits = |t: &BotTrade| t.out_price.is_none() && t.kept_at.is_none();
        if !trades.iter().any(waits) {
            end_bot(app, b, None, now)?;
        }
    }
    Ok(())
}

/// One bot at one look.
struct Turn<'a, P: OrderPort, M: Messenger + Clone> {
    app: &'a App<P, M>,
    b: &'a Bot,
    rule: &'a Rule,
    l: &'a Look,
    look: &'a StockLook,
    now: DateTime<Utc>,
    numbers: Option<&'a Numbers>,
    seen: &'a HashMap<String, Seen>,
    today: Today<'a>,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Turn<'_, P, M> {
    /// Looks at the rule once and gives the bot's line for the page.
    fn take(&self, w: &mut Watched) -> anyhow::Result<String> {
        let st = self.app.store();
        let trades = st.bot_trades(self.b.id)?;
        if trades.iter().any(|t| t.out_price.is_none()) {
            // One trade at a time: the rule looks for its next crossing after this one.
            w.eye = Eye::new(Again::Fired);
            return Ok(String::new());
        }
        if self.rule.buys() && trades.len() as i64 >= self.rule.act.times.unwrap_or(1) {
            end_bot(self.app, self.b, None, self.now)?;
            return Ok(String::new());
        }
        w.prev_close = w
            .prev_close
            .or(self.look.prev_close.as_deref().and_then(dec));
        if let Some(e) = w.ends.ended(self.rule, self.l) {
            let why = bot_rule::end_words(e);
            end_bot(self.app, self.b, Some(why), self.now)?;
            return Ok(String::new());
        }
        let line = self.rule.line(w.prev_close);
        if w.waiting.is_none() {
            let Some((key, words)) = self.goes_off(w, line.as_ref())? else {
                return Ok(self.waits_for(w, line));
            };
            let tell = !self.rule.buys();
            let text = self.telling(&words);
            let s = BotSignal {
                id: 0,
                bot_id: self.b.id,
                version: self.b.version,
                at: store::stamp(self.now),
                symbol: self.rule.watch.stock.clone(),
                price: self.l.last.or(self.l.bid).map(dec_text),
                did: tell.then(|| "told".to_string()),
                words: if tell { text.clone() } else { words },
            };
            let Some(signal) = st.bot_signal_add(&s, &key)? else {
                return Ok(self.waits_for(w, line));
            };
            if tell {
                end_bot(self.app, self.b, None, self.now)?;
                let a = self.app.clone();
                // Not waited for: a slow message holds up no look.
                drop(tokio::task::spawn_blocking(move || a.host.notify(&text)));
                return Ok(String::new());
            }
            let time = match &self.rule.watch.when {
                When::Clock(t) => typed::minutes(t).zip(self.b.day.parse().ok()),
                _ => None,
            };
            let since = time.map_or(self.l.at, |(min, d)| day_on(d).ms(min));
            w.waiting = Some(Waiting {
                signal,
                line,
                since,
            });
        }
        let Some(x) = &w.waiting else {
            return Ok(String::new());
        };
        let no_buy = |why: String| {
            st.bot_signal_over(x.signal, "no_buy", &format!("No buy: {why}."))
                .map(|_| String::new())
        };
        let says = match self.buys(x)? {
            Buys::Wait(why) => return Ok(format!("Went off, waits: {why}")),
            Buys::Done => String::new(),
            Buys::No(why) => no_buy(why)?,
        };
        w.waiting = None;
        Ok(says)
    }

    /// Whether the rule goes off now: the key of that signal and its words.
    fn goes_off(
        &self,
        w: &mut Watched,
        line: Option<&Line>,
    ) -> anyhow::Result<Option<(String, String)>> {
        let s = &self.rule.watch.stock;
        if let When::Clock(t) = &self.rule.watch.when {
            let (Some(min), Some(d)) = (typed::minutes(t), self.b.day.parse().ok()) else {
                return Ok(None);
            };
            let key = format!("clock:{}", self.b.day);
            let at = typed::clock_words(min);
            return Ok(match typed::hour(&day_on(d), min, self.l.at) {
                Hour::Before => None,
                Hour::Now => Some((key, format!("{s}: it is {at}"))),
                Hour::Gone => {
                    let gone = BotSignal {
                        id: 0,
                        bot_id: self.b.id,
                        version: self.b.version,
                        at: store::stamp(self.now),
                        symbol: s.clone(),
                        price: None,
                        did: Some("missed".into()),
                        words: format!("Missed: nothing was looking at {at}."),
                    };
                    let st = self.app.store();
                    st.bot_signal_add(&gone, &key)?;
                    end_bot(self.app, self.b, None, self.now)?;
                    None
                }
            });
        }
        let Some(line) = line else { return Ok(None) };
        let Some(near) = w.eye.crossed(line, self.l) else {
            return Ok(None);
        };
        let level = dec_text(line.level);
        let key = format!("price:{}:{level}:{near}", self.b.version);
        let words = match &self.rule.watch.when {
            When::UpPercent(p) => format!("{s} is up {p}% on the day"),
            When::DownPercent(p) => format!("{s} is down {p}% on the day"),
            _ if line.over => format!("{s} is over {}", price_words(line.level)),
            _ => format!("{s} is under {}", price_words(line.level)),
        };
        Ok(Some((key, words)))
    }

    fn telling(&self, words: &str) -> String {
        let at = self.l.last.or(self.l.bid);
        let at = at.map_or(String::new(), |p| format!(", now {}", price_words(p)));
        format!("Your bot: {words}{at}.")
    }

    /// What it waits for, in one line.
    fn waits_for(&self, w: &Watched, line: Option<Line>) -> String {
        if line.is_none() && !matches!(self.rule.watch.when, When::Clock(_)) {
            return NO_CLOSE.into();
        }
        if self.l.halted {
            return format!("{} is halted", self.rule.watch.stock);
        }
        if !self.l.sure {
            return format!("{UNCLEAR} of {} now", self.rule.watch.stock);
        }
        let Some((line, why)) = line.zip(w.eye.waits()) else {
            return String::new();
        };
        let next = "it waits for the next time it crosses";
        match why {
            Again::Start | Again::Fired => {
                let side = if line.over { "over" } else { "under" };
                let level = price_words(line.level);
                format!("The price is already {side} {level}: {next}")
            }
            Again::Restart => format!("The program restarted: {next}"),
            Again::Gap => format!("Nothing was seen for a while: {next}"),
            Again::Halt => format!("It was halted: {next}"),
        }
    }

    /// The check before a pretend buy, and the buy.
    fn buys(&self, x: &Waiting) -> anyhow::Result<Buys> {
        let st = self.app.store();
        let no = |why: String| Ok(Buys::No(why));
        if self.app.root.join("PAUSE").exists() {
            return no("PAUSE is on".into());
        }
        if over_at(self.b, self.rule).is_some_and(|t| self.l.at >= t) {
            return no("its time was up before a clear price".into());
        }
        let Some(n) = self.numbers else {
            return no("your numbers are not set".into());
        };
        if st.bot_day_hit(self.today.day)?.is_some() {
            return no(format!(
                "the day's loss of {} is reached",
                money_words(n.day_loss)
            ));
        }
        let trades = st.bot_trades_since(self.today.from)?;
        let b = books(&trades, self.today, self.seen, bid);
        if b.open >= n.at_once {
            return no(format!("{} trades are open already", b.open));
        }
        let (ask, limit) = match typed::view(self.rule, x.line.as_ref(), self.l) {
            View::Wait(why) => return Ok(Buys::Wait(why.into())),
            View::Over(why) => return no(why),
            View::Buy { ask, limit } => (ask, limit),
        };
        if let Some(s) = b.unknown {
            let why = format!("there is no price of {s}, so the day's result is not known");
            return Ok(Buys::Wait(why));
        }
        let s = typed::shares(self.rule, n, limit, b.in_use);
        let (needs, left) = (s.cost.max(limit), (n.money - b.in_use).max(0));
        if needs > left {
            let (needs, left) = (money_words(needs), money_words(left));
            return no(format!("it needs {needs} and {left} is not in use"));
        }
        if s.n == 0 {
            let at = price_words(limit);
            return no(format!("your numbers leave no whole share at {at}"));
        }
        let held = Held::new(ask, s.n, ask);
        let stop = held.stop_at(self.rule).map(dec_text);
        let target = self.rule.until.iter().find_map(|e| match e {
            End::Over(p) => Some(p.as_str()),
            _ => None,
        });
        let words = format!(
            "Would have bought {} at {}{}",
            s.n,
            price_words(ask),
            self.oddly(x, ask)
        );
        let buy = BotBuy {
            signal_id: x.signal,
            shares: s.n,
            limit_price: &dec_text(limit),
            stop: stop.as_deref(),
            target,
            in_price: &dec_text(ask),
            at: &store::stamp(self.now),
            words: &words,
            times: self.rule.act.times.unwrap_or(1),
            at_once: n.at_once,
            open: b.open,
            day: self.today.day,
        };
        Ok(match st.bot_buy(&buy)? {
            BotBought::Bought(_) | BotBought::Gone => Buys::Done,
            BotBought::TimesFull => Buys::No("it has bought as often as its rule says".into()),
            BotBought::AtOnceFull => Buys::No("too many trades are open already".into()),
            BotBought::Changed => Buys::Wait("another trade has just changed".into()),
        })
    }

    /// What is unusual about a buy: that it came long after the rule went off, and an ask far over
    /// the last trade.
    fn oddly(&self, x: &Waiting, ask: i128) -> String {
        let mut out = String::new();
        let minutes = (self.l.at - x.since) / 60_000;
        if minutes > 0 {
            let late = match (minutes / 60, minutes % 60) {
                (0, m) => format!("{m} min"),
                (h, m) => format!("{h} h {m} min"),
            };
            out.push_str(&format!(", {late} late"));
        }
        if let Some(last) = self.l.last.filter(|last| ask > self.rule.limit(*last)) {
            let over = ((ask - last) * 100 + last / 2) / last;
            out.push_str(&format!(". The ask was {over}% over the last trade"));
        }
        out
    }
}

enum Buys {
    Done,
    Wait(String),
    No(String),
}
