//! Jeszie's own working orders at Interactive Brokers, from the chart's box
//! and the Orders panel: cancel one, or change a working limit's price
//! (Preview, then Confirm within the ticket's window). The me book only, in
//! the order's own mode, through the engine (`engine::own`). A cancel needs
//! no password: it only takes risk away.

use super::*;
use engine::own::{CancelDone, ChangeChecked, ChangeDone};

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct CancelBody {
    /// The order's mode: "paper" or "live".
    account: String,
    order_ref: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChangePreviewBody {
    account: String,
    order_ref: String,
    new_price: f64,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct ChangeConfirmBody {
    account: String,
    order_ref: String,
    /// The order's price as the Preview read it.
    old_price: f64,
    new_price: f64,
    /// Jeszie's Go ahead on an excluded ticker.
    #[serde(default)]
    go_ahead: bool,
    /// Jeszie's tick of "I want it to fill now", for a price the Preview
    /// said is through the market.
    #[serde(default)]
    fill_now: bool,
}

/// A Preview key's mark for a change the quote said fills at once.
const FILLS_NOW: &str = "|fills_now";

/// The plain next step after a change IBKR's list did not confirm.
pub(crate) const TAKE_NEXT: &str = "When IBKR's app shows the new price, tap Take IBKR's price.";
const TAKE_NEXT_LATER: &str = "when the store takes writes again, tap Take IBKR's price.";

/// What the quote says of a new limit: a BUY at or above the ask, or a SELL
/// at or below the bid, fills at once. (words, fills at once); None: it
/// rests.
pub(crate) fn through_market(
    side: Side,
    new: f64,
    q: Option<&::broker::Quote>,
    read_at: &str,
) -> Option<(String, bool)> {
    let (other, who) = match side {
        Side::Buy => (q.and_then(|q| q.ask), "sellers ask"),
        Side::Sell => (q.and_then(|q| q.bid), "buyers bid"),
    };
    match other.filter(|p| p.is_finite() && *p > 0.0) {
        None => Some((
            "No live price was read: the terminal cannot tell whether this fills at once.".into(),
            false,
        )),
        Some(p) => {
            let fills = match side {
                Side::Buy => cents(new) >= cents(p),
                Side::Sell => cents(new) <= cents(p),
            };
            fills.then(|| {
                (
                    format!(
                        "At {new:.2} this order would fill at once: {who} {p:.2} (IBKR, {}, read {read_at}).",
                        quote_kind(q.and_then(|q| q.data_type.as_deref()))
                    ),
                    true,
                )
            })
        }
    }
}

/// The quote's kind as IBKR sent it, in the line's words.
pub(crate) fn quote_kind(data_type: Option<&str>) -> &'static str {
    match data_type.unwrap_or("") {
        "live" => "live",
        t if t.starts_with("delayed frozen") => "delayed, the last values before the close",
        t if t.starts_with("delayed") => "delayed about 15 minutes",
        t if t.starts_with("frozen") => "the last live values before the close",
        _ => "kind not said",
    }
}

/// How long a change's Preview quote is taken at its Confirm.
const QUOTE_FOR: chrono::Duration = chrono::Duration::seconds(60);

fn account_of(a: &str) -> Result<Mode, ApiError> {
    match a {
        "paper" => Ok(Mode::Paper),
        "live" => Ok(Mode::Live),
        _ => Err(ApiError::bad("account: paper or live")),
    }
}

fn ref_ok(r: &str) -> Result<(), ApiError> {
    if r.starts_with("me-")
        && r.len() <= 64
        && r.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
    {
        Ok(())
    } else {
        Err(ApiError::bad(
            "not an order of your book: only your own book's orders are cancelled or changed here",
        ))
    }
}

fn cents(p: f64) -> i64 {
    (p * 100.0).round() as i64
}

/// What a change's Preview was of: the order, its price then, the new price
/// and its shares filled then, in its mode.
fn change_key(mode: Mode, r: &str, old: f64, new: f64, filled: f64) -> String {
    format!(
        "change|{mode}|{r}|{}|{}|{}",
        cents(old),
        cents(new),
        (filled * 1e4).round() as i64
    )
}

fn whole(n: f64) -> String {
    if (n - n.round()).abs() < 1e-9 {
        format!("{}", n.round() as i64)
    } else {
        format!("{n:.4}")
    }
}

/// An order in full: "BUY 10 GLDM LIMIT 71.80 · DAY".
pub(crate) fn order_words(o: &store::OrderRow) -> String {
    let how = match (o.order_type.as_str(), o.limit_price, o.stop_price) {
        ("LMT", Some(p), _) => format!("LIMIT {p:.2} · DAY"),
        ("STP", _, Some(p)) => format!("STOP {p:.2} · GTC"),
        ("MOO", ..) => "MARKET ON OPEN".to_string(),
        (t, ..) => t.to_string(),
    };
    format!("{} {} {} {how}", o.side.as_str(), whole(o.shares), o.symbol)
}

fn mode_words(m: Mode) -> &'static str {
    match m {
        Mode::Paper => "PAPER",
        Mode::Live => "LIVE (REAL MONEY)",
    }
}

/// The engine and key of the order's mode: paper's, or the live Gateway's
/// once it is logged in (asked for here, like the live ticket). The me
/// book's mode is read here, as the ticket reads it; the page's `account`
/// is only compared with it, before anything is started. Err: the answer
/// for the page.
#[allow(clippy::type_complexity)]
fn own_side<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    mode: Mode,
) -> Result<(Arc<Host<P, M>>, Option<Arc<BookKey>>), Value> {
    let book = match app.host.engine.strategy_mode("me") {
        Ok(m) => m,
        Err(e) => {
            return Err(json!({
                "done": "refused", "reason": "mode_not_read",
                "words": format!("Your book's mode could not be read ({e:#}); nothing was asked of IBKR."),
            }));
        }
    };
    if book != mode {
        return Err(json!({
            "done": "refused", "reason": "not_the_books_mode",
            "words": format!(
                "This order is {} and your book is {} now: only orders in your book's mode are cancelled or changed here. Nothing was asked of IBKR; use IBKR's own app for it.",
                mode_words(mode),
                mode_words(book)
            ),
        }));
    }
    if mode == app.host.engine.mode() {
        return Ok((app.host.clone(), None));
    }
    *app.live.wanted_until.lock().expect("live") = Some(chrono::Utc::now() + live::TICKET_HOLD);
    app.live
        .release
        .store(false, std::sync::atomic::Ordering::SeqCst);
    engine::live_gateway::clear_released(&app.root);
    match app.live.host() {
        Some((h, k)) => {
            // Limits as they are now, as the ticket reads them.
            let _ = h.engine.reload(&app.host.engine.settings_now());
            Ok((h, Some(k)))
        }
        None => Err(json!({
            "done": "refused", "reason": "live_gateway_starting",
            "words": "This order is LIVE: the live Gateway is starting for it (it holds your IBKR login until you release it or 30 minutes after your last use; approve on your phone if IBKR asks). Nothing was sent. Try again in a minute.",
        })),
    }
}

/// The order and what the books say of it now, for an answer.
fn order_now<P: OrderPort, M: Messenger + Clone>(
    h: &Host<P, M>,
    mode: Mode,
    r: &str,
) -> Result<Option<(store::OrderRow, f64, f64)>, ApiError> {
    let s = &h.engine.store;
    let Some(o) = s.order_by_ref(mode, r)? else {
        return Ok(None);
    };
    let filled = h.engine.filled_shares(r)?;
    let held = s.position(&o.strategy, mode, &o.symbol)?;
    Ok(Some((o, filled, held)))
}

/// Why this request's own read-back cannot be taken as read now: it did
/// not run (another held the lock, a service run waited, or time ran out:
/// what is shown is an older one's), or it failed. None: it ran now and
/// completed.
fn not_read_now(rb: &engine::ReadBack) -> Option<String> {
    match (&rb.problem, rb.ran_now) {
        (Some(p), true) => Some(p.clone()),
        (_, false) => Some(
            "it could not run now: another read-back or a service run held it, or it took too long; an older one's verdict is not taken".into(),
        ),
        (None, true) => None,
    }
}

fn src_of(mode: Mode, r: &str) -> String {
    format!(
        "table orders, row order_ref={r} mode={mode}; table fills, rows order_ref={r}; table notes, kinds {} and {}",
        engine::own::ASKED,
        engine::own::ANSWERED
    )
}

/// POST /api/ticket/cancel: one working order of the me book, by its
/// reference, in its own mode.
pub(crate) async fn cancel<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<CancelBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a cancel: {}", e.body_text())))?;
    let mode = account_of(&b.account)?;
    ref_ok(&b.order_ref)?;
    let (h, k) = match own_side(&app, mode) {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    let r = b.order_ref.clone();
    let app2 = app.clone();
    // On its own task: a page that goes cannot leave the step half done.
    let task = tokio::spawn(async move {
        let app = app2;
        let key: &BookKey = k.as_deref().unwrap_or(&app.me);
        let named = order_now(&h, mode, &r)?.map(|x| order_words(&x.0));
        let done = h.engine.cancel_own(key, &r).await?;
        // The fills and the order's state as the broker has them now.
        let rb = if matches!(done, CancelDone::Refused(_)) {
            None
        } else {
            Some(
                h.engine
                    .read_back_for_screen(Duration::ZERO, READ_TIMEOUT)
                    .await,
            )
        };
        let now = order_now(&h, mode, &r)?;
        let (status, filled, held, shares, sym) = match &now {
            Some((o, f, hd)) => (o.status.clone(), *f, *hd, o.shares, o.symbol.clone()),
            None => (String::new(), 0.0, 0.0, 0.0, String::new()),
        };
        let read = match rb.as_ref().and_then(not_read_now) {
            Some(p) => format!(
                " The read-back after it did not complete ({p}); the books may not show every fill yet."
            ),
            None => String::new(),
        };
        let (kind, words) = match &done {
            CancelDone::Refused(why) => ("refused", format!("Not cancelled: {why}.")),
            CancelDone::Answer { word } if word == "cancelled" => {
                if filled < 1e-9 {
                    ("cancelled", format!("Cancelled. None of it filled.{read}"))
                } else if filled + 1e-9 < shares {
                    (
                        "part_cancelled",
                        format!(
                            "Partly filled, then cancelled: {} of {} filled; your book holds {} {sym}.{read}",
                            whole(filled),
                            whole(shares),
                            whole(held)
                        ),
                    )
                } else {
                    (
                        "filled",
                        format!(
                            "IBKR said cancelled, but all {} filled first; your book holds {} {sym}.{read}",
                            whole(shares),
                            whole(held)
                        ),
                    )
                }
            }
            CancelDone::Answer { .. } => (
                "filled",
                format!(
                    "Too late: it filled. {} of {} booked so far; your book holds {} {sym}. A fill not read yet is booked by the next read-back.{read}",
                    whole(filled),
                    whole(shares),
                    whole(held)
                ),
            ),
            CancelDone::Unclear(detail) => (
                "unclear",
                format!(
                    "No clear answer from IBKR ({detail}). The cancel may or may not have reached it, and it is not sent again by itself. The books now show it {}. Nothing more is asked of this order until a read-back that began after it has run.{read}",
                    if status.is_empty() {
                        "nowhere".to_string()
                    } else {
                        status.to_ascii_uppercase()
                    }
                ),
            ),
        };
        app.log("/api/ticket/cancel", peer, &format!("{r} ({mode}): {kind}"));
        Ok::<Value, ApiError>(json!({
            "done": kind, "words": words, "order_ref": r, "order": named,
            "mode": mode.as_str(), "mode_words": mode_words(mode),
            "status": status, "filled": filled, "shares": shares, "held": held,
            "src": src_of(mode, &r),
        }))
    });
    let v = task
        .await
        .map_err(|_| ApiError::bad("the cancel did not finish"))??;
    Ok(Json(v))
}

/// The change in words: "BUY 10 GLDM LIMIT 71.80 -> 71.60".
fn change_words(o: &store::OrderRow, old: f64, new: f64) -> String {
    format!(
        "{} {} {} LIMIT {old:.2} -> {new:.2}",
        o.side.as_str(),
        whole(o.shares),
        o.symbol
    )
}

fn rest_words(filled: f64, shares: f64, rest: u32, new: f64) -> Option<String> {
    (filled > 1e-9).then(|| {
        format!(
            "{} of {} already filled stay filled; only the unfilled {rest} move to {new:.2}.",
            whole(filled),
            whole(shares)
        )
    })
}

/// POST /api/ticket/change/preview: every check a new order at the new
/// price runs, and IBKR's what-if; nothing is sent.
pub(crate) async fn change_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<ChangePreviewBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not a price change: {}", e.body_text())))?;
    let mode = account_of(&b.account)?;
    ref_ok(&b.order_ref)?;
    let (h, k) = match own_side(&app, mode) {
        Ok(x) => x,
        Err(mut v) => {
            v["passed"] = json!(false);
            return Ok(Json(v));
        }
    };
    let key: &BookKey = k.as_deref().unwrap_or(&app.me);
    let r = b.order_ref.as_str();
    let rb = h
        .engine
        .read_back_for_screen(Duration::ZERO, READ_TIMEOUT)
        .await;
    if let Some(p) = not_read_now(&rb) {
        return Ok(Json(json!({
            "passed": false, "reason": "read_back",
            "detail": format!("the read-back did not complete ({p}); a part fill could not be seen, so no change is previewed"),
        })));
    }
    let p = h.engine.preview_change(key, r, b.new_price).await?;
    let row = h.engine.store.order_by_ref(mode, r)?;
    let v = match (&p, &row) {
        (
            ChangeChecked::Passed {
                old,
                new,
                filled,
                rest,
                preview,
                est_cost,
                notices,
            },
            Some(o),
        ) => {
            // The same quote the ticket's Preview reads.
            let q = app.read("quote", app.host.engine.quote(&o.symbol)).await;
            let read = app.host.now();
            let at = read.to_rfc3339();
            let market = through_market(o.side, *new, q.as_ref().ok(), &ny_seconds(&at));
            let fills_now = market.as_ref().is_some_and(|m| m.1);
            {
                let mut pv = app.previews.lock().expect("previews");
                pv.retain(|_, t| t.elapsed() < PREVIEW_FOR);
                let plain = change_key(mode, r, *old, *new, *filled);
                let mut key = plain.clone();
                if fills_now {
                    key.push_str(FILLS_NOW);
                }
                pv.insert(key, Instant::now());
                let mut cq = app.change_quotes.lock().expect("change quotes");
                cq.retain(|_, t| read - *t < QUOTE_FOR);
                cq.insert(plain, read);
            }
            json!({
                "passed": true, "order_ref": r, "mode": mode.as_str(), "mode_words": mode_words(mode),
                "market": market.map(|(words, fills)| json!({
                    "words": words, "fills_now": fills,
                    "src": match &q {
                        Ok(q) => format!("IBKR quote at {at} ({}): bid {:?}, ask {:?}", q.data_type.clone().unwrap_or_default(), q.bid, q.ask),
                        Err(e) => format!("no quote: {e}"),
                    },
                })),
                "order": order_words(o), "words": change_words(o, *old, *new),
                "old": old, "new": new, "filled": filled, "rest": rest, "shares": o.shares,
                "rest_words": rest_words(*filled, o.shares, *rest, *new),
                "value": *rest as f64 * new, "est_cost": est_cost,
                "est_cost_src": "station_core::CostModel::ibkr_pro() in crates/core/src/costs.rs (slippage 0.03% of value plus $0.005 a share, min $1.00, max 1%: CLAUDE.md's cost)",
                "broker": {
                    "status": preview.status, "commission": preview.commission,
                    "initial_margin_change": preview.initial_margin_change,
                    "warning": preview.warning, "notices": preview.notices,
                    "src": "IBKR what-if preview of the unfilled rest at the new price (nothing placed)",
                },
                "notices": notices,
                "src": src_of(mode, r),
            })
        }
        (ChangeChecked::Refused { reason, detail }, _) => {
            let mark = match &row {
                Some(o) => mark_json(&h.engine.store, mode, o)?,
                None => Value::Null,
            };
            let why = match reason {
                Some(x) => x.as_str(),
                None if !mark.is_null() => "price_differs",
                None => "not_changeable",
            };
            json!({
                "passed": false, "reason": why, "detail": detail,
                "order": row.as_ref().map(order_words), "price_differs": mark,
            })
        }
        (ChangeChecked::Passed { .. }, None) => {
            return Err(ApiError::bad(format!("no order {r}")));
        }
    };
    app.log(
        "/api/ticket/change/preview",
        peer,
        &format!(
            "{r} ({mode}) to {:.2}: {}",
            b.new_price,
            if v["passed"] == true {
                "passed"
            } else {
                "refused"
            }
        ),
    );
    Ok(Json(v))
}

/// POST /api/ticket/change/confirm: the change previewed, bound to the
/// order, its old price, the new price, its fills then and its mode; one
/// modify through the engine.
pub(crate) async fn change_confirm<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<ChangeConfirmBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) =
        body.map_err(|e| ApiError::bad(format!("not a price change: {}", e.body_text())))?;
    let mode = account_of(&b.account)?;
    ref_ok(&b.order_ref)?;
    if !(b.old_price.is_finite() && b.new_price.is_finite()) {
        return Err(ApiError::bad("prices are numbers"));
    }
    let (h, k) = match own_side(&app, mode) {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    let r = b.order_ref.clone();
    let rb = h
        .engine
        .read_back_for_screen(Duration::ZERO, READ_TIMEOUT)
        .await;
    if let Some(p) = not_read_now(&rb) {
        return Ok(Json(json!({
            "done": "refused", "changed": false,
            "words": format!("Not changed: the read-back did not complete ({p}), so a part fill since the Preview could not be ruled out. Nothing was sent; preview again."),
        })));
    }
    let Some((row, filled, held)) = order_now(&h, mode, &r)? else {
        return Err(ApiError::bad(format!("no order {r} in {mode}")));
    };
    let plain = change_key(mode, &r, b.old_price, b.new_price, filled);
    let through = format!("{plain}{FILLS_NOW}");
    let (fresh_plain, fresh_through) = {
        let pv = app.previews.lock().expect("previews");
        let fresh = |k: &str| pv.get(k).is_some_and(|t| t.elapsed() < PREVIEW_FOR);
        (fresh(&plain), fresh(&through))
    };
    if !fresh_plain && !fresh_through {
        return Err(ApiError::bad(
            "preview this change first (Preview change runs every check and IBKR's what-if), or the order moved since its Preview: preview again",
        ));
    }
    // A quote older than a minute is not taken as the market's now: the
    // Preview is asked again, with a fresh quote and its line.
    let quoted = app
        .change_quotes
        .lock()
        .expect("change quotes")
        .get(&plain)
        .copied();
    if !quoted.is_some_and(|t| app.host.now() - t <= QUOTE_FOR) {
        return Ok(Json(json!({
            "done": "refused", "changed": false, "reason": "preview_again",
            "words": format!(
                "Not changed: the Preview's quote was read {}, more than 60 seconds ago, and prices move. Preview again. Nothing was sent.",
                quoted.map(|t| format!("at {}", ny_seconds(&t.to_rfc3339()))).unwrap_or_else(|| "at a time not kept".into())
            ),
        })));
    }
    if fresh_through && !b.fill_now {
        return Ok(Json(json!({
            "done": "need_fill_now", "changed": false, "need_fill_now": true,
            "words": format!("At {:.2} this order fills at once (the Preview's quote): tick \"I want it to fill now\" to confirm it. Nothing was sent.", b.new_price),
        })));
    }
    let key_now = if fresh_through {
        through.clone()
    } else {
        plain.clone()
    };
    // An excluded ticker: a notice, and Jeszie may go ahead (one allowance),
    // as on the ticket. A sale that only reduces is never stopped.
    let s = &h.engine.store;
    let rest = row.shares - filled;
    let reduces = row.side == Side::Sell
        && rest <= held - (s.working_sell_shares("me", mode, &row.symbol)? - row.shares) + 1e-9;
    let excluded = h
        .engine
        .exclusions()
        .ok()
        .and_then(|(x, _)| x.blocking(&row.symbol).map(|it| it.name.clone()));
    let allowed = s
        .open_allowance("me", mode, &row.symbol, h.engine.now())?
        .is_some();
    if excluded.is_some() && !reduces && !allowed && !b.go_ahead {
        return Ok(Json(json!({
            "done": "need_go_ahead", "changed": false, "need_go_ahead": true,
            "words": format!("{} is on your exclusion list \"{}\". Press Go ahead to change this order once.", row.symbol, excluded.unwrap_or_default()),
        })));
    }
    // This Preview is spent now, with any other Preview of the same change
    // (a plain one beside one through the market): a second Confirm finds
    // none.
    let spent = {
        let mut pv = app.previews.lock().expect("previews");
        let spent = pv.remove(&key_now).is_some();
        pv.remove(&plain);
        pv.remove(&through);
        spent
    };
    if !spent {
        return Err(ApiError::bad(
            "this change was already confirmed once: preview again",
        ));
    }
    app.change_quotes
        .lock()
        .expect("change quotes")
        .remove(&plain);
    let go_ahead = excluded.is_some() && !reduces && !allowed;
    let app2 = app.clone();
    let task = tokio::spawn(async move {
        let app = app2;
        let key: &BookKey = k.as_deref().unwrap_or(&app.me);
        let mut given = None;
        if go_ahead {
            let (id, _, _) = h.engine.add_allowance(
                "me",
                &row.symbol,
                "Go ahead on a price change from the chart",
                BY,
            )?;
            given = Some(id);
        }
        let done = h
            .engine
            .change_price(key, &r, b.old_price, b.new_price, filled)
            .await;
        // A Go ahead for a change not seen at IBKR is taken back, and said:
        // the change may be on there, and the next change asks again.
        let mut back = None;
        if let Some(id) = given
            && !matches!(&done, Ok(ChangeDone::Answer { status, .. }) if status == "working")
        {
            let maybe_on = matches!(
                &done,
                Ok(ChangeDone::NotSeen { .. }
                    | ChangeDone::Unclear(_)
                    | ChangeDone::Unwritten { .. })
            );
            back = Some(
                match h.engine.revoke_allowance(
                    id,
                    &format!("allowance id {id} taken back: the change it was for did not go"),
                    BY,
                ) {
                    Ok(_) if maybe_on => format!(
                        " Your Go ahead on {} was taken back with it, though the change may be on at IBKR; a later change asks Go ahead again.",
                        row.symbol
                    ),
                    Ok(_) => format!(" Your Go ahead on {} was taken back with it.", row.symbol),
                    Err(e) => format!(
                        " Your Go ahead on {} (allowance id {id}) could not be taken back ({e:#}); it stays open until it is used or taken back by hand.",
                        row.symbol
                    ),
                },
            );
        }
        let done = done?;
        let what = change_words(&row, b.old_price, b.new_price);
        // What the books show of the order after the read-back that follows
        // the step: the words say that, never a price it may not be at.
        if !matches!(done, ChangeDone::Refused { .. }) {
            let _ = h
                .engine
                .read_back_for_screen(Duration::ZERO, READ_TIMEOUT)
                .await;
        }
        let now = order_now(&h, mode, &r)?;
        let ended = match &now {
            Some((o, f, _)) if o.status != "working" => Some(format!(
                " The books now show it {} ({} of {} filled).",
                o.status.to_ascii_uppercase(),
                whole(*f),
                whole(o.shares)
            )),
            None => Some(" The books do not show the order.".to_string()),
            _ => None,
        };
        let (kind, words) = match &done {
            ChangeDone::Refused { detail, .. } => ("refused", format!("Not changed: {detail}.")),
            ChangeDone::Answer { status, .. } if status == "working" => (
                "changed",
                format!(
                    "Changed: {what}. IBKR holds it at {:.2} now.{}",
                    b.new_price,
                    rest_words(filled, row.shares, rest.floor() as u32, b.new_price)
                        .map(|w| format!(" {w}"))
                        .unwrap_or_default()
                ),
            ),
            ChangeDone::Answer { status, .. } if status == "filled" => (
                "filled",
                "Too late: it filled before the change; the read-back books it.".to_string(),
            ),
            ChangeDone::Answer { status, detail } if status == "rejected" => (
                "rejected",
                match &ended {
                    None => format!(
                        "IBKR refused the change ({detail}). IBKR's list shows it at {:.2} still; the books keep that price.",
                        b.old_price
                    ),
                    Some(e) => format!("IBKR refused the change ({detail}).{e}"),
                },
            ),
            ChangeDone::NotSeen {
                status,
                detail,
                held,
            } => (
                "not_seen",
                format!(
                    "Not confirmed: asked for {:.2}; IBKR answered {status} ({detail}), but IBKR's list {}: look at IBKR before another step.{} The books keep {:.2}; the change is not sent again by itself. {TAKE_NEXT}",
                    b.new_price,
                    held.words(),
                    ended.clone().unwrap_or_default(),
                    b.old_price
                ),
            ),
            ChangeDone::Unwritten { detail, held } => (
                "not_written",
                format!(
                    "IBKR's list {} for {r}, but {detail}. The order is marked; {TAKE_NEXT_LATER}",
                    held.words()
                ),
            ),
            ChangeDone::Answer { status, detail } => (
                "other",
                format!(
                    "IBKR answered {status} ({detail}).{} Look at IBKR before another step.",
                    ended.clone().unwrap_or_else(|| format!(
                        " The books show it WORKING at {:.2}.",
                        b.old_price
                    ))
                ),
            ),
            ChangeDone::Unclear(detail) => (
                "unclear",
                format!(
                    "No clear answer from IBKR ({detail}).{} The books keep {:.2} and the read-back cannot read a limit price, so look at IBKR. The change is not sent again by itself, and nothing more is asked of this order until a read-back that began after it has run. {TAKE_NEXT}",
                    ended.clone().unwrap_or_else(|| format!(
                        " The order may be at {:.2} or at {:.2}.",
                        b.old_price, b.new_price
                    )),
                    b.old_price
                ),
            ),
        };
        app.log(
            "/api/ticket/change/confirm",
            peer,
            &format!(
                "{r} ({mode}) {:.2} -> {:.2}: {kind}",
                b.old_price, b.new_price
            ),
        );
        Ok::<Value, ApiError>(json!({
            "done": kind, "changed": kind == "changed",
            "words": format!("{words}{}", back.unwrap_or_default()), "order_ref": r,
            "change": what, "mode": mode.as_str(), "mode_words": mode_words(mode),
            "status": now.as_ref().map(|x| x.0.status.clone()),
            "limit_price": now.as_ref().and_then(|x| x.0.limit_price),
            "filled": now.as_ref().map(|x| x.1),
            "src": src_of(mode, &r),
        }))
    });
    let v = task
        .await
        .map_err(|_| ApiError::bad("the change did not finish"))??;
    Ok(Json(v))
}

/// A stamp of the store's (UTC) in New York's clock: "9:41:03 am".
pub(crate) fn ny_seconds(stamp: &str) -> String {
    match chrono::DateTime::parse_from_rfc3339(stamp) {
        Ok(t) => calendar::ny(t.with_timezone(&chrono::Utc))
            .1
            .format("%-I:%M:%S %P")
            .to_string(),
        Err(_) => stamp.to_string(),
    }
}

/// The order's mark, for the screen: IBKR's list, last read, showed another
/// price than the books hold now. Null when there is none.
pub(crate) fn mark_json(
    s: &store::Store,
    mode: Mode,
    o: &store::OrderRow,
) -> Result<Value, ApiError> {
    Ok(
        match engine::own::price_mark(s, mode, &o.order_ref, o.limit_price, &o.status)? {
            None => Value::Null,
            Some(m) => json!({
                "ibkr": m.ibkr, "books": m.books, "read_at": m.read_at,
                "words": format!("{} (IBKR's list read {})", m.words(), ny_seconds(&m.read_at)),
                "src": format!(
                    "table notes, kinds {} and {}, ref={} mode={mode}; table orders, row order_ref={} mode={mode}",
                    engine::own::PRICE_DIFFERS, engine::own::PRICE_AGREES, o.order_ref, o.order_ref
                ),
            }),
        },
    )
}

/// The mark of a me order by its reference, for the screen's lists. Null
/// for any other order.
pub(crate) fn mark_of_ref(s: &store::Store, mode: Mode, r: Option<&str>) -> Value {
    let Some(r) = r.filter(|r| r.starts_with("me-")) else {
        return Value::Null;
    };
    match s.order_by_ref(mode, r) {
        Ok(Some(row)) if row.strategy == "me" => mark_json(s, mode, &row).unwrap_or(Value::Null),
        _ => Value::Null,
    }
}

/// IBKR's own status word on a working me order, as the books hold it, with
/// the time it was given: the word IBKR answered when the order was sent
/// (a change writes other words). The read-back leaves a working row as it
/// is, so the word is not refreshed. The time is the row's last write, or
/// its own time once a fill is booked (a booked fill writes the row again,
/// not the word). Null for any other order, or a word not known here.
pub(crate) fn status_of_ref(s: &store::Store, mode: Mode, r: Option<&str>) -> Value {
    let Some(r) = r.filter(|r| r.starts_with("me-")) else {
        return Value::Null;
    };
    let Ok(Some(row)) = s.order_by_ref(mode, r) else {
        return Value::Null;
    };
    if row.strategy != "me" || row.status != "working" {
        return Value::Null;
    }
    let plain = match row.detail.as_str() {
        "ApiPending" => "not passed on by IBKR yet",
        "PendingSubmit" => "on its way, not confirmed yet",
        "PreSubmitted" => "held by IBKR, not at the exchange yet",
        "Submitted" => "at the exchange",
        "PendingCancel" => "a cancel asked, not confirmed yet",
        _ => return Value::Null,
    };
    let filled = s.fills(mode, r).map(|f| !f.is_empty()).unwrap_or(true);
    let (at, column) = if filled {
        (row.created_at.clone(), "created_at")
    } else {
        let written = s
            .query_json("SELECT updated_at FROM orders WHERE id = ?1", &[&row.id])
            .ok()
            .and_then(|r| r.first()?.get("updated_at")?.as_str().map(String::from));
        match written {
            Some(t) => (t, "updated_at"),
            None => (row.created_at.clone(), "created_at"),
        }
    };
    json!({
        "word": row.detail,
        "at": at,
        "words": format!("IBKR said at {}: {} ({plain})", ny_seconds(&at), row.detail),
        "src": format!(
            "table orders, row id={}, columns detail and {column}: IBKR's word when the order was sent, and when; the read-back does not refresh it",
            row.id
        ),
    })
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct LookBody {
    account: String,
    order_ref: String,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub(crate) struct TakeBody {
    account: String,
    order_ref: String,
    /// The two prices the confirm named.
    books_price: f64,
    ibkr_price: f64,
}

fn take_src(mode: Mode, r: &str) -> String {
    format!(
        "IBKR's open orders read now; table orders, row order_ref={r} mode={mode}; table notes, kinds {} and {}; table changes",
        engine::own::PRICE_DIFFERS,
        engine::own::PRICE_AGREES
    )
}

/// POST /api/ticket/price/look: IBKR's limit price of one working limit
/// order of the me book, read now, beside the books'; the first step of
/// "Take IBKR's price". Sends nothing; writes only the order's mark.
pub(crate) async fn price_look<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<LookBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a look: {}", e.body_text())))?;
    let mode = account_of(&b.account)?;
    ref_ok(&b.order_ref)?;
    let (h, k) = match own_side(&app, mode) {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    let key: &BookKey = k.as_deref().unwrap_or(&app.me);
    let r = b.order_ref.as_str();
    let v = match h.engine.look_price(key, r).await? {
        Err(w) => json!({"done": "refused", "words": format!("Not read: {w}.")}),
        Ok((row, held)) => {
            let books = row.limit_price.unwrap_or_default();
            let order = order_words(&row);
            match held {
                engine::own::Held::At(p) if cents(p) == cents(books) => json!({
                    "done": "same", "books": books, "ibkr": p, "order": order,
                    "words": format!("IBKR's list shows {p:.2}, the books' price: nothing to take."),
                }),
                engine::own::Held::At(p) => json!({
                    "done": "differs", "books": books, "ibkr": p, "order": order,
                    "mode_words": mode_words(mode),
                    "words": format!("IBKR holds {p:.2}; the books say {books:.2}."),
                    "confirm": format!(
                        "Take IBKR's price for {order} · Interactive Brokers · {}? IBKR holds {p:.2}; the books say {books:.2}. Nothing is sent to IBKR: the books' price becomes {p:.2}, with a row in Changes.",
                        mode_words(mode)
                    ),
                }),
                h => json!({
                    "done": "not_read", "books": books, "order": order,
                    "words": format!("IBKR's list {} for {r}: nothing to take; look at IBKR.", h.words()),
                }),
            }
        }
    };
    app.log(
        "/api/ticket/price/look",
        peer,
        &format!("{r} ({mode}): {}", v["done"].as_str().unwrap_or("")),
    );
    let mut v = v;
    v["order_ref"] = json!(r);
    v["mode"] = json!(mode.as_str());
    v["src"] = json!(take_src(mode, r));
    Ok(Json(v))
}

/// POST /api/ticket/price/take: "Take IBKR's price", after its confirm named
/// both prices. IBKR's open orders are read again now; the books' price is
/// set to IBKR's only when they list the order as the books hold it and
/// both prices are still the ones named. Sends nothing to IBKR.
pub(crate) async fn price_take<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: Result<Json<TakeBody>, axum::extract::rejection::JsonRejection>,
) -> Answer {
    app.require(&headers)?;
    let Json(b) = body.map_err(|e| ApiError::bad(format!("not a take: {}", e.body_text())))?;
    let mode = account_of(&b.account)?;
    ref_ok(&b.order_ref)?;
    if !(b.books_price.is_finite() && b.ibkr_price.is_finite()) {
        return Err(ApiError::bad("prices are numbers"));
    }
    let (h, k) = match own_side(&app, mode) {
        Ok(x) => x,
        Err(v) => return Ok(Json(v)),
    };
    let r = b.order_ref.clone();
    let app2 = app.clone();
    // On its own task: a page that goes cannot leave the step half done.
    let task = tokio::spawn(async move {
        let app = app2;
        let key: &BookKey = k.as_deref().unwrap_or(&app.me);
        let done = h
            .engine
            .take_ibkr_price(key, &r, b.books_price, b.ibkr_price)
            .await?;
        let now = h.engine.store.order_by_ref(mode, &r)?;
        let named = now.as_ref().map(order_words);
        let (kind, words) = match &done {
            engine::own::Taken::Refused(w) => ("refused", format!("Not taken: {w}.")),
            engine::own::Taken::Same(p) => (
                "same",
                format!(
                    "IBKR's list shows {p:.2}, the books' price: nothing to take; nothing was written."
                ),
            ),
            engine::own::Taken::Taken { old, new } => (
                "taken",
                format!(
                    "Taken: the books hold it at {new:.2} now (was {old:.2}), as IBKR's list shows; a row is in Changes. Nothing was sent to IBKR."
                ),
            ),
        };
        app.log(
            "/api/ticket/price/take",
            peer,
            &format!("{r} ({mode}): {kind}"),
        );
        let mark = match &now {
            Some(o) => mark_json(&h.engine.store, mode, o)?,
            None => Value::Null,
        };
        Ok::<Value, ApiError>(json!({
            "done": kind, "taken": kind == "taken", "words": words, "order_ref": r, "order": named,
            "mode": mode.as_str(), "mode_words": mode_words(mode),
            "limit_price": now.as_ref().and_then(|o| o.limit_price),
            "price_differs": mark, "src": take_src(mode, &r),
        }))
    });
    let v = task
        .await
        .map_err(|_| ApiError::bad("the take did not finish"))??;
    Ok(Json(v))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The line says the quote's kind and when it was read; never a bare
    /// "now".
    #[test]
    fn the_line_says_the_quotes_kind_and_time() {
        let q = |t: &str| ::broker::Quote {
            bid: Some(72.1),
            ask: Some(72.16),
            data_type: Some(t.into()),
            ..Default::default()
        };
        let words = |t: &str| {
            through_market(Side::Buy, 72.4, Some(&q(t)), "9:41:03 am")
                .unwrap()
                .0
        };
        assert_eq!(
            words("live"),
            "At 72.40 this order would fill at once: sellers ask 72.16 (IBKR, live, read 9:41:03 am)."
        );
        assert_eq!(
            words("delayed (15 to 20 minutes)"),
            "At 72.40 this order would fill at once: sellers ask 72.16 (IBKR, delayed about 15 minutes, read 9:41:03 am)."
        );
        assert!(
            words("delayed frozen (the last delayed values; the market is closed)")
                .contains("(IBKR, delayed, the last values before the close, read")
        );
        assert!(
            words("frozen (the last live values; the market is closed)")
                .contains("(IBKR, the last live values before the close, read")
        );
        assert!(words("").contains("(IBKR, kind not said, read"));
        for t in ["live", "delayed (15 to 20 minutes)", ""] {
            assert!(!words(t).contains("now"), "{t}");
        }
    }
}
