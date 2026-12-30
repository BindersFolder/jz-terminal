use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use broker::{BrokerContract, ExecutionWithContract, OpenOrder, OptionOrderSpec, Preview};
use chrono::{DateTime, NaiveDate, Utc};
use station_core::{Autonomy, Mode, Side, SkipReason};
use store::{
    MissedOptionFill, NewOptionOrder, OptionAdjust, OptionAdjustKind, OptionContract, OptionFill,
    OptionFillOutcome, OptionInsert, OptionSettings, OwnWrite,
};

use crate::{
    BookKey, Engine, ME, MIN_FREE_FOR_ENTRY, OrderPort, Outcome, Refusal, calendar, free_bytes,
    modes, no_answer, refuse, refuse_passing, seal,
};
use alerts::Messenger;

pub const OPTION_PER_DAY: u32 = 50;

pub const MULTIPLIER: f64 = 100.0;

const DAY_VALUE_FROM: chrono::NaiveTime = match chrono::NaiveTime::from_hms_opt(8, 0, 0) {
    Some(t) => t,
    None => panic!("8:00"),
};

enum DayRow {
    None,
    Signed(f64),
    Unsigned(String),
}

fn day_value_text(
    mode: Mode,
    d: NaiveDate,
    value: f64,
    cash: f64,
    stocks: f64,
    options: f64,
    set_at: &str,
) -> String {
    format!("option_day_value|{ME}|{mode}|{d}|{value}|{cash}|{stocks}|{options}|{set_at}")
}

const MARGIN_NOISE: f64 = 0.005;

pub const NO_MARGIN: &str = "IBKR gave no margin number: only the two counts guard this sale";

pub enum Count {
    Bad(String),
    Twice(String),
}

pub fn broker_option_count(
    rows: &[broker::PositionWithContract],
    con_id: i32,
) -> std::result::Result<f64, Count> {
    let mine: Vec<&broker::PositionWithContract> = rows
        .iter()
        .filter(|p| p.contract.con_id == con_id)
        .collect();
    for p in &mine {
        option_row_ok(&p.contract).map_err(Count::Bad)?;
    }
    match mine.as_slice() {
        [] => Ok(0.0),
        [one] => Ok(one.position.shares),
        many => Err(Count::Twice(format!(
            "IBKR lists con id {con_id} on {} rows ({}): the count is not added up; nothing is decided until it lists one",
            many.len(),
            many.iter()
                .map(|p| format!("{} {}", p.contract.local_symbol, p.position.shares))
                .collect::<Vec<_>>()
                .join("; ")
        ))),
    }
}

pub const FIRST_LINES: OptionSettings = OptionSettings {
    order_pct_bp: 1000,
    day_pct_bp: 3500,
    order_second_bp: 2500,
    day_second_bp: 6500,
};

pub const FIRST_LINES_BY: &str = "set by the program from Jeszie's answer of Dec 2";

const DAY_FIXED: &str = "option_day_value_fixed";

pub const REWRITTEN_BY: &str = "written again by the program with the last lines set, the lines found removed around the program";

pub const DEC2_AGAIN_BY: &str = "written again by the program with the Dec 2 numbers, the lines found removed around the program and no signed record of the last ones";

const LINES_RECORD: &str = "option_lines_record";

fn lines_record_text(s: &OptionSettings) -> String {
    format!(
        "option_lines_record|{}|{}|{}|{}",
        s.order_pct_bp, s.day_pct_bp, s.order_second_bp, s.day_second_bp
    )
}

#[derive(Debug, Clone, PartialEq)]
pub enum LinesRecord {
    None,
    Signed(OptionSettings),
    Outside(String),
}

const PREVIEW_MINUTES: i64 = 10;

const DAY_VALUE_KEY: &str = "option_day_value";

const WORKING: &[&str] = &["sending", "working", "unknown"];

pub fn option_ref(day: NaiveDate, con_id: i32, side: Side, n: u32) -> String {
    format!(
        "meopt-{}-{con_id}-{}-{n}",
        day.format("%Y%m%d"),
        side.as_str()
    )
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionIntent {
    pub strategy: String,
    pub version: String,
    pub underlying: String,
    pub expiry: String,
    pub strike: f64,
    pub right: String,
    pub con_id: i32,
    pub side: Side,
    pub contracts: u32,
    pub limit: f64,
}

impl OptionIntent {
    pub fn premium(&self) -> f64 {
        self.contracts as f64 * self.limit * MULTIPLIER
    }

    pub fn words(&self) -> String {
        format!(
            "{} {} {} {}",
            self.underlying.to_ascii_uppercase(),
            self.expiry,
            self.strike,
            self.right
        )
    }

    fn invalid(&self) -> Option<String> {
        if self.contracts == 0 {
            return Some("no contracts".into());
        }
        if !(self.limit.is_finite() && self.limit > 0.0) {
            return Some(format!("a limit of {} is not a price", self.limit));
        }
        if !(self.strike.is_finite() && self.strike > 0.0) {
            return Some(format!("a strike of {} is not a price", self.strike));
        }
        if self.right != "C" && self.right != "P" {
            return Some(format!("right '{}' is not C or P", self.right));
        }
        if self.con_id <= 0 {
            return Some(format!("con id {} is not a contract", self.con_id));
        }
        if NaiveDate::parse_from_str(&self.expiry, "%Y-%m-%d").is_err() || self.expiry.len() != 10 {
            return Some(format!("expiry '{}' is not YYYY-MM-DD", self.expiry));
        }
        if self.underlying.trim().is_empty() {
            return Some("no underlying".into());
        }
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Need {
    OverFirstLine,
    OverSecondLine,
    HeldOutside,
    HeldOrWorking,
    Unclear,
    Margin,
}

impl Need {
    pub fn proof(self) -> bool {
        self == Need::OverSecondLine
    }
    pub fn margin(self) -> bool {
        self == Need::Margin
    }
}

pub type Needs = BTreeMap<Need, String>;

#[derive(Debug, Clone, PartialEq)]
struct Terms {
    mode: Mode,
    con_id: i32,
    side: Side,
    contracts: u32,
    limit_cents: i64,
}

fn terms(mode: Mode, i: &OptionIntent) -> Terms {
    Terms {
        mode,
        con_id: i.con_id,
        side: i.side,
        contracts: i.contracts,
        limit_cents: (i.limit * 100.0).round() as i64,
    }
}

#[derive(Debug, Clone)]
pub struct PreviewRecord {
    terms: Terms,
    needs: BTreeSet<Need>,
    unclear: BTreeSet<String>,
    margin: MarginSeen,
    at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum MarginSeen {
    NotAsked,
    NoRise,
    Rise(f64),
    NoNumber,
}

const MARGIN_ALLOWANCE_SHARE: f64 = 0.05;
const MARGIN_ALLOWANCE_LEAST: f64 = 10.0;

fn margin_allowance(shown: f64) -> f64 {
    (shown * MARGIN_ALLOWANCE_SHARE).max(MARGIN_ALLOWANCE_LEAST)
}

#[derive(Debug)]
pub struct OptionGo {
    preview_id: String,
    ticked: bool,
    proved: bool,
    margin_ticked: bool,
}

impl OptionGo {
    pub fn from_jeszie(preview_id: &str, ticked: bool, proved: bool) -> Self {
        Self::from_jeszie_with_margin(preview_id, ticked, proved, false)
    }
    pub fn from_jeszie_with_margin(
        preview_id: &str,
        ticked: bool,
        proved: bool,
        margin_ticked: bool,
    ) -> Self {
        OptionGo {
            preview_id: preview_id.to_string(),
            ticked,
            proved,
            margin_ticked,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum OptionPreviewed {
    Passed {
        preview_id: String,
        order_ref: String,
        preview: Box<Preview>,
        premium: f64,
        needs: Needs,
        notices: Vec<String>,
    },
    Refused {
        reason: SkipReason,
        detail: String,
    },
}

struct Checked {
    spec: OptionOrderSpec,
    contract: OptionContract,
    preview: Preview,
    needs: Needs,
    notices: Vec<String>,
    allowance: Option<i64>,
    own: Option<(f64, f64)>,
    unclear: Vec<String>,
    margin: MarginSeen,
}

pub fn option_row_ok(c: &BrokerContract) -> std::result::Result<(), String> {
    if c.sec_type != "OPT" {
        return Err(format!(
            "con id {} is {}, not an option",
            c.con_id, c.sec_type
        ));
    }
    if c.right != "C" && c.right != "P" {
        return Err(format!(
            "con id {}: right '{}' is not C or P",
            c.con_id, c.right
        ));
    }
    if !(c.strike.is_finite() && c.strike > 0.0) {
        return Err(format!(
            "con id {}: strike {} is not above 0",
            c.con_id, c.strike
        ));
    }
    if c.multiplier != "100" {
        return Err(format!(
            "con id {}: multiplier '{}' is not 100",
            c.con_id, c.multiplier
        ));
    }
    if c.expiry.len() != 8 || !c.expiry.chars().all(|ch| ch.is_ascii_digit()) {
        return Err(format!(
            "con id {}: expiry '{}' is not eight digits",
            c.con_id, c.expiry
        ));
    }
    Ok(())
}

pub fn quote_words(q: &broker::Quote) -> String {
    match (q.bid, q.ask) {
        (Some(b), Some(a)) if b.is_finite() && a.is_finite() && b > 0.0 && a > 0.0 => {
            format!("bid {b:.2}, ask {a:.2}")
        }
        _ => "no price".to_string(),
    }
}

pub(crate) fn stock_execution(e: broker::BrokerExecution) -> ExecutionWithContract {
    ExecutionWithContract {
        contract: BrokerContract {
            con_id: 0,
            sec_type: "STK".into(),
            symbol: e.symbol.clone(),
            currency: "USD".into(),
            expiry: String::new(),
            strike: 0.0,
            right: String::new(),
            multiplier: String::new(),
            local_symbol: e.symbol.clone(),
            trading_class: String::new(),
        },
        execution: e,
        exercise: String::new(),
    }
}

pub(crate) fn stock_position(p: broker::BrokerPosition) -> broker::PositionWithContract {
    broker::PositionWithContract {
        contract: BrokerContract {
            con_id: 0,
            sec_type: p.sec_type.clone(),
            symbol: p.symbol.clone(),
            currency: p.currency.clone(),
            expiry: String::new(),
            strike: 0.0,
            right: String::new(),
            multiplier: String::new(),
            local_symbol: p.symbol.clone(),
            trading_class: String::new(),
        },
        position: p,
    }
}

fn ymd8(expiry: &str) -> String {
    expiry.replace('-', "")
}

fn on_tick(limit: f64, tick: f64) -> bool {
    let n = limit / tick;
    (n - n.round()).abs() < 1e-6
}

fn preview_id() -> Result<String> {
    let mut b = [0u8; 16];
    getrandom::getrandom(&mut b).map_err(|e| anyhow::anyhow!("no random bytes: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

impl<P: OrderPort, M: Messenger> Engine<P, M> {
    pub fn set_option_settings(&self, s: &OptionSettings, by: &str) -> Result<()> {
        self.store.set_option_settings(s, by)?;
        self.keep_lines_record(s)?;
        self.reseal("the option lines, set on Limits")
    }

    fn keep_lines_record(&self, s: &OptionSettings) -> Result<()> {
        let Some(sig) = seal::sign_row(&self.root, &lines_record_text(s)) else {
            return Ok(());
        };
        let j = serde_json::json!({
            "order_pct_bp": s.order_pct_bp, "day_pct_bp": s.day_pct_bp,
            "order_second_bp": s.order_second_bp, "day_second_bp": s.day_second_bp,
            "sig": sig,
        });
        self.store
            .set_host_state(ME, Mode::Paper, LINES_RECORD, &j.to_string())
    }

    pub fn option_lines_record(&self) -> Result<LinesRecord> {
        let Some(raw) = self.store.host_state(ME, Mode::Paper, LINES_RECORD)? else {
            return Ok(LinesRecord::None);
        };
        let j: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        let bp = |k: &str| j[k].as_i64();
        if let (Some(a), Some(b), Some(c), Some(d), Some(sig)) = (
            bp("order_pct_bp"),
            bp("day_pct_bp"),
            bp("order_second_bp"),
            bp("day_second_bp"),
            j["sig"].as_str(),
        ) {
            let s = OptionSettings {
                order_pct_bp: a,
                day_pct_bp: b,
                order_second_bp: c,
                day_second_bp: d,
            };
            if seal::row_signed(&self.root, &lines_record_text(&s), sig) {
                return Ok(LinesRecord::Signed(s));
            }
        }
        Ok(LinesRecord::Outside(raw))
    }

    pub fn option_lines(&self) -> Result<std::result::Result<OptionSettings, String>> {
        let _one = self.option_fix.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((s, by, at)) = self.store.option_settings()? {
            self.say_written_again(&s, &by, &at)?;
            return Ok(Ok(s));
        }
        let ever_set = !self
            .store
            .query_json(
                "SELECT id FROM changes WHERE what = ?1 ORDER BY id DESC LIMIT 1",
                &[&store::OPTION_SETTINGS],
            )?
            .is_empty();
        match self.option_lines_record()? {
            LinesRecord::Signed(again) => {
                self.store.set_option_settings(&again, REWRITTEN_BY)?;
                self.reseal(REWRITTEN_BY)?;
            }
            LinesRecord::Outside(raw) => {
                self.store
                    .set_option_settings(&FIRST_LINES, DEC2_AGAIN_BY)?;
                self.keep_lines_record(&FIRST_LINES)?;
                self.reseal(DEC2_AGAIN_BY)?;
                self.say_no_record(&format!(
                    "the record of the last numbers set reads Outside (not signed by the program: {}), so it was not taken",
                    raw.chars().take(120).collect::<String>()
                ))?;
            }
            LinesRecord::None if ever_set => {
                self.store
                    .set_option_settings(&FIRST_LINES, DEC2_AGAIN_BY)?;
                self.keep_lines_record(&FIRST_LINES)?;
                self.reseal(DEC2_AGAIN_BY)?;
                self.say_no_record("no signed record of the last numbers set was kept")?;
            }
            LinesRecord::None => {
                self.store
                    .set_option_settings(&FIRST_LINES, FIRST_LINES_BY)?;
                self.keep_lines_record(&FIRST_LINES)?;
                self.reseal("the option lines, written by the program from your answer of Dec 2")?;
            }
        }
        Ok(match self.store.option_settings()? {
            Some((s, by, at)) => {
                self.say_written_again(&s, &by, &at)?;
                Ok(s)
            }
            None => Err("the option lines could not be read back after they were written".into()),
        })
    }

    fn say_no_record(&self, why: &str) -> Result<()> {
        let text = format!(
            "The option lines were found removed around the program and {why}: the Dec 2 numbers were written instead ({}% and {}% of the book a buy, {}% and {}% a day). Set yours again on Limits.",
            FIRST_LINES.order_pct_bp as f64 / 100.0,
            FIRST_LINES.order_second_bp as f64 / 100.0,
            FIRST_LINES.day_pct_bp as f64 / 100.0,
            FIRST_LINES.day_second_bp as f64 / 100.0
        );
        self.alert(ME, &text);
        let at = self.now().to_rfc3339();
        self.store
            .insert_note(ME, self.mode, "option_lines_record_outside", &at, &text)?;
        self.store.insert_change(
            "option_lines_record_outside",
            "removed",
            &text,
            "the program",
        )?;
        Ok(())
    }

    fn say_written_again(&self, s: &OptionSettings, by: &str, at: &str) -> Result<()> {
        if by != REWRITTEN_BY
            || !self
                .store
                .notes("option_lines_written_again", Some(at))?
                .is_empty()
        {
            return Ok(());
        }
        let text = format!(
            "The option lines were found removed around the program and were written again with the last numbers set: {}% and {}% of the book a buy, {}% and {}% a day",
            s.order_pct_bp as f64 / 100.0,
            s.order_second_bp as f64 / 100.0,
            s.day_pct_bp as f64 / 100.0,
            s.day_second_bp as f64 / 100.0
        );
        self.alert(ME, &text);
        self.store
            .insert_note(ME, self.mode, "option_lines_written_again", at, &text)?;
        self.store.insert_change(
            "option_lines_written_again",
            "removed",
            &text,
            "the program",
        )?;
        Ok(())
    }

    pub fn fix_option_day_value(&self, now: DateTime<Utc>) -> std::result::Result<f64, String> {
        let _one = self.option_fix.lock().unwrap_or_else(|e| e.into_inner());
        let (d, t) = calendar::ny(now);
        if !calendar::is_trading_day(d) || t < DAY_VALUE_FROM || t >= calendar::close_time(d) {
            return Err(format!(
                "the day's value is fixed on a trading day from 8:00 am New York until the close ({d} {})",
                t.format("%H:%M")
            ));
        }
        let fail = |e: anyhow::Error| {
            let text = format!("the {ME} book's option day value could not be fixed: {e:#}");
            let _ = self.note_once(ME, "option_day_value_failed", &d.to_string(), &text);
            text
        };
        let mut missing = false;
        match self.signed_day_value(d).map_err(fail)? {
            DayRow::Signed(v) => return Ok(v),
            DayRow::None => missing = true,
            DayRow::Unsigned(raw) => {
                let text = format!(
                    "The {ME} book's option day value for {d} was written around the program ({raw}): not taken; fixed again from the book."
                );
                use sha2::Digest;
                let row = format!("{:x}", sha2::Sha256::digest(raw.as_bytes()));
                if self
                    .note_once(
                        "system",
                        "store_outside_change",
                        &format!("{DAY_VALUE_KEY}:{d}:{}:{}", self.mode, &row[..16]),
                        &text,
                    )
                    .unwrap_or(true)
                {
                    self.alert("system", &text);
                    let _ = self.store.insert_change(
                        "store_outside_change",
                        &raw,
                        &text,
                        "the program (option day value)",
                    );
                }
            }
        }
        let (value, cash, stocks, options) = match self.option_book_value().map_err(fail)? {
            Some(v) => v,
            None => return Err(format!("{ME} has no {} book", self.mode)),
        };
        let set_at = now.to_rfc3339_opts(chrono::SecondsFormat::Millis, true);
        let text = day_value_text(self.mode, d, value, cash, stocks, options, &set_at);
        let Some(sig) = seal::sign_row(&self.root, &text) else {
            let _ = self.note_once(
                ME,
                "option_day_value_unsigned",
                &d.to_string(),
                "the seal key (data/seal.key) is missing: the option day value is worked out at each order and not kept until the store check makes the key again",
            );
            return Ok(value);
        };
        self.store
            .set_host_state(
                ME,
                self.mode,
                DAY_VALUE_KEY,
                &serde_json::json!({
                    "day": d.to_string(),
                    "value": value,
                    "cash": cash,
                    "stocks": stocks,
                    "options": options,
                    "set_at": set_at,
                    "sig": sig,
                })
                .to_string(),
            )
            .map_err(fail)?;
        let day_ref = format!("{d}:{}", self.mode);
        let before = self
            .store
            .notes(DAY_FIXED, Some(&day_ref))
            .map_err(fail)?
            .into_iter()
            .filter(|n| n.mode == self.mode)
            .count();
        let line = format!("${value:.2} at {set_at}");
        if missing && before > 0 {
            let text = format!(
                "The {ME} book's option day value for {d} ({}) was fixed again, its row missing from the store: now {line}",
                self.mode
            );
            self.alert("system", &text);
            let _ = self.store.insert_change(
                "option_day_value_fixed_again",
                "missing",
                &text,
                "the program",
            );
        }
        let _ = self
            .store
            .insert_note(ME, self.mode, DAY_FIXED, &day_ref, &line);
        Ok(value)
    }

    pub fn option_day_value_kept(&self, now: DateTime<Utc>) -> Option<f64> {
        match self.signed_day_value(calendar::ny(now).0) {
            Ok(DayRow::Signed(v)) => Some(v),
            _ => None,
        }
    }

    fn signed_day_value(&self, d: NaiveDate) -> Result<DayRow> {
        let Some(raw) = self.store.host_state(ME, self.mode, DAY_VALUE_KEY)? else {
            return Ok(DayRow::None);
        };
        let j: serde_json::Value = serde_json::from_str(&raw).unwrap_or_default();
        if j["day"].as_str() != Some(&d.to_string()) {
            return Ok(DayRow::None);
        }
        let n = |k: &str| j[k].as_f64();
        if let (Some(value), Some(cash), Some(stocks), Some(options), Some(at), Some(sig)) = (
            n("value"),
            n("cash"),
            n("stocks"),
            n("options"),
            j["set_at"].as_str(),
            j["sig"].as_str(),
        ) && seal::row_signed(
            &self.root,
            &day_value_text(self.mode, d, value, cash, stocks, options, at),
            sig,
        ) {
            return Ok(DayRow::Signed(value));
        }
        Ok(DayRow::Unsigned(raw))
    }

    fn option_book_value(&self) -> Result<Option<(f64, f64, f64, f64)>> {
        let Some(book) = self.store.book(ME, self.mode)? else {
            return Ok(None);
        };
        let mut stocks = 0.0;
        for p in self.store.positions(ME, self.mode)? {
            let close = self
                .store
                .bars(&p.symbol)?
                .last()
                .map(|b| b.close)
                .filter(|c| c.is_finite() && *c > 0.0)
                .unwrap_or(p.avg_price);
            stocks += p.shares * close;
        }
        let options: f64 = self
            .store
            .option_positions(ME, self.mode)?
            .iter()
            .map(|p| p.contracts * p.avg_premium * p.contract.multiplier)
            .sum();
        Ok(Some((
            book.cash + stocks + options,
            book.cash,
            stocks,
            options,
        )))
    }

    fn bot_funds(&self) -> Result<BTreeSet<String>> {
        let mut out = self.store.other_books_symbols()?;
        let system = self.system();
        if let Some(b) = &system.bot1 {
            out.insert(b.core.engine.to_ascii_uppercase());
            out.insert(b.core.safe.to_ascii_uppercase());
            if let Some(c) = &b.cash {
                out.insert(c.to_ascii_uppercase());
            }
            for (k, v) in &b.trade_as {
                out.insert(k.to_ascii_uppercase());
                out.insert(v.to_ascii_uppercase());
            }
        }
        for s in ["bot1", "bot1_ai"] {
            if let Some((_, tickers)) = self.sleeve_borrowing(s) {
                out.extend(tickers.iter().map(|t| t.to_ascii_uppercase()));
            }
        }
        Ok(out)
    }

    fn next_option(&self, d: NaiveDate, con_id: i32, side: Side) -> Result<Option<(String, u32)>> {
        for n in 1..=OPTION_PER_DAY {
            let r = option_ref(d, con_id, side, n);
            if self.store.option_order_by_ref(self.mode, &r)?.is_none() {
                return Ok(Some((r, n)));
            }
        }
        Ok(None)
    }

    fn option_unclear(
        &self,
        d: NaiveDate,
        con_id: i32,
        side: Side,
    ) -> Result<Vec<(String, String)>> {
        let mut out = vec![];
        for n in 1..=OPTION_PER_DAY {
            let r = option_ref(d, con_id, side, n);
            match self.store.option_order_by_ref(self.mode, &r)? {
                Some(o) if o.status == "unknown" || o.status == "sending" => {
                    out.push((r, o.status))
                }
                Some(_) => {}
                None => break,
            }
        }
        Ok(out)
    }

    pub async fn preview_option(&self, key: &BookKey, i: &OptionIntent) -> Result<OptionPreviewed> {
        option_only(key, i)?;
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let r = match day {
            Some(d) => match self.next_option(d, i.con_id, i.side)? {
                Some((r, _)) => r,
                None => {
                    return Ok(OptionPreviewed::Refused {
                        reason: SkipReason::WorkingOrder,
                        detail: cap_words(i),
                    });
                }
            },
            None => format!("meopt-nodate-{}-{}", i.con_id, i.side.as_str()),
        };
        Ok(match self.option_checks(i, &r, now, day, true).await {
            Ok(c) => {
                let id = preview_id()?;
                self.option_previews.lock().expect("previews").insert(
                    id.clone(),
                    PreviewRecord {
                        terms: terms(self.mode, i),
                        needs: c.needs.keys().copied().collect(),
                        unclear: c.unclear.iter().cloned().collect(),
                        margin: c.margin,
                        at: now,
                    },
                );
                let mut notices = c.notices;
                if let Ok(q) = self.port.option_quote(i.con_id).await {
                    notices.push(format!("Now: {}.", quote_words(&q)));
                } else {
                    notices.push("Now: no price.".into());
                }
                OptionPreviewed::Passed {
                    preview_id: id,
                    order_ref: r,
                    preview: Box::new(c.preview),
                    premium: i.premium(),
                    needs: c.needs,
                    notices,
                }
            }
            Err(Refusal(reason, detail, _)) => OptionPreviewed::Refused { reason, detail },
        })
    }

    pub async fn submit_option(
        &self,
        key: &BookKey,
        i: &OptionIntent,
        go: &OptionGo,
    ) -> Result<Outcome> {
        option_only(key, i)?;
        let _one = self.own_send.lock().await;
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let record = self
            .option_previews
            .lock()
            .expect("previews")
            .remove(&go.preview_id);
        let shown = match record {
            None => {
                return self.option_refused(
                    i,
                    day,
                    SkipReason::PreviewFailed,
                    "no preview of this order to send on (each is sent once): preview again".into(),
                );
            }
            Some(p) if p.terms != terms(self.mode, i) => {
                return self.option_refused(
                    i,
                    day,
                    SkipReason::PreviewFailed,
                    "this is not the order previewed: preview again".into(),
                );
            }
            Some(p)
                if now.signed_duration_since(p.at) > chrono::Duration::minutes(PREVIEW_MINUTES) =>
            {
                return self.option_refused(
                    i,
                    day,
                    SkipReason::PreviewFailed,
                    format!(
                        "the preview is more than {PREVIEW_MINUTES} minutes old: preview again"
                    ),
                );
            }
            Some(p) => p,
        };
        let Some(d) = day else {
            return self.option_refused(
                i,
                day,
                SkipReason::MarketClosed,
                "no trading calendar for this date".into(),
            );
        };
        let Some((r, _)) = self.next_option(d, i.con_id, i.side)? else {
            return self.option_refused(i, day, SkipReason::WorkingOrder, cap_words(i));
        };
        let c = match self.option_checks(i, &r, now, day, false).await {
            Ok(c) => c,
            Err(Refusal(reason, detail, passing)) => {
                return self.option_skip(i, &r, reason, detail, passing);
            }
        };
        let unseen: Vec<&String> = c
            .unclear
            .iter()
            .filter(|r| !shown.unclear.contains(*r))
            .collect();
        if !unseen.is_empty() {
            return self.option_skip(
                i,
                &r,
                SkipReason::PreviewFailed,
                format!(
                    "{} has no clear answer and the preview did not show it: preview again",
                    unseen
                        .iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                false,
            );
        }
        let more: Vec<&String> = c
            .needs
            .iter()
            .filter(|(n, _)| !shown.needs.contains(n))
            .map(|(_, w)| w)
            .collect();
        if !more.is_empty() {
            return self.option_skip(
                i,
                &r,
                SkipReason::PreviewFailed,
                format!(
                    "it now needs more than the preview showed ({}): preview again",
                    more.iter()
                        .map(|s| s.as_str())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                false,
            );
        }
        let changed = match (shown.margin, c.margin) {
            (MarginSeen::Rise(a), MarginSeen::Rise(b)) if b > a + margin_allowance(a) => {
                Some(format!(
                    "IBKR's what-if at the send says the margin would rise by ${b:.2}; the preview showed ${a:.2}, and at most ${:.2} more is let through (5% of it, at least $10, for a price that moved)",
                    margin_allowance(a)
                ))
            }
            (MarginSeen::NoNumber, MarginSeen::NoRise | MarginSeen::Rise(_)) => Some(
                "IBKR's what-if at the send gives a margin number; the preview had none".into(),
            ),
            (MarginSeen::NoRise | MarginSeen::Rise(_), MarginSeen::NoNumber) => Some(
                "IBKR's what-if at the send gives no margin number; the preview had one".into(),
            ),
            _ => None,
        };
        if let Some(why) = changed {
            return self.option_skip(
                i,
                &r,
                SkipReason::PreviewFailed,
                format!("{why}: preview again; nothing is sent"),
                false,
            );
        }
        if c.needs.keys().any(|n| !n.margin()) && !go.ticked {
            return self.option_skip(
                i,
                &r,
                SkipReason::AwaitingApproval,
                format!(
                    "needs your tick: {}",
                    c.needs
                        .iter()
                        .filter(|(n, _)| !n.margin())
                        .map(|(_, w)| w.clone())
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
                false,
            );
        }
        if let Some(w) = c.needs.get(&Need::Margin)
            && !go.margin_ticked
        {
            return self.option_skip(
                i,
                &r,
                SkipReason::AwaitingApproval,
                format!("needs your margin tick: {w}; nothing is sent"),
                false,
            );
        }
        if c.needs.keys().any(|n| n.proof()) && !go.proved {
            return self.option_skip(
                i,
                &r,
                SkipReason::AwaitingApproval,
                "over the second line: needs your tick and a proof (Touch ID, a sign-in key or the password)"
                    .into(),
                false,
            );
        }
        self.option_send(i, c, d).await
    }

    async fn option_send(&self, i: &OptionIntent, c: Checked, day: NaiveDate) -> Result<Outcome> {
        let r = c.spec.order_ref.clone();
        let own = c.own.map(|(before, after)| OwnWrite {
            before,
            after,
            words: format!(
                "the broker holds {after} of {} outside the books, read before {r}",
                i.words()
            ),
        });
        let row = NewOptionOrder {
            strategy: ME.into(),
            mode: self.mode,
            version: i.version.clone(),
            order_ref: r.clone(),
            session_day: day.to_string(),
            contract: c.contract.clone(),
            side: i.side,
            contracts: i.contracts as f64,
            limit_price: i.limit,
        };
        match self
            .store
            .insert_option_order_with_own(&row, own.as_ref(), "the option door")?
        {
            OptionInsert::Inserted(_) => {}
            OptionInsert::Duplicate => {
                return self.option_skip(
                    i,
                    &r,
                    SkipReason::WorkingOrder,
                    format!("reference {r} was already used for this session day"),
                    false,
                );
            }
            OptionInsert::Refused(why) => {
                return self.option_skip(i, &r, SkipReason::OverOrderLimit, why, false);
            }
        }
        if let Some(id) = c.allowance {
            self.store.use_allowance(id, &r)?;
        }
        if c.notices.iter().any(|n| n == NO_MARGIN) {
            let _ = self
                .store
                .insert_note(ME, self.mode, "option_no_margin_number", &r, NO_MARGIN);
        }
        match self.port.place_option_order(&c.spec).await {
            Ok(p) => {
                let status = match p.status.as_str() {
                    "filled" | "cancelled" => "working",
                    s => s,
                };
                self.store.update_option_order(
                    self.mode,
                    &r,
                    status,
                    Some(p.order_id as i64),
                    &p.detail,
                )?;
                Ok(Outcome::Sent {
                    order_ref: r,
                    broker_order_id: p.order_id,
                    status: p.status,
                })
            }
            Err(e) => {
                let m = e.to_string();
                self.store
                    .update_option_order(self.mode, &r, "unknown", None, &m)?;
                self.alert(
                    ME,
                    &format!("{r}: sent, no clear answer from the broker ({m}). Saved as unknown; it will not be resent."),
                );
                Ok(Outcome::Unknown {
                    order_ref: r,
                    detail: m,
                })
            }
        }
    }

    pub async fn cancel_option(&self, key: &BookKey, r: &str) -> Result<String> {
        if key.strategy() != ME {
            anyhow::bail!("only the {ME} book cancels its option orders");
        }
        self.store.probe_write()?;
        let Some(o) = self.store.option_order_by_ref(self.mode, r)? else {
            anyhow::bail!("no option order {r} in {}", self.mode);
        };
        if o.strategy != ME {
            anyhow::bail!("{r} is not the {ME} book's");
        }
        if !WORKING.contains(&o.status.as_str()) {
            anyhow::bail!("{r} is {}: nothing to cancel", o.status);
        }
        let Some(id) = o.broker_order_id.filter(|id| *id > 0) else {
            anyhow::bail!("{r} has no broker order id yet: wait for the read-back");
        };
        Ok(self.port.cancel_option_order(id as i32).await?)
    }

    fn option_refused(
        &self,
        i: &OptionIntent,
        day: Option<NaiveDate>,
        reason: SkipReason,
        detail: String,
    ) -> Result<Outcome> {
        let r = match day {
            Some(d) => option_ref(d, i.con_id, i.side, 1),
            None => format!("meopt-nodate-{}-{}", i.con_id, i.side.as_str()),
        };
        self.option_skip(i, &r, reason, detail, false)
    }

    fn option_skip(
        &self,
        i: &OptionIntent,
        r: &str,
        reason: SkipReason,
        detail: String,
        passing: bool,
    ) -> Result<Outcome> {
        self.store.insert_skip(&store::Skip {
            strategy: ME.into(),
            mode: self.mode,
            version: i.version.clone(),
            order_ref: r.to_string(),
            symbol: i.words(),
            side: i.side,
            shares: i.contracts as f64,
            reason,
            detail: detail.clone(),
        })?;
        Ok(Outcome::Skipped {
            order_ref: r.to_string(),
            reason,
            detail,
            passing,
        })
    }

    async fn option_checks(
        &self,
        i: &OptionIntent,
        r: &str,
        now: DateTime<Utc>,
        day: Option<NaiveDate>,
        dry: bool,
    ) -> Result<Checked, Refusal> {
        let db = |e: anyhow::Error| Refusal(SkipReason::PreviewFailed, format!("store: {e}"), true);
        let mut notices = vec![];
        let mut needs = Needs::new();
        let mut allowance = None;
        let buy = i.side == Side::Buy;
        let con = i.con_id as i64;

        if let Some(why) = i.invalid() {
            return refuse(SkipReason::OverOrderLimit, why);
        }
        let held_book = self
            .store
            .option_positions(ME, self.mode)
            .map_err(db)?
            .iter()
            .filter(|p| p.contract.con_id == con)
            .map(|p| p.contracts)
            .sum::<f64>();
        let selling = self
            .store
            .option_working_sell_contracts(ME, self.mode, con)
            .map_err(db)?;
        if !buy && i.contracts as f64 > held_book - selling {
            return refuse(
                SkipReason::NoShares,
                format!(
                    "sells {} contracts but the book holds {held_book} with {selling} already in working sales: a sale only closes",
                    i.contracts
                ),
            );
        }

        if !dry {
            if let Err(e) = self.store.probe_write() {
                return refuse_passing(
                    SkipReason::PreviewFailed,
                    format!("the store takes no write ({e:#}); nothing is sent until it does"),
                );
            }
            if buy
                && let Ok(free) = free_bytes(&self.root)
                && free < MIN_FREE_FOR_ENTRY
            {
                return refuse_passing(
                    SkipReason::PreviewFailed,
                    format!(
                        "only {} MB free on the disk; no new option until there is room (sales still go)",
                        free / (1024 * 1024)
                    ),
                );
            }
        }

        if let Some(h) = self
            .store
            .option_halts(Some(ME), self.mode)
            .map_err(db)?
            .into_iter()
            .find(|h| h.con_id.is_none() || h.con_id == Some(con))
        {
            return refuse(
                SkipReason::BooksMismatch,
                format!("option orders halted since {}: {}", h.since, h.detail),
            );
        }
        if buy && let Some(h) = self.store.halts(Some(ME), self.mode).map_err(db)?.first() {
            return refuse(
                SkipReason::BooksMismatch,
                format!("the {ME} book is halted since {}: {}", h.since, h.detail),
            );
        }

        let want = self.strategy_mode(ME).map_err(db)?;
        if want != self.mode && buy {
            return refuse(
                SkipReason::ModeMismatch,
                format!(
                    "{ME} is set to {want}; this order would go to the {} Gateway",
                    self.mode
                ),
            );
        }
        self.gateway_account(!dry).await?;

        let autonomy = if self.mode == Mode::Live {
            modes::live_autonomy_of(&self.mode_rows().map_err(db)?, ME)
        } else {
            self.system().autonomy_for(ME, self.mode)
        };
        match autonomy {
            Autonomy::Auto => {}
            Autonomy::Alerts => {
                return refuse(
                    SkipReason::AutonomyAlerts,
                    format!(
                        "the {ME} book is on alerts in {}: nothing is sent",
                        self.mode
                    ),
                );
            }
            Autonomy::Approve if !buy => {}
            Autonomy::Approve => {
                return refuse(
                    SkipReason::AwaitingApproval,
                    "approve mode is not built for options: nothing is sent",
                );
            }
        }

        let under = i.underlying.to_ascii_uppercase();
        if buy {
            match self.exclusions().map(|(x, _)| x) {
                Ok(x) => {
                    if let Some(item) = x.blocking(&under) {
                        let open = self
                            .store
                            .open_allowance(ME, self.mode, &under, now)
                            .map_err(db)?;
                        if let Some(id) = open {
                            allowance = Some(id);
                            notices.push(format!(
                                "{under} is on the list \"{}\"; you allowed it for one trade",
                                item.name
                            ));
                        } else if dry {
                            notices.push(format!(
                                "{under} is on your exclusion list \"{}\". You may still go ahead.",
                                item.name
                            ));
                        } else {
                            return refuse(
                                SkipReason::Excluded,
                                format!(
                                    "on the list \"{}\"; press Go ahead on the ticket to trade it once",
                                    item.name
                                ),
                            );
                        }
                    }
                }
                Err(e) => {
                    return refuse(
                        SkipReason::Excluded,
                        format!("exclusion checklist unreadable, every buy blocked: {e:#}"),
                    );
                }
            }
            if self.bot_funds().map_err(db)?.contains(&under) {
                return refuse(
                    SkipReason::Excluded,
                    format!(
                        "{under} is a fund a bot holds or trades: not until the expiry step is installed"
                    ),
                );
            }
        }

        let premium = i.premium();
        if buy {
            self.check_store_seal().await.map_err(db)?;
            let s = match self.option_lines().map_err(db)? {
                Ok(s) => s,
                Err(why) => return refuse(SkipReason::OverOrderLimit, why),
            };
            let Some(d) = day else {
                return refuse(
                    SkipReason::MarketClosed,
                    "no trading calendar for this date",
                );
            };
            if d != calendar::ny(now).0 {
                return refuse(
                    SkipReason::MarketClosed,
                    "option day limit orders go only while the market is open",
                );
            }
            let value = match self.fix_option_day_value(now) {
                Ok(v) if v.is_finite() && v > 0.0 => v,
                Ok(v) => {
                    return refuse(
                        SkipReason::NoMoney,
                        format!("the {ME} book's value today is ${v:.2}: no buy"),
                    );
                }
                Err(why) => return refuse(SkipReason::MarketClosed, why),
            };
            let line = |bp: i64| value * bp as f64 / 10000.0;
            let so_far = self
                .store
                .option_day_line_value(ME, self.mode, &d.to_string())
                .map_err(db)?;
            let today = so_far + premium;
            let (o1, o2, d1, d2) = (
                line(s.order_pct_bp),
                line(s.order_second_bp),
                line(s.day_pct_bp),
                line(s.day_second_bp),
            );
            if premium > o2 || today > d2 {
                needs.insert(
                    Need::OverSecondLine,
                    format!(
                        "${premium:.2} (${today:.2} today with this) is over a second line (${o2:.2} an order, ${d2:.2} a day, of ${value:.2}): your tick and a proof"
                    ),
                );
            } else if premium > o1 || today > d1 {
                needs.insert(
                    Need::OverFirstLine,
                    format!(
                        "${premium:.2} (${today:.2} today with this) is over a first line (${o1:.2} an order, ${d1:.2} a day, of ${value:.2}): your tick"
                    ),
                );
            }
        }

        let mut free = 0.0;
        if buy {
            let Some(book) = self.store.book(ME, self.mode).map_err(db)? else {
                return refuse(
                    SkipReason::NoMoney,
                    format!("{ME} has no {} book", self.mode),
                );
            };
            let stock_tied = self.store.working_buy_value(ME, self.mode).map_err(db)?;
            let option_tied = self
                .store
                .option_tied_buy_value(ME, self.mode)
                .map_err(db)?;
            free = book.cash - stock_tied - option_tied;
            if premium > free {
                return refuse(
                    SkipReason::NoMoney,
                    format!(
                        "needs ${premium:.2}; the book has ${free:.2} free (cash ${:.2}, ${stock_tied:.2} in working stock buys, ${option_tied:.2} in working option buys{})",
                        book.cash,
                        self.tied_words(ME)
                    ),
                );
            }
        }

        let rows = match self.port.positions_full().await {
            Ok(v) => v,
            Err(e) => {
                return refuse_passing(
                    SkipReason::BooksMismatch,
                    format!("could not read the broker's positions: {e}"),
                );
            }
        };
        let broker_count = match broker_option_count(&rows, i.con_id) {
            Ok(n) => n,
            Err(Count::Bad(why)) => return refuse(SkipReason::BooksMismatch, why),
            Err(Count::Twice(why)) => {
                self.listed_twice(i.con_id, now, &why);
                return refuse_passing(SkipReason::BooksMismatch, why);
            }
        };
        let own = self.store.option_own(self.mode, con).map_err(db)?;
        let ours = held_book + own;
        let mut own_write = None;
        if broker_count < 0.0 {
            return refuse(
                SkipReason::BooksMismatch,
                format!("the broker is short {broker_count} of this contract: nothing is sent"),
            );
        }
        if broker_count + 1e-9 < ours {
            return refuse(
                SkipReason::BooksMismatch,
                format!(
                    "the broker holds {broker_count} of this contract; the book holds {held_book} and you {own} outside it: nothing is sent until they agree"
                ),
            );
        }
        if buy && broker_count > ours + 1e-9 {
            let unsettled = self
                .store
                .option_orders_with_status(self.mode, WORKING)
                .map_err(db)?
                .iter()
                .any(|o| o.strategy == ME && o.contract.con_id == con);
            let unread = self.unread_option_fill(i.con_id).await?;
            if unsettled || unread {
                return refuse_passing(
                    SkipReason::BooksMismatch,
                    format!(
                        "the broker holds {broker_count} of this contract and the book {ours}, with {}: read back first",
                        if unsettled {
                            "an order of it still working or unclear"
                        } else {
                            "a fill of it not read yet"
                        }
                    ),
                );
            }
            own_write = Some((own, broker_count - held_book));
            needs.insert(
                Need::HeldOutside,
                format!(
                    "you hold {} of this contract outside the terminal (the broker {broker_count}, the book {held_book}); they stay yours: your tick",
                    broker_count - held_book
                ),
            );
        } else if buy && own > 0.0 {
            needs.insert(
                Need::HeldOutside,
                format!("you hold {own} of this contract outside the terminal; they stay yours: your tick"),
            );
        }
        if buy {
            let working = self
                .store
                .option_orders_with_status(self.mode, WORKING)
                .map_err(db)?
                .into_iter()
                .filter(|o| o.strategy == ME && o.contract.con_id == con)
                .count();
            if held_book > 0.0 || working > 0 {
                needs.insert(
                    Need::HeldOrWorking,
                    format!(
                        "the book already holds {held_book} of this contract with {working} order(s) of it working: your tick"
                    ),
                );
            }
        }

        let unclear = match day {
            Some(d) => self.option_unclear(d, i.con_id, i.side).map_err(db)?,
            None => vec![],
        };
        if !unclear.is_empty() {
            needs.insert(
                Need::Unclear,
                format!(
                    "An earlier order of this contract and side today has no clear answer: look at Orders ({}). It is never sent again. Your tick",
                    unclear
                        .iter()
                        .map(|(r, s)| format!("{r}, {s}"))
                        .collect::<Vec<_>>()
                        .join("; ")
                ),
            );
        }

        let infos = match self
            .port
            .option_details(&under, &ymd8(&i.expiry), i.strike, &i.right)
            .await
        {
            Ok(v) => v,
            Err(e) if no_answer(&e) => {
                return refuse_passing(SkipReason::PreviewFailed, format!("contract details: {e}"));
            }
            Err(e) => return refuse(SkipReason::PreviewFailed, format!("contract details: {e}")),
        };
        let [info] = infos.as_slice() else {
            return refuse(
                SkipReason::PreviewFailed,
                format!(
                    "IBKR lists {} contracts for {}, not one",
                    infos.len(),
                    i.words()
                ),
            );
        };
        let k = &info.contract;
        if let Err(why) = option_row_ok(k) {
            return refuse(SkipReason::PreviewFailed, why);
        }
        if k.con_id != i.con_id
            || k.currency != "USD"
            || k.trading_class.to_ascii_uppercase() != under
            || k.symbol.to_ascii_uppercase() != under
            || k.expiry != ymd8(&i.expiry)
            || (k.strike - i.strike).abs() > 1e-9
            || k.right != i.right
        {
            return refuse(
                SkipReason::PreviewFailed,
                format!(
                    "IBKR's contract is not the one asked for: con id {}, {} {} {} {} {} class {}",
                    k.con_id, k.symbol, k.expiry, k.strike, k.right, k.currency, k.trading_class
                ),
            );
        }
        let Some(d) = day else {
            return refuse(
                SkipReason::MarketClosed,
                "no trading calendar for this date",
            );
        };
        let expiry = NaiveDate::parse_from_str(&i.expiry, "%Y-%m-%d").expect("checked above");
        if expiry < d {
            return refuse(
                SkipReason::MarketClosed,
                format!("{} has expired", i.words()),
            );
        }
        if expiry == d && buy {
            notices.push(format!("{} expires today.", i.words()));
        }
        let tick = info.min_tick;
        if !(tick.is_finite() && tick > 0.0) {
            return refuse(
                SkipReason::PreviewFailed,
                format!("IBKR gives no price step for {}", i.words()),
            );
        }
        if i.limit < tick - 1e-9 || !on_tick(i.limit, tick) {
            return refuse(
                SkipReason::OverOrderLimit,
                format!(
                    "a limit of {} is not on this contract's price step of {tick}",
                    i.limit
                ),
            );
        }

        if !calendar::is_open(now) {
            return refuse(
                SkipReason::MarketClosed,
                "option day limit orders go only while the market is open",
            );
        }

        let spec = OptionOrderSpec {
            con_id: i.con_id,
            side: i.side,
            contracts: i.contracts,
            limit: i.limit,
            order_ref: r.to_string(),
        };
        let contract = OptionContract {
            con_id: con,
            underlying: under.clone(),
            expiry: i.expiry.clone(),
            strike: i.strike,
            right: i.right.clone(),
            multiplier: MULTIPLIER,
            local_symbol: k.local_symbol.clone(),
            trading_class: k.trading_class.clone(),
        };

        let preview = match self.port.preview_option_order(&spec).await {
            Ok(p) if p.ok() => p,
            Ok(p) => {
                return refuse(
                    SkipReason::PreviewFailed,
                    format!(
                        "broker preview refused: {} {} {}",
                        p.reject_reason,
                        p.warning,
                        p.notices.join("; ")
                    ),
                );
            }
            Err(e) if no_answer(&e) => {
                return refuse_passing(SkipReason::PreviewFailed, e.to_string());
            }
            Err(e) => return refuse(SkipReason::PreviewFailed, e.to_string()),
        };
        let mut margin = MarginSeen::NotAsked;
        if !buy {
            match preview.initial_margin_change {
                Some(m) if m.is_finite() && m < f64::MAX => {
                    margin = MarginSeen::NoRise;
                    if m > MARGIN_NOISE {
                        margin = MarginSeen::Rise(m);
                        needs.insert(
                            Need::Margin,
                            format!(
                                "IBKR's what-if says this sale would raise the margin by ${m:.2}: it may sell more than is held, or what it closes holds other margin down; your margin tick"
                            ),
                        );
                    }
                }
                _ => {
                    margin = MarginSeen::NoNumber;
                    notices.push(NO_MARGIN.into());
                    needs.insert(Need::Margin, format!("{NO_MARGIN}; your margin tick"));
                }
            }
            if !dry {
                let rows = match self.port.positions_full().await {
                    Ok(v) => v,
                    Err(e) => {
                        return refuse_passing(
                            SkipReason::BooksMismatch,
                            format!(
                                "could not read the broker's positions again before the send: {e}"
                            ),
                        );
                    }
                };
                let again = match broker_option_count(&rows, i.con_id) {
                    Ok(n) => n,
                    Err(Count::Bad(why)) => return refuse(SkipReason::BooksMismatch, why),
                    Err(Count::Twice(why)) => {
                        self.listed_twice(i.con_id, now, &why);
                        return refuse_passing(SkipReason::BooksMismatch, why);
                    }
                };
                if again + 1e-9 < ours {
                    return refuse_passing(
                        SkipReason::BooksMismatch,
                        format!(
                            "read again before the send, the broker holds {again} of this contract; the book holds {held_book} and you {own} outside it: nothing is sent"
                        ),
                    );
                }
            }
        }
        if buy {
            let commission = match preview.commission {
                Some(c)
                    if c.is_finite()
                        && c >= 0.0
                        && c <= option_commission_cap(i.contracts as f64) =>
                {
                    c
                }
                other => {
                    return refuse(
                        SkipReason::PreviewFailed,
                        format!("IBKR's what-if gave no usable commission ({other:?}): no buy"),
                    );
                }
            };
            if premium + commission > free {
                return refuse(
                    SkipReason::NoMoney,
                    format!(
                        "needs ${:.2} with IBKR's commission ${commission:.2}; the book has ${free:.2} free{}",
                        premium + commission,
                        match self.tied_words(ME) {
                            w if w.is_empty() => w,
                            w => format!(", after working option buys{w}"),
                        }
                    ),
                );
            }
        }
        Ok(Checked {
            spec,
            contract,
            preview,
            needs,
            notices,
            allowance,
            own: own_write,
            unclear: unclear.into_iter().map(|(r, _)| r).collect(),
            margin,
        })
    }

    pub(crate) fn listed_twice(&self, con_id: i32, now: DateTime<Utc>, why: &str) {
        let _ = self.note_once(
            ME,
            "option_listed_twice",
            &format!("{con_id}:{}", calendar::ny(now).0),
            why,
        );
    }

    async fn unread_option_fill(&self, con_id: i32) -> Result<bool, Refusal> {
        let db = |e: anyhow::Error| Refusal(SkipReason::PreviewFailed, format!("store: {e}"), true);
        let execs = match self.port.executions_full().await {
            Ok(v) => v,
            Err(e) => {
                return refuse_passing(
                    SkipReason::BooksMismatch,
                    format!("could not read the broker's fills: {e}"),
                );
            }
        };
        for x in execs.iter().filter(|x| x.contract.con_id == con_id) {
            let r = &x.execution.order_ref;
            if self
                .store
                .option_order_by_ref(self.mode, r)
                .map_err(db)?
                .is_some()
                && !self
                    .store
                    .option_fills(self.mode, r)
                    .map_err(db)?
                    .iter()
                    .any(|f| f.exec_id == x.execution.exec_id)
            {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(crate) fn option_read_back(
        &self,
        execs: &[ExecutionWithContract],
        open: &[OpenOrder],
        completed: &[OpenOrder],
        last: bool,
    ) -> (usize, usize, bool) {
        let mut booked = 0;
        for x in execs.iter().filter(|x| x.contract.sec_type == "OPT") {
            match self.book_option_execution(x) {
                Ok(true) => booked += 1,
                Ok(false) => {}
                Err(e) => {
                    let _ = self.note_once(
                        ME,
                        "option_read_back_error",
                        &x.execution.exec_id,
                        &format!(
                            "{}: an option fill could not be booked ({e:#}); tried again at the next read-back",
                            x.execution.order_ref
                        ),
                    );
                }
            }
        }
        let (updated, unsure) = match self.option_statuses(execs, open, completed, last) {
            Ok(v) => v,
            Err(e) => {
                let _ = self.note_once(
                    ME,
                    "option_read_back_error",
                    &format!("statuses {}", calendar::ny((self.clock)()).0),
                    &format!("option order statuses could not be read back ({e:#}); tried again at the next read-back"),
                );
                (0, true)
            }
        };
        (booked, updated, unsure)
    }

    fn option_halt(&self, con: Option<i64>, kind: &str, exec_id: &str, text: &str) -> Result<()> {
        if !self.store.notes(DEALT, Some(exec_id))?.is_empty() {
            return Ok(());
        }
        self.store.set_option_halt(ME, self.mode, con, kind, text)?;
        if self.note_once(ME, kind, exec_id, text)? {
            self.alert(ME, text);
        }
        Ok(())
    }

    fn book_option_execution(&self, x: &ExecutionWithContract) -> Result<bool> {
        let e = &x.execution;
        let con = x.contract.con_id as i64;
        let Some(o) = self.store.option_order_by_ref(self.mode, &e.order_ref)? else {
            let text = if self.store.order_by_ref(self.mode, &e.order_ref)?.is_some() {
                format!(
                    "an option execution ({} {} of con id {con} @ {}) carries the stock order reference '{}': not booked",
                    e.side, e.shares, e.price, e.order_ref
                )
            } else {
                format!(
                    "an option execution ({} {} of con id {con} @ {}) under ref '{}' is not an option order of the books: booked to no book",
                    e.side, e.shares, e.price, e.order_ref
                )
            };
            self.note_once("none", "option_unbooked_fill", &e.exec_id, &text)?;
            return Ok(false);
        };
        let Some(commission) = e.commission else {
            self.commission_waits(&o.order_ref, x)?;
            return Ok(false);
        };
        let booked = self.store.option_fills(self.mode, &o.order_ref)?;
        if booked.iter().any(|f| f.exec_id == e.exec_id) {
            return Ok(false);
        }
        if let Err(why) = option_row_ok(&x.contract) {
            self.option_halt(
                Some(o.contract.con_id),
                "option_bad_contract",
                &e.exec_id,
                &format!("{}: {why}; not booked, the contract halted", o.order_ref),
            )?;
            return Ok(false);
        }
        if !(e.price.is_finite() && e.price > 0.0) {
            self.option_halt(
                Some(o.contract.con_id),
                "option_bad_price",
                &e.exec_id,
                &format!(
                    "{}: a fill at {} is not a price above 0; not booked, the contract halted",
                    o.order_ref, e.price
                ),
            )?;
            return Ok(false);
        }
        let by_hand: Vec<&OptionFill> = booked
            .iter()
            .filter(|f| f.exec_id.starts_with("manual-"))
            .collect();
        if con == o.contract.con_id && !by_hand.is_empty() {
            let saved = serde_json::json!({
                "order_ref": o.order_ref,
                "exec_id": e.exec_id,
                "con_id": con,
                "side": e.side.as_str(),
                "contracts": e.shares,
                "price": e.price,
                "commission": commission,
                "filled_at": e.time,
            });
            if self
                .store
                .notes(REAL, Some(&e.exec_id))?
                .iter()
                .all(|n| n.mode != self.mode)
            {
                self.store
                    .insert_note(ME, self.mode, REAL, &e.exec_id, &saved.to_string())?;
            }
            self.option_halt(
                Some(o.contract.con_id),
                HAND,
                &e.exec_id,
                &format!(
                    "{}: IBKR lists execution {} ({} {} at {}, commission ${commission:.2}) and the order carries {}; not booked, the contract halted. If it is the fill booked by hand: Swap puts IBKR's in its place, at IBKR's numbers. If it is another fill: Book beside",
                    o.order_ref,
                    e.exec_id,
                    e.side,
                    e.shares,
                    e.price,
                    by_hand
                        .iter()
                        .map(|f| format!(
                            "{} ({} at {}, commission ${:.2}, booked by hand)",
                            f.exec_id, f.contracts, f.price, f.commission
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
            )?;
            return Ok(false);
        }
        let base = |id: &str| {
            id.rsplit_once('.')
                .map(|(b, _)| b.to_string())
                .unwrap_or_default()
        };
        if !base(&e.exec_id).is_empty()
            && let Some(was) = booked.iter().find(|f| base(&f.exec_id) == base(&e.exec_id))
        {
            self.option_halt(
                Some(o.contract.con_id),
                "option_corrected_fill",
                &e.exec_id,
                &format!(
                    "{}: execution {} ({} {} at {}, commission ${:.2}) corrects {} as booked ({} {} at {}, commission ${:.2}); not booked again, the contract halted. Book any difference on My trade (option), then Checked",
                    o.order_ref,
                    e.exec_id,
                    e.side,
                    e.shares,
                    e.price,
                    commission,
                    was.exec_id,
                    was.side.as_str(),
                    was.contracts,
                    was.price,
                    was.commission
                ),
            )?;
            return Ok(false);
        }
        let booked_n: f64 = booked.iter().map(|f| f.contracts).sum();
        let beyond_book = e.side == Side::Sell
            && self
                .store
                .option_positions(ME, self.mode)?
                .iter()
                .find(|p| p.contract.con_id == con)
                .map_or(0.0, |p| p.contracts)
                + 1e-9
                < e.shares;
        if con == o.contract.con_id && !beyond_book && booked_n + e.shares > o.contracts + 1e-9 {
            self.option_halt(
                Some(o.contract.con_id),
                "option_over_order",
                &e.exec_id,
                &format!(
                    "{}: execution {} ({} {} at {}, commission ${commission:.2}) would take the order over its {} contracts, {booked_n} booked already; not booked, the contract halted. Checked keeps the fills as they are booked",
                    o.order_ref, e.exec_id, e.side, e.shares, e.price, o.contracts
                ),
            )?;
            return Ok(false);
        }
        let f = OptionFill {
            mode: self.mode,
            order_ref: o.order_ref.clone(),
            exec_id: e.exec_id.clone(),
            con_id: con,
            side: e.side,
            contracts: e.shares,
            price: e.price,
            commission,
            filled_at: e.time.clone(),
        };
        match self.store.record_option_fill(&f)? {
            OptionFillOutcome::Booked => {
                if e.side == Side::Buy
                    && let Some(b) = self.store.book(ME, self.mode)?
                    && b.cash < 0.0
                {
                    let text = format!(
                        "{}: an option buy took the {ME} book's cash to ${:.2}",
                        o.order_ref, b.cash
                    );
                    if self.note_once(ME, "option_overdraft", &e.exec_id, &text)? {
                        self.alert(ME, &text);
                    }
                }
                Ok(true)
            }
            OptionFillOutcome::AlreadyBooked => Ok(false),
            OptionFillOutcome::UnknownOrder => {
                self.note_once(
                    "none",
                    "option_unbooked_fill",
                    &e.exec_id,
                    &format!(
                        "{}: no option order has this reference; booked to no book",
                        e.order_ref
                    ),
                )?;
                Ok(false)
            }
            OptionFillOutcome::NotTheOrders(why) => {
                self.option_halt(
                    Some(con),
                    "option_not_the_orders",
                    &e.exec_id,
                    &format!(
                        "{}: execution {} is not this order's ({why}); not booked, the contract halted",
                        o.order_ref, e.exec_id
                    ),
                )?;
                Ok(false)
            }
            OptionFillOutcome::WouldGoNegative { held } => {
                self.option_halt(
                    Some(con),
                    "option_negative_fill",
                    &e.exec_id,
                    &format!(
                        "{}: execution {} sold {} but the book holds {held}; not booked, the contract halted",
                        o.order_ref, e.exec_id, e.shares
                    ),
                )?;
                Ok(false)
            }
        }
    }

    fn option_statuses(
        &self,
        execs: &[ExecutionWithContract],
        open: &[OpenOrder],
        completed: &[OpenOrder],
        last: bool,
    ) -> Result<(usize, bool)> {
        let mut updated = 0;
        let mut unsure = false;
        let today = calendar::ny((self.clock)()).0.to_string();
        for o in self.store.option_orders_with_status(self.mode, WORKING)? {
            let same = |b: &&OpenOrder| b.order_ref == o.order_ref;
            let in_execs = execs.iter().any(|e| e.execution.order_ref == o.order_ref);
            let young = chrono::DateTime::parse_from_rfc3339(&o.created_at)
                .map(|t| Utc::now().signed_duration_since(t.with_timezone(&Utc)))
                .unwrap_or_default()
                < self.gone_after;
            let booked = self.store.option_fills(self.mode, &o.order_ref)?;
            let filled: f64 = booked.iter().map(|f| f.contracts).sum();
            let unbooked = execs.iter().any(|e| {
                e.execution.order_ref == o.order_ref
                    && !booked.iter().any(|f| f.exec_id == e.execution.exec_id)
            });
            let ended = |b: &OpenOrder| -> Option<&'static str> {
                match b.status.as_str() {
                    "Filled" if filled + 1e-9 >= o.contracts => Some("filled"),
                    "Filled" => None,
                    "Cancelled" | "ApiCancelled" if unbooked => None,
                    "Cancelled" | "ApiCancelled" => Some("cancelled"),
                    "Inactive" => Some("rejected"),
                    _ => None,
                }
            };
            let broker = open
                .iter()
                .find(same)
                .or_else(|| completed.iter().find(same));
            let (status, id, detail) = match broker {
                Some(b) if b.is_working() => {
                    if o.status == "working" && o.broker_order_id.is_some() {
                        continue;
                    }
                    ("working", Some(b.order_id), b.status.clone())
                }
                Some(b) => match ended(b) {
                    Some(st) => (st, Some(b.order_id).filter(|id| *id != 0), b.status.clone()),
                    None if b.status == "Filled" => {
                        if !in_execs && !young && o.session_day != today {
                            if !last {
                                if self
                                    .store
                                    .notes("option_fill_not_readable", Some(&o.order_ref))?
                                    .is_empty()
                                {
                                    unsure = true;
                                }
                                continue;
                            }
                            let text = format!(
                                "{}: filled at the broker, but its fill is not in today's executions; it cannot be booked from the API: book it on Missed fill (option)",
                                o.order_ref
                            );
                            if self.note_once(
                                ME,
                                "option_fill_not_readable",
                                &o.order_ref,
                                &text,
                            )? {
                                self.alert(ME, &text);
                            }
                        }
                        continue;
                    }
                    None => continue,
                },
                None if in_execs => continue,
                None => {
                    if young {
                        continue;
                    }
                    if !last {
                        unsure = true;
                        continue;
                    }
                    let detail = if o.status == "working" {
                        "not in the broker's open orders, completed orders or today's fills"
                    } else {
                        "never arrived at the broker: in none of its open orders, completed orders or today's fills"
                    };
                    self.alert(ME, &format!("{}: {detail}.", o.order_ref));
                    ("gone", None, detail.to_string())
                }
            };
            self.store.update_option_order(
                self.mode,
                &o.order_ref,
                status,
                id.map(|i| i as i64),
                &detail,
            )?;
            updated += 1;
        }
        Ok((updated, unsure))
    }

    fn commission_waits(&self, order_ref: &str, x: &ExecutionWithContract) -> Result<()> {
        let e = &x.execution;
        let seen = self.store.notes(COMMISSION_WAITING, Some(&e.exec_id))?;
        let Some(first) = seen.first() else {
            self.store.insert_note(
                ME,
                self.mode,
                COMMISSION_WAITING,
                &e.exec_id,
                &format!(
                    "{order_ref}: execution {} waits for its commission",
                    e.exec_id
                ),
            )?;
            return Ok(());
        };
        let waited = chrono::DateTime::parse_from_rfc3339(&first.created_at)
            .map(|t| Utc::now().signed_duration_since(t.with_timezone(&Utc)))
            .unwrap_or_default();
        if waited >= self.commission_after {
            let text = format!(
                "{order_ref}: execution {} ({} {} of con id {} at {}) has had no commission from IBKR since {}: not booked, its premium stays tied. If it does not come, book it on Missed fill (option) with IBKR's commission",
                e.exec_id, e.side, e.shares, x.contract.con_id, e.price, first.created_at
            );
            if self.note_once(ME, "option_commission_missing", &e.exec_id, &text)? {
                self.alert(ME, &text);
            }
        }
        Ok(())
    }

    pub fn last_option_compare(&self) -> Vec<String> {
        self.last_option_compare
            .lock()
            .expect("option compare")
            .clone()
    }

    pub(crate) fn option_compare(
        &self,
        rows: &[broker::PositionWithContract],
        execs: &[ExecutionWithContract],
        open: &[OpenOrder],
        completed: &[OpenOrder],
        last: bool,
        moving: bool,
    ) -> bool {
        match self.option_compare_inner(rows, execs, open, completed, last, moving) {
            Ok((problems, unsure)) => {
                *self.last_option_compare.lock().expect("option compare") = problems;
                unsure
            }
            Err(e) => {
                let _ = self.note_once(
                    ME,
                    "option_read_back_error",
                    &format!("compare {}", calendar::ny((self.clock)()).0),
                    &format!(
                        "the option comparison could not be made ({e:#}); nothing decided, tried again at the next read-back"
                    ),
                );
                false
            }
        }
    }

    fn option_compare_inner(
        &self,
        rows: &[broker::PositionWithContract],
        execs: &[ExecutionWithContract],
        open: &[OpenOrder],
        completed: &[OpenOrder],
        last: bool,
        moving: bool,
    ) -> Result<(Vec<String>, bool)> {
        let now = (self.clock)();
        let (today, t) = calendar::ny(now);
        let positions = self.store.option_positions(ME, self.mode)?;
        let orders: Vec<store::OptionOrderRow> = self
            .store
            .option_orders_with_status(self.mode, store::STATUSES)?
            .into_iter()
            .filter(|o| o.strategy == ME)
            .collect();
        let mut cons: BTreeMap<i64, OptionContract> = BTreeMap::new();
        for p in &positions {
            cons.insert(p.contract.con_id, p.contract.clone());
        }
        for o in &orders {
            cons.entry(o.contract.con_id)
                .or_insert_with(|| o.contract.clone());
        }
        let mut problems = vec![];
        let mut unsure = false;
        for (&con, k) in &cons {
            let words = format!("{} {} {} {}", k.underlying, k.expiry, k.strike, k.right);
            let held = positions
                .iter()
                .find(|p| p.contract.con_id == con)
                .map(|p| p.contracts)
                .unwrap_or(0.0);
            let own = self.store.option_own(self.mode, con)?;
            if let Ok(exp) = NaiveDate::parse_from_str(&k.expiry, "%Y-%m-%d")
                && (exp < today || (exp == today && t >= calendar::close_time(today)))
            {
                if held + own > 1e-9 {
                    let text = format!(
                        "{words} (con id {con}) expired on {exp}: waits for the expiry step"
                    );
                    let _ = self.note_once(
                        ME,
                        "option_expired",
                        &format!("{con}:{}", self.mode),
                        &text,
                    );
                    problems.push(text);
                }
                continue;
            }
            let broker = match broker_option_count(rows, con as i32) {
                Ok(n) => n,
                Err(Count::Bad(why)) => {
                    problems.push(format!("{words}: {why}; nothing decided"));
                    continue;
                }
                Err(Count::Twice(why)) => {
                    self.listed_twice(con as i32, now, &why);
                    problems.push(format!("{words}: {why}"));
                    continue;
                }
            };
            let mut pending = 0.0;
            for o in orders.iter().filter(|o| o.contract.con_id == con) {
                let fills = self.store.option_fills(self.mode, &o.order_ref)?;
                let sign = if o.side == Side::Buy { 1.0 } else { -1.0 };
                let listed: Vec<&ExecutionWithContract> = execs
                    .iter()
                    .filter(|x| x.execution.order_ref == o.order_ref)
                    .collect();
                for x in &listed {
                    if x.execution.commission.is_none()
                        && !fills.iter().any(|f| f.exec_id == x.execution.exec_id)
                    {
                        pending += sign * x.execution.shares;
                    }
                }
                if listed.is_empty() && WORKING.contains(&o.status.as_str()) {
                    let same = |b: &&OpenOrder| b.order_ref == o.order_ref;
                    if let Some(b) = open
                        .iter()
                        .find(same)
                        .or_else(|| completed.iter().find(same))
                        && b.status == "Filled"
                        && o.session_day == today.to_string()
                    {
                        let booked: f64 = fills.iter().map(|f| f.contracts).sum();
                        pending += sign * (o.contracts - booked).max(0.0);
                    }
                }
            }
            let books = held + own + pending;
            if (broker - books).abs() < 1e-9 {
                self.option_seen.lock().expect("option seen").remove(&con);
                if own.abs() < 1e-9 {
                    for o in orders.iter().filter(|o| {
                        o.contract.con_id == con
                            && o.side == Side::Buy
                            && o.status == "gone"
                            && o.session_day < today.to_string()
                    }) {
                        let listed = execs.iter().any(|x| x.execution.order_ref == o.order_ref);
                        let booked: f64 = self
                            .store
                            .option_fills(self.mode, &o.order_ref)?
                            .iter()
                            .map(|f| f.contracts)
                            .sum();
                        if listed || booked + 1e-9 >= o.contracts {
                            continue;
                        }
                        if !last {
                            unsure = true;
                            continue;
                        }
                        let text = format!(
                            "{}: gone at the broker, and the broker's count of {words} agrees with the books without it: cancelled with {booked} of {} filled; its cash is free. If it did fill and was sold again in IBKR's own app, the book holds neither trade",
                            o.order_ref, o.contracts
                        );
                        self.alert(ME, &text);
                        self.store.update_option_order(
                            self.mode,
                            &o.order_ref,
                            "cancelled",
                            None,
                            &text,
                        )?;
                        self.store.insert_note(
                            ME,
                            self.mode,
                            "option_gone_unfilled",
                            &o.order_ref,
                            &text,
                        )?;
                    }
                }
                if !moving
                    && self.store.clear_option_halt(
                        ME,
                        self.mode,
                        Some(con),
                        MISMATCH,
                        "the program (the counts agree)",
                    )? > 0
                {
                    let text = format!(
                        "{words} (con id {con}): the books and the broker agree again at {broker}; its option halt is cleared"
                    );
                    self.alert(ME, &text);
                    self.store.insert_note(
                        ME,
                        self.mode,
                        "option_mismatch_cleared",
                        &con.to_string(),
                        &text,
                    )?;
                }
                continue;
            }
            let text = format!(
                "{words} (con id {con}): the books hold {books} (the book {held}, yours {own}, fills not booked yet {pending}), the broker {broker}"
            );
            problems.push(text.clone());
            let halt = self
                .store
                .option_halts(Some(ME), self.mode)?
                .into_iter()
                .find(|h| h.con_id == Some(con) && h.reason == MISMATCH);
            let halted = halt.is_some();
            let confirmed = halt.as_ref().is_some_and(|h| h.detail == text)
                || self
                    .option_seen
                    .lock()
                    .expect("option seen")
                    .get(&con)
                    .is_some_and(|t| *t == text);
            if halted && confirmed {
                continue;
            }
            if !last {
                unsure = true;
                continue;
            }
            self.option_seen
                .lock()
                .expect("option seen")
                .insert(con, text.clone());
            if let Some(h) = halt {
                if h.detail == text {
                    continue;
                }
                self.store.insert_note(
                    ME,
                    self.mode,
                    "option_mismatch_changed",
                    &con.to_string(),
                    &format!("{text}: the contract stays halted"),
                )?;
                continue;
            }
            if self
                .store
                .set_option_halt(ME, self.mode, Some(con), MISMATCH, &text)?
            {
                let text = format!(
                    "{text}: the {ME} book's {} orders of this contract are halted until they agree",
                    self.mode
                );
                self.alert(ME, &text);
                self.store
                    .insert_note(ME, self.mode, MISMATCH, &con.to_string(), &text)?;
            }
        }
        Ok((problems, unsure))
    }

    pub async fn option_checked(&self, key: &BookKey, con_id: i64, by: &str) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let halts: Vec<store::OptionHalt> = self
            .store
            .option_halts(Some(ME), self.mode)?
            .into_iter()
            .filter(|h| h.con_id == Some(con_id) && h.reason != MISMATCH)
            .collect();
        if halts.is_empty() {
            anyhow::bail!(
                "con id {con_id} has no halt an execution set in {}; a difference of counts clears itself once they agree",
                self.mode
            );
        }
        let left = self.hand_left(con_id)?;
        if !left.is_empty() {
            anyhow::bail!(
                "con id {con_id}: IBKR's execution {} is held back beside a fill booked by hand and is booked nowhere: Swap or Book beside it (or take the hand fill back the same session)",
                left.join(", ")
            );
        }
        let mark = format!("-{con_id}-");
        let mut dealt: Vec<String> = vec![];
        for h in &halts {
            for n in self.store.notes(&h.reason, None)? {
                if n.mode == self.mode
                    && n.text.split(':').next().is_some_and(|r| r.contains(&mark))
                    && self.store.notes(DEALT, Some(&n.r#ref))?.is_empty()
                {
                    self.store.insert_note(
                        ME,
                        self.mode,
                        DEALT,
                        &n.r#ref,
                        &format!("execution {} checked by {by}", n.r#ref),
                    )?;
                    dealt.push(n.r#ref.clone());
                }
            }
            self.store
                .clear_option_halt(ME, self.mode, Some(con_id), &h.reason, by)?;
        }
        let words = format!(
            "con id {con_id} ({}): {} cleared; execution(s) {} are not halted on again",
            self.mode,
            halts
                .iter()
                .map(|h| h.reason.as_str())
                .collect::<Vec<_>>()
                .join(", "),
            if dealt.is_empty() {
                "none".to_string()
            } else {
                dealt.join(", ")
            }
        );
        self.store.insert_change(
            "option_halt_checked",
            &halts
                .iter()
                .map(|h| h.detail.as_str())
                .collect::<Vec<_>>()
                .join("; "),
            &words,
            by,
        )?;
        Ok(words)
    }

    pub async fn my_trade_option(&self, key: &BookKey, con_id: i64, by: &str) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        if !self
            .store
            .option_halts(Some(ME), self.mode)?
            .iter()
            .any(|h| h.con_id == Some(con_id) && h.reason == MISMATCH)
        {
            anyhow::bail!(
                "con id {con_id} has no halt for a difference of counts in {}: My trade (option) is for that",
                self.mode
            );
        }
        let (today, _) = calendar::ny((self.clock)());
        let last_session = last_trading_day(today);
        for o in self
            .store
            .option_orders_with_status(self.mode, store::STATUSES)?
            .iter()
            .filter(|o| o.strategy == ME && o.contract.con_id == con_id)
        {
            let booked: f64 = self
                .store
                .option_fills(self.mode, &o.order_ref)?
                .iter()
                .map(|f| f.contracts)
                .sum();
            let open = WORKING.contains(&o.status.as_str())
                || (o.status == "gone" && o.session_day >= last_session.to_string())
                || (o.status == "filled" && booked + 1e-9 < o.contracts);
            if open {
                anyhow::bail!(
                    "{} is {} with {booked} of {} booked: it may be the difference; let it settle, or book its fill on Missed fill (option)",
                    o.order_ref,
                    o.status,
                    o.contracts
                );
            }
        }
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, con_id as i32) {
            Ok(n) => n,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        for x in execs.iter().filter(|x| x.contract.con_id as i64 == con_id) {
            if self
                .store
                .option_order_by_ref(self.mode, &x.execution.order_ref)?
                .is_some()
                && !self
                    .store
                    .option_fills(self.mode, &x.execution.order_ref)?
                    .iter()
                    .any(|f| f.exec_id == x.execution.exec_id)
            {
                anyhow::bail!(
                    "IBKR lists execution {} of {} not booked yet: read back first",
                    x.execution.exec_id,
                    x.execution.order_ref
                );
            }
        }
        let held = self
            .store
            .option_positions(ME, self.mode)?
            .iter()
            .find(|p| p.contract.con_id == con_id)
            .map(|p| p.contracts)
            .unwrap_or(0.0);
        let own = self.store.option_own(self.mode, con_id)?;
        let new_own = broker - held;
        if new_own < -1e-9 {
            anyhow::bail!(
                "the broker holds {broker} of con id {con_id} and the book {held}: fewer than the book, so it is not a trade of yours outside it; a sale of the book's is booked on Missed fill (option)"
            );
        }
        if (new_own - own).abs() < 1e-9 {
            anyhow::bail!("con id {con_id}: yours are {own} already; nothing differs");
        }
        let words = format!(
            "My trade (option): the broker holds {broker} of con id {con_id}, the book {held}: yours {own} -> {new_own}"
        );
        let batch = self.store.adjust_option(
            &OptionAdjust {
                strategy: ME.into(),
                mode: self.mode,
                kind: OptionAdjustKind::Own,
                con_id,
                contracts_before: own,
                contracts_after: new_own.max(0.0),
                avg_after: 0.0,
                cash_after: None,
                reason: "my_trade".into(),
                words: words.clone(),
            },
            by,
        )?;
        let _ = self.sync_held().await;
        Ok(format!("{words} (adjustment {batch}; Undo puts it back)"))
    }

    pub async fn undo_option_adjustment(&self, key: &BookKey, by: &str) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let Some(batch) = self.store.option_undoable(ME, self.mode)? else {
            anyhow::bail!(
                "the {ME} book has no option adjustment in {} that can be undone",
                self.mode
            );
        };
        let line = self
            .store
            .undo_option_adjustment(ME, self.mode, batch, by)?;
        let _ = self.sync_held().await;
        Ok(line)
    }

    pub async fn book_missed_option_fill(
        &self,
        key: &BookKey,
        m: &OptionMissedFill,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let Some(o) = self.store.option_order_by_ref(self.mode, &m.order_ref)? else {
            anyhow::bail!("no option order {} in {}", m.order_ref, self.mode);
        };
        if o.strategy != ME {
            anyhow::bail!("{} is not the {ME} book's", o.order_ref);
        }
        let n = m.contracts;
        if !(n.is_finite() && n >= 1.0 && n.fract() == 0.0) {
            anyhow::bail!("{n} is not a whole number of contracts of 1 or more");
        }
        if !(m.price.is_finite() && m.price > 0.0) {
            anyhow::bail!("a price of {} is not above 0", m.price);
        }
        let inside = match o.side {
            Side::Buy => m.price <= o.limit_price + 1e-9,
            Side::Sell => m.price + 1e-9 >= o.limit_price,
        };
        if !inside {
            anyhow::bail!(
                "a {} at {} is outside the order's limit of {}",
                o.side.as_str(),
                m.price,
                o.limit_price
            );
        }
        let cap = option_commission_cap(n);
        if !(m.commission.is_finite() && m.commission >= 0.0 && m.commission <= cap + 1e-9) {
            anyhow::bail!(
                "a commission of {} is not between $0 and the most for {n} contracts, $10 plus $10 a contract (${cap:.2})",
                m.commission
            );
        }
        let fills = self.store.option_fills(self.mode, &o.order_ref)?;
        let booked: f64 = fills.iter().map(|f| f.contracts).sum();
        if booked + n > o.contracts + 1e-9 {
            anyhow::bail!(
                "{} is for {} contracts and {booked} are booked: {n} more is more than the order",
                o.order_ref,
                o.contracts
            );
        }
        let open = self
            .port
            .open_orders()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's open orders: {e}"))?;
        if open
            .iter()
            .any(|b| b.order_ref == o.order_ref && b.is_working())
        {
            anyhow::bail!(
                "{} is still working at the broker: its fills come back by themselves",
                o.order_ref
            );
        }
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        let listed: Vec<&ExecutionWithContract> = execs
            .iter()
            .filter(|x| {
                x.execution.order_ref == o.order_ref
                    && !fills.iter().any(|f| f.exec_id == x.execution.exec_id)
            })
            .collect();
        let exec_id = if let Some(x) = listed
            .iter()
            .find(|x| Some(&x.execution.exec_id) == m.exec_id.as_ref())
        {
            if x.execution.commission.is_some() {
                anyhow::bail!(
                    "IBKR lists execution {} with its commission: it is booked at the next read-back",
                    x.execution.exec_id
                );
            }
            if (x.execution.shares - n).abs() > 1e-9 || (x.execution.price - m.price).abs() > 1e-9 {
                anyhow::bail!(
                    "IBKR lists execution {} as {} at {}: book it as listed",
                    x.execution.exec_id,
                    x.execution.shares,
                    x.execution.price
                );
            }
            x.execution.exec_id.clone()
        } else if let Some(x) = listed.first() {
            anyhow::bail!(
                "IBKR lists execution {} of {} ({} at {}) not booked: book that one, by its id",
                x.execution.exec_id,
                o.order_ref,
                x.execution.shares,
                x.execution.price
            );
        } else if let Some(id) = &m.exec_id {
            anyhow::bail!("IBKR does not list execution {id} today: leave the id empty");
        } else {
            format!("manual-{}-{}", o.order_ref, fills.len() + 1)
        };
        let con = o.contract.con_id;
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, con as i32) {
            Ok(b) => b,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let held = self
            .store
            .option_positions(ME, self.mode)?
            .iter()
            .find(|p| p.contract.con_id == con)
            .map(|p| p.contracts)
            .unwrap_or(0.0);
        let own = self.store.option_own(self.mode, con)?;
        let mut pending = 0.0;
        for x in execs.iter().filter(|x| {
            x.contract.con_id as i64 == con
                && x.execution.commission.is_none()
                && x.execution.exec_id != exec_id
        }) {
            if let Some(r) = self
                .store
                .option_order_by_ref(self.mode, &x.execution.order_ref)?
                && !self
                    .store
                    .option_fills(self.mode, &r.order_ref)?
                    .iter()
                    .any(|f| f.exec_id == x.execution.exec_id)
            {
                pending += if r.side == Side::Buy {
                    x.execution.shares
                } else {
                    -x.execution.shares
                };
            }
        }
        let ours = held + pending;
        let own_taken = match o.side {
            Side::Buy => {
                let free = broker - ours - own;
                if free + 1e-9 >= n {
                    0.0
                } else if broker - ours + 1e-9 >= n {
                    (n - free.max(0.0)).min(own)
                } else {
                    anyhow::bail!(
                        "the broker holds {broker} of con id {con}; the book {held}, fills not booked {pending}, yours {own}: no gap of {n} to book"
                    );
                }
            }
            Side::Sell => {
                if held + 1e-9 < n || ours + own - broker + 1e-9 < n {
                    anyhow::bail!(
                        "the broker holds {broker} of con id {con}; the book {held}, fills not booked {pending}, yours {own}: no gap of {n} to book"
                    );
                }
                0.0
            }
        };
        let words = format!(
            "Missed fill (option): {} {n} of {} at {} booked under {} ({exec_id}){}",
            o.side.as_str(),
            o.contract.local_symbol,
            m.price,
            o.order_ref,
            if own_taken > 0.0 {
                format!(", {own_taken} moved out of yours into the book")
            } else {
                String::new()
            }
        );
        self.store.book_missed_option_fill(
            &MissedOptionFill {
                fill: OptionFill {
                    mode: self.mode,
                    order_ref: o.order_ref.clone(),
                    exec_id: exec_id.clone(),
                    con_id: con,
                    side: o.side,
                    contracts: n,
                    price: m.price,
                    commission: m.commission,
                    filled_at: m.filled_at.clone(),
                },
                own_before: own,
                own_taken,
                words: words.clone(),
            },
            by,
        )?;
        let _ = self.sync_held().await;
        Ok(words)
    }

    pub async fn take_back_missed_option_fill(
        &self,
        key: &BookKey,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let reason = format!("{}{exec_id}", store::MISSED_FILL);
        let booked = self
            .store
            .option_adjustments(self.mode)?
            .into_iter()
            .find(|r| r["reason"].as_str() == Some(&reason) && r["undone_at"].is_null())
            .and_then(|r| r["created_at"].as_str().map(str::to_string));
        let Some(booked) = booked else {
            anyhow::bail!(
                "no fill booked by hand as execution {exec_id} in {}",
                self.mode
            );
        };
        let now = (self.clock)();
        let allowed = chrono::DateTime::parse_from_rfc3339(&booked)
            .ok()
            .map(|t| t.with_timezone(&Utc))
            .is_some_and(|b| {
                let (bd, _) = calendar::ny(b);
                let (nd, nt) = calendar::ny(now);
                let close_day = calendar::session_day(b).unwrap_or(bd);
                nd < close_day || (nd == close_day && nt < calendar::close_time(close_day))
            });
        if !allowed {
            anyhow::bail!(
                "execution {exec_id} was booked by hand at {booked}: it can be taken back only until the close of that session; when IBKR's execution of it has come, Swap puts IBKR's in its place"
            );
        }
        let line = self
            .store
            .take_back_missed_option_fill(self.mode, exec_id, by)?;
        let _ = self.sync_held().await;
        Ok(line)
    }

    fn saved_real(&self, exec_id: &str) -> Result<OptionFill> {
        let Some(n) = self
            .store
            .notes(REAL, Some(exec_id))?
            .into_iter()
            .find(|n| n.mode == self.mode)
        else {
            anyhow::bail!(
                "no execution {exec_id} held back beside a fill booked by hand in {}",
                self.mode
            );
        };
        let v: serde_json::Value = serde_json::from_str(&n.text)?;
        let num = |k: &str| {
            v[k].as_f64()
                .ok_or_else(|| anyhow::anyhow!("execution {exec_id}: no {k} kept"))
        };
        Ok(OptionFill {
            mode: self.mode,
            order_ref: v["order_ref"].as_str().unwrap_or_default().to_string(),
            exec_id: exec_id.to_string(),
            con_id: v["con_id"]
                .as_i64()
                .ok_or_else(|| anyhow::anyhow!("execution {exec_id}: no con id kept"))?,
            side: Side::parse(v["side"].as_str().unwrap_or_default())
                .ok_or_else(|| anyhow::anyhow!("execution {exec_id}: no side kept"))?,
            contracts: num("contracts")?,
            price: num("price")?,
            commission: num("commission")?,
            filled_at: v["filled_at"].as_str().unwrap_or_default().to_string(),
        })
    }

    fn dealt_mark(&self, con_id: i64, exec_id: &str, note: String) -> Result<store::HandDealt> {
        let rest = self
            .hand_left(con_id)?
            .into_iter()
            .filter(|e| e != exec_id)
            .count();
        Ok(store::HandDealt {
            exec_id: exec_id.to_string(),
            note_kind: DEALT.to_string(),
            note,
            clear: (rest == 0).then(|| (con_id, HAND.to_string())),
        })
    }

    fn unbooked_of(
        &self,
        execs: &[ExecutionWithContract],
        con_id: i64,
        except: &str,
    ) -> Result<f64> {
        let mut pending = 0.0;
        for x in execs
            .iter()
            .filter(|x| x.contract.con_id as i64 == con_id && x.execution.exec_id != except)
        {
            if let Some(r) = self
                .store
                .option_order_by_ref(self.mode, &x.execution.order_ref)?
                && !self
                    .store
                    .option_fills(self.mode, &r.order_ref)?
                    .iter()
                    .any(|f| f.exec_id == x.execution.exec_id)
            {
                pending += if r.side == Side::Buy {
                    x.execution.shares
                } else {
                    -x.execution.shares
                };
            }
        }
        Ok(pending)
    }

    fn another_may_explain(&self, con_id: i64, but: &str) -> Result<Option<String>> {
        let (today, _) = calendar::ny((self.clock)());
        let last_session = last_trading_day(today);
        for x in self
            .store
            .option_orders_with_status(self.mode, store::STATUSES)?
            .iter()
            .filter(|x| x.strategy == ME && x.contract.con_id == con_id && x.order_ref != but)
        {
            let booked: f64 = self
                .store
                .option_fills(self.mode, &x.order_ref)?
                .iter()
                .map(|f| f.contracts)
                .sum();
            if WORKING.contains(&x.status.as_str())
                || (x.status == "gone" && x.session_day >= last_session.to_string())
                || (x.status == "filled" && booked + 1e-9 < x.contracts)
            {
                return Ok(Some(format!(
                    "{} of the same contract is {} with {booked} of {} booked",
                    x.order_ref, x.status, x.contracts
                )));
            }
        }
        Ok(None)
    }

    fn hand_left(&self, con_id: i64) -> Result<Vec<String>> {
        let mut left = vec![];
        for n in self.store.notes(REAL, None)? {
            if n.mode != self.mode || !self.store.notes(DEALT, Some(&n.r#ref))?.is_empty() {
                continue;
            }
            let Ok(f) = self.saved_real(&n.r#ref) else {
                continue;
            };
            if f.con_id == con_id
                && !self
                    .store
                    .option_fills(self.mode, &f.order_ref)?
                    .iter()
                    .any(|b| b.exec_id == f.exec_id)
            {
                left.push(n.r#ref.clone());
            }
        }
        Ok(left)
    }

    pub async fn swap_hand_fill(
        &self,
        key: &BookKey,
        hand_id: &str,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        if !hand_id.starts_with(HAND_ID) {
            anyhow::bail!(
                "{hand_id} is not a fill booked by hand (those begin {HAND_ID}): Swap takes only those; nothing changed"
            );
        }
        let real = self.saved_real(exec_id)?;
        self.real_inside(&real)?;
        let words =
            format!("Swap: IBKR's execution {exec_id} in the place of {hand_id}, booked by hand");
        let dealt = self.dealt_mark(
            real.con_id,
            exec_id,
            format!("execution {exec_id} booked by {by}"),
        )?;
        let line = self.store.swap_hand_fill_marked(
            self.mode,
            hand_id,
            &real,
            &words,
            by,
            Some(&dealt),
        )?;
        let _ = self.sync_held().await;
        Ok(line)
    }

    pub async fn take_out_hand_fill(
        &self,
        key: &BookKey,
        hand_id: &str,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let words = format!(
            "Take out: {hand_id}, booked by hand, is IBKR's execution {exec_id}, booked beside it"
        );
        let line = self
            .store
            .take_out_hand_fill(self.mode, hand_id, exec_id, &words, by)?;
        let _ = self.sync_held().await;
        Ok(line)
    }

    fn real_inside(&self, real: &OptionFill) -> Result<()> {
        let Some(o) = self.store.option_order_by_ref(self.mode, &real.order_ref)? else {
            anyhow::bail!("no option order {} in {}", real.order_ref, self.mode);
        };
        let inside = real.price.is_finite()
            && real.price > 0.0
            && match o.side {
                Side::Buy => real.price <= o.limit_price + 1e-9,
                Side::Sell => real.price + 1e-9 >= o.limit_price,
            };
        if !inside {
            anyhow::bail!(
                "execution {} is kept at {}, outside {}'s limit of {}: nothing changed",
                real.exec_id,
                real.price,
                o.order_ref,
                o.limit_price
            );
        }
        let cap = option_commission_cap(real.contracts);
        if !(real.commission.is_finite() && real.commission >= 0.0 && real.commission <= cap + 1e-9)
        {
            anyhow::bail!(
                "execution {} is kept with a commission of {}, not between $0 and ${cap:.2}: nothing changed",
                real.exec_id,
                real.commission
            );
        }
        Ok(())
    }

    pub async fn option_checked_keep_hand(
        &self,
        key: &BookKey,
        con_id: i64,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        if !self.hand_left(con_id)?.iter().any(|e| e == exec_id) {
            anyhow::bail!(
                "execution {exec_id} is not held back beside a fill booked by hand for con id {con_id} in {}",
                self.mode
            );
        }
        let real = self.saved_real(exec_id)?;
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        let pending = self.unbooked_of(&execs, con_id, exec_id)?;
        if pending.abs() > 1e-9 {
            anyhow::bail!(
                "IBKR lists other executions of con id {con_id} not booked ({pending}): read back first"
            );
        }
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, con_id as i32) {
            Ok(n) => n,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let held = self.held_of(con_id)?;
        let own = self.store.option_own(self.mode, con_id)?;
        if (broker - held - own).abs() > 1e-9 {
            anyhow::bail!(
                "the broker holds {broker} of con id {con_id}, the book {held} and yours {own}: they differ, so execution {exec_id} cannot be kept out; nothing changed"
            );
        }
        let words = format!(
            "Checked: IBKR's execution {exec_id} ({} {} at {}, commission ${:.2}) kept out of the books under {}; the fill booked by hand stays as booked; the broker holds {broker}, the book {held}, yours {own}",
            real.side.as_str(),
            real.contracts,
            real.price,
            real.commission,
            real.order_ref
        );
        let dealt = self.dealt_mark(
            con_id,
            exec_id,
            format!("execution {exec_id} kept out by {by}: the counts agree without it"),
        )?;
        self.store
            .mark_dealt(ME, self.mode, &dealt, (HAND_KEPT, "", &words), by)?;
        Ok(words)
    }

    fn held_of(&self, con_id: i64) -> Result<f64> {
        Ok(self
            .store
            .option_positions(ME, self.mode)?
            .iter()
            .find(|p| p.contract.con_id == con_id)
            .map(|p| p.contracts)
            .unwrap_or(0.0))
    }

    pub async fn book_beside_hand_fill(
        &self,
        key: &BookKey,
        exec_id: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let real = self.saved_real(exec_id)?;
        self.real_inside(&real)?;
        let Some(o) = self.store.option_order_by_ref(self.mode, &real.order_ref)? else {
            anyhow::bail!("no option order {} in {}", real.order_ref, self.mode);
        };
        if let Some(why) = self.another_may_explain(real.con_id, &o.order_ref)? {
            anyhow::bail!(
                "{why}: it may explain the broker's count, so Book beside could count the fill booked by hand twice; let it settle first"
            );
        }
        let booked: f64 = self
            .store
            .option_fills(self.mode, &o.order_ref)?
            .iter()
            .map(|f| f.contracts)
            .sum();
        if booked + real.contracts > o.contracts + 1e-9 {
            anyhow::bail!(
                "{} is for {} contracts and {booked} are booked: execution {exec_id} beside them is more than the order; if it is the fill booked by hand, Swap",
                o.order_ref,
                o.contracts
            );
        }
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, real.con_id as i32) {
            Ok(n) => n,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        let pending = self.unbooked_of(&execs, real.con_id, exec_id)?;
        let held = self.held_of(real.con_id)?;
        let own = self.store.option_own(self.mode, real.con_id)?;
        let after = match real.side {
            Side::Buy => held + pending + own + real.contracts,
            Side::Sell => held + pending + own - real.contracts,
        };
        let counted_twice = match real.side {
            Side::Buy => after > broker + 1e-9,
            Side::Sell => after + 1e-9 < broker,
        };
        if counted_twice {
            anyhow::bail!(
                "the broker holds {broker} of con id {}; the book {held}, fills not booked {pending} and yours {own}: with execution {exec_id} beside them the books would hold {after}, so it is the fill booked by hand: Swap",
                real.con_id
            );
        }
        let line = format!(
            "Book beside: execution {exec_id} ({} {} at {}, commission ${:.2}) booked under {}",
            real.side.as_str(),
            real.contracts,
            real.price,
            real.commission,
            o.order_ref
        );
        let dealt = self.dealt_mark(
            real.con_id,
            exec_id,
            format!("execution {exec_id} booked by {by}"),
        )?;
        match self.store.book_beside_marked(&real, &line, by, &dealt)? {
            OptionFillOutcome::Booked => {}
            other => anyhow::bail!("execution {exec_id} not booked ({other:?})"),
        }
        let _ = self.sync_held().await;
        Ok(line)
    }

    pub async fn option_did_not_fill(
        &self,
        key: &BookKey,
        order_ref: &str,
        by: &str,
    ) -> Result<String> {
        me_key(key)?;
        let _one = self.read_back.lock().await;
        let Some(o) = self.store.option_order_by_ref(self.mode, order_ref)? else {
            anyhow::bail!("no option order {order_ref} in {}", self.mode);
        };
        if o.strategy != ME || o.side != Side::Buy || o.status != "gone" {
            anyhow::bail!(
                "{order_ref} is a {} {} of {}: only a gone buy of the {ME} book is ended this way",
                o.status,
                o.side.as_str(),
                o.strategy
            );
        }
        let (today, t) = calendar::ny((self.clock)());
        let over = NaiveDate::parse_from_str(&o.session_day, "%Y-%m-%d")
            .is_ok_and(|d| d < today || (d == today && t >= calendar::close_time(d)));
        if !over {
            anyhow::bail!(
                "{order_ref} is of {}: only after that session's close",
                o.session_day
            );
        }
        let con = o.contract.con_id;
        let last_session = last_trading_day(today);
        for x in self
            .store
            .option_orders_with_status(self.mode, store::STATUSES)?
            .iter()
            .filter(|x| x.strategy == ME && x.contract.con_id == con && x.order_ref != o.order_ref)
        {
            let booked: f64 = self
                .store
                .option_fills(self.mode, &x.order_ref)?
                .iter()
                .map(|f| f.contracts)
                .sum();
            if WORKING.contains(&x.status.as_str())
                || (x.status == "gone" && x.session_day >= last_session.to_string())
                || (x.status == "filled" && booked + 1e-9 < x.contracts)
            {
                anyhow::bail!(
                    "{} of the same contract is {} with {booked} of {} booked: it may hide this buy's fill in the broker's count; let it settle, or book its fill on Missed fill (option)",
                    x.order_ref,
                    x.status,
                    x.contracts
                );
            }
        }
        let open = self
            .port
            .open_orders()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's open orders: {e}"))?;
        if open
            .iter()
            .any(|b| b.order_ref == o.order_ref && b.is_working())
        {
            anyhow::bail!("{order_ref} is working at the broker");
        }
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        if let Some(x) = execs.iter().find(|x| x.execution.order_ref == o.order_ref) {
            anyhow::bail!(
                "IBKR lists execution {} of {order_ref}: it filled",
                x.execution.exec_id
            );
        }
        for x in execs.iter().filter(|x| x.contract.con_id as i64 == con) {
            if self
                .store
                .option_order_by_ref(self.mode, &x.execution.order_ref)?
                .is_some()
                && !self
                    .store
                    .option_fills(self.mode, &x.execution.order_ref)?
                    .iter()
                    .any(|f| f.exec_id == x.execution.exec_id)
            {
                anyhow::bail!(
                    "IBKR lists execution {} of {} not booked yet: read back first",
                    x.execution.exec_id,
                    x.execution.order_ref
                );
            }
        }
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, con as i32) {
            Ok(n) => n,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let held = self
            .store
            .option_positions(ME, self.mode)?
            .iter()
            .find(|p| p.contract.con_id == con)
            .map(|p| p.contracts)
            .unwrap_or(0.0);
        let own = self.store.option_own(self.mode, con)?;
        if broker > held + own + 1e-9 {
            anyhow::bail!(
                "the broker holds {broker} of con id {con}, the book {held} and yours {own}: the extra may be this buy; book it on Missed fill (option)"
            );
        }
        let booked: f64 = self
            .store
            .option_fills(self.mode, &o.order_ref)?
            .iter()
            .map(|f| f.contracts)
            .sum();
        let tied = (o.contracts - booked).max(0.0) * o.limit_price * o.contract.multiplier;
        let text = format!(
            "{order_ref}: did not fill, by {by}'s word (the broker holds {broker} of con id {con}, the book {held}, yours {own}): cancelled with {booked} of {} filled; ${tied:.2} of cash is free",
            o.contracts
        );
        self.store
            .end_gone_buy_unfilled(self.mode, &o.order_ref, &text, by)?;
        Ok(text)
    }

    pub(crate) fn tied_words(&self, strategy: &str) -> String {
        match self.store.option_tied_buys(strategy, self.mode) {
            Ok(v) if !v.is_empty() => format!(
                " ({})",
                v.iter()
                    .map(|(r, s, d)| format!("{r} {s} ${d:.2}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            _ => String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct HeldBack {
    pub real: OptionFill,
    pub hand: Vec<OptionFill>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OptionCounts {
    pub broker: f64,
    pub held: f64,
    pub own: f64,
    pub pending: f64,
}

impl<P: OrderPort, M: Messenger> Engine<P, M> {
    pub fn held_back(&self) -> Result<Vec<HeldBack>> {
        let mut out = vec![];
        for n in self.store.notes(REAL, None)? {
            if n.mode != self.mode || !self.store.notes(DEALT, Some(&n.r#ref))?.is_empty() {
                continue;
            }
            let Ok(real) = self.saved_real(&n.r#ref) else {
                continue;
            };
            let fills = self.store.option_fills(self.mode, &real.order_ref)?;
            if fills.iter().any(|f| f.exec_id == real.exec_id)
                || out
                    .iter()
                    .any(|h: &HeldBack| h.real.exec_id == real.exec_id)
            {
                continue;
            }
            let hand = fills
                .into_iter()
                .filter(|f| f.exec_id.starts_with(HAND_ID))
                .collect();
            out.push(HeldBack { real, hand });
        }
        Ok(out)
    }

    pub async fn option_counts(&self, con_id: i64) -> Result<OptionCounts> {
        let rows = self
            .port
            .positions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's positions: {e}"))?;
        let broker = match broker_option_count(&rows, con_id as i32) {
            Ok(n) => n,
            Err(Count::Bad(why) | Count::Twice(why)) => anyhow::bail!(why),
        };
        let execs = self
            .port
            .executions_full()
            .await
            .map_err(|e| anyhow::anyhow!("could not read the broker's fills: {e}"))?;
        Ok(OptionCounts {
            broker,
            held: self.held_of(con_id)?,
            own: self.store.option_own(self.mode, con_id)?,
            pending: self.unbooked_of(&execs, con_id, "")?,
        })
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionMissedFill {
    pub order_ref: String,
    pub contracts: f64,
    pub price: f64,
    pub commission: f64,
    pub filled_at: String,
    pub exec_id: Option<String>,
}

const DEALT: &str = "option_dealt";

pub const HAND_ID: &str = "manual-";

pub const HAND_KEPT: &str = "option_hand_kept";

const HAND: &str = "option_hand_and_real";

const REAL: &str = "option_real_execution";

const MISMATCH: &str = "option_mismatch";

const COMMISSION_WAITING: &str = "option_commission_waiting";

pub fn option_commission_cap(contracts: f64) -> f64 {
    10.0 + 10.0 * contracts
}

fn last_trading_day(d: NaiveDate) -> NaiveDate {
    let mut x = d;
    for _ in 0..14 {
        match x.pred_opt() {
            Some(p) => x = p,
            None => break,
        }
        if calendar::is_trading_day(x) {
            return x;
        }
    }
    x
}

fn me_key(key: &BookKey) -> Result<()> {
    if key.strategy() != ME {
        anyhow::bail!("options are the {ME} book's only, not {}'s", key.strategy());
    }
    Ok(())
}

fn option_only(key: &BookKey, i: &OptionIntent) -> Result<()> {
    if key.strategy() != ME || i.strategy != ME {
        anyhow::bail!(
            "options are the {ME} book's only ({} key, {} order)",
            key.strategy(),
            i.strategy
        );
    }
    Ok(())
}

fn cap_words(i: &OptionIntent) -> String {
    format!(
        "{OPTION_PER_DAY} orders of {} {} today already: the most a day in one contract and side",
        i.side,
        i.words()
    )
}
