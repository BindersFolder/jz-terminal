//! The daily list: each symbol the first time its row reaches the line
//! (MET at or above the line set on the scanner), a REACHED alert, a
//! Telegram line, and the list's copy at Webull. Facts only.

use std::collections::{BTreeMap, BTreeSet};

use ::engine::calendar;
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use serde_json::{Value, json};
use store::{DailyList, Store};

pub const KIND: &str = "reached";
/// How many pillars there are: a stock that meets them all is told on every page.
pub const ALL: u8 = 5;
pub const BY: &str = "program";
pub const RETRY: chrono::Duration = chrono::Duration::minutes(1);
pub const COPY_EVERY: std::time::Duration = std::time::Duration::from_secs(30);
pub const COPY_PER_MINUTE: usize = 10;
pub const COPY_ADD_MAX: usize = 50;
pub const COPY_FEED: &str = "Webull copy";
pub const CHANGE: &str = "Scanner daily list Webull copy";
pub const DELETE_TRIES: usize = 3;
pub const DELETE_EVERY: chrono::Duration = chrono::Duration::minutes(10);
pub const WEBULL_LISTS_MAX: usize = 20;
pub const TELEGRAM_RETRIES: usize = 5;
pub const TELEGRAM_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Failed deletes of a retired day's copy, by day: how many, and the last.
pub type DeleteFailed = BTreeMap<String, (usize, DateTime<Utc>)>;

#[derive(Debug, Default)]
pub struct Mem {
    pub day: Option<NaiveDate>,
    pub seen: BTreeSet<String>,
    /// Told today that they meet all five.
    pub five: BTreeSet<String>,
    pub five_day: Option<NaiveDate>,
    pub unlisted: BTreeSet<String>,
    pub list_tried: Option<DateTime<Utc>>,
    pub list_gone: bool,
    pub list_full: bool,
    pub words: String,
    /// Said beside the words when fewer days are kept than set.
    pub kept: Option<String>,
    pub copy: super::engine::FeedWord,
    pub copy_next: Option<DateTime<Utc>>,
    pub copy_failures: usize,
    pub delete_failed: DeleteFailed,
    /// Webull lists not made by this program, as last read.
    pub webull_others: Option<usize>,
}

impl Mem {
    pub fn say(&mut self, w: String) {
        self.words = match &self.kept {
            Some(k) => format!("{w}; {k}"),
            None => w,
        };
    }
}

/// Whether the trading calendar holds days for this year.
pub fn calendar_knows(year: i32) -> bool {
    (2..=10).any(|d| NaiveDate::from_ymd_opt(year, 1, d).is_some_and(calendar::is_trading_day))
}

pub fn calendar_words(year: i32) -> String {
    format!(
        "the trading calendar holds no days for {year}; no daily list, REACHED or Telegram line until they are added"
    )
}

#[derive(Debug, Clone)]
pub struct Reach {
    pub symbol: String,
    pub met: u8,
    pub change_pct: Option<f64>,
    pub price: Option<f64>,
    pub catalyst: Option<String>,
    pub country: Option<String>,
    pub row: Value,
}

pub fn list_name(day: NaiveDate) -> String {
    format!("Scanner {}", day.format("%b %-d"))
}

/// A row at or past the line now: a fresh print and a price, counted in the
/// preset's hours, MET at or above the line, and not in a hidden country.
/// While any country is hidden, a row waits until its country was read.
pub fn reach(r: &Value, line: u8, hidden: &[String]) -> Option<Reach> {
    if r["print_stale"] != false
        || r["price"].as_f64().is_none()
        || r["score"]["counts"] == false
        || (!hidden.is_empty() && r["country_read"] != true)
        || super::view::country_hidden(r, hidden)
    {
        return None;
    }
    let met = u8::try_from(r["score"]["met"].as_u64()?).ok()?;
    let symbol = r["symbol"].as_str()?.to_string();
    (met >= line).then(|| Reach {
        symbol,
        met,
        change_pct: r["change_pct"].as_f64(),
        price: r["price"].as_f64(),
        catalyst: if super::wall::json_news_is_screen_only(&r["news"])
            || super::wall::json_news_is_screen_only(&r["news_lane"])
        {
            Some("on screen only".into())
        } else {
            r["catalyst"]["kind"]
                .as_str()
                .filter(|k| *k != "none")
                .map(str::to_string)
        },
        country: r["listing"]["country"]["code"]
            .as_str()
            .or_else(|| r["listing"]["country"]["name"].as_str())
            .filter(|c| !c.is_empty())
            .map(str::to_string),
        row: r.clone(),
    })
}

pub fn detail(line: u8, met: u8) -> String {
    format!("{line}/5 · MET {met}/5")
}

/// The same line for a stock that meets all five.
pub fn five_text(all: &[Reach]) -> String {
    lines(all, &|_| "ALL 5 PILLARS.".into())
}

pub fn telegram_text(line: u8, reached: &[Reach]) -> String {
    lines(reached, &|r| format!("REACHED {line}/5. MET {}/5,", r.met))
}

fn lines(rows: &[Reach], what: &dyn Fn(&Reach) -> String) -> String {
    rows.iter()
        .map(|r| {
            format!(
                "Scanner: {} {} {}, {}, catalyst {}, country {}.",
                r.symbol,
                what(r),
                r.change_pct
                    .map_or("% up ?".to_string(), |c| format!("{c:+.1}%")),
                r.price
                    .map_or("price ?".to_string(), |p| format!("${p:.2}")),
                r.catalyst.as_deref().unwrap_or("none"),
                r.country.as_deref().unwrap_or("?"),
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// An answer a resend cannot change: Telegram not set up, or a 4xx other
/// than 429 (a text too long, a wrong chat or token).
pub fn telegram_final(e: &str) -> bool {
    e == "telegram is not set up"
        || e.strip_prefix("telegram answered HTTP ")
            .and_then(|c| c.trim().parse::<u16>().ok())
            .is_some_and(|c| (400..500).contains(&c) && c != 429)
}

/// Sends the line; a failed send is tried again once a minute, at most
/// `TELEGRAM_RETRIES` more times, unless the answer is final. The last
/// error comes back.
pub fn send_retrying(
    text: &str,
    send: &dyn Fn(&str) -> Result<(), String>,
    wait: &dyn Fn(),
) -> Result<(), String> {
    let mut last = String::new();
    for i in 0..=TELEGRAM_RETRIES {
        if i > 0 {
            wait();
        }
        match send(text) {
            Ok(()) => return Ok(()),
            Err(e) if telegram_final(&e) => return Err(e),
            Err(e) => last = e,
        }
    }
    Err(last)
}

/// How many days of lists fit beside the other lists, here and at Webull
/// (each side holds at most 20).
pub fn keep_fit(keep: u32, others_here: usize, others_webull: Option<usize>) -> usize {
    let room = store::WATCHLISTS_MAX
        .saturating_sub(others_here)
        .min(WEBULL_LISTS_MAX.saturating_sub(others_webull.unwrap_or(0)));
    (keep as usize).min(room)
}

/// The days of lists to retire so that `keep` stay, newest first.
pub fn to_retire(lists: &[DailyList], keep: usize) -> Vec<DailyList> {
    let mut live: Vec<&DailyList> = lists
        .iter()
        .filter(|l| l.retired_at.is_none() && l.watchlist_id.is_some())
        .collect();
    live.sort_by(|a, b| b.day.cmp(&a.day));
    live.into_iter().skip(keep).cloned().collect()
}

/// Makes the day's list when needed (retiring the oldest so that `keep`
/// stay, fewer when the other lists leave no room) and puts each unlisted
/// name on it. A list deleted by hand is not made again that day; a full
/// one is said once and not tried again that day.
pub fn fill_list(
    s: &Store,
    day: NaiveDate,
    keep: u32,
    mem: &mut Mem,
    now: DateTime<Utc>,
) -> Result<usize, String> {
    let d = day.to_string();
    if mem.list_gone || mem.list_full || mem.unlisted.is_empty() {
        return Ok(0);
    }
    if mem.list_tried.is_some_and(|t| now - t < RETRY) {
        return Ok(0);
    }
    mem.list_tried = Some(now);
    let err = |e: anyhow::Error| format!("the daily list: {e:#}");
    let id = match s.daily_list(&d).map_err(err)?.and_then(|l| l.watchlist_id) {
        Some(id) => id,
        None => {
            let lists = s.daily_lists().map_err(err)?;
            let ours: BTreeSet<i64> = lists
                .iter()
                .filter(|l| l.retired_at.is_none())
                .filter_map(|l| l.watchlist_id)
                .collect();
            let others = s
                .watchlists()
                .map_err(err)?
                .iter()
                .filter(|w| !ours.contains(&w.id))
                .count();
            let fit = keep_fit(keep, others, mem.webull_others);
            if fit == 0 {
                return Err(format!(
                    "no room for {}: the other watchlists fill the 20",
                    list_name(day)
                ));
            }
            mem.kept = (fit < keep as usize)
                .then(|| format!("kept {fit} of {keep} days: the other lists leave no more room"));
            for l in to_retire(&lists, fit - 1) {
                if let Some(id) = l.watchlist_id {
                    s.delete_watchlist(id).map_err(err)?;
                }
                s.daily_list_retired(&l.day).map_err(err)?;
            }
            let name = list_name(day);
            let l = s
                .create_watchlist(&name, BY)
                .map_err(|e| format!("{name} could not be made: {e:#}"))?;
            s.daily_list_set(&d, l.id).map_err(err)?;
            l.id
        }
    };
    let Some(local) = s.watchlist(id).map_err(err)? else {
        mem.list_gone = true;
        return Err(format!(
            "{} was deleted; it is not made again today",
            list_name(day)
        ));
    };
    let held = local.items.len();
    let mut added = 0;
    for sym in mem.unlisted.clone() {
        if held + added >= store::WATCH_ITEMS_MAX {
            mem.list_full = true;
            return Err(format!(
                "{} is full ({} names); later names are not listed today",
                list_name(day),
                store::WATCH_ITEMS_MAX
            ));
        }
        s.add_watch_item(id, &sym, "stock or fund", BY)
            .map_err(|e| format!("{sym} is not on {}: {e:#}", list_name(day)))?;
        s.daily_mark_listed(&d, &sym).map_err(err)?;
        mem.unlisted.remove(&sym);
        added += 1;
    }
    mem.list_tried = None;
    Ok(added)
}

/// Why a create gave no list id.
#[derive(Debug, Clone, PartialEq)]
pub enum CreateErr {
    /// Not sent, or Webull said no: no list was made.
    Refused(String),
    /// No clear answer: Webull may have made the list.
    Unclear(String),
}

impl CreateErr {
    /// Read from the Webull client's words `raw`: a 4xx (429 and 404
    /// included) or a request not sent is refused; anything else is
    /// unclear. `words` are what is said.
    pub fn of(raw: &str, words: String) -> CreateErr {
        let code = raw
            .strip_prefix("Webull answered ")
            .and_then(|r| r.get(..3))
            .and_then(|c| c.parse::<u16>().ok());
        if raw.starts_with("no answer from Webull") {
            CreateErr::Unclear(words)
        } else if code.is_some_and(|c| (400..500).contains(&c))
            || raw.starts_with("Webull is busy")
            || raw.contains("not asked")
        {
            CreateErr::Refused(words)
        } else {
            CreateErr::Unclear(words)
        }
    }
}

/// The Webull side of the copy. Each call is one request to Webull.
pub trait Copier {
    fn lists(&self) -> Result<Vec<(String, String)>, String>;
    fn create(&self, name: &str) -> Result<Option<String>, CreateErr>;
    fn add(&self, id: &str, symbols: &[String]) -> Result<(), String>;
    fn delete(&self, id: &str) -> Result<(), String>;
}

#[derive(Debug, Default, PartialEq)]
pub struct Round {
    pub copied: usize,
    pub said: Vec<String>,
    /// Webull lists not made by this program, when the round read them,
    /// kept when the round ends in an error too.
    pub others: Option<usize>,
    pub error: Option<String>,
}

fn day_name(day: &str) -> String {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").map_or_else(|_| day.to_string(), list_name)
}

fn store_err(e: anyhow::Error) -> String {
    format!("the daily list: {e:#}")
}

/// One round of the copy: today's copy first (made once; a Webull list of
/// the same name is taken only after a create of ours went unanswered),
/// with the names on today's list not copied yet; then the copies of
/// retired lists are deleted. When Webull's lists leave no room for
/// today's, the deletes go first. A failed delete is tried again after
/// `DELETE_EVERY`; after `DELETE_TRIES` the copy is marked retired, left at
/// Webull, and written to Changes.
pub fn copy_round(
    s: &Store,
    c: &dyn Copier,
    today: NaiveDate,
    now: DateTime<Utc>,
    room: &mut dyn FnMut() -> bool,
    delete_failed: &mut DeleteFailed,
) -> Round {
    let lists = match s.daily_lists() {
        Ok(l) => l,
        Err(e) => {
            return Round {
                error: Some(store_err(e)),
                ..Default::default()
            };
        }
    };
    let mut p = Pass {
        s,
        c,
        now,
        room,
        delete_failed,
        lists,
        at_webull: None,
        deletes_done: false,
        round: Round::default(),
    };
    let first = p.today_copy(today);
    let rest = p.delete_retired();
    let mut round = p.round;
    let errors: Vec<String> = [first.as_ref().err(), rest.as_ref().err()]
        .into_iter()
        .flatten()
        .cloned()
        .collect();
    round.copied = first.unwrap_or(0);
    if !errors.is_empty() {
        let mut all = errors;
        all.append(&mut round.said);
        round.error = Some(all.join("; "));
    }
    round
}

struct Pass<'a> {
    s: &'a Store,
    c: &'a dyn Copier,
    now: DateTime<Utc>,
    room: &'a mut dyn FnMut() -> bool,
    delete_failed: &'a mut DeleteFailed,
    lists: Vec<DailyList>,
    at_webull: Option<Vec<(String, String)>>,
    deletes_done: bool,
    round: Round,
}

impl Pass<'_> {
    fn today_copy(&mut self, today: NaiveDate) -> Result<usize, String> {
        let s = self.s;
        let d = today.to_string();
        let Some(l) = self
            .lists
            .iter()
            .find(|l| l.day == d && l.retired_at.is_none())
            .cloned()
        else {
            return Ok(0);
        };
        let Some(local) = l.watchlist_id.and_then(|id| s.watchlist(id).ok().flatten()) else {
            return Ok(0);
        };
        let name = list_name(today);
        let id = match &l.copy_id {
            Some(id) => id.clone(),
            None => {
                if !(self.room)() {
                    return Ok(0);
                }
                let at_webull = self.c.lists()?;
                self.at_webull = Some(at_webull.clone());
                let ours: BTreeSet<&str> = self
                    .lists
                    .iter()
                    .filter(|x| x.copy_retired_at.is_none())
                    .filter_map(|x| x.copy_id.as_deref())
                    .collect();
                let same = at_webull
                    .iter()
                    .find(|(_, n)| *n == name)
                    .map(|(id, _)| id.clone());
                let taken = same.as_deref().filter(|_| l.copy_asked_at.is_some());
                self.round.others = Some(
                    at_webull
                        .iter()
                        .filter(|(id, _)| !ours.contains(id.as_str()) && Some(id.as_str()) != taken)
                        .count(),
                );
                let id = match (same, l.copy_asked_at.is_some()) {
                    (Some(id), true) => id,
                    (Some(_), false) => {
                        return Err(format!(
                            "the name {name} is taken at Webull by a list this program did not make; it is left alone"
                        ));
                    }
                    (None, _) => {
                        if at_webull.len() >= WEBULL_LISTS_MAX {
                            self.delete_retired()?;
                        }
                        if !(self.room)() {
                            return Ok(0);
                        }
                        s.daily_copy_asked(&d).map_err(store_err)?;
                        match self.c.create(&name) {
                            Ok(Some(id)) => id,
                            Ok(None) => {
                                return Err(format!(
                                    "Webull did not name the new list's id; {name} is looked for by name next time"
                                ));
                            }
                            Err(CreateErr::Refused(e)) => {
                                s.daily_copy_unasked(&d).map_err(store_err)?;
                                return Err(format!("{name} was not made at Webull: {e}"));
                            }
                            Err(CreateErr::Unclear(e)) => {
                                return Err(format!("{e}; {name} is looked for by name next time"));
                            }
                        }
                    }
                };
                s.daily_copy_set(&d, &id).map_err(store_err)?;
                id
            }
        };
        let on_list: BTreeSet<&str> = local.items.iter().map(|i| i.symbol.as_str()).collect();
        let todo: Vec<String> = s
            .daily_names(&d)
            .map_err(store_err)?
            .into_iter()
            .filter(|n| n.listed && n.copied_at.is_none() && on_list.contains(n.symbol.as_str()))
            .map(|n| n.symbol)
            .take(COPY_ADD_MAX)
            .collect();
        if todo.is_empty() || !(self.room)() {
            return Ok(0);
        }
        self.c.add(&id, &todo)?;
        s.daily_mark_copied(&d, &todo).map_err(store_err)?;
        Ok(todo.len())
    }

    /// The copies of retired lists, deleted once a round at most. A copy
    /// whose create went unanswered is looked for by its name.
    fn delete_retired(&mut self) -> Result<(), String> {
        if self.deletes_done {
            return Ok(());
        }
        self.deletes_done = true;
        let s = self.s;
        let due: Vec<DailyList> = self
            .lists
            .iter()
            .filter(|l| l.retired_at.is_some() && l.copy_retired_at.is_none())
            .cloned()
            .collect();
        for l in due {
            if self
                .delete_failed
                .get(&l.day)
                .is_some_and(|(_, at)| self.now - *at < DELETE_EVERY)
            {
                continue;
            }
            let id = match &l.copy_id {
                Some(id) => id.clone(),
                None if l.copy_asked_at.is_some() => {
                    if self.at_webull.is_none() {
                        if !(self.room)() {
                            break;
                        }
                        self.at_webull = Some(self.c.lists()?);
                    }
                    let name = day_name(&l.day);
                    match self.at_webull.iter().flatten().find(|(_, n)| *n == name) {
                        Some((id, _)) => id.clone(),
                        None => {
                            s.daily_copy_retired(&l.day).map_err(store_err)?;
                            continue;
                        }
                    }
                }
                None => {
                    s.daily_copy_retired(&l.day).map_err(store_err)?;
                    continue;
                }
            };
            if !(self.room)() {
                break;
            }
            match self.c.delete(&id) {
                Ok(()) => {
                    self.delete_failed.remove(&l.day);
                    s.daily_copy_retired(&l.day).map_err(store_err)?;
                }
                Err(e) => {
                    let n = self
                        .delete_failed
                        .entry(l.day.clone())
                        .or_insert((0, self.now));
                    n.0 += 1;
                    n.1 = self.now;
                    if n.0 >= DELETE_TRIES {
                        self.delete_failed.remove(&l.day);
                        s.daily_copy_retired(&l.day).map_err(store_err)?;
                        let line = format!(
                            "{}'s copy could not be deleted at Webull ({e}); left there",
                            day_name(&l.day)
                        );
                        let _ = s.insert_change(CHANGE, "", &line, BY);
                        self.round.said.push(line);
                    } else {
                        self.round.said.push(format!(
                            "{}'s copy not deleted ({e}); tried again in {} min",
                            day_name(&l.day),
                            DELETE_EVERY.num_minutes()
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

pub fn json(set: &super::engine::Daily, alert_on: bool, mem: &Mem, today: NaiveDate) -> Value {
    let same = mem.day == Some(today);
    json!({
        "line": set.line,
        "lines": super::engine::DAILY_LINES,
        "list": set.list,
        "alert": alert_on,
        "telegram": set.telegram,
        "keep_days": set.keep_days,
        "keep_days_max": super::engine::DAILY_KEEP_MAX,
        "name": list_name(today),
        "count": if same { mem.seen.len() } else { 0 },
        "words": if !calendar_knows(today.year()) {
            calendar_words(today.year())
        } else if same {
            mem.words.clone()
        } else {
            String::new()
        },
        "copy": mem.copy,
        "src": "tables scanner_daily_names, scanner_daily_lists and scanner_daily_copy_asked, watchlists",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 11).unwrap()
    }

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-12-11T15:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    fn row(sym: &str, met: u64, country: &str) -> Value {
        json!({"symbol": sym, "print_stale": false, "price": 3.45, "change_pct": 42.12,
               "score": {"met": met, "counts": true},
               "catalyst": {"kind": "FDA"},
               "country_read": true,
               "listing": {"country": {"code": country}}})
    }

    fn reaching(table: &Value, line: u8, hidden: &[String]) -> Vec<Reach> {
        let rows = table["rows"].as_array().unwrap();
        rows.iter().filter_map(|r| reach(r, line, hidden)).collect()
    }

    #[test]
    fn while_a_country_is_hidden_a_row_waits_until_its_country_is_read() {
        let mut unread = row("WAIT", 5, "");
        unread["listing"]["country"] = json!({"state": "unknown", "code": null});
        unread["country_read"] = json!(false);
        let mut failed = row("FAIL", 5, "");
        failed["listing"]["country"] = json!({"state": "unknown", "code": null});
        let t = json!({"rows": [unread, row("USAA", 5, "US"), row("CHIN", 5, "CN"), failed]});
        let got = |hidden: &[String]| -> Vec<String> {
            reaching(&t, 4, hidden)
                .into_iter()
                .map(|r| r.symbol)
                .collect()
        };
        assert_eq!(got(&["CN".into()]), ["USAA", "FAIL"]);
        assert_eq!(got(&[]), ["WAIT", "USAA", "CHIN", "FAIL"]);
        let mut now_read = t.clone();
        now_read["rows"][0]["country_read"] = json!(true);
        now_read["rows"][0]["listing"]["country"] = json!({"state": "known", "code": "CN"});
        assert!(
            reaching(&now_read, 4, &["CN".into()])
                .iter()
                .all(|r| r.symbol != "WAIT"),
            "read as a hidden country: hidden"
        );
        now_read["rows"][0]["listing"]["country"] = json!({"state": "known", "code": "CA"});
        assert!(
            reaching(&now_read, 4, &["CN".into()])
                .iter()
                .any(|r| r.symbol == "WAIT")
        );
    }

    #[test]
    fn a_failed_telegram_send_is_tried_again_up_to_five_times() {
        let sent = RefCell::new(0);
        let waits = RefCell::new(0);
        let fail_twice = |_: &str| {
            *sent.borrow_mut() += 1;
            if *sent.borrow() <= 2 {
                Err("down".to_string())
            } else {
                Ok(())
            }
        };
        let wait = || *waits.borrow_mut() += 1;
        assert!(send_retrying("x", &fail_twice, &wait).is_ok());
        assert_eq!((*sent.borrow(), *waits.borrow()), (3, 2));
        *sent.borrow_mut() = 0;
        *waits.borrow_mut() = 0;
        let never = |_: &str| {
            *sent.borrow_mut() += 1;
            Err("down".to_string())
        };
        assert_eq!(send_retrying("x", &never, &wait).unwrap_err(), "down");
        assert_eq!((*sent.borrow(), *waits.borrow()), (6, 5));
    }

    #[test]
    fn the_days_kept_fit_beside_the_other_lists_and_a_full_list_is_said_once() {
        let saved = |v: &str| {
            let v = v.to_string();
            super::super::engine::settings(&move |k| {
                (k == super::super::engine::DAILY_KEEP).then(|| v.clone())
            })
            .daily
            .keep_days
        };
        assert_eq!(saved("30"), super::super::engine::DAILY_KEEP_MAX);
        assert_eq!(saved("7"), 7);
        assert!(super::super::engine::daily_keep_ok(20).is_err());
        assert_eq!(keep_fit(30, 1, None), 19);
        assert_eq!(keep_fit(10, 1, Some(15)), 5);
        assert_eq!(keep_fit(10, 20, None), 0);
        let s = Store::open_in_memory().unwrap();
        for i in 0..16 {
            s.create_watchlist(&format!("mine {i}"), "jeszie").unwrap();
        }
        for d in 1..=4 {
            let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            let mut m = Mem::default();
            m.unlisted.insert("ABCD".into());
            fill_list(&s, day, 10, &mut m, now()).unwrap();
        }
        assert_eq!(s.watchlists().unwrap().len(), store::WATCHLISTS_MAX);
        let mut m = Mem {
            webull_others: Some(18),
            ..Default::default()
        };
        m.unlisted.insert("ABCD".into());
        fill_list(
            &s,
            NaiveDate::from_ymd_opt(2026, 12, 7).unwrap(),
            10,
            &mut m,
            now(),
        )
        .unwrap();
        let kept: Vec<String> = s
            .watchlists()
            .unwrap()
            .into_iter()
            .map(|l| l.name)
            .filter(|n| n.starts_with("Scanner "))
            .collect();
        assert_eq!(
            kept,
            ["Scanner Dec 4", "Scanner Dec 7"],
            "two fit at Webull"
        );

        let d = day().to_string();
        let mut m = Mem::default();
        for i in 0..store::WATCH_ITEMS_MAX + 2 {
            let sym = format!("S{i:03}");
            s.daily_reach(&d, &sym, now(), 4, 4).unwrap();
            m.unlisted.insert(sym);
        }
        let e = fill_list(&s, day(), 10, &mut m, now()).unwrap_err();
        assert!(e.contains("is full (50 names)"), "{e}");
        assert!(m.list_full);
        assert_eq!(m.unlisted.len(), 2);
        assert_eq!(fill_list(&s, day(), 10, &mut m, now() + RETRY).unwrap(), 0);
        assert_eq!(
            fill_list(&s, day(), 10, &mut m, now() + RETRY * 5).unwrap(),
            0
        );
    }

    #[test]
    fn a_row_reaches_the_line_only_fresh_counted_and_in_a_shown_country() {
        let mut stale = row("STAL", 5, "US");
        stale["print_stale"] = json!(true);
        let mut off_hours = row("HOUR", 5, "US");
        off_hours["score"]["counts"] = json!(false);
        let t = json!({"rows": [row("ABCD", 4, "US"), row("LOWW", 3, "US"), row("CHIN", 5, "CN"),
                                 stale, off_hours, row("NOCO", 5, "")]});
        let got: Vec<String> = reaching(&t, 4, &["CN".into()])
            .into_iter()
            .map(|r| r.symbol)
            .collect();
        assert_eq!(got, ["ABCD", "NOCO"]);
        assert_eq!(reaching(&t, 3, &[]).len(), 4);
        assert_eq!(reaching(&t, 5, &[]).len(), 2);
    }

    #[test]
    fn the_telegram_line_says_facts_only() {
        let r = reaching(&json!({"rows": [row("ABCD", 5, "CN")]}), 4, &[]);
        let t = telegram_text(4, &r);
        assert_eq!(
            t,
            "Scanner: ABCD REACHED 4/5. MET 5/5, +42.1%, $3.45, catalyst FDA, country CN."
        );
        for w in ["buy", "sell", "BUY", "SELL"] {
            assert!(!t.contains(w));
        }
        assert_eq!(
            five_text(&r),
            "Scanner: ABCD ALL 5 PILLARS. +42.1%, $3.45, catalyst FDA, country CN."
        );
        assert_eq!(list_name(day()), "Scanner Dec 11");
        let mut screen = row("ABCD", 5, "CN");
        screen["news"] = json!({"state": "found", "source": "ALPACA"});
        let r = reaching(&json!({"rows": [screen]}), 4, &[]);
        assert_eq!(
            telegram_text(4, &r),
            "Scanner: ABCD REACHED 4/5. MET 5/5, +42.1%, $3.45, catalyst on screen only, country CN."
        );
    }

    #[test]
    fn the_list_is_made_once_filled_and_a_name_removed_by_hand_is_not_put_back() {
        let s = Store::open_in_memory().unwrap();
        let mut m = Mem::default();
        let d = day().to_string();
        assert!(s.daily_reach(&d, "ABCD", now(), 4, 4).unwrap());
        m.unlisted.insert("ABCD".into());
        assert_eq!(fill_list(&s, day(), 10, &mut m, now()).unwrap(), 1);
        let id = s.daily_list(&d).unwrap().unwrap().watchlist_id.unwrap();
        let l = s.watchlist(id).unwrap().unwrap();
        assert_eq!(l.name, "Scanner Dec 11");
        assert_eq!(l.created_by, "program");
        s.remove_watch_item(id, "ABCD").unwrap();
        assert!(!s.daily_reach(&d, "ABCD", now(), 5, 4).unwrap());
        assert_eq!(fill_list(&s, day(), 10, &mut m, now()).unwrap(), 0);
        assert!(s.watchlist(id).unwrap().unwrap().items.is_empty());
        s.delete_watchlist(id).unwrap();
        m.unlisted.insert("WXYZ".into());
        assert!(fill_list(&s, day(), 10, &mut m, now()).is_err());
        assert!(m.list_gone);
        assert_eq!(
            s.watchlists().unwrap().len(),
            1,
            "only Bot 1: not made again"
        );
    }

    #[test]
    fn older_lists_are_retired_so_that_the_days_kept_stay() {
        let s = Store::open_in_memory().unwrap();
        for d in 1..=4 {
            let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            let mut m = Mem::default();
            m.unlisted.insert("ABCD".into());
            fill_list(&s, day, 3, &mut m, now()).unwrap();
        }
        let names: Vec<String> = s
            .watchlists()
            .unwrap()
            .into_iter()
            .map(|l| l.name)
            .collect();
        assert_eq!(
            names,
            ["Bot 1", "Scanner Dec 2", "Scanner Dec 3", "Scanner Dec 4"]
        );
        let lists = s.daily_lists().unwrap();
        assert!(
            lists
                .iter()
                .find(|l| l.day == "2026-12-01")
                .unwrap()
                .retired_at
                .is_some()
        );
    }

    #[test]
    fn a_failed_fill_waits_a_minute_before_trying_again() {
        let s = Store::open_in_memory().unwrap();
        for i in 0..store::WATCHLISTS_MAX - 1 {
            s.create_watchlist(&format!("mine {i}"), "jeszie").unwrap();
        }
        let mut m = Mem::default();
        m.unlisted.insert("ABCD".into());
        assert!(fill_list(&s, day(), 10, &mut m, now()).is_err());
        assert_eq!(fill_list(&s, day(), 10, &mut m, now()).unwrap(), 0);
        s.delete_watchlist(2).unwrap();
        assert_eq!(fill_list(&s, day(), 10, &mut m, now() + RETRY).unwrap(), 1);
    }

    #[derive(Default)]
    struct FakeCopy {
        lists: RefCell<Vec<(String, String, Vec<String>)>>,
        asked: RefCell<Vec<String>>,
        no_id: bool,
        no_delete: bool,
        refuse: Option<&'static str>,
    }

    fn ok(r: Round) -> Result<Round, String> {
        match r.error.clone() {
            Some(e) => Err(e),
            None => Ok(r),
        }
    }

    fn round(
        s: &Store,
        c: &dyn Copier,
        today: NaiveDate,
        room: &mut dyn FnMut() -> bool,
    ) -> Result<usize, String> {
        ok(copy_round(s, c, today, now(), room, &mut BTreeMap::new())).map(|r| r.copied)
    }

    impl Copier for FakeCopy {
        fn lists(&self) -> Result<Vec<(String, String)>, String> {
            self.asked.borrow_mut().push("lists".into());
            Ok(self
                .lists
                .borrow()
                .iter()
                .map(|l| (l.0.clone(), l.1.clone()))
                .collect())
        }
        fn create(&self, name: &str) -> Result<Option<String>, CreateErr> {
            self.asked.borrow_mut().push("create".into());
            if let Some(e) = self.refuse {
                return Err(CreateErr::of(e, e.to_string()));
            }
            let id = format!("w{}", self.lists.borrow().len() + 1);
            self.lists
                .borrow_mut()
                .push((id.clone(), name.into(), vec![]));
            Ok((!self.no_id).then_some(id))
        }
        fn add(&self, id: &str, symbols: &[String]) -> Result<(), String> {
            self.asked
                .borrow_mut()
                .push(format!("add {}", symbols.join(",")));
            let mut l = self.lists.borrow_mut();
            let l = l.iter_mut().find(|l| l.0 == id).ok_or("no list")?;
            l.2.extend(symbols.iter().cloned());
            Ok(())
        }
        fn delete(&self, id: &str) -> Result<(), String> {
            self.asked.borrow_mut().push(format!("delete {id}"));
            if self.no_delete {
                return Err("refused".into());
            }
            self.lists.borrow_mut().retain(|l| l.0 != id);
            Ok(())
        }
    }

    #[test]
    fn todays_copy_comes_first_and_a_copy_that_will_not_delete_is_left_after_three_tries() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy {
            no_delete: true,
            ..Default::default()
        };
        let mut room = || true;
        let mut failed = BTreeMap::new();
        let fill = |d: u32| {
            let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            let mut m = Mem::default();
            m.unlisted.insert("ABCD".into());
            s.daily_reach(&day.to_string(), "ABCD", now(), 4, 4)
                .unwrap();
            fill_list(&s, day, 1, &mut m, now()).unwrap();
            day
        };
        let d1 = fill(1);
        ok(copy_round(&s, &c, d1, now(), &mut room, &mut failed)).unwrap();
        let d2 = fill(2);
        let mut said = vec![];
        for i in 0..DELETE_TRIES {
            let at = now() + DELETE_EVERY * i32::try_from(i).unwrap();
            let r = ok(copy_round(&s, &c, d2, at, &mut room, &mut failed)).unwrap();
            said.extend(r.said);
        }
        let asked = c.asked.borrow().clone();
        assert_eq!(
            asked[3..],
            [
                "lists",
                "create",
                "add ABCD",
                "delete w1",
                "delete w1",
                "delete w1"
            ],
            "today's copy before the delete"
        );
        assert_eq!(said.len(), 3);
        assert!(
            said[2].contains("Scanner Dec 1's copy could not be deleted"),
            "{said:?}"
        );
        assert_eq!(
            said.iter().filter(|w| w.contains("left there")).count(),
            1,
            "said once"
        );
        let changes = s
            .query_json(
                &format!("SELECT after FROM changes WHERE what = '{CHANGE}'"),
                &[],
            )
            .unwrap();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert!(
            changes[0]["after"]
                .as_str()
                .unwrap()
                .contains("Scanner Dec 1's copy could not be deleted")
        );
        let r = ok(copy_round(
            &s,
            &c,
            d2,
            now() + DELETE_EVERY * 3,
            &mut room,
            &mut failed,
        ))
        .unwrap();
        assert!(r.said.is_empty());
        assert_eq!(c.asked.borrow().len(), asked.len(), "left alone");
        assert!(
            s.daily_list("2026-12-01")
                .unwrap()
                .unwrap()
                .copy_retired_at
                .is_some()
        );
        assert!(failed.is_empty());
    }

    #[test]
    fn a_same_named_list_not_made_here_is_left_alone() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy::default();
        c.lists
            .borrow_mut()
            .push(("mine".into(), "Scanner Dec 11".into(), vec!["KEEP".into()]));
        c.lists
            .borrow_mut()
            .push(("other".into(), "Longs".into(), vec![]));
        let mut m = Mem::default();
        s.daily_reach(&day().to_string(), "ABCD", now(), 4, 4)
            .unwrap();
        m.unlisted.insert("ABCD".into());
        fill_list(&s, day(), 10, &mut m, now()).unwrap();
        let mut room = || true;
        let e = round(&s, &c, day(), &mut room).unwrap_err();
        assert!(e.contains("is taken at Webull"), "{e}");
        assert_eq!(*c.asked.borrow(), ["lists"]);
        assert_eq!(c.lists.borrow()[0].2, ["KEEP"], "not filled");
        let l = s.daily_list(&day().to_string()).unwrap().unwrap();
        assert!(l.copy_id.is_none() && l.copy_asked_at.is_none());
        let r = copy_round(&s, &c, day(), now(), &mut room, &mut BTreeMap::new());
        assert!(r.error.is_some());
        assert_eq!(
            r.others,
            Some(2),
            "counted though the round ends in an error"
        );
        let fresh = FakeCopy::default();
        fresh
            .lists
            .borrow_mut()
            .push(("other".into(), "Longs".into(), vec![]));
        let r = ok(copy_round(
            &s,
            &fresh,
            day(),
            now(),
            &mut room,
            &mut BTreeMap::new(),
        ))
        .unwrap();
        assert_eq!((r.copied, r.others), (1, Some(1)));
    }

    #[test]
    fn the_copy_is_made_once_filled_and_retired_with_its_list() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy::default();
        let mut room = || true;
        assert_eq!(round(&s, &c, day(), &mut room).unwrap(), 0);
        assert!(c.asked.borrow().is_empty(), "no list today: nothing asked");
        let mut m = Mem::default();
        for sym in ["ABCD", "WXYZ"] {
            s.daily_reach(&day().to_string(), sym, now(), 4, 4).unwrap();
            m.unlisted.insert(sym.into());
        }
        fill_list(&s, day(), 2, &mut m, now()).unwrap();
        assert_eq!(round(&s, &c, day(), &mut room).unwrap(), 2);
        assert_eq!(round(&s, &c, day(), &mut room).unwrap(), 0);
        assert_eq!(*c.asked.borrow(), ["lists", "create", "add ABCD,WXYZ"]);
        assert_eq!(c.lists.borrow()[0].1, "Scanner Dec 11");
        let next = NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        for d in [12, 13, 14] {
            let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
            let mut m = Mem::default();
            m.unlisted.insert("NEWW".into());
            s.daily_reach(&day.to_string(), "NEWW", now(), 4, 4)
                .unwrap();
            fill_list(&s, day, 2, &mut m, now()).unwrap();
        }
        round(&s, &c, next, &mut room).unwrap();
        assert!(c.asked.borrow().contains(&"delete w1".to_string()));
        let names: Vec<String> = c.lists.borrow().iter().map(|l| l.1.clone()).collect();
        assert_eq!(names, ["Scanner Dec 14"]);
    }

    #[test]
    fn an_unclear_create_is_looked_for_by_name_before_another_is_made() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy {
            no_id: true,
            ..Default::default()
        };
        let mut m = Mem::default();
        s.daily_reach(&day().to_string(), "ABCD", now(), 4, 4)
            .unwrap();
        m.unlisted.insert("ABCD".into());
        fill_list(&s, day(), 10, &mut m, now()).unwrap();
        let mut room = || true;
        assert!(round(&s, &c, day(), &mut room).is_err());
        assert_eq!(round(&s, &c, day(), &mut room).unwrap(), 1);
        assert_eq!(*c.asked.borrow(), ["lists", "create", "lists", "add ABCD"]);
        assert_eq!(c.lists.borrow().len(), 1);
        let mut none = || false;
        s.daily_reach(&day().to_string(), "WXYZ", now(), 4, 4)
            .unwrap();
        m.unlisted.insert("WXYZ".into());
        fill_list(&s, day(), 10, &mut m, now() + RETRY).unwrap();
        assert_eq!(
            round(&s, &c, day(), &mut none).unwrap(),
            0,
            "no room: nothing asked"
        );
        assert_eq!(c.asked.borrow().len(), 4);
    }

    fn fill_day(s: &Store, d: u32, keep: u32) -> NaiveDate {
        let day = NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        let mut m = Mem::default();
        m.unlisted.insert("ABCD".into());
        s.daily_reach(&day.to_string(), "ABCD", now(), 4, 4)
            .unwrap();
        fill_list(s, day, keep, &mut m, now()).unwrap();
        day
    }

    #[test]
    fn a_failed_delete_is_tried_again_only_after_ten_minutes() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy {
            no_delete: true,
            ..Default::default()
        };
        let mut room = || true;
        let mut failed = DeleteFailed::new();
        let d1 = fill_day(&s, 1, 1);
        ok(copy_round(&s, &c, d1, now(), &mut room, &mut failed)).unwrap();
        let d2 = fill_day(&s, 2, 1);
        let r = ok(copy_round(&s, &c, d2, now(), &mut room, &mut failed)).unwrap();
        assert!(r.said[0].contains("tried again in 10 min"), "{r:?}");
        let deletes = || {
            c.asked
                .borrow()
                .iter()
                .filter(|a| a.starts_with("delete"))
                .count()
        };
        assert_eq!(deletes(), 1);
        for m in [1, 5, 9] {
            let at = now() + chrono::Duration::minutes(m);
            let r = ok(copy_round(&s, &c, d2, at, &mut room, &mut failed)).unwrap();
            assert!(r.said.is_empty());
        }
        assert_eq!(deletes(), 1, "not again inside ten minutes");
        ok(copy_round(
            &s,
            &c,
            d2,
            now() + DELETE_EVERY,
            &mut room,
            &mut failed,
        ))
        .unwrap();
        assert_eq!(deletes(), 2);
    }

    #[test]
    fn when_webull_holds_twenty_lists_the_aged_out_copy_is_deleted_before_the_create() {
        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy::default();
        let mut room = || true;
        let d1 = fill_day(&s, 1, 1);
        round(&s, &c, d1, &mut room).unwrap();
        for i in 0..WEBULL_LISTS_MAX - 1 {
            c.lists
                .borrow_mut()
                .push((format!("j{i}"), format!("mine {i}"), vec![]));
        }
        let d2 = fill_day(&s, 2, 1);
        c.asked.borrow_mut().clear();
        let r = ok(copy_round(
            &s,
            &c,
            d2,
            now(),
            &mut room,
            &mut BTreeMap::new(),
        ))
        .unwrap();
        assert_eq!(
            *c.asked.borrow(),
            ["lists", "delete w1", "create", "add ABCD"]
        );
        assert_eq!((r.copied, r.others), (1, Some(WEBULL_LISTS_MAX - 1)));

        let s = Store::open_in_memory().unwrap();
        let c = FakeCopy::default();
        let d1 = fill_day(&s, 1, 1);
        round(&s, &c, d1, &mut room).unwrap();
        let d2 = fill_day(&s, 2, 1);
        c.asked.borrow_mut().clear();
        round(&s, &c, d2, &mut room).unwrap();
        assert_eq!(
            *c.asked.borrow(),
            ["lists", "create", "add ABCD", "delete w1"],
            "with room, today's copy still comes first"
        );
    }

    #[test]
    fn a_refused_create_takes_its_mark_off_and_an_unanswered_one_keeps_it() {
        for (raw, refused) in [
            ("Webull answered 400: too many lists", true),
            ("Webull answered 404 to /watchlist/create", true),
            ("Webull is busy, try again", true),
            ("not asked: no Webull access token", true),
            ("Webull answered 503: down", false),
            ("no answer from Webull: timed out", false),
            ("Webull's answer was not JSON", false),
        ] {
            assert_eq!(
                matches!(CreateErr::of(raw, raw.into()), CreateErr::Refused(_)),
                refused,
                "{raw}"
            );
        }
        let s = Store::open_in_memory().unwrap();
        let d = fill_day(&s, 11, 10);
        let c = FakeCopy {
            refuse: Some("Webull answered 400: too many lists"),
            ..Default::default()
        };
        let mut room = || true;
        let e = round(&s, &c, d, &mut room).unwrap_err();
        assert!(e.contains("Scanner Dec 11 was not made at Webull"), "{e}");
        assert!(
            s.daily_list(&d.to_string())
                .unwrap()
                .unwrap()
                .copy_asked_at
                .is_none()
        );
        let mine = FakeCopy::default();
        mine.lists
            .borrow_mut()
            .push(("mine".into(), "Scanner Dec 11".into(), vec!["KEEP".into()]));
        let e = round(&s, &mine, d, &mut room).unwrap_err();
        assert!(e.contains("is taken at Webull"), "{e}");
        assert_eq!(
            mine.lists.borrow()[0].2,
            ["KEEP"],
            "a list made by hand after the refusal is left alone"
        );

        let s = Store::open_in_memory().unwrap();
        let d = fill_day(&s, 11, 10);
        let c = FakeCopy {
            refuse: Some("no answer from Webull: timed out"),
            ..Default::default()
        };
        let e = round(&s, &c, d, &mut room).unwrap_err();
        assert!(e.contains("looked for by name next time"), "{e}");
        assert!(
            s.daily_list(&d.to_string())
                .unwrap()
                .unwrap()
                .copy_asked_at
                .is_some()
        );
    }

    #[test]
    fn an_unanswered_copy_whose_list_ages_out_is_found_by_name_and_deleted() {
        let s = Store::open_in_memory().unwrap();
        let mut room = || true;
        let c = FakeCopy {
            no_id: true,
            ..Default::default()
        };
        let d1 = fill_day(&s, 1, 1);
        assert!(round(&s, &c, d1, &mut room).is_err());
        let later = FakeCopy::default();
        *later.lists.borrow_mut() = c.lists.borrow().clone();
        let d2 = fill_day(&s, 2, 1);
        round(&s, &later, d2, &mut room).unwrap();
        assert!(later.asked.borrow().contains(&"delete w1".to_string()));
        let names: Vec<String> = later.lists.borrow().iter().map(|l| l.1.clone()).collect();
        assert_eq!(names, ["Scanner Dec 2"]);
        assert!(
            s.daily_list("2026-12-01")
                .unwrap()
                .unwrap()
                .copy_retired_at
                .is_some()
        );
    }

    #[test]
    fn fewer_days_kept_than_set_is_said_on_the_daily_line() {
        let s = Store::open_in_memory().unwrap();
        for i in 0..16 {
            s.create_watchlist(&format!("mine {i}"), "jeszie").unwrap();
        }
        let mut m = Mem::default();
        m.unlisted.insert("ABCD".into());
        fill_list(&s, day(), 10, &mut m, now()).unwrap();
        let kept = "kept 3 of 10 days: the other lists leave no more room";
        assert_eq!(m.kept.as_deref(), Some(kept));
        m.say("1 names on Scanner Dec 11".into());
        assert_eq!(m.words, format!("1 names on Scanner Dec 11; {kept}"));
        let s = Store::open_in_memory().unwrap();
        let mut m = Mem::default();
        m.unlisted.insert("ABCD".into());
        fill_list(&s, day(), 3, &mut m, now()).unwrap();
        assert_eq!(m.kept, None);
    }

    #[test]
    fn a_year_the_calendar_does_not_hold_is_said_on_the_daily_line() {
        assert!(calendar_knows(2026) && calendar_knows(2027));
        assert!(!calendar_knows(2029));
        let set = super::super::engine::Settings::default().daily;
        let v = json(
            &set,
            true,
            &Mem::default(),
            NaiveDate::from_ymd_opt(2029, 3, 1).unwrap(),
        );
        assert_eq!(v["words"], calendar_words(2029));
        assert!(calendar_words(2029).contains("no days for 2029"));
        let v = json(&set, true, &Mem::default(), day());
        assert_eq!(v["words"], "");
    }

    #[test]
    fn a_final_telegram_answer_is_not_sent_again() {
        let sent = RefCell::new(0);
        let waits = RefCell::new(0);
        let wait = || *waits.borrow_mut() += 1;
        let too_long = |_: &str| {
            *sent.borrow_mut() += 1;
            Err("telegram answered HTTP 400".to_string())
        };
        assert_eq!(
            send_retrying("x", &too_long, &wait).unwrap_err(),
            "telegram answered HTTP 400"
        );
        assert_eq!((*sent.borrow(), *waits.borrow()), (1, 0));
        assert!(telegram_final("telegram is not set up"));
        assert!(telegram_final("telegram answered HTTP 403"));
        for retried in [
            "telegram answered HTTP 429",
            "telegram answered HTTP 502",
            "telegram unreachable (Dns)",
        ] {
            assert!(!telegram_final(retried), "{retried}");
        }
    }
}
