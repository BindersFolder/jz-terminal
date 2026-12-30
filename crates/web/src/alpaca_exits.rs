//! What only Alpaca has of the stops and targets this server watches: its house for the shared
//! code in `crate::exits`, and its routes. One set of keys is one account, so no account is named.

use std::net::SocketAddr;
use std::ops::Deref;
use std::sync::Arc;

use alerts::Messenger;
use alpaca::Mode;
use axum::Json;
use axum::extract::rejection::JsonRejection;
use axum::extract::{ConnectInfo, State};
use axum::http::HeaderMap;
use engine::OrderPort;
use serde::Deserialize;
use store::alpaca::{AlpacaOrderRow, Book, NewAlpacaOrder};
use store::exits::{ExitPlan, Exits};

use crate::alpaca_ticket::{FLOW, neutral_position, neutral_remote, neutral_row};
use crate::broker::{Broker, Flow, FlowState, HoldStore, Position, RemoteOrder};
use crate::exits::{
    BookWord, ExitState, House, LiveExitsBody, MoveBody, NoKey, OffBody, Place, Purpose, Reader,
    RemoveBody, RowBody, SentRow, StartBody, exits_on_row,
};
use crate::{Answer, App, Inner, exits};

/// The stops on Alpaca's stocks.
pub struct Alpaca<P: OrderPort, M: Messenger + Clone>(App<P, M>);

impl<P: OrderPort, M: Messenger + Clone> Clone for Alpaca<P, M> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<P: OrderPort, M: Messenger + Clone> Deref for Alpaca<P, M> {
    type Target = Inner<P, M>;
    fn deref(&self) -> &Inner<P, M> {
        &self.0
    }
}

pub fn house<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &App<P, M>,
) -> Alpaca<P, M> {
    Alpaca(app.clone())
}

fn mode_of(book: Book) -> Mode {
    match book {
        Book::Paper => Mode::Paper,
        Book::Live => Mode::Live,
    }
}

fn sent_row(r: &AlpacaOrderRow) -> SentRow {
    SentRow {
        row: neutral_row(r),
        sending_at: r.sending_at.clone(),
        account_key: r.account_key.clone(),
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> House for Alpaca<P, M> {
    type P = P;
    type M = M;

    fn flow(&self) -> &'static Flow {
        &FLOW
    }

    fn turns(&self) -> Arc<FlowState> {
        self.alpaca.flow.clone()
    }

    fn broker(&self) -> Arc<dyn Broker> {
        self.0.clone()
    }

    fn holds(&self) -> Arc<dyn HoldStore> {
        self.0.clone()
    }

    fn exits(&self) -> &ExitState {
        &self.alpaca.exits
    }

    fn stops(&self) -> Exits<'_> {
        self.store().apaper_exits()
    }

    fn order_row(&self, book: Book, client_ref: &str) -> anyhow::Result<Option<SentRow>> {
        let row = self.store().apaper_by_client(book, client_ref)?;
        Ok(row.as_ref().map(sent_row))
    }

    fn order_rows(&self, book: Book, status: &str) -> anyhow::Result<Vec<SentRow>> {
        let rows = self.store().apaper_with(book, status)?;
        Ok(rows.iter().map(sent_row).collect())
    }

    fn never_sent(&self, book: Book, id: i64, words: &str, at: &str) -> anyhow::Result<bool> {
        self.store().apaper_never_sent(book, id, words, at)
    }

    fn account(&self, _book: Book, _key: &str) -> Option<String> {
        None
    }

    fn reader(&self, at: &Place, purpose: Purpose) -> Result<Box<dyn Reader>, String> {
        let mode = mode_of(at.book);
        let client = match purpose {
            Purpose::Look => self.alpaca_client_any(mode)?.spare(),
            Purpose::Sale => self.alpaca_client_any(mode)?.for_send(),
            Purpose::Start => self.alpaca_client(mode)?,
        };
        Ok(Box::new(Account {
            app: self.0.clone(),
            client,
        }))
    }

    fn live_proof(&self) -> Result<&'static str, String> {
        self.alpaca_client_any(Mode::Live)?;
        Ok(crate::proof::action::ALPACA_LIVE_EXITS_ON)
    }
}

/// The account one set of keys reaches.
struct Account<P: OrderPort, M: Messenger + Clone> {
    app: App<P, M>,
    client: alpaca::Client,
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Reader for Account<P, M> {
    fn key(&self) -> Result<String, NoKey> {
        let id = self.client.account_identity().map_err(NoKey::Unread)?;
        let id = id.ok_or(NoKey::NoAccount)?;
        let key = self.app.alpaca.bind_key(self.app.store(), &id);
        key.ok_or(NoKey::NoSalt)
    }

    fn open(&self) -> Result<Vec<RemoteOrder>, String> {
        let open = self.client.open_orders(500)?;
        Ok(open.iter().map(neutral_remote).collect())
    }

    fn shares(&self) -> Result<Vec<Position>, String> {
        let all = self.client.positions()?.into_iter();
        let stocks = all.filter(|p| !p.asset.is_crypto());
        Ok(stocks.map(neutral_position).collect())
    }

    fn order(&self, client_ref: &str) -> Result<Option<RemoteOrder>, String> {
        let o = self.client.order_by_client_id(client_ref)?;
        Ok(o.as_ref().map(neutral_remote))
    }
}

impl<P: OrderPort + 'static, M: Messenger + Clone + 'static> Inner<P, M> {
    /// The open paper stops by name, for the question before the paper keys are taken away.
    pub(crate) fn left_without_alpaca_paper_keys(&self) -> Option<String> {
        let rows = self.store().apaper_exits().exit_rows(Book::Paper, None);
        crate::exits::left_without_keys(rows, |_| None)
    }

    /// The open stops, for a page that only shows them.
    pub(crate) fn open_alpaca_stops(&self, live: bool) -> anyhow::Result<Vec<exits::OpenStop>> {
        let book = if live { Book::Live } else { Book::Paper };
        exits::open_stops(&house(&self.app()), book)
    }
}

/// `broker::HoldStore::exit_sale`.
pub(crate) fn exit_sale_in<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    app: &Inner<P, M>,
    book: Book,
    id: i64,
    version: i64,
    n: &crate::broker::NewOrder,
) -> anyhow::Result<Result<AlpacaOrderRow, String>> {
    let st = app.store();
    if st
        .apaper_exits()
        .exit_row(id)?
        .is_none_or(|r| r.book != book)
    {
        return Ok(Err("This stop is over.".into()));
    }
    let o = &n.order;
    let new = NewAlpacaOrder {
        preview_ref: &n.preview_ref,
        client_order_id: &o.client_ref,
        symbol: &o.symbol,
        side: o.side.word(),
        order_type: if o.limit { "limit" } else { "market" },
        qty: o.qty.as_deref(),
        notional: o.notional.as_deref(),
        limit_price: o.limit_price.as_deref(),
        created_at: &n.created_at,
        expires_at: &n.expires_at,
        session: o.session.word(),
    };
    let house = house(&app.app());
    let on = |s| exits_on_row(&house, s);
    st.apaper_exit_sale(id, version, &new, &n.created_at, on)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProtectBody {
    mode: BookWord,
    symbol: String,
    plan: ExitPlan,
}

pub async fn exits_preview<P: OrderPort + 'static, M: Messenger + Clone + 'static>(
    State(app): State<App<P, M>>,
    headers: HeaderMap,
    b: Result<Json<ProtectBody>, JsonRejection>,
) -> Answer {
    let asked = |b: ProtectBody| {
        let at = Place {
            book: b.mode.into(),
            account: None,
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
