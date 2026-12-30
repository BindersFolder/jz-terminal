//! A rule typed in words, once it is a rule: its form, its check, and what one look at a price
//! makes of it. It reads nothing and has no clock: whoever calls it, live or over old prices,
//! hands it the look and the time.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Every number here is a decimal in text, counted in billionths.
pub const ONE: i128 = 1_000_000_000;
/// Two looks further apart than this have not seen a crossing between them.
pub const GAP_MS: i64 = 10_000;
/// How far apart the two readings are that set something off.
pub const TWICE_MS: i64 = 3_000;
/// Two readings further apart than this are not two in a row.
const LOST_MS: i64 = 60_000;
/// Two sources give one trade times of their own: only one later by more than this is another.
const SAME_TRADE_MS: i64 = 2_000;
/// How late a rule for a clock time may still go off.
const LATE_MS: i64 = 60_000;
/// A bot stops this many minutes before the market does.
const BEFORE_END: u32 = 15;
const USUAL_CLOSE: u32 = 16 * 60;
const MOST_TIMES: i64 = 20;

/// A decimal over zero, at most nine places.
pub fn dec(t: &str) -> Option<i128> {
    let (whole, part) = t.split_once('.').unwrap_or((t, ""));
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if whole.is_empty() || whole.len() > 12 || part.len() > 9 || !digits(whole) || !digits(part) {
        return None;
    }
    let part: i128 = format!("{part:0<9}").parse().ok()?;
    Some(whole.parse::<i128>().ok()? * ONE + part).filter(|v| *v > 0)
}

/// With two places at least: 5 is "5.00".
pub fn dec_text(v: i128) -> String {
    let (sign, v) = (if v < 0 { "-" } else { "" }, v.abs());
    let part = format!("{:09}", v % ONE);
    let part = part.trim_end_matches('0');
    format!("{sign}{}.{part:0<2}", v / ONE)
}

pub(crate) fn whole_text(v: i128) -> String {
    let t = dec_text(v);
    t.strip_suffix(".00").unwrap_or(&t).to_string()
}

/// One tick: a cent from a dollar up, a hundredth of a cent under it.
pub(crate) fn step(v: i128) -> i128 {
    if v >= ONE { ONE / 100 } else { ONE / 10_000 }
}

/// To the tick, never up.
pub(crate) fn tick(v: i128) -> i128 {
    v / step(v) * step(v)
}

fn percent_of(v: i128, pct: i128) -> i128 {
    v * pct / (100 * ONE)
}

/// "$5.00".
pub fn price_words(v: i128) -> String {
    format!("${}", dec_text(v))
}

/// "$404", and "$12.80".
pub fn money_words(v: i128) -> String {
    let v = v / (ONE / 100) * (ONE / 100);
    let sign = if v < 0 { "-" } else { "" };
    format!("{sign}${}", whole_text(v.abs()))
}

/// "+$12.80" and "-$45".
pub fn result_words(v: i128) -> String {
    let plus = if v > 0 { "+" } else { "" };
    format!("{plus}{}", money_words(v))
}

/// "15:45" as minutes of the day.
pub fn minutes(t: &str) -> Option<u32> {
    let (h, m) = t.split_once(':')?;
    if h.is_empty() || h.len() > 2 || m.len() != 2 {
        return None;
    }
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}

fn clock_text(min: u32) -> String {
    format!("{:02}:{:02}", min / 60, min % 60)
}

/// "3:45 PM".
pub fn clock_words(min: u32) -> String {
    let half = if min < 720 { "AM" } else { "PM" };
    format!("{}:{:02} {half}", (min / 60 + 11) % 12 + 1, min % 60)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub watch: Watch,
    #[serde(rename = "do")]
    pub act: Act,
    #[serde(default)]
    pub until: Vec<End>,
    #[serde(default)]
    pub then: Option<Then>,
    #[serde(default)]
    pub runs: Runs,
    #[serde(default)]
    pub size: Option<Size>,
    #[serde(default)]
    pub account: Account,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Watch {
    pub stock: String,
    pub when: When,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum When {
    Over(String),
    Under(String),
    UpPercent(String),
    DownPercent(String),
    Clock(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Act {
    pub act: Kind,
    /// The most a buy pays. Without it, 1% over the price it goes off at.
    #[serde(default)]
    pub not_over: Option<String>,
    #[serde(default)]
    pub stop: Option<Stop>,
    #[serde(default)]
    pub times: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Buy,
    Tell,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stop {
    Price(String),
    Dollars(String),
    Percent(String),
    TrailPercent(String),
    TrailDollars(String),
}

/// What ends the watching and the trade, whichever comes first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    Over(String),
    Under(String),
    Clock(String),
    Won(String),
    Lost(String),
    UpPercent(String),
    DownPercent(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Then {
    Sell,
    KeepStop,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Runs {
    #[default]
    Today,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Size {
    Shares(i64),
    Dollars(String),
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Account {
    #[serde(default)]
    pub mode: AccountMode,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AccountMode {
    #[default]
    Paper,
    Live,
}

/// The trading day a rule runs on, in New York's minutes: its close, and the end of its evening.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Day {
    pub midnight_ms: i64,
    pub close: u32,
    pub end: u32,
}

impl Day {
    pub fn ms(&self, min: u32) -> i64 {
        self.midnight_ms + i64::from(min) * 60_000
    }

    /// The last minute a bot may still be started for this day.
    pub fn last(&self) -> u32 {
        self.end - BEFORE_END
    }

    pub fn early(&self) -> bool {
        self.close < USUAL_CLOSE
    }

    pub fn before_close(&self) -> u32 {
        self.close - BEFORE_END
    }

    /// When a rule that names no time ends, if it starts at `from`.
    fn usual_end(&self, from: i64) -> u32 {
        if from < self.ms(self.before_close()) {
            self.before_close()
        } else {
            self.last()
        }
    }
}

/// The numbers and times in the typed words.
#[derive(Debug, Default)]
pub struct Said {
    /// Each as a number, a time, or both: "until 10" may be either.
    all: Vec<(Option<i128>, Vec<u32>)>,
    /// Those typed in digits: which of `all`, from where to where, and as they stand there.
    typed: Vec<(usize, usize, usize, String)>,
    sells: bool,
    /// The words speak of keeping the shares past the day.
    keeps: bool,
}

const NUMBER_WORDS: [(&str, i128); 15] = [
    ("once", 1),
    ("one", 1),
    ("twice", 2),
    ("two", 2),
    ("three", 3),
    ("four", 4),
    ("five", 5),
    ("six", 6),
    ("seven", 7),
    ("eight", 8),
    ("nine", 9),
    ("ten", 10),
    ("twenty", 20),
    ("fifty", 50),
    ("hundred", 100),
];

impl Said {
    pub fn of(words: &str) -> Self {
        let low = words.to_lowercase();
        let c: Vec<char> = low.chars().collect();
        let digit = |i: usize| c.get(i).is_some_and(char::is_ascii_digit);
        let mut said = Self {
            all: vec![],
            typed: vec![],
            sells: low.contains("sell"),
            keeps: ["overnight", "keep", "hold", "next day"]
                .iter()
                .any(|w| low.contains(w)),
        };
        let mut i = 0;
        while i < c.len() {
            let glued = i > 0 && (c[i - 1].is_alphanumeric() || c[i - 1] == '.');
            if glued || !(digit(i) || c[i] == '.' && digit(i + 1)) {
                i += 1;
                continue;
            }
            let from = i;
            let mut t = String::new();
            while digit(i) || (c.get(i) == Some(&',') && (1..=3).all(|n| digit(i + n))) {
                if c[i] != ',' {
                    t.push(c[i]);
                }
                i += 1;
            }
            let hour = t.parse::<u32>().ok().filter(|h| *h < 24);
            let minute = (c.get(i) == Some(&':') && digit(i + 1) && digit(i + 2))
                .then(|| c[i + 1..i + 3].iter().collect::<String>());
            if minute.is_some() {
                i += 3;
            } else if c.get(i) == Some(&'.') && digit(i + 1) {
                t.push('.');
                i += 1;
                while digit(i) {
                    t.push(c[i]);
                    i += 1;
                }
            }
            let to = i;
            let rest: String = c[i..].iter().take(12).collect();
            let rest = rest.trim_start();
            let next: String = rest.chars().take_while(|c| c.is_alphabetic()).collect();
            let half = ["am", "a.m", "pm", "p.m"]
                .iter()
                .position(|h| next == *h || h.contains('.') && rest.starts_with(h));
            let min = minute.as_ref().map_or(Some(0), |m| m.parse().ok());
            let mut clocks = vec![];
            if let Some((h, m)) = hour.zip(min).filter(|(_, m)| *m < 60)
                && !t.contains('.')
            {
                let (am, pm) = (h % 12 * 60 + m, (h % 12 + 12) * 60 + m);
                match half {
                    Some(0 | 1) => clocks.push(am),
                    Some(_) => clocks.push(pm),
                    None if h > 12 || h == 0 => clocks.push(h * 60 + m),
                    None => clocks.extend([am, pm]),
                }
            }
            if t.starts_with('.') {
                t.insert(0, '0');
            }
            // A bare 0 is neither a price nor a time.
            if minute.is_some() || half.is_some() || dec(&t).is_some() {
                let text = c[from..to].iter().collect();
                said.typed.push((said.all.len(), from, to, text));
            }
            let n = dec(&t).filter(|_| minute.is_none() && half.is_none());
            let n = n.map(|n| match next.as_str() {
                "cents" | "cent" | "c" => n / 100,
                "k" => n * 1000,
                _ if rest.starts_with('¢') => n / 100,
                _ => n,
            });
            said.all.push((n, clocks));
        }
        for w in low.split(|c: char| !c.is_alphabetic()) {
            if let Some((_, n)) = NUMBER_WORDS.iter().find(|(t, _)| *t == w) {
                said.all.push((Some(n * ONE), vec![]));
            }
            if w == "noon" {
                said.all.push((None, vec![720]));
            }
        }
        said
    }

    /// The numbers the rule holds nowhere, as they were typed. "3 40" and "3,40" can be 3.40, and
    /// 340 as well.
    pub fn unused(&self, r: &Rule) -> Vec<String> {
        let (prices, times) = r.numbers();
        let has = |v: i128| prices.contains(&v);
        let used = |i: usize| {
            let (n, clocks) = &self.all[i];
            n.is_some_and(|n| has(n) || has(n / 100)) || clocks.iter().any(|c| times.contains(c))
        };
        let mut out = vec![];
        let mut at = 0;
        while let Some((i, _, to, text)) = self.typed.get(at) {
            at += 1;
            let next = self.typed.get(at).filter(|(_, from, _, cents)| {
                let whole = |t: &str| t.bytes().all(|b| b.is_ascii_digit());
                *from == to + 1 && whole(text) && whole(cents) && cents.len() == 2
            });
            if let Some((j, _, _, cents)) = next {
                let one = dec(&format!("{text}.{cents}"));
                if one.is_some_and(has) || !used(*i) && !used(*j) {
                    at += 1;
                    if !one.is_some_and(has) {
                        out.push(format!("{text} {cents}"));
                    }
                    continue;
                }
            }
            if !used(*i) {
                out.push(text.clone());
            }
        }
        out
    }

    fn has(&self, t: &str) -> bool {
        dec(t).is_some_and(|v| self.all.iter().any(|(n, _)| *n == Some(v)))
    }

    fn has_clock(&self, t: &str) -> bool {
        minutes(t).is_some_and(|m| self.all.iter().any(|(_, c)| c.contains(&m)))
    }

    /// Whether every number and time in `other` is here too.
    pub fn holds(&self, other: &Said) -> bool {
        other.all.iter().all(|(n, clocks)| {
            self.all.iter().any(|(mine, times)| {
                n.is_some() && n == mine || clocks.iter().any(|c| times.contains(c))
            })
        })
    }
}

/// A symbol as the price sources write it: "$brk-b" is "BRK.B".
pub fn symbol(t: &str) -> String {
    let t = t.trim().trim_start_matches('$');
    t.to_ascii_uppercase().replace('-', ".")
}

/// Symbols that are ordinary words too, or that a hasty reading makes of one.
const WORDS: &str = " A AGO ALL AM AN AND ANY ARE AS AT BACK BE BIG BUY BY CAN CASH DAY DO EAT FAST FOR \
     FUN GAIN GO GOOD HAS HE HIGH HIT HOLD HOPE IF IN IT ITS KEY LIFE LOVE LOW MAN ME MORE MOVE MY NEW \
     NEXT NICE NO NOW OF OFF ON ONE OPEN OR OUT OVER PLAY PM PRICE REAL RIDE RUN SAY SEE SELL SHE \
     SHORT SO STAY STOCK STOP TELL THE TO TRADE TRUE TWO UNDER UP US VERY WATCH WAY WE WELL WHEN \
     WITH YOU ";

/// Whether the words name this stock, in capitals or not. One that is an ordinary word as well
/// counts only in capitals among words that are not, or as "$it".
pub fn names_stock(words: &str, stock: &str) -> bool {
    let word = WORDS.contains(&format!(" {stock} "));
    let loud = !words.contains(|c: char| c.is_ascii_lowercase());
    names(words, stock, |w| {
        !word || w.starts_with('$') || w == stock && !loud
    })
}

/// Whether the words, as the answer to "Which stock is it?", are this stock.
pub fn answers_stock(words: &str, stock: &str) -> bool {
    names(words, stock, |_| true)
}

fn names(words: &str, stock: &str, ok: impl Fn(&str) -> bool) -> bool {
    words
        .split(|c: char| !(c.is_ascii_alphanumeric() || ".-$".contains(c)))
        .map(|w| w.trim_matches(['.', '-']))
        .any(|w| symbol(w) == stock && ok(w))
}

/// A price made the usual way: "5" is "5.00". What is no price is left for the check.
fn tidy(p: &mut String) {
    if let Some(v) = dec(p) {
        *p = dec_text(v);
    }
}

impl Rule {
    pub fn buys(&self) -> bool {
        self.act.act == Kind::Buy
    }

    /// Every number in it, and every time in minutes.
    fn numbers(&self) -> (Vec<i128>, Vec<u32>) {
        let a = &self.act;
        let mut prices: Vec<Option<i128>> = vec![a.not_over.as_deref().and_then(dec)];
        let mut times = vec![];
        match &self.watch.when {
            When::Over(v) | When::Under(v) | When::UpPercent(v) | When::DownPercent(v) => {
                prices.push(dec(v))
            }
            When::Clock(t) => times.extend(minutes(t)),
        }
        if let Some(
            Stop::Price(v)
            | Stop::Dollars(v)
            | Stop::Percent(v)
            | Stop::TrailPercent(v)
            | Stop::TrailDollars(v),
        ) = &a.stop
        {
            prices.push(dec(v));
        }
        for e in &self.until {
            match e {
                End::Clock(t) => times.extend(minutes(t)),
                End::Over(v)
                | End::Under(v)
                | End::Won(v)
                | End::Lost(v)
                | End::UpPercent(v)
                | End::DownPercent(v) => prices.push(dec(v)),
            }
        }
        prices.push(a.times.map(|n| i128::from(n) * ONE));
        prices.push(match &self.size {
            Some(Size::Shares(n)) => Some(i128::from(*n) * ONE),
            Some(Size::Dollars(d)) => dec(d),
            None => None,
        });
        (prices.into_iter().flatten().collect(), times)
    }

    /// The form everyone else sees: a rule that only tells has no buy, size or sale in it.
    pub fn json(&self) -> Value {
        let mut v = json!(self);
        if !self.buys() {
            v["do"] = json!({"act": "tell"});
            if let Some(o) = v.as_object_mut() {
                o.remove("then");
                o.remove("size");
            }
        }
        v
    }

    /// Fills what is missing for that day and names it: the most it pays, how often, what it does
    /// at the end, and when that is.
    fn complete(&mut self, day: &Day, now_ms: i64) -> Vec<String> {
        let mut filled = vec![];
        self.watch.stock = symbol(&self.watch.stock);
        let mut starts = now_ms;
        match &mut self.watch.when {
            When::Over(p) | When::Under(p) => tidy(p),
            When::Clock(t) => {
                if let Some(m) = minutes(t) {
                    *t = clock_text(m);
                    starts = starts.max(day.ms(m));
                }
            }
            _ => {}
        }
        if self.buys() {
            if let (None, When::Over(p) | When::Under(p)) = (&self.act.not_over, &self.watch.when)
                && let Some(level) = dec(p)
            {
                self.act.not_over = Some(dec_text(tick(level + percent_of(level, ONE))));
                filled.push("do.not_over".to_string());
            }
            if let Some(p) = &mut self.act.not_over {
                tidy(p);
            }
            if let Some(Stop::Price(p) | Stop::Dollars(p) | Stop::TrailDollars(p)) =
                &mut self.act.stop
            {
                tidy(p);
            }
            if self.act.times.is_none() {
                self.act.times = Some(1);
                filled.push("do.times".to_string());
            }
        }
        for (i, e) in self.until.iter_mut().enumerate() {
            match e {
                End::Over(p) | End::Under(p) => tidy(p),
                End::Clock(t) => {
                    let Some(m) = minutes(t) else { continue };
                    let late = day.early() && m >= day.close;
                    *t = clock_text(if late { day.before_close() } else { m });
                    if late {
                        filled.push(format!("until.{i}"));
                    }
                }
                _ => {}
            }
        }
        if !self.until.iter().any(|e| matches!(e, End::Clock(_))) {
            filled.push(format!("until.{}", self.until.len()));
            let end = clock_text(day.usual_end(starts));
            self.until.push(End::Clock(end));
        }
        if self.buys() && self.then.is_none() {
            self.then = Some(Then::Sell);
            filled.push("then".to_string());
        }
        filled
    }

    /// Fills the gaps, and names them and every number the typed words do not have.
    pub fn from_words(mut self, said: &Said, day: &Day, now_ms: i64) -> (Self, Vec<String>) {
        let mut filled = self.complete(day, now_ms);
        let mut made = |path: String, ok: bool| {
            if !ok && !filled.contains(&path) {
                filled.push(path);
            }
        };
        let when = match &self.watch.when {
            When::Over(v) | When::Under(v) | When::UpPercent(v) | When::DownPercent(v) => {
                said.has(v)
            }
            When::Clock(t) => said.has_clock(t),
        };
        made("watch.when".into(), when);
        if let Some(p) = &self.act.not_over {
            made("do.not_over".into(), said.has(p));
        }
        if let Some(
            Stop::Price(v)
            | Stop::Dollars(v)
            | Stop::Percent(v)
            | Stop::TrailPercent(v)
            | Stop::TrailDollars(v),
        ) = &self.act.stop
        {
            made("do.stop".into(), said.has(v));
        }
        if let Some(n) = self.act.times {
            made("do.times".into(), said.has(&n.to_string()));
        }
        for (i, e) in self.until.iter().enumerate() {
            let ok = match e {
                End::Clock(t) => said.has_clock(t),
                End::Over(v)
                | End::Under(v)
                | End::Won(v)
                | End::Lost(v)
                | End::UpPercent(v)
                | End::DownPercent(v) => said.has(v),
            };
            made(format!("until.{i}"), ok);
        }
        match self.then {
            Some(Then::Sell) => made("then".into(), said.sells),
            Some(Then::KeepStop) => made("then".into(), said.keeps),
            None => {}
        }
        match &self.size {
            Some(Size::Shares(n)) => made("size".into(), said.has(&n.to_string())),
            Some(Size::Dollars(d)) => made("size".into(), said.has(d)),
            None => {}
        }
        (self, filled)
    }

    /// The same rule changed by hand: what was filled in and is still the same stays marked.
    pub fn from_hand(
        mut self,
        old: &Rule,
        was: &[String],
        day: &Day,
        now_ms: i64,
    ) -> (Self, Vec<String>) {
        let marked = |p: &str| was.iter().any(|w| w == p);
        // A limit filled in for another price is worked out again.
        let limit = |r: &Rule| r.act.not_over.as_deref().and_then(dec);
        let moved = self.watch.when != old.watch.when;
        if moved && marked("do.not_over") && limit(&self) == limit(old) {
            self.act.not_over = None;
        }
        let mut filled = self.complete(day, now_ms);
        let mut keep = |path: String, before: String, same: bool| {
            if same && marked(&before) && !filled.contains(&path) {
                filled.push(path);
            }
        };
        let same = [
            ("watch.when", self.watch.when == old.watch.when),
            ("do.not_over", self.act.not_over == old.act.not_over),
            ("do.stop", self.act.stop == old.act.stop),
            ("do.times", self.act.times == old.act.times),
            ("then", self.then == old.then),
            ("size", self.size == old.size),
        ];
        for (p, same) in same {
            keep(p.into(), p.into(), same);
        }
        for (i, e) in self.until.iter().enumerate() {
            if let Some(j) = old.until.iter().position(|o| o == e) {
                keep(format!("until.{i}"), format!("until.{j}"), true);
            }
        }
        (self, filled)
    }

    /// The rule as it starts: an end the program filled in for another day is worked out again.
    pub fn at_start(
        mut self,
        was: &[String],
        same_day: bool,
        day: &Day,
        now_ms: i64,
    ) -> (Self, Vec<String>) {
        let old = self.clone();
        let gone = |i: usize, e: &End| {
            let End::Clock(t) = e else { return false };
            let passed = minutes(t).is_some_and(|m| day.ms(m) <= now_ms);
            was.contains(&format!("until.{i}")) && (!same_day || passed)
        };
        let ends = std::mem::take(&mut self.until);
        self.until = (ends.into_iter().enumerate())
            .filter(|(i, e)| !gone(*i, e))
            .map(|(_, e)| e)
            .collect();
        self.from_hand(&old, was, day, now_ms)
    }

    /// The minute it ends at the latest.
    pub fn ends_at(&self) -> Option<u32> {
        let clocks = self.until.iter().filter_map(|e| match e {
            End::Clock(t) => minutes(t),
            _ => None,
        });
        clocks.min()
    }

    /// The price it waits for; none for a clock, or while yesterday's close is not known.
    pub fn line(&self, prev_close: Option<i128>) -> Option<Line> {
        let of_close = |p: &str, up: bool| {
            let (close, p) = (prev_close?, percent_of(prev_close?, dec(p)?));
            Some(if up { close + p } else { close - p })
        };
        let (level, over) = match &self.watch.when {
            When::Over(p) => (dec(p)?, true),
            When::Under(p) => (dec(p)?, false),
            When::UpPercent(p) => (of_close(p, true)?, true),
            When::DownPercent(p) => (of_close(p, false)?, false),
            When::Clock(_) => return None,
        };
        Some(Line { level, over })
    }

    /// The most a buy may pay, over the level or, without one, over the ask it sees.
    pub fn limit(&self, over: i128) -> i128 {
        let typed = self.act.not_over.as_deref().and_then(dec);
        typed.unwrap_or_else(|| tick(over + percent_of(over, ONE)))
    }

    /// Nothing, or why it cannot be a rule, in one line.
    pub fn check(&self, day: &Day, now_ms: i64) -> Result<(), String> {
        let s = &self.watch.stock;
        let part = |p: &str| !p.is_empty() && p.bytes().all(|b| b.is_ascii_uppercase());
        let (root, class) = s.split_once('.').unwrap_or((s, "A"));
        if !part(root) || root.len() > 5 || !part(class) || class.len() > 3 {
            return Err(format!("{s} is not a stock's symbol."));
        }
        let price = |p: &str| dec(p).ok_or_else(|| format!("{p} is not a price."));
        let share = |p: &str| {
            let v = dec(p).ok_or_else(|| format!("{p} is not a percent."))?;
            if v >= 1000 * ONE {
                return Err(format!("{p}% is too much."));
            }
            Ok(v)
        };
        let less = |p: &str| match share(p)? {
            v if v >= 100 * ONE => Err(format!("{p}% down is the whole price.")),
            v => Ok(v),
        };
        let time = |t: &str| {
            let m = minutes(t).ok_or_else(|| format!("{t} is not a time."))?;
            if m >= day.end {
                let end = clock_words(day.end);
                return Err(format!("A bot's day ends at {end}, New York time."));
            }
            if day.ms(m) <= now_ms {
                return Err(format!("{} has passed.", clock_words(m)));
            }
            Ok(m)
        };
        let mut from = None;
        let level = match &self.watch.when {
            When::Over(p) | When::Under(p) => Some(price(p)?),
            When::UpPercent(p) => share(p).map(|_| None)?,
            When::DownPercent(p) => less(p).map(|_| None)?,
            When::Clock(t) => {
                from = Some(time(t)?);
                None
            }
        };
        for e in &self.until {
            match e {
                End::Clock(t) => {
                    let m = time(t)?;
                    if let Some(f) = from.filter(|f| m <= *f) {
                        let (m, f) = (clock_words(m), clock_words(f));
                        return Err(format!("It would end at {m}, before it begins at {f}."));
                    }
                }
                End::Over(p) | End::Under(p) => {
                    let v = price(p)?;
                    let (over, buys) = (matches!(e, End::Over(_)), self.buys());
                    if let Some(l) = level.filter(|l| buys && if over { v <= *l } else { v >= *l })
                    {
                        let side = if over { "over" } else { "under" };
                        return Err(format!(
                            "It ends at {}, which is not {side} the buy at {}.",
                            price_words(v),
                            price_words(l)
                        ));
                    }
                }
                End::Won(_) | End::Lost(_) | End::UpPercent(_) | End::DownPercent(_)
                    if !self.buys() =>
                {
                    return Err("It only tells, so nothing can be won or lost.".into());
                }
                End::Won(d) | End::Lost(d) => {
                    price(d)?;
                }
                End::UpPercent(p) => {
                    share(p)?;
                }
                End::DownPercent(p) => {
                    less(p)?;
                }
            }
        }
        let a = &self.act;
        if !self.buys() {
            let more = a.not_over.is_some() || a.stop.is_some() || a.times.is_some();
            if more || self.size.is_some() || self.then == Some(Then::KeepStop) {
                return Err("It only tells, so it has no stop, size or limit.".into());
            }
            return Ok(());
        }
        if let Some(p) = &a.not_over {
            let most = price(p)?;
            let over = matches!(self.watch.when, When::Over(_));
            if let Some(l) = level.filter(|l| over && most <= *l) {
                return Err(format!(
                    "It buys over {} and may pay {} at most, so it could never buy.",
                    price_words(l),
                    price_words(most)
                ));
            }
        }
        match &a.stop {
            Some(Stop::Price(p)) => {
                let v = price(p)?;
                let at = level.or(a.not_over.as_deref().and_then(dec));
                if let Some(l) = at.filter(|l| v >= *l) {
                    return Err(format!(
                        "The stop at {} is not under the buy at {}.",
                        price_words(v),
                        price_words(l)
                    ));
                }
            }
            Some(Stop::Dollars(p) | Stop::TrailDollars(p)) => {
                let v = price(p)?;
                if let Some(l) = level.filter(|l| v >= *l) {
                    return Err(format!(
                        "A stop {} under a buy at {} is no stop.",
                        price_words(v),
                        price_words(l)
                    ));
                }
            }
            Some(Stop::Percent(p) | Stop::TrailPercent(p)) => {
                less(p)?;
            }
            None if self.then == Some(Then::KeepStop) => {
                return Err("There is no stop to keep at the end.".into());
            }
            None => {}
        }
        if !(1..=MOST_TIMES).contains(&a.times.unwrap_or(1)) {
            return Err(format!("It can buy 1 to {MOST_TIMES} times."));
        }
        match &self.size {
            Some(Size::Shares(n)) if !(1..=1_000_000).contains(n) => {
                Err(format!("{n} is not a number of shares."))
            }
            Some(Size::Dollars(d)) => price(d).map(|_| ()),
            _ => Ok(()),
        }
    }
}

/// One look at a stock, at a time.
#[derive(Debug, Clone, Default)]
pub struct Look {
    pub at: i64,
    pub ask: Option<i128>,
    pub bid: Option<i128>,
    pub last: Option<i128>,
    /// When `last` traded: seen again, it is still one trade.
    pub last_ms: Option<i64>,
    /// Where the prices are from: two sources can tell of one trade.
    pub src: &'static str,
    /// The price can be trusted alone.
    pub sure: bool,
    /// Bid and ask are far apart, so the bid alone says little.
    pub wide: bool,
    /// An ask near enough to the bid that a stop may go by it, also without a trade.
    pub offer: Option<i128>,
    pub halted: bool,
    pub halts_read: bool,
}

/// One trade as one source tells of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Print {
    src: &'static str,
    ms: i64,
    price: i128,
}

impl Print {
    fn of(l: &Look) -> Option<Self> {
        let (price, ms) = l.last.zip(l.last_ms)?;
        Some(Self {
            src: l.src,
            ms,
            price,
        })
    }

    /// Whether this is `first` seen again, as the stops tell it: from one source it has the same
    /// time, from another a time not clearly later and the same price to the cent.
    fn again(&self, first: &Print) -> bool {
        if self.src == first.src {
            return self.ms == first.ms;
        }
        let near = (self.price - first.price).abs() < ONE / 100;
        near && self.ms - first.ms <= SAME_TRADE_MS
    }
}

/// A first reading: when, and with which trade beside it.
type First = (i64, Option<Print>);

/// Whether something is there for the second time, `TWICE_MS` apart. `alone`: this look says so
/// without its last trade; otherwise one trade seen again is still the first reading.
fn twice(first: &mut Option<First>, there: bool, alone: bool, l: &Look) -> bool {
    if !there {
        *first = None;
        return false;
    }
    let print = Print::of(l);
    let (since, was) = *first.get_or_insert((l.at, print));
    let same = !alone && print.zip(was).is_some_and(|(p, w)| p.again(&w));
    l.at - since >= TWICE_MS && !same
}

/// What a stop goes by, and the trade that rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Low {
    pub price: i128,
    print: Option<Print>,
}

impl Low {
    /// Whether both are one trade.
    pub fn same(&self, other: &Low) -> bool {
        self.print
            .zip(other.print)
            .is_some_and(|(a, b)| a.again(&b))
    }
}

impl Look {
    /// What a stop goes by: the bid, or with a wide quote the last trade where that is higher.
    /// Without a bid it is the last trade.
    pub fn low(&self) -> Option<Low> {
        let trade = self.last.filter(|_| self.wide || self.bid.is_none());
        Some(Low {
            price: self.bid.max(trade)?,
            print: Print::of(self).filter(|_| trade.is_some()),
        })
    }
}

/// A price to be crossed, upwards or downwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub level: i128,
    pub over: bool,
}

impl Line {
    fn past(&self, p: i128) -> bool {
        if self.over {
            p > self.level
        } else {
            p < self.level
        }
    }

    /// The side of the quote that is past the line last.
    fn front(&self, l: &Look) -> Option<i128> {
        if self.over { l.bid } else { l.ask }
    }

    /// Whether the quote alone is past it.
    fn quoted(&self, l: &Look) -> bool {
        self.front(l).is_some_and(|p| self.past(p))
    }

    /// Whether the price is past it. None where the last trade and the quote do not agree.
    fn side(&self, l: &Look) -> Option<bool> {
        let past = |p: i128| self.past(p);
        let back = if self.over { l.ask } else { l.bid };
        let front = self.quoted(l);
        match l.last {
            Some(t) if past(t) => back.is_none_or(past).then_some(true),
            Some(_) => (!front).then_some(false),
            None if front => Some(true),
            None => back.is_some_and(|p| !past(p)).then_some(false),
        }
    }
}

/// Why a crossing has to be seen from its beginning again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Again {
    Start,
    Restart,
    Gap,
    Halt,
    /// It went off, so the next one is a new crossing.
    Fired,
}

/// What has been seen of one rule's price so far.
#[derive(Debug, Clone)]
pub struct Eye {
    /// When it was last on this side of the line.
    near: Option<i64>,
    /// The first reading past it.
    far: Option<First>,
    seen: Option<i64>,
    again: Again,
    past: bool,
}

impl Eye {
    pub fn new(why: Again) -> Self {
        Self {
            near: None,
            far: None,
            seen: None,
            again: why,
            past: false,
        }
    }

    /// The price is past the line already, so it waits for the next crossing; and since what.
    pub fn waits(&self) -> Option<Again> {
        (self.near.is_none() && self.past).then_some(self.again)
    }

    /// Some when the line is crossed: both sides seen with no gap between, the far one twice. It
    /// gives the time of the near side.
    pub fn crossed(&mut self, line: &Line, l: &Look) -> Option<i64> {
        if l.halted {
            *self = Self::new(Again::Halt);
            return None;
        }
        if !l.sure {
            return None;
        }
        let gap = self.seen.is_some_and(|t| l.at - t > GAP_MS);
        if gap && self.near.is_some() {
            *self = Self::new(Again::Gap);
        }
        self.seen = Some(l.at);
        match line.side(l)? {
            false => (self.near, self.far, self.past) = (Some(l.at), None, false),
            true => {
                self.past = true;
                let near = self.near?;
                if twice(&mut self.far, true, line.quoted(l), l) {
                    *self = Self::new(Again::Fired);
                    self.seen = Some(l.at);
                    return Some(near);
                }
            }
        }
        None
    }
}

/// What a clock time is at `now`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hour {
    Before,
    Now,
    Gone,
}

pub fn hour(day: &Day, min: u32, now_ms: i64) -> Hour {
    match now_ms - day.ms(min) {
        ..0 => Hour::Before,
        0..LATE_MS => Hour::Now,
        _ => Hour::Gone,
    }
}

/// What a buy that went off can do at this look.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum View {
    Buy { ask: i128, limit: i128 },
    Wait(&'static str),
    Over(String),
}

pub fn view(rule: &Rule, line: Option<&Line>, l: &Look) -> View {
    if l.halted {
        return View::Over("it was halted before a clear price".into());
    }
    if !l.sure {
        return View::Wait("no clear price");
    }
    if let Some(line) = line.filter(|line| line.side(l) == Some(false)) {
        let side = if line.over { "under" } else { "over" };
        let level = price_words(line.level);
        return View::Over(format!("it was back {side} {level} before a clear price"));
    }
    let Some(ask) = l.ask else {
        return View::Wait("no real ask");
    };
    let limit = rule.limit(line.map_or(ask, |l| l.level));
    if ask > limit {
        let (ask, limit) = (price_words(ask), price_words(limit));
        return View::Over(format!("it ran past your limit, {ask} against {limit}"));
    }
    let target = |e: &End| match e {
        End::Over(p) => dec(p),
        _ => None,
    };
    if let Some(t) = rule.until.iter().filter_map(target).find(|t| ask >= *t) {
        let (ask, t) = (price_words(ask), price_words(t));
        return View::Over(format!("it ran past your target, {ask} against {t}"));
    }
    let stop = Held::new(ask, 1, ask).stop_at(rule);
    let low = l.low().map_or(ask, |low| low.price);
    if let Some((p, s)) = Some(low).zip(stop).filter(|(p, s)| p <= s) {
        let (p, s) = (price_words(p), price_words(s));
        return View::Over(format!("it is at your stop already, {p} against {s}"));
    }
    if !l.halts_read {
        return View::Wait("the halt list cannot be read");
    }
    View::Buy { ask, limit }
}

/// The user's four numbers for all bots together.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Numbers {
    pub money: i128,
    pub risk: i128,
    pub day_loss: i128,
    pub at_once: i64,
}

/// Which number the shares come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum By {
    Risk,
    Money,
    Left,
    Typed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shares {
    pub n: i64,
    pub by: By,
    pub cost: i128,
    /// What is lost at the stop; the whole cost without one.
    pub risk: i128,
}

/// How far under a buy at `at` the stop is; the whole price without one.
fn stop_gap(rule: &Rule, at: i128) -> i128 {
    let v = |t: &str| dec(t).unwrap_or(0);
    let gap = match &rule.act.stop {
        Some(Stop::Price(p)) => at - v(p),
        Some(Stop::Dollars(d) | Stop::TrailDollars(d)) => v(d),
        Some(Stop::Percent(p) | Stop::TrailPercent(p)) => percent_of(at, v(p)),
        None => at,
    };
    gap.clamp(1, at.max(1))
}

pub fn shares(rule: &Rule, n: &Numbers, limit: i128, in_use: i128) -> Shares {
    let gap = stop_gap(rule, limit);
    let limit = limit.max(1);
    match &rule.size {
        Some(Size::Shares(n)) => counted(i128::from(*n), By::Typed, limit, gap),
        Some(Size::Dollars(d)) => counted(dec(d).unwrap_or(0) / limit, By::Typed, limit, gap),
        None => full_size(n, limit, gap, in_use),
    }
}

/// The shares the user's own numbers allow for a buy at `limit` with its stop `gap` under it.
pub fn full_size(n: &Numbers, limit: i128, gap: i128, in_use: i128) -> Shares {
    let (limit, gap) = (limit.max(1), gap.max(1));
    let each = n.money / i128::from(n.at_once.max(1));
    let all = [
        (n.risk / gap, By::Risk),
        (each / limit, By::Money),
        ((n.money - in_use).max(0) / limit, By::Left),
    ];
    let (n, by) = all.into_iter().min_by_key(|(n, _)| *n).unwrap_or(all[0]);
    counted(n, by, limit, gap)
}

fn counted(n: i128, by: By, limit: i128, gap: i128) -> Shares {
    let n = n.min(i128::from(i64::MAX));
    Shares {
        n: n as i64,
        by,
        cost: limit * n,
        risk: gap * n,
    }
}

/// A pretend trade that is followed to its end.
#[derive(Debug, Clone)]
pub struct Held {
    pub in_price: i128,
    pub shares: i64,
    /// The highest bid so far that was seen twice: a trailing stop follows it.
    pub high: i128,
    before: Option<i128>,
    /// When a look last said anything of it.
    seen: Option<i64>,
    /// The first reading at the stop, and at each end.
    runs: Vec<Option<First>>,
    /// The stop it reached while nobody was bidding: it goes out at the next bid.
    hit: Option<i128>,
}

/// What ended a trade: the user, its stop, or an end of the rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    User,
    Stop(i128),
    End(End),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Sell {
        price: i128,
        why: Why,
    },
    /// The rule is over and its stop is kept.
    Keep(End),
    /// The stop is reached, and there is no bid to go out at.
    NoBid(i128),
}

impl Held {
    pub fn new(in_price: i128, shares: i64, high: i128) -> Self {
        Self {
            in_price,
            shares,
            high,
            before: None,
            seen: None,
            runs: vec![],
            hit: None,
        }
    }

    pub fn result(&self, at: i128) -> i128 {
        (at - self.in_price) * i128::from(self.shares)
    }

    pub fn stop_at(&self, rule: &Rule) -> Option<i128> {
        let v = |t: &str| dec(t).unwrap_or(0);
        Some(tick(match rule.act.stop.as_ref()? {
            Stop::Price(p) => v(p),
            Stop::Dollars(d) => self.in_price - v(d),
            Stop::Percent(p) => self.in_price - percent_of(self.in_price, v(p)),
            Stop::TrailDollars(d) => self.high - v(d),
            Stop::TrailPercent(p) => self.high - percent_of(self.high, v(p)),
        }))
    }

    /// Whether that end is reached at this price.
    fn at_end(&self, e: &End, bid: i128) -> bool {
        let v = |t: &str| dec(t).unwrap_or(0);
        let of_buy = |p: &str| percent_of(self.in_price, v(p));
        match e {
            End::Over(p) => bid >= v(p),
            End::Under(p) => bid < v(p),
            End::Won(d) => self.result(bid) >= v(d),
            End::Lost(d) => self.result(bid) <= -v(d),
            End::UpPercent(p) => bid - self.in_price >= of_buy(p),
            End::DownPercent(p) => self.in_price - bid >= of_buy(p),
            End::Clock(_) => false,
        }
    }

    /// One look. `kept`: the rule is over and only the stop counts. `now`: the user ended it.
    /// A price counts when it was there twice; a time and the user need only a price to go out at.
    pub fn follow(
        &mut self,
        rule: &Rule,
        kept: bool,
        now: bool,
        day: &Day,
        l: &Look,
    ) -> Option<Out> {
        if l.halted {
            (self.before, self.runs) = (None, vec![]);
            return None;
        }
        // An ask at the stop or under it needs no trade beside it.
        let offered = (self.stop_at(rule).zip(l.offer)).is_some_and(|(s, ask)| ask <= s);
        if !(l.sure || offered) {
            return None;
        }
        let low = l.low()?;
        if self.seen.is_some_and(|t| l.at - t > LOST_MS) {
            (self.before, self.runs) = (None, vec![]);
        }
        self.seen = Some(l.at);
        let sure = l.bid.filter(|_| l.sure);
        if let Some(bid) = sure {
            self.high = self.high.max(self.before.map_or(self.high, |b| b.min(bid)));
            self.before = sure;
        }
        self.runs.resize(rule.until.len() + 1, None);
        let alone = low.print.is_none();
        let stop = self.stop_at(rule);
        let at_stop = offered || stop.is_some_and(|s| low.price <= s);
        let stopped = twice(&mut self.runs[0], at_stop, offered || alone, l);
        let Some(bid) = l.bid else {
            let new = stop.filter(|_| stopped && self.hit.is_none())?;
            self.hit = Some(new);
            return Some(Out::NoBid(new));
        };
        let sell = |why| Some(Out::Sell { price: bid, why });
        if now && sure.is_some() {
            return sell(Why::User);
        }
        if let Some(s) = self.hit {
            return sell(Why::Stop(s));
        }
        let mut runs = std::mem::take(&mut self.runs);
        let mut over = None;
        for (i, e) in rule
            .until
            .iter()
            .enumerate()
            .filter(|_| !kept && sure.is_some())
        {
            let time = |t: &str| minutes(t).is_some_and(|m| day.ms(m) <= l.at);
            let there = matches!(e, End::Clock(t) if time(t));
            let down = matches!(e, End::Under(_) | End::Lost(_) | End::DownPercent(_));
            let reached = self.at_end(e, if down { low.price } else { bid });
            if twice(&mut runs[i + 1], reached, !down || alone, l) || there {
                over = over.or(Some(e));
            }
        }
        self.runs = runs;
        match (stop.filter(|_| stopped), over) {
            (Some(s), _) => sell(Why::Stop(s)),
            (None, Some(e)) if rule.then == Some(Then::KeepStop) => Some(Out::Keep(e.clone())),
            (None, Some(e)) => sell(Why::End(e.clone())),
            (None, None) => None,
        }
    }
}

/// Which price ends the watching before anything was bought. A target of a buy on the way down is
/// over the price from the start, so it ends only the trade.
#[derive(Debug, Clone, Default)]
pub struct Ends(Vec<(bool, Option<First>)>);

impl Ends {
    pub fn ended<'a>(&mut self, rule: &'a Rule, l: &Look) -> Option<&'a End> {
        self.0.resize(rule.until.len(), (false, None));
        if l.halted || !l.sure {
            return None;
        }
        let down = matches!(rule.watch.when, When::Under(_) | When::DownPercent(_));
        let target = down && rule.buys();
        for (e, (near, first)) in rule.until.iter().zip(&mut self.0) {
            let (p, over) = match e {
                End::Over(p) if !target => (p, true),
                End::Under(p) => (p, false),
                _ => continue,
            };
            let line = Line {
                level: dec(p)?,
                over,
            };
            match line.side(l) {
                Some(false) => (*near, *first) = (true, None),
                Some(true) if *near && twice(first, true, line.quoted(l), l) => return Some(e),
                _ => {}
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: Day = Day {
        midnight_ms: 0,
        close: 960,
        end: 1200,
    };
    /// A day that closes at 1:00 PM.
    const SHORT: Day = Day {
        midnight_ms: 0,
        close: 780,
        end: 1020,
    };
    const TEN: i64 = 600 * 60_000;

    fn rule(v: Value) -> Rule {
        serde_json::from_value(v).unwrap()
    }

    fn first() -> Rule {
        rule(json!({
            "watch": {"stock": "QMVR", "when": {"over": "5.00"}},
            "do": {"act": "buy", "stop": {"price": "4.80"}},
            "until": [{"over": "5.60"}]
        }))
    }

    const FIRST: &str = "Hey bot, watch QMVR. If it trades over $5.00, buy with a stop at $4.80, until it hits $5.60.";

    fn d(t: &str) -> i128 {
        dec(t).unwrap()
    }

    fn done(r: Rule, words: &str) -> (Rule, Vec<String>) {
        r.from_words(&Said::of(words), &DAY, TEN)
    }

    #[test]
    fn decimals_are_exact_and_nothing_else_is_one() {
        assert_eq!(dec("0.40"), Some(400_000_000));
        assert_eq!(dec_text(d("5")), "5.00");
        assert_eq!(dec_text(d("0.1234")), "0.1234");
        assert_eq!(dec_text(-d("12.8")), "-12.80");
        for bad in [
            "",
            "0",
            "0.00",
            "-1",
            "+1",
            "1e3",
            ".5",
            "5 ",
            "1,000",
            "NaN",
            "1.0000000001",
        ] {
            assert_eq!(dec(bad), None, "{bad}");
        }
        assert_eq!(money_words(d("404")), "$404");
        assert_eq!(result_words(d("12.8")), "+$12.80");
        assert_eq!(result_words(-d("45")), "-$45");
        assert_eq!(clock_words(945), "3:45 PM");
        assert_eq!(
            (clock_words(0), clock_words(720)),
            ("12:00 AM".into(), "12:00 PM".into())
        );
        assert_eq!(
            (minutes("09:05"), minutes("24:00"), minutes("9:5")),
            (Some(545), None, None)
        );
    }

    #[test]
    fn the_first_sentence_is_filled_in_and_says_what_was() {
        let (r, filled) = done(first(), FIRST);
        assert_eq!(
            r.json(),
            json!({
                "watch": {"stock": "QMVR", "when": {"over": "5.00"}},
                "do": {"act": "buy", "not_over": "5.05", "stop": {"price": "4.80"}, "times": 1},
                "until": [{"over": "5.60"}, {"clock": "15:45"}],
                "then": "sell", "runs": "today", "size": null, "account": {"mode": "paper"}
            })
        );
        assert_eq!(filled, ["do.not_over", "do.times", "until.1", "then"]);
        assert_eq!(r.check(&DAY, TEN), Ok(()));
    }

    #[test]
    fn a_number_the_words_do_not_have_is_marked_as_filled_in() {
        let said =
            Said::of("buy 1,500 of it over $5, 40 cents under, give up at 10:30 or 2 pm, .5%");
        for yes in ["1500", "5.00", "0.40", "0.5"] {
            assert!(said.has(yes), "{yes}");
        }
        for no in ["40", "10", "2", "30"] {
            assert!(!said.has(no), "{no}");
        }
        for (t, has) in [
            ("10:30", true),
            ("22:30", true),
            ("14:00", true),
            ("02:00", false),
        ] {
            assert_eq!(said.has_clock(t), has, "{t}");
        }
        assert!(said.holds(&Said::of("40 cents at 10:30")));
        assert!(!said.holds(&Said::of("over $5.12")));

        let mut r = first();
        r.act.stop = Some(Stop::Percent("7".into()));
        r.watch.when = When::Over("5.10".into());
        let (_, filled) = done(r, FIRST);
        assert!(filled.contains(&"do.stop".to_string()), "{filled:?}");
        assert!(filled.contains(&"watch.when".to_string()), "{filled:?}");
        assert!(names_stock("Tell me if plmf goes", "PLMF"));
        assert!(!names_stock("Tell me if PLMFX goes", "PLMF"));
    }

    #[test]
    fn an_unknown_field_is_refused_at_every_level() {
        let good = json!({
            "watch": {"stock": "QMVR", "when": {"over": "5.00"}},
            "do": {"act": "buy", "stop": {"price": "4.80"}},
            "until": [{"over": "5.60"}], "size": {"shares": 5}, "account": {"mode": "live"}
        });
        assert!(serde_json::from_value::<Rule>(good.clone()).is_ok());
        for at in [
            "",
            "/watch",
            "/watch/when",
            "/do",
            "/do/stop",
            "/until/0",
            "/size",
            "/account",
        ] {
            let mut bad = good.clone();
            let o = bad.pointer_mut(at).unwrap().as_object_mut().unwrap();
            o.insert("clock".into(), json!("10:30"));
            assert!(serde_json::from_value::<Rule>(bad).is_err(), "{at}");
        }
        let mut number = good.clone();
        number["watch"]["when"] = json!({"over": 5.0});
        assert!(serde_json::from_value::<Rule>(number).is_err());
        let mut every_day = good;
        every_day["runs"] = json!("every_day");
        assert!(serde_json::from_value::<Rule>(every_day).is_err());
    }

    #[test]
    fn a_rule_that_only_tells_has_no_buy_in_it() {
        let r = rule(
            json!({"watch": {"stock": "PLMF", "when": {"over": "11"}}, "do": {"act": "tell"}}),
        );
        let (r, filled) = done(r, "Tell me if PLMF goes back over $11, don't buy.");
        assert_eq!(
            r.json(),
            json!({
                "watch": {"stock": "PLMF", "when": {"over": "11.00"}}, "do": {"act": "tell"},
                "until": [{"clock": "15:45"}], "runs": "today", "account": {"mode": "paper"}
            })
        );
        assert_eq!(filled, ["until.0"]);
        assert_eq!(r.check(&DAY, TEN), Ok(()));
        let again: Rule = serde_json::from_value(r.json()).unwrap();
        assert_eq!(again, r);
    }

    #[test]
    fn a_rule_that_cannot_work_is_refused_in_words() {
        let no = |change: &dyn Fn(&mut Rule), part: &str| {
            let (mut r, _) = done(first(), FIRST);
            change(&mut r);
            let e = r.check(&DAY, TEN).unwrap_err();
            assert!(e.contains(part), "{e}");
        };
        no(&|r| r.watch.stock = "QM VR".into(), "not a stock's symbol");
        no(
            &|r| r.watch.when = When::Over("0".into()),
            "0 is not a price",
        );
        no(
            &|r| r.act.stop = Some(Stop::Price("5.00".into())),
            "not under the buy",
        );
        no(
            &|r| r.act.stop = Some(Stop::Dollars("6".into())),
            "is no stop",
        );
        no(
            &|r| r.act.stop = Some(Stop::TrailPercent("100".into())),
            "the whole price",
        );
        no(&|r| r.act.not_over = Some("4.90".into()), "could never buy");
        no(
            &|r| r.until[0] = End::Over("4.90".into()),
            "not over the buy",
        );
        no(
            &|r| r.until[1] = End::Clock("09:59".into()),
            "9:59 AM has passed",
        );
        no(
            &|r| r.until[1] = End::Clock("20:30".into()),
            "ends at 8:00 PM",
        );
        no(&|r| r.act.times = Some(0), "1 to 20 times");
        no(&|r| r.size = Some(Size::Shares(0)), "number of shares");
        no(
            &|r| {
                r.watch.when = When::Clock("15:50".into());
                r.act.stop = None;
                r.until = vec![End::Clock("15:45".into())];
            },
            "before it begins at 3:50 PM",
        );
    }

    #[test]
    fn a_time_after_an_early_close_comes_before_it() {
        let with = |t: &str, day: &Day| {
            let mut r = first();
            r.until = vec![End::Clock(t.into())];
            r.from_words(&Said::of("until 3:45 or 3:55 or noon"), day, TEN)
        };
        let (r, filled) = with("15:45", &SHORT);
        assert_eq!(r.until, [End::Clock("12:45".into())]);
        assert!(filled.contains(&"until.0".to_string()));
        assert_eq!(with("12:00", &SHORT).0.until, [End::Clock("12:00".into())]);
        let (r, filled) = with("15:55", &DAY);
        assert_eq!(r.until, [End::Clock("15:55".into())]);
        assert!(!filled.contains(&"until.0".to_string()));
        // Nothing typed: 15 minutes before the close, or before the evening ends after that.
        let end = |day: &Day, at: u32| {
            let r = first().from_words(&Said::of(FIRST), day, day.ms(at)).0;
            r.ends_at().unwrap()
        };
        assert_eq!((end(&DAY, 600), end(&DAY, 946)), (945, 1185));
        assert_eq!((end(&SHORT, 600), end(&SHORT, 800)), (765, 1005));
    }

    #[test]
    fn a_number_changed_by_hand_is_no_longer_filled_in() {
        let (old, was) = done(first(), FIRST);
        let mut new = old.clone();
        new.act.not_over = Some("5.10".into());
        new.until.insert(0, End::Lost("15".into()));
        let (new, filled) = new.from_hand(&old, &was, &DAY, TEN);
        assert_eq!(filled, ["do.times", "then", "until.2"]);
        assert_eq!(new.act.not_over.as_deref(), Some("5.10"));
        // Started on a short day, its filled-in end moves and a typed one would not.
        let (r, _) = new.clone().at_start(&filled, false, &SHORT, TEN);
        assert_eq!(r.ends_at(), Some(765));
        let (r, _) = new.at_start(&filled, true, &DAY, DAY.ms(950));
        assert_eq!(r.ends_at(), Some(1185));
    }

    /// One look with a cent between bid and ask, and a trade of its own at the bid.
    fn at(ms: i64, p: &str) -> Look {
        Look {
            at: ms,
            bid: Some(d(p)),
            ask: Some(d(p) + ONE / 100),
            last: Some(d(p)),
            last_ms: Some(ms),
            src: "first",
            sure: true,
            wide: false,
            offer: Some(d(p) + ONE / 100),
            halted: false,
            halts_read: true,
        }
    }

    const FIVE: Line = Line {
        level: 5 * ONE,
        over: true,
    };

    #[test]
    fn a_crossing_needs_both_sides_and_the_far_one_twice() {
        let mut e = Eye::new(Again::Start);
        assert_eq!(e.crossed(&FIVE, &at(0, "4.98")), None);
        assert_eq!(e.crossed(&FIVE, &at(3_000, "5.02")), None);
        assert_eq!(
            e.crossed(&FIVE, &at(4_000, "5.02")),
            None,
            "only a second later"
        );
        assert_eq!(e.crossed(&FIVE, &at(6_000, "5.03")), Some(0));
        // It went off: over the line still is no new crossing.
        assert_eq!(e.crossed(&FIVE, &at(9_000, "5.04")), None);
        assert_eq!(e.crossed(&FIVE, &at(12_000, "5.04")), None);
        assert_eq!(e.waits(), Some(Again::Fired));
        let under = Line {
            over: false,
            ..FIVE
        };
        let mut e = Eye::new(Again::Start);
        for (ms, p, want) in [
            (0, "5.02", None),
            (3_000, "4.98", None),
            (6_000, "4.98", Some(0)),
        ] {
            assert_eq!(e.crossed(&under, &at(ms, p)), want, "{p}");
        }
    }

    #[test]
    fn one_odd_print_is_no_crossing() {
        let odd = |ms: i64| Look {
            bid: Some(d("4.98")),
            ask: Some(d("5.01")),
            last: Some(d("5.01")),
            last_ms: Some(3_000),
            ..at(ms, "4.98")
        };
        let mut e = Eye::new(Again::Start);
        e.crossed(&FIVE, &at(0, "4.98"));
        for ms in [3_000, 6_000, 9_000, 12_000] {
            assert_eq!(e.crossed(&FIVE, &odd(ms)), None, "the same trade at {ms}");
        }
        // The bid over the line, or another trade over it, is a second reading.
        assert_eq!(e.crossed(&FIVE, &at(15_000, "5.01")), Some(0));
        // An ask still under the line speaks against the print.
        let mut e = Eye::new(Again::Start);
        e.crossed(&FIVE, &at(0, "4.98"));
        for ms in [3_000, 6_000] {
            let l = Look {
                ask: Some(d("4.99")),
                last_ms: Some(ms),
                ..odd(ms)
            };
            assert_eq!(e.crossed(&FIVE, &l), None);
        }
    }

    #[test]
    fn a_gap_a_halt_and_a_price_past_the_line_all_wait_for_the_next_crossing() {
        let mut e = Eye::new(Again::Start);
        for ms in [0, 3_000, 6_000] {
            assert_eq!(e.crossed(&FIVE, &at(ms, "5.20")), None);
        }
        assert_eq!(e.waits(), Some(Again::Start));
        e.crossed(&FIVE, &at(9_000, "4.99"));
        assert_eq!(e.waits(), None);
        for ms in [39_000, 42_000, 45_000] {
            assert_eq!(
                e.crossed(&FIVE, &at(ms, "5.01")),
                None,
                "after 30 s without a look"
            );
        }
        assert_eq!(e.waits(), Some(Again::Gap));
        e.crossed(&FIVE, &at(48_000, "4.99"));
        let halt = Look {
            halted: true,
            ..at(51_000, "4.99")
        };
        assert_eq!(e.crossed(&FIVE, &halt), None);
        for ms in [54_000, 57_000, 60_000] {
            assert_eq!(
                e.crossed(&FIVE, &at(ms, "5.30")),
                None,
                "resumed over the line"
            );
        }
        assert_eq!(e.waits(), Some(Again::Halt));
        // Looks that cannot be trusted are none: after ten seconds of them there is a gap.
        e.crossed(&FIVE, &at(63_000, "4.99"));
        for ms in [66_000, 69_000, 72_000] {
            e.crossed(
                &FIVE,
                &Look {
                    sure: false,
                    ..at(ms, "4.99")
                },
            );
        }
        for ms in [75_000, 78_000] {
            assert_eq!(e.crossed(&FIVE, &at(ms, "5.01")), None);
        }
    }

    #[test]
    fn a_buy_waits_for_a_real_ask_and_ends_when_it_ran_away() {
        let (r, _) = done(first(), FIRST);
        let v = |l: Look| view(&r, Some(&FIVE), &l);
        let buy = |ask: &str| View::Buy {
            ask: d(ask),
            limit: d("5.05"),
        };
        assert_eq!(v(at(0, "5.02")), buy("5.03"));
        assert_eq!(
            v(Look {
                ask: None,
                ..at(0, "5.02")
            }),
            View::Wait("no real ask")
        );
        let unread = Look {
            halts_read: false,
            ..at(0, "5.02")
        };
        assert_eq!(v(unread), View::Wait("the halt list cannot be read"));
        assert_eq!(
            v(Look {
                sure: false,
                ..at(0, "5.02")
            }),
            View::Wait("no clear price")
        );
        for (l, part) in [
            (at(0, "5.08"), "ran past your limit, $5.09 against $5.05"),
            (at(0, "4.98"), "back under $5.00"),
            (
                Look {
                    halted: true,
                    ..at(0, "5.02")
                },
                "halted",
            ),
        ] {
            let View::Over(why) = v(l) else {
                panic!("{part}")
            };
            assert!(why.contains(part), "{why}");
        }
        // It can be over its target before the limit is reached.
        let mut low = r.clone();
        low.until[0] = End::Over("5.03".into());
        let why = "it ran past your target, $5.03 against $5.03";
        let got = view(&low, Some(&FIVE), &at(0, "5.02"));
        assert_eq!(got, View::Over(why.into()));
        // With no price of its own, a clock rule pays up to 1% over the ask it sees.
        let mut clock = r.clone();
        (clock.watch.when, clock.act.not_over) = (When::Clock("10:30".into()), None);
        let want = View::Buy {
            ask: d("5.03"),
            limit: d("5.08"),
        };
        assert_eq!(view(&clock, None, &at(0, "5.02")), want);
        assert_eq!(hour(&DAY, 630, DAY.ms(630) - 1), Hour::Before);
        assert_eq!(hour(&DAY, 630, DAY.ms(630) + 5_000), Hour::Now);
        assert_eq!(hour(&DAY, 630, DAY.ms(632)), Hour::Gone);
    }

    const NUMBERS: Numbers = Numbers {
        money: 2_000 * ONE,
        risk: 20 * ONE,
        day_loss: 60 * ONE,
        at_once: 3,
    };

    #[test]
    fn the_smallest_number_sets_the_shares() {
        let (mut r, _) = done(first(), FIRST);
        let limit = d("5.05");
        let n = |r: &Rule, in_use| {
            let s = shares(r, &NUMBERS, limit, in_use);
            (s.n, s.by, money_words(s.cost), money_words(s.risk))
        };
        assert_eq!(n(&r, 0), (80, By::Risk, "$404".into(), "$20".into()));
        assert_eq!(
            n(&r, d("1900")),
            (19, By::Left, "$95.95".into(), "$4.75".into())
        );
        r.act.stop = Some(Stop::Percent("1".into()));
        assert_eq!(n(&r, 0).0, 132);
        assert_eq!(n(&r, 0).1, By::Money);
        r.act.stop = None;
        assert_eq!((n(&r, 0).0, n(&r, 0).3), (3, "$15.15".to_string()));
        r.size = Some(Size::Dollars("500".into()));
        assert_eq!((n(&r, 0).0, n(&r, 0).1), (99, By::Typed));
        r.size = Some(Size::Shares(25));
        assert_eq!(n(&r, d("1999")).0, 25);
    }

    fn followed(r: &Rule, looks: &[(i64, &str)]) -> Option<Out> {
        let mut h = Held::new(d("5.03"), 80, d("5.03"));
        let mut out = None;
        for (ms, p) in looks {
            assert_eq!(out, None, "over before {ms}");
            out = h.follow(r, false, false, &DAY, &at(*ms, p));
        }
        out
    }

    #[test]
    fn a_trade_ends_at_the_bid_after_two_readings() {
        let (r, _) = done(first(), FIRST);
        let sell = |p: &str, why| Some(Out::Sell { price: d(p), why });
        let stop = Why::Stop(d("4.80"));
        assert_eq!(
            followed(&r, &[(0, "4.79"), (3_000, "4.70")]),
            sell("4.70", stop)
        );
        assert_eq!(followed(&r, &[(0, "4.79"), (2_000, "4.70")]), None);
        assert_eq!(
            followed(&r, &[(0, "4.79"), (3_000, "4.81"), (6_000, "4.79")]),
            None
        );
        assert_eq!(
            followed(&r, &[(0, "4.79"), (70_000, "4.79")]),
            None,
            "too far apart"
        );
        let hit = Why::End(End::Over("5.60".into()));
        assert_eq!(
            followed(&r, &[(0, "5.61"), (3_000, "5.60")]),
            sell("5.60", hit)
        );
        // The stop and the time at one look: the stop says why.
        let both = [(DAY.ms(945) - 3_000, "4.79"), (DAY.ms(945), "4.79")];
        assert_eq!(followed(&r, &both), sell("4.79", Why::Stop(d("4.80"))));
        // A time is there or not, and goes out at the next price there is.
        let late = [(DAY.ms(945) - 1, "5.10"), (DAY.ms(945), "5.12")];
        assert_eq!(
            followed(&r, &late),
            sell("5.12", Why::End(End::Clock("15:45".into())))
        );
        let mut won = r.clone();
        won.until[0] = End::Won("8".into());
        let hit = Why::End(End::Won("8".into()));
        assert_eq!(
            followed(&won, &[(0, "5.13"), (3_000, "5.13")]),
            sell("5.13", hit)
        );
    }

    #[test]
    fn a_trailing_stop_follows_a_high_seen_twice() {
        let (mut r, _) = done(first(), FIRST);
        r.act.stop = Some(Stop::TrailDollars("0.20".into()));
        let mut h = Held::new(d("5.03"), 80, d("5.03"));
        for (ms, p, stop) in [
            (0, "5.03", "4.83"),
            (3_000, "5.50", "4.83"),
            (6_000, "5.30", "5.10"),
            (9_000, "5.10", "5.10"),
        ] {
            assert_eq!(h.follow(&r, false, false, &DAY, &at(ms, p)), None);
            assert_eq!(h.stop_at(&r), Some(d(stop)), "{ms}");
        }
        let want = Out::Sell {
            price: d("5.09"),
            why: Why::Stop(d("5.10")),
        };
        assert_eq!(
            h.follow(&r, false, false, &DAY, &at(12_000, "5.09")),
            Some(want)
        );
    }

    #[test]
    fn a_halt_sells_nothing_and_a_kept_stop_outlives_the_rule() {
        let (mut r, _) = done(first(), FIRST);
        let mut h = Held::new(d("5.03"), 80, d("5.03"));
        let halted = |ms| Look {
            halted: true,
            ..at(ms, "4.50")
        };
        h.follow(&r, false, false, &DAY, &at(0, "4.70"));
        assert_eq!(h.follow(&r, false, true, &DAY, &halted(3_000)), None);
        assert_eq!(h.follow(&r, false, false, &DAY, &at(6_000, "4.70")), None);
        let out = h.follow(&r, false, false, &DAY, &at(9_000, "4.60"));
        assert!(matches!(out, Some(Out::Sell { .. })), "{out:?}");
        // The user's own end takes the first real price.
        let mut h = Held::new(d("5.03"), 80, d("5.03"));
        let none = Look {
            bid: None,
            ..at(0, "5.10")
        };
        assert_eq!(h.follow(&r, false, true, &DAY, &none), None);
        let want = Out::Sell {
            price: d("5.10"),
            why: Why::User,
        };
        assert_eq!(
            h.follow(&r, false, true, &DAY, &at(3_000, "5.10")),
            Some(want)
        );
        r.then = Some(Then::KeepStop);
        let late = at(DAY.ms(946), "5.10");
        let mut h = Held::new(d("5.03"), 80, d("5.03"));
        let kept = Out::Keep(End::Clock("15:45".into()));
        assert_eq!(h.follow(&r, false, false, &DAY, &late), Some(kept));
        assert_eq!(h.follow(&r, true, false, &DAY, &late), None);
    }

    #[test]
    fn an_end_before_a_buy_must_be_reached_from_the_other_side() {
        let (mut r, _) = done(first(), FIRST);
        r.until = vec![End::Under("4.50".into()), End::Clock("15:45".into())];
        let mut e = Ends::default();
        for ms in [0, 3_000] {
            assert_eq!(e.ended(&r, &at(ms, "4.40")), None, "there from the start");
        }
        e.ended(&r, &at(6_000, "4.60"));
        assert_eq!(e.ended(&r, &at(9_000, "4.40")), None);
        assert_eq!(
            e.ended(&r, &at(12_000, "4.40")),
            Some(&End::Under("4.50".into()))
        );
        // The target of a buy on the way down is over the price from the start.
        r.watch.when = When::Under("5.00".into());
        r.until[0] = End::Over("5.60".into());
        let mut e = Ends::default();
        for (ms, p) in [(0, "5.50"), (3_000, "5.70"), (6_000, "5.70")] {
            assert_eq!(e.ended(&r, &at(ms, p)), None);
        }
    }

    #[test]
    fn one_trade_seen_again_ends_nothing_and_a_watcher_ends_on_the_way_down_too() {
        let (mut r, _) = done(first(), FIRST);
        r.until = vec![End::Under("4.50".into()), End::Clock("15:45".into())];
        // A bid far from its ask, and one trade at $4.45.
        let odd = |ms: i64, traded: i64| Look {
            bid: Some(d("4.30")),
            ask: Some(d("5.10")),
            last: Some(d("4.45")),
            last_ms: Some(traded),
            wide: true,
            ..at(ms, "4.45")
        };
        let mut e = Ends::default();
        e.ended(&r, &at(0, "4.95"));
        for ms in [3_000, 6_000, 9_000] {
            assert_eq!(e.ended(&r, &odd(ms, 3_000)), None, "the same trade at {ms}");
        }
        let hit = End::Under("4.50".into());
        assert_eq!(e.ended(&r, &odd(12_000, 12_000)), Some(&hit));
        // One that only tells has no target: every end is one, on the way down as well.
        let tell = rule(json!({
            "watch": {"stock": "PLMF", "when": {"under": "5.00"}}, "do": {"act": "tell"},
            "until": [{"over": "5.60"}]
        }));
        let mut e = Ends::default();
        for ms in [0, 3_000] {
            assert_eq!(e.ended(&tell, &at(ms, "5.50")), None);
        }
        assert_eq!(e.ended(&tell, &at(6_000, "5.70")), None);
        let hit = End::Over("5.60".into());
        assert_eq!(e.ended(&tell, &at(9_000, "5.70")), Some(&hit));
    }
}
