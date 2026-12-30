use super::*;

pub const ASKED: &str = "own_step_asked";
pub const ANSWERED: &str = "own_step_answer";
pub const UNCLEAR: &str = "own_step_unclear";
pub const PRICE_DIFFERS: &str = "own_price_differs";
pub const PRICE_AGREES: &str = "own_price_agrees";

#[derive(Debug, Clone, PartialEq)]
pub struct PriceMark {
    pub ibkr: f64,
    pub books: f64,
    pub read_at: String,
}

impl PriceMark {
    pub fn words(&self) -> String {
        format!(
            "IBKR holds {:.2}; the books say {:.2}",
            self.ibkr, self.books
        )
    }
}

fn last_price_note(store: &Store, mode: Mode, r: &str) -> Result<Option<(bool, store::Note)>> {
    let last = |kind: &str| -> Result<Option<store::Note>> {
        Ok(store
            .notes(kind, Some(r))?
            .into_iter()
            .rfind(|n| n.mode == mode))
    };
    Ok(match (last(PRICE_DIFFERS)?, last(PRICE_AGREES)?) {
        (Some(d), Some(a)) if a.id > d.id => Some((false, a)),
        (Some(d), _) => Some((true, d)),
        (None, Some(a)) => Some((false, a)),
        (None, None) => None,
    })
}

pub fn price_mark(
    store: &Store,
    mode: Mode,
    r: &str,
    books: Option<f64>,
    status: &str,
) -> Result<Option<PriceMark>> {
    let Some(books) = books.filter(|_| status == "working") else {
        return Ok(None);
    };
    let Some((true, n)) = last_price_note(store, mode, r)? else {
        return Ok(None);
    };
    let v: serde_json::Value = serde_json::from_str(&n.text).unwrap_or_default();
    let (Some(ibkr), Some(then)) = (v["ibkr"].as_f64(), v["books"].as_f64()) else {
        return Ok(None);
    };
    if cents(then) != cents(books) || cents(ibkr) == cents(books) {
        return Ok(None);
    }
    Ok(Some(PriceMark {
        ibkr,
        books,
        read_at: n.created_at,
    }))
}

#[derive(Debug, Clone, PartialEq)]
pub enum Held {
    At(f64),
    NotListed,
    Unread(String),
}

impl Held {
    pub fn words(&self) -> String {
        match self {
            Held::At(p) => format!("shows {p:.2}"),
            Held::NotListed => "does not show the order".into(),
            Held::Unread(e) => format!("could not be read ({e})"),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CancelDone {
    Refused(String),
    Answer { word: String },
    Unclear(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChangeChecked {
    Passed {
        old: f64,
        new: f64,
        filled: f64,
        rest: u32,
        preview: Preview,
        est_cost: f64,
        notices: Vec<String>,
    },
    Refused {
        reason: Option<SkipReason>,
        detail: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ChangeDone {
    Refused {
        reason: Option<SkipReason>,
        detail: String,
    },
    Answer {
        status: String,
        detail: String,
    },
    NotSeen {
        status: String,
        detail: String,
        held: Held,
    },
    Unclear(String),
    Unwritten {
        detail: String,
        held: Held,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Taken {
    Refused(String),
    Same(f64),
    Taken { old: f64, new: f64 },
}

pub const BY: &str = "Jeszie (screen)";

fn whole(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 {
        format!("{}", n.round() as i64)
    } else {
        format!("{n:.4}")
    }
}

fn limit_words(row: &store::OrderRow, p: f64) -> String {
    format!(
        "{} {} {} LIMIT {p:.2} · DAY",
        row.side.as_str(),
        whole(row.shares),
        row.symbol
    )
}

pub(crate) struct StepGuard<'a> {
    set: &'a std::sync::Mutex<std::collections::BTreeSet<String>>,
    r: String,
}

impl Drop for StepGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().expect("own steps").remove(&self.r);
    }
}

fn cents(p: f64) -> i64 {
    (p * 100.0).round() as i64
}

fn not_working_words(r: &str, status: &str) -> String {
    match status {
        "sending" => format!("{r} is still being sent; nothing to cancel or change yet"),
        "unknown" => format!(
            "{r}'s send had no answer; the read-back settles where it is before anything else is asked"
        ),
        s => format!("{r} is not working any more: it is {s}"),
    }
}

impl<P: OrderPort, M: Messenger> Engine<P, M> {
    fn own_step(&self, r: &str) -> Option<StepGuard<'_>> {
        let mut s = self.own_steps.lock().expect("own steps");
        if !s.insert(r.to_string()) {
            return None;
        }
        Some(StepGuard {
            set: &self.own_steps,
            r: r.to_string(),
        })
    }

    fn own_row(&self, key: &BookKey, r: &str) -> Result<Result<store::OrderRow, String>> {
        Ok(match self.store.order_by_ref(self.mode, r)? {
            None => Err(format!("no order {r} in {}", self.mode)),
            Some(o) if o.strategy != key.strategy => Err(format!(
                "{r} is {}'s order: only your own book's orders are cancelled or changed here",
                o.strategy
            )),
            Some(o) => Ok(o),
        })
    }

    fn stop_or_bracket(&self, row: &store::OrderRow) -> Result<Option<String>> {
        let r = &row.order_ref;
        if row.order_type == "STP" {
            return Ok(Some(format!(
                "{r} is a stop: a stop is not cancelled or changed here (a cancel would take its protection away); use IBKR's own app"
            )));
        }
        let child = self
            .store
            .orders_with_status(self.mode, store::WORKING)?
            .into_iter()
            .any(|o| o.parent_ref.as_deref() == Some(r.as_str()));
        Ok((row.parent_ref.is_some() || child).then(|| {
            format!(
                "{r} is part of a bracket (an order and its stop): a bracket's part is not cancelled or changed here; use IBKR's own app"
            )
        }))
    }

    pub fn filled_shares(&self, r: &str) -> Result<f64> {
        Ok(self
            .store
            .fills(self.mode, r)?
            .iter()
            .map(|f| f.shares)
            .sum())
    }

    fn read_back_since(&self, t: &str) -> bool {
        let Ok(t) = DateTime::parse_from_rfc3339(t) else {
            return false;
        };
        self.last_read_back
            .lock()
            .expect("read back")
            .as_ref()
            .filter(|x| x.2.is_ok())
            .and_then(|x| DateTime::parse_from_rfc3339(&x.3).ok())
            .is_some_and(|began| began > t)
    }

    pub(crate) fn own_room_back(&self, strategy: &str, limit_day: &str) -> Result<f64> {
        if strategy != ME {
            return Ok(0.0);
        }
        let Some(unbooked) = self.unbooked.lock().expect("unbooked").clone() else {
            return Ok(0.0);
        };
        let mut back = 0.0;
        for o in self.store.orders_with_status(self.mode, &["cancelled"])? {
            if o.strategy != ME
                || o.side != Side::Buy
                || o.order_type == "STP"
                || unbooked.contains(&o.order_ref)
            {
                continue;
            }
            let day = self
                .store
                .order_session(self.mode, &o.order_ref)?
                .map_or_else(|| o.session_day.clone(), |(_, d)| d);
            if day != limit_day {
                continue;
            }
            let mut stepped = self.store.notes(ASKED, Some(&o.order_ref))?;
            stepped.extend(self.store.notes(ANSWERED, Some(&o.order_ref))?);
            let last = stepped
                .into_iter()
                .filter(|n| n.mode == self.mode)
                .max_by(|a, b| a.created_at.cmp(&b.created_at));
            if last.is_some_and(|n| !self.read_back_since(&n.created_at)) {
                continue;
            }
            let rest = o.shares - self.filled_shares(&o.order_ref)?;
            if rest > 1e-9 {
                back += rest * o.est_price;
            }
        }
        Ok(back)
    }

    pub fn unclear_step(&self, r: &str) -> Result<Option<String>> {
        let Some(asked) = self
            .store
            .notes(ASKED, Some(r))?
            .into_iter()
            .rfind(|n| n.mode == self.mode)
        else {
            return Ok(None);
        };
        let answered = self
            .store
            .notes(ANSWERED, Some(r))?
            .iter()
            .any(|n| n.mode == self.mode && n.id > asked.id);
        if answered || self.read_back_since(&asked.created_at) {
            return Ok(None);
        }
        let what: serde_json::Value = serde_json::from_str(&asked.text).unwrap_or_default();
        Ok(Some(format!(
            "the last {} of {r} (asked at {}) had no clear answer from IBKR; it is not sent again by itself, and nothing more is asked of this order until a read-back that began after it has run",
            what["what"].as_str().unwrap_or("step"),
            asked.created_at
        )))
    }

    pub async fn held_limit(&self, order_id: i32) -> Held {
        match self.port.open_order_limits().await {
            Ok(l) => match l.iter().find(|o| o.order_id == order_id && o.is_working()) {
                Some(o) => match o.limit_price {
                    Some(p) => Held::At(p),
                    None => Held::Unread("listed without a limit price".into()),
                },
                None => Held::NotListed,
            },
            Err(e) => Held::Unread(e.to_string()),
        }
    }

    fn mark_price(&self, r: &str, held: &Held) -> Result<()> {
        let Held::At(ibkr) = *held else {
            return Ok(());
        };
        let Some(row) = self.store.order_by_ref(self.mode, r)? else {
            return Ok(());
        };
        let Some(books) = row.limit_price else {
            return Ok(());
        };
        let text = serde_json::json!({"ibkr": ibkr, "books": books}).to_string();
        if cents(ibkr) == cents(books) {
            if matches!(last_price_note(&self.store, self.mode, r)?, Some((true, _))) {
                self.store
                    .insert_note(&row.strategy, self.mode, PRICE_AGREES, r, &text)?;
            }
            return Ok(());
        }
        let marked = price_mark(&self.store, self.mode, r, Some(books), &row.status)?;
        if row.status != "working" || marked.is_some_and(|m| cents(m.ibkr) == cents(ibkr)) {
            return Ok(());
        }
        self.store
            .insert_note(&row.strategy, self.mode, PRICE_DIFFERS, r, &text)
    }

    async fn held_limit_marked(&self, r: &str, order_id: i32) -> Result<Held> {
        let held = self.held_limit(order_id).await;
        self.mark_price(r, &held)?;
        Ok(held)
    }

    fn takeable(&self, key: &BookKey, r: &str) -> Result<Result<store::OrderRow, String>> {
        let row = match self.own_row(key, r)? {
            Ok(o) => o,
            Err(w) => return Ok(Err(w)),
        };
        if let Some(w) = self.stop_or_bracket(&row)? {
            return Ok(Err(w));
        }
        if row.order_type != "LMT" {
            return Ok(Err(format!(
                "{r} is not a limit order ({}); only a limit order's price is taken here",
                row.order_type
            )));
        }
        if row.status != "working" {
            return Ok(Err(not_working_words(r, &row.status)));
        }
        if row.broker_order_id.is_none() {
            return Ok(Err(format!(
                "{r}'s IBKR order id is not known yet; the read-back settles it first"
            )));
        }
        if row.limit_price.is_none() {
            return Ok(Err(format!("{r} has no limit price in the books")));
        }
        Ok(Ok(row))
    }

    pub async fn look_price(
        &self,
        key: &BookKey,
        r: &str,
    ) -> Result<Result<(store::OrderRow, Held), String>> {
        let row = match self.takeable(key, r)? {
            Ok(o) => o,
            Err(w) => return Ok(Err(w)),
        };
        if let Err(w) = self.own_account().await {
            return Ok(Err(w));
        }
        let id = row.broker_order_id.unwrap_or_default() as i32;
        let held = self.held_limit_marked(r, id).await?;
        Ok(Ok((row, held)))
    }

    pub async fn take_ibkr_price(
        &self,
        key: &BookKey,
        r: &str,
        books_seen: f64,
        ibkr_seen: f64,
    ) -> Result<Taken> {
        let Some(_g) = self.own_step(r) else {
            return Ok(Taken::Refused(format!(
                "a cancel, a change or a price taken of {r} is already on its way"
            )));
        };
        let row = match self.takeable(key, r)? {
            Ok(o) => o,
            Err(w) => return Ok(Taken::Refused(w)),
        };
        let books = row.limit_price.unwrap_or_default();
        if cents(books) != cents(books_seen) {
            return Ok(Taken::Refused(format!(
                "the books hold {r} at {books:.2} now, not the {books_seen:.2} your confirm named: look again"
            )));
        }
        if let Err(e) = self.store.probe_write() {
            return Ok(Taken::Refused(format!(
                "the store takes no write ({e:#}); nothing is written until it does"
            )));
        }
        if let Err(w) = self.own_account().await {
            return Ok(Taken::Refused(w));
        }
        let open = match self.port.open_orders().await {
            Ok(o) => o,
            Err(e) => {
                return Ok(Taken::Refused(format!(
                    "IBKR's open orders could not be read ({e}); nothing was written"
                )));
            }
        };
        let Some(at) = open.iter().find(|o| o.order_ref == r && o.is_working()) else {
            return Ok(Taken::Refused(format!(
                "IBKR's open orders do not list {r} working now; nothing was written"
            )));
        };
        let id = row.broker_order_id.unwrap_or_default();
        if id != at.order_id as i64
            || at.side != row.side.as_str()
            || at.symbol != row.symbol
            || (at.shares - row.shares).abs() > 1e-9
        {
            return Ok(Taken::Refused(format!(
                "IBKR lists {r} as order id {} {} {} {}, the books as order id {id} {} {} {}; nothing was written",
                at.order_id,
                at.side,
                whole(at.shares),
                at.symbol,
                row.side.as_str(),
                whole(row.shares),
                row.symbol
            )));
        }
        let held = self.held_limit_marked(r, at.order_id).await?;
        let ibkr = match held {
            Held::At(p) => p,
            h => {
                return Ok(Taken::Refused(format!(
                    "IBKR's list {} for {r}; nothing was written",
                    h.words()
                )));
            }
        };
        if cents(ibkr) == cents(books) {
            return Ok(Taken::Same(books));
        }
        if cents(ibkr) != cents(ibkr_seen) {
            return Ok(Taken::Refused(format!(
                "IBKR's list shows {ibkr:.2} for {r} now, not the {ibkr_seen:.2} your confirm named; nothing was written: look again"
            )));
        }
        if let Err(e) = self.store.insert_change(
            &format!("order price ({}) {r}", self.mode),
            &limit_words(&row, books),
            &format!("{} (taken from IBKR's list)", limit_words(&row, ibkr)),
            BY,
        ) {
            return Ok(Taken::Refused(format!(
                "its row in Changes could not be written ({e:#}), so the books' price is not set without it; nothing was written"
            )));
        }
        if let Err(e) = self.store.set_limit_price(
            self.mode,
            r,
            ibkr,
            &format!("limit {books:.2} taken from IBKR's list: {ibkr:.2}"),
        ) {
            return Ok(Taken::Refused(format!(
                "its row in Changes was written, but the books' price could not be set ({e:#}); the books keep {books:.2} and the order stays marked"
            )));
        }
        self.mark_price(r, &held)?;
        Ok(Taken::Taken {
            old: books,
            new: ibkr,
        })
    }

    async fn own_account(&self) -> Result<(), String> {
        match self.port.account().await {
            Ok(a) if self.mode == Mode::Live => {
                if !station_core::live::is_live_id(&a) {
                    return Err(format!(
                        "the live Gateway reports {}, not a live account",
                        station_core::live::mask(&a)
                    ));
                }
                match self.store.live_account() {
                    Ok(Some((first, _))) if first == a => Ok(()),
                    Ok(Some((first, _))) => Err(format!(
                        "the live Gateway is on {}, not {} (the live account first seen)",
                        station_core::live::mask(&a),
                        station_core::live::mask(&first)
                    )),
                    Ok(None) => Err("no live account has been seen yet".into()),
                    Err(e) => Err(format!("store: {e:#}")),
                }
            }
            Ok(_) => Ok(()),
            Err(BrokerError::AccountMismatch(m)) => Err(m),
            Err(e) => Err(format!("could not confirm the account: {e}")),
        }
    }

    pub async fn cancel_own(&self, key: &BookKey, r: &str) -> Result<CancelDone> {
        let Some(_g) = self.own_step(r) else {
            return Ok(CancelDone::Refused(format!(
                "a cancel or a change of {r} is already on its way"
            )));
        };
        let row = match self.own_row(key, r)? {
            Ok(o) => o,
            Err(w) => return Ok(CancelDone::Refused(w)),
        };
        if let Some(w) = self.stop_or_bracket(&row)? {
            return Ok(CancelDone::Refused(w));
        }
        if row.status != "working" {
            return Ok(CancelDone::Refused(not_working_words(r, &row.status)));
        }
        if row.broker_order_id.is_none() {
            return Ok(CancelDone::Refused(format!(
                "{r}'s IBKR order id is not known yet; the read-back settles it first"
            )));
        }
        if let Some(w) = self.unclear_step(r)? {
            return Ok(CancelDone::Refused(w));
        }
        if let Err(e) = self.store.probe_write() {
            return Ok(CancelDone::Refused(format!(
                "the store takes no write ({e:#}); nothing is cancelled until it does"
            )));
        }
        if let Err(w) = self.own_account().await {
            return Ok(CancelDone::Refused(w));
        }
        self.store.insert_note(
            &row.strategy,
            self.mode,
            ASKED,
            r,
            &serde_json::json!({"what": "cancel"}).to_string(),
        )?;
        Ok(match self.cancel_any(r).await {
            Ok(a) if a == "cancelled" || a == "filled" => {
                self.store.insert_note(
                    &row.strategy,
                    self.mode,
                    ANSWERED,
                    r,
                    &serde_json::json!({"what": "cancel", "answer": a}).to_string(),
                )?;
                CancelDone::Answer { word: a }
            }
            Ok(a) => CancelDone::Unclear(format!("IBKR's answer was \"{a}\"")),
            Err(e) => CancelDone::Unclear(format!("{e:#}")),
        })
    }

    #[allow(clippy::type_complexity)]
    fn change_of(
        &self,
        key: &BookKey,
        r: &str,
        new: f64,
    ) -> Result<Result<(store::OrderRow, f64, Intent), (Option<SkipReason>, String)>> {
        let row = match self.own_row(key, r)? {
            Ok(o) => o,
            Err(w) => return Ok(Err((None, w))),
        };
        if let Some(w) = self.stop_or_bracket(&row)? {
            return Ok(Err((None, w)));
        }
        if row.order_type != "LMT" {
            return Ok(Err((
                None,
                format!(
                    "{r} is not a limit order ({}); only a limit order's price is changed here",
                    row.order_type
                ),
            )));
        }
        if let Some((session, _)) = self.store.order_session(self.mode, r)?
            && session != "regular"
        {
            return Ok(Err((
                None,
                format!(
                    "{r} is an order for the {session} session: its price is not changed here; cancel it and enter a new one"
                ),
            )));
        }
        if row.status != "working" {
            return Ok(Err((None, not_working_words(r, &row.status))));
        }
        if row.broker_order_id.is_none() {
            return Ok(Err((
                None,
                format!("{r}'s IBKR order id is not known yet; the read-back settles it first"),
            )));
        }
        if let Some(w) = self.unclear_step(r)? {
            return Ok(Err((None, w)));
        }
        let Some(old) = row.limit_price else {
            return Ok(Err((None, format!("{r} has no limit price in the books"))));
        };
        if !(new.is_finite() && new > 0.0 && new < 1_000_000.0) {
            return Ok(Err((None, "a new price above zero".into())));
        }
        let new = (new * 100.0).round() / 100.0;
        if cents(new) == cents(old) {
            return Ok(Err((
                None,
                format!("{r} is already at {old:.2}: nothing to change"),
            )));
        }
        let filled = self.filled_shares(r)?;
        let rest = (row.shares - filled).floor();
        if rest < 1.0 {
            return Ok(Err((
                None,
                format!("{r} has no unfilled shares left to change"),
            )));
        }
        let i = Intent {
            strategy: row.strategy.clone(),
            version: row.version.clone(),
            symbol: row.symbol.clone(),
            side: row.side,
            shares: rest as u32,
            kind: OrderKind::Limit(new),
            est_price: new,
            stop: None,
            sleeve: false,
            slot: None,
        };
        Ok(Ok((row, filled, i)))
    }

    pub async fn preview_change(&self, key: &BookKey, r: &str, new: f64) -> Result<ChangeChecked> {
        let one = if key.strategy == ME {
            Some(self.own_send.lock().await)
        } else {
            None
        };
        let (row, filled, i) = match self.change_of(key, r, new)? {
            Ok(x) => x,
            Err((reason, detail)) => return Ok(ChangeChecked::Refused { reason, detail }),
        };
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let checked = self
            .checks(&i, r, now, day, true, false, Some(&row), row.strategy == ME)
            .await;
        drop(one);
        if checked.is_ok() {
            let old = row.limit_price.unwrap_or_default();
            let id = row.broker_order_id.unwrap_or_default() as i32;
            match self.held_limit_marked(r, id).await? {
                Held::At(p) if cents(p) == cents(old) => {}
                Held::At(p) => {
                    return Ok(ChangeChecked::Refused {
                        reason: None,
                        detail: format!(
                            "IBKR holds {r} at {p:.2}; the books say {old:.2}. Tap Take IBKR's price first, then preview the change"
                        ),
                    });
                }
                h => {
                    return Ok(ChangeChecked::Refused {
                        reason: None,
                        detail: format!(
                            "IBKR's list {} for {r}, the books {old:.2}: look at IBKR before another step",
                            h.words()
                        ),
                    });
                }
            }
        }
        Ok(match checked {
            Ok(c) => ChangeChecked::Passed {
                old: row.limit_price.unwrap_or_default(),
                new: i.est_price,
                filled,
                rest: i.shares,
                preview: c.preview,
                est_cost: station_core::CostModel::ibkr_pro().cost(i.shares as f64, i.est_price),
                notices: c.notices,
            },
            Err(Refusal(reason, detail, _)) => ChangeChecked::Refused {
                reason: Some(reason),
                detail,
            },
        })
    }

    pub async fn change_price(
        &self,
        key: &BookKey,
        r: &str,
        old: f64,
        new: f64,
        filled_seen: f64,
    ) -> Result<ChangeDone> {
        let _one = if key.strategy == ME {
            Some(self.own_send.lock().await)
        } else {
            None
        };
        let Some(_g) = self.own_step(r) else {
            return Ok(ChangeDone::Refused {
                reason: None,
                detail: format!("a cancel or a change of {r} is already on its way"),
            });
        };
        let (row, filled, i) = match self.change_of(key, r, new)? {
            Ok(x) => x,
            Err((reason, detail)) => return Ok(ChangeDone::Refused { reason, detail }),
        };
        let moved = |detail: String| {
            Ok(ChangeDone::Refused {
                reason: None,
                detail,
            })
        };
        let now_at = row.limit_price.unwrap_or_default();
        if cents(now_at) != cents(old) {
            return moved(format!(
                "{r} is now at {now_at:.2}, not the {old:.2} you previewed: preview again"
            ));
        }
        if (filled - filled_seen).abs() > 1e-9 {
            return moved(format!(
                "{r} has {filled} shares filled now, {filled_seen} at the Preview: preview again"
            ));
        }
        let now = (self.clock)();
        let day = calendar::session_day(now);
        let checked = match self
            .checks(
                &i,
                r,
                now,
                day,
                false,
                false,
                Some(&row),
                row.strategy == ME,
            )
            .await
        {
            Ok(c) => c,
            Err(Refusal(reason, detail, _)) => {
                self.store.insert_skip(&store::Skip {
                    strategy: row.strategy.clone(),
                    mode: self.mode,
                    version: row.version.clone(),
                    order_ref: r.to_string(),
                    symbol: row.symbol.clone(),
                    side: row.side,
                    shares: i.shares as f64,
                    reason,
                    detail: format!("price change to {:.2}: {detail}", i.est_price),
                })?;
                return Ok(ChangeDone::Refused {
                    reason: Some(reason),
                    detail,
                });
            }
        };
        let open = match self.port.open_orders().await {
            Ok(o) => o,
            Err(e) => {
                return moved(format!(
                    "IBKR's open orders could not be read ({e}); nothing was sent"
                ));
            }
        };
        let Some(at) = open.iter().find(|o| o.order_ref == r && o.is_working()) else {
            return moved(format!(
                "{r} is not working in IBKR's open orders now; nothing was sent"
            ));
        };
        if row.broker_order_id != Some(at.order_id as i64) {
            return moved(format!(
                "IBKR lists {r} as order id {}, the books as {}: look at IBKR before another step; nothing was sent",
                at.order_id,
                row.broker_order_id
                    .map(|i| i.to_string())
                    .unwrap_or_else(|| "none".into())
            ));
        }
        if (at.shares - row.shares).abs() > 1e-9 {
            return moved(format!(
                "IBKR holds {r} for {} shares, the books for {}; nothing was sent",
                at.shares, row.shares
            ));
        }
        match self.held_limit_marked(r, at.order_id).await? {
            Held::At(p) if cents(p) == cents(now_at) => {}
            Held::At(p) => {
                return moved(format!(
                    "IBKR's list shows {p:.2} for {r}, the books {now_at:.2}; nothing was sent. Tap Take IBKR's price first"
                ));
            }
            h => {
                return moved(format!(
                    "IBKR's list {} for {r}, the books {now_at:.2}: look at IBKR before another step; nothing was sent",
                    h.words()
                ));
            }
        }
        self.store.insert_note(
            &row.strategy,
            self.mode,
            ASKED,
            r,
            &serde_json::json!({"what": "change", "old": old, "new": i.est_price}).to_string(),
        )?;
        let change = Change {
            order_id: at.order_id,
            parent_id: at.parent_id,
            spec: OrderSpec {
                symbol: row.symbol.clone(),
                side: row.side,
                shares: row.shares.round() as u32,
                kind: OrderKind::Limit(i.est_price),
                order_ref: r.to_string(),
                stop: None,
            },
        };
        let new = i.est_price;
        let unclear = |seen: &str| {
            self.store.insert_note(
                &row.strategy,
                self.mode,
                UNCLEAR,
                r,
                &serde_json::json!({"what": "change", "old": old, "new": new, "seen": seen})
                    .to_string(),
            )
        };
        let placed = match self.port.modify_order(&change).await {
            Ok(p) => p,
            Err(e) => {
                unclear(&format!("no answer: {e}"))?;
                return Ok(ChangeDone::Unclear(e.to_string()));
            }
        };
        if placed.order_id != at.order_id {
            let w = format!(
                "IBKR answered for order id {}, not {} ({} {})",
                placed.order_id, at.order_id, placed.status, placed.detail
            );
            unclear(&w)?;
            return Ok(ChangeDone::Unclear(w));
        }
        let answered = |held: Option<&Held>| {
            self.store.insert_note(
                &row.strategy,
                self.mode,
                ANSWERED,
                r,
                &serde_json::json!({"what": "change", "old": old, "new": new, "answer": placed.status, "detail": placed.detail, "seen": held.map(Held::words)}).to_string(),
            )
        };
        if placed.status == "filled" {
            answered(None)?;
            return Ok(ChangeDone::Answer {
                status: placed.status,
                detail: placed.detail,
            });
        }
        // The first status after a modify is not proof: IBKR's own list is.
        let held = self.held_limit(at.order_id).await;
        let shows = |p: f64| matches!(held, Held::At(h) if cents(h) == cents(p));
        match placed.status.as_str() {
            "working" if shows(new) => {
                if let Err(e) = self.store.insert_change(
                    &format!("order price ({}) {r}", self.mode),
                    &limit_words(&row, old),
                    &format!(
                        "{} (IBKR's open orders show {new:.2})",
                        limit_words(&row, new)
                    ),
                    BY,
                ) {
                    let detail = format!(
                        "its row in Changes could not be written ({e:#}), so the books keep {old:.2}"
                    );
                    let _ = unclear(&format!("IBKR's list shows {new:.2}; {detail}"));
                    let _ = self.mark_price(r, &held);
                    return Ok(ChangeDone::Unwritten { detail, held });
                }
                self.store.set_limit_price(
                    self.mode,
                    r,
                    new,
                    &format!(
                        "limit moved from {old:.2} to {new:.2}: {}; IBKR's open orders show {new:.2}",
                        placed.detail
                    ),
                )?;
                if let Some(id) = checked.allowance {
                    self.store.use_allowance(id, r)?;
                }
            }
            "rejected" if shows(old) => {}
            _ => {
                unclear(&format!(
                    "IBKR answered {} ({}); its open orders {}",
                    placed.status,
                    placed.detail,
                    held.words()
                ))?;
                self.mark_price(r, &held)?;
                return Ok(ChangeDone::NotSeen {
                    status: placed.status,
                    detail: placed.detail,
                    held,
                });
            }
        }
        answered(Some(&held))?;
        self.mark_price(r, &held)?;
        Ok(ChangeDone::Answer {
            status: placed.status,
            detail: placed.detail,
        })
    }
}
