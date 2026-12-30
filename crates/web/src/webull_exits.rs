//! What only Webull has of the stops and targets this server watches: its house for the shared
//! code in `crate::exits`, and its routes. One login reaches several accounts, so a row's key is
//! the account id its orders keep, and every read, cancel and sale of it is made in that account
//! alone.

use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;

use alerts::Messenger;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use chrono::{DateTime, Utc};
use engine::OrderPort;
use serde::Deserialize;
use store::asset::OrderAsset;
use store::exits::{Book, ExitPlan, ExitPrices, ExitRow, Exits, ONE, units, units_text};
use store::webull::{NewWebullOrder, WebullOrderRow};
use webull::{KEPT_FROM_LOOKS, Mode};

use crate::broker::{
    Broker, Flow, FlowState, HoldStore, Position, RemoteOrder, StockRows, dollars_words,
};
use crate::exits::{
    BookWord, ExitState, House, LiveExitsBody, MoveBody, NoKey, OffBody, PART_LOOSE, Place,
    Purpose, Reader, RemoveBody, RowBody, SentRow, StartBody, day_time, exits_on_row, part_words,
};
use crate::webull_market::{ends_within_a_day, usable_token};
use crate::webull_ticket::{
    FLOW, access_denied, for_stops, neutral_row, neutral_said, patient_client, sale_client,
    shares_of, stop_account, trading_off,
};
use crate::{Answer, App, Inner, exits};

/// The stops on Webull's stocks.
pub struct Webull<P: OrderPort, M: Messenger + Clone>(App<P, M>);

impl<P: OrderPort, M: Messenger + Clone> Clone for Webull<P, M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<P: OrderPort, M: Messenger + Clone> Deref for Webull<P, M> {
    type Target = Inner<P, M>;
    fn deref(&self) -> &Inner<P, M> {
        &self.0
    }
}

pub fn house<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Webull<P, M> {
    Webull(app.clone())
}

fn mode_of(book: Book) -> Mode {
    match book {
        Book::Paper => Mode::Paper,
        Book::Live => Mode::Live,
    }
}

fn sent_row(r: &WebullOrderRow) -> SentRow {
    SentRow {
        row: neutral_row(r),
        sending_at: r.sending_at.clone(),
        account_key: Some(r.account_id.clone()),
    }
}

/// How long the stops ask Webull nothing after it refused the LIVE access, in seconds.
const DENIED_FOR: i64 = 10;

const DENIED: &str = "Webull does not take the LIVE access any more: press Request access on Setup and approve it in the Webull app";

/// How Webull's answer begins for a stock it takes no overnight orders for.
const NOT_OVERNIGHT: &str = "OPENAPI_OVERNIGHT_CANT_SUPPORT_TICKER";

/// Webull takes a part of a share only from this much, in billionths of a dollar.
const PART_FROM: i128 = 5 * ONE;

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> House for Webull<P, M> {
    type P = P;
    type M = M;

    fn flow(&self) -> &'static Flow {
        &FLOW
    }

    fn turns(&self) -> Arc<FlowState> {
        self.webull.flow.clone()
    }

    fn broker(&self) -> Arc<dyn Broker> {
        for_stops(&self.0)
    }

    fn holds(&self) -> Arc<dyn HoldStore> {
        for_stops(&self.0)
    }

    fn exits(&self) -> &ExitState {
        &self.webull.exits
    }

    fn stops(&self) -> Exits<'_> {
        self.store().wpaper_exits()
    }

    fn order_row(&self, book: Book, client_ref: &str) -> anyhow::Result<Option<SentRow>> {
        let row = self.store().wpaper_by_client(book.into(), client_ref)?;
        Ok(row.as_ref().map(sent_row))
    }

    fn order_rows(&self, book: Book, status: &str) -> anyhow::Result<Vec<SentRow>> {
        let rows = self.store().wpaper_with(book.into(), status)?;
        Ok(rows.iter().map(sent_row).collect())
    }

    fn never_sent(&self, book: Book, id: i64, words: &str, at: &str) -> anyhow::Result<bool> {
        self.store().wpaper_never_sent(book.into(), id, words, at)
    }

    fn account(&self, _book: Book, key: &str) -> Option<String> {
        Some(key.to_string()).filter(|k| !k.is_empty())
    }

    fn account_name(&self, at: &Place) -> Option<String> {
        let id = at.account.as_deref()?;
        Some(self.webull.account_name(mode_of(at.book), id))
    }

    /// With the ticket's trading switch off Webull is not asked for anything.
    fn reader(&self, at: &Place, purpose: Purpose) -> Result<Box<dyn Reader>, String> {
        let mode = mode_of(at.book);
        let denied = access_denied(&self.0).filter(|_| mode == Mode::Live);
        let lately = |t: DateTime<Utc>| (self.host.now() - t).num_seconds().abs() < DENIED_FOR;
        if purpose != Purpose::Start && denied.is_some_and(lately) {
            return Err(DENIED.into());
        }
        Ok(Box::new(Account {
            id: stop_account(mode, at.account.as_deref())?,
            client: match purpose {
                Purpose::Look => patient_client(&self.0, mode, KEPT_FROM_LOOKS)?,
                Purpose::Start => patient_client(&self.0, mode, 0)?,
                Purpose::Sale => sale_client(&self.0, mode)?,
            },
        }))
    }

    fn shut(&self, book: Book) -> Option<String> {
        let mode = mode_of(book);
        if !self.webull_on(mode) {
            return Some(trading_off(mode).trim_end_matches('.').into());
        }
        if let Some(w) = self.no_webull_keys(mode) {
            return Some(w);
        }
        if mode == Mode::Paper {
            return None;
        }
        match usable_token(&self.0) {
            Err(w) => Some(w),
            Ok(_) => access_denied(&self.0).map(|_| DENIED.into()),
        }
    }

    fn ends_soon(&self, book: Book) -> Option<(String, String)> {
        let until = ends_within_a_day(&self.0).filter(|_| book == Book::Live)?;
        let words = format!(
            "Webull access ends {}. After that a stop cannot sell. Press Request access on Setup before then and approve it in the Webull app.",
            day_time(until)
        );
        Some((store::stamp(until), words))
    }

    fn not_overnight(&self, said: &str) -> bool {
        said.contains(NOT_OVERNIGHT)
    }

    /// Webull's reads are few a minute, and its open orders are a read of their own.
    fn follows_alone(&self) -> bool {
        true
    }

    fn waits_once(&self) -> bool {
        true
    }

    fn live_proof(&self) -> Result<&'static str, String> {
        self.webull_client_any(Mode::Live, true)?;
        Ok(crate::proof::action::WEBULL_LIVE_EXITS_ON)
    }

    fn part_from(&self) -> Option<i128> {
        Some(PART_FROM)
    }

    fn part_words(&self, plan: &ExitPlan, at: &ExitPrices, size: Option<i128>) -> Vec<String> {
        let stop = at.stop.as_deref().and_then(units);
        let (Some(n), Some(stop)) = (size.filter(|n| n % ONE != 0), stop) else {
            return part_words(plan, size);
        };
        let worth = n % ONE * stop / ONE;
        if plan.no_lower.is_some() || worth >= PART_FROM && n < ONE {
            return part_words(plan, size);
        }
        // It does not wait for the morning here: the stop is over once its whole shares are sold.
        let part = units_text(n % ONE);
        let (stop, target) = if worth < PART_FROM {
            let w = format!(
                "Webull sells a part of a share only from $5. At your stop {part} of a share is about {}, so it is not sold.",
                dollars_words(&units_text(worth))
            );
            (w, PART_LOOSE)
        } else {
            let w = format!(
                "Webull sells a part of a share only in the regular session. After hours your stop sells the whole shares, and {part} of a share is left."
            );
            let left = "The target sells whole shares only. In the regular session your stop still covers the part left over. After hours it is left and no longer watched.";
            (w, left)
        };
        let target = plan.target.as_ref().map(|_| target.to_string());
        std::iter::once(stop).chain(target).collect()
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// The open paper stops by name, for the question before the paper keys are taken away: from
    /// then on none of them can sell.
    pub(crate) fn left_without_paper_keys(&self) -> Option<String> {
        let rows = self.store().wpaper_exits().exit_rows(Book::Paper, None);
        crate::exits::left_without_keys(rows, |r| {
            Some(self.webull.account_name(Mode::Paper, &r.account_key))
        })
    }

    /// The open stops, for a page that only shows them.
    pub(crate) fn open_webull_stops(
        &self,
        live: bool,
    ) -> anyhow::Result<Vec<crate::exits::OpenStop>> {
        let book = if live { Book::Live } else { Book::Paper };
        crate::exits::open_stops(&house(&self.app()), book)
    }
}

/// One of the login's accounts, named by the stop's row.
struct Account {
    id: String,
    client: webull::Client,
}

impl Reader for Account {
    fn key(&self) -> Result<String, NoKey> {
        Ok(self.id.clone())
    }

    fn open(&self) -> Result<Vec<RemoteOrder>, String> {
        let open = self.client.open_orders(&self.id, 100)?;
        Ok(shares_of(&[], &open).open)
    }

    /// A stock whose row does not say what it is, or how many, is given with no count: it is not
    /// known, and never none held.
    fn shares(&self) -> Result<Vec<Position>, String> {
        let all = self.client.positions(&self.id)?;
        let StockRows {
            mut positions,
            unsaid,
            ..
        } = shares_of(&all, &[]);
        for symbol in unsaid {
            if !positions.iter().any(|p| p.symbol == symbol) {
                positions.push(Position {
                    symbol,
                    long: true,
                    ..Default::default()
                });
            }
        }
        Ok(positions)
    }

    fn order(&self, client_ref: &str) -> Result<Option<RemoteOrder>, String> {
        let o = self.client.order(&self.id, client_ref)?;
        Ok(o.as_ref().map(neutral_said))
    }
}

/// `broker::HoldStore::exit_sale`.
pub(crate) fn exit_sale_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
    book: store::webull::Book,
    id: i64,
    version: i64,
    n: &crate::broker::NewOrder,
) -> anyhow::Result<Result<WebullOrderRow, String>> {
    let st = app.store();
    if st
        .wpaper_exits()
        .exit_row(id)?
        .is_none_or(|r| r.book != book.into())
    {
        return Ok(Err("This stop is over.".into()));
    }
    let o = &n.order;
    let new = NewWebullOrder {
        preview_ref: &n.preview_ref,
        client_order_id: &o.client_ref,
        account_id: o.account.as_deref().unwrap_or_default(),
        symbol: &o.symbol,
        side: o.side.word(),
        order_type: if o.limit { "limit" } else { "market" },
        qty: o.qty.as_deref().unwrap_or_default(),
        limit_price: o.limit_price.as_deref(),
        ref_price: o.ref_price.as_deref(),
        created_at: &n.created_at,
        expires_at: &n.expires_at,
        session: o.session.word(),
    };
    let house = house(app);
    let on = |s| exits_on_row(&house, s);
    st.wpaper_exit_sale(id, version, &new, &n.created_at, on)
}

/// The open stop an order is a buy or a sale of, in the order's own account.
pub(crate) fn stop_of<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    book: store::webull::Book,
    o: &WebullOrderRow,
) -> anyhow::Result<Option<ExitRow>> {
    if o.asset != OrderAsset::Stock {
        return Ok(None);
    }
    let st = app.store().wpaper_exits();
    let row = st.exit_open(book.into(), &o.account_id, &o.symbol)?;
    let cid = &o.client_order_id;
    Ok(row.filter(|r| {
        r.buys.iter().any(|b| b.client_order_id == *cid)
            || r.sales.iter().any(|s| s.client_order_id == *cid)
            || r.others.iter().any(|s| s.client_order_id == *cid)
    }))
}

/// Brings an answer or a read of an order to its stop, once the order's own row is written: call
/// it after every such write. A stop that does not take it never stands in the order's way, and
/// takes it at its next look.
pub(crate) fn follow_order<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    book: store::webull::Book,
    id: i64,
    at: &str,
) {
    let st = app.store();
    let told = || -> anyhow::Result<()> {
        let Some(o) = st.wpaper_row(book, id)? else {
            return Ok(());
        };
        if let Some(row) = stop_of(app, book, &o)? {
            st.wpaper_exits()
                .exit_follow(row.id, &engine::exits::prices, at)?;
        }
        Ok(())
    };
    if let Err(e) = told() {
        eprintln!("Webull order {id} was not brought to its stop: {e:#}");
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectBody {
    mode: BookWord,
    account: String,
    symbol: String,
    plan: ExitPlan,
}

pub async fn exits_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    b: Result<Json<ProtectBody>, JsonRejection>,
) -> Answer {
    let asked = |b: ProtectBody| {
        let account = b.account.trim();
        if account.is_empty() {
            return Err("Say which Webull account the shares are in.".into());
        }
        let at = Place {
            book: b.mode.into(),
            account: Some(account.into()),
        };
        Ok((at, b.symbol, b.plan))
    };
    exits::exits_preview(&house(&app), headers, b, asked).await
}

pub async fn exits_start<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<StartBody>, JsonRejection>,
) -> Answer {
    exits::exits_start(&house(&app), peer, headers, b).await
}

pub async fn exits_move<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<MoveBody>, JsonRejection>,
) -> Answer {
    exits::exits_move(&house(&app), peer, headers, b).await
}

pub async fn exits_sell_now<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<RowBody>, JsonRejection>,
) -> Answer {
    exits::exits_sell_now(&house(&app), peer, headers, b).await
}

pub async fn exits_resume<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<RowBody>, JsonRejection>,
) -> Answer {
    exits::exits_resume(&house(&app), peer, headers, b).await
}

pub async fn exits_remove<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<RemoveBody>, JsonRejection>,
) -> Answer {
    exits::exits_remove(&house(&app), peer, headers, b).await
}

pub async fn exits_off_all<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<OffBody>, JsonRejection>,
) -> Answer {
    exits::exits_off_all(&house(&app), peer, headers, b).await
}

pub async fn live_exits<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
) -> Answer {
    exits::live_exits(&house(&app), headers).await
}

pub async fn set_live_exits<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    b: Result<Json<LiveExitsBody>, JsonRejection>,
) -> Answer {
    exits::set_live_exits(&house(&app), peer, headers, b).await
}
