use std::time::Duration;

use ibapi::contracts::{Contract, OptionRight, SecurityType};
#[cfg(test)]
use ibapi::orders::ExecutionSide;
use ibapi::orders::{ExecutionData, OptionExerciseType, Order, OrderData, TimeInForce};
use ibapi::prelude::*;
use station_core::Side;
use tokio::time::{Instant, timeout, timeout_at};

use crate::lines::{Held, OnCompleted, OnOpenOrders, OnPositions, Read};
use crate::{
    BrokerError, BrokerExecution, BrokerPosition, BrokerResult, OpenOrder, OrderDesk, Placed,
    Preview, Request, action, ask, berr, execution_of, first_status, order_of, orders_held,
    position_of, positions_held, read_err, sec_type_code,
};

#[derive(Debug, Clone, PartialEq)]
pub struct OptionOrderSpec {
    pub con_id: i32,
    pub side: Side,
    pub contracts: u32,
    pub limit: f64,
    pub order_ref: String,
}

impl OrderDesk {
    pub async fn preview_option_order(&self, spec: &OptionOrderSpec) -> BrokerResult<Preview> {
        ask(&self.tx, |r| Request::OptionPreview(spec.clone(), r)).await
    }
    pub async fn place_option_order(&self, spec: &OptionOrderSpec) -> BrokerResult<Placed> {
        ask(&self.tx, |r| Request::OptionPlace(spec.clone(), r)).await
    }
    pub async fn cancel_option_order(&self, order_id: i32) -> BrokerResult<String> {
        ask(&self.tx, |r| Request::Cancel(order_id, r)).await
    }
}

fn option_spec_refusal(spec: &OptionOrderSpec) -> Option<BrokerError> {
    let why = if spec.con_id <= 0 {
        format!("con id {} is not a contract", spec.con_id)
    } else if spec.contracts == 0 {
        "zero contracts".to_string()
    } else if !(spec.limit.is_finite() && spec.limit > 0.0) {
        format!("a limit of {} is not a price", spec.limit)
    } else if !spec.order_ref.starts_with("meopt-") {
        format!("{} is not an option reference", spec.order_ref)
    } else {
        return None;
    };
    Some(BrokerError::Broker(format!("option order refused: {why}")))
}

pub(crate) fn option_order(account: &str, spec: &OptionOrderSpec) -> Order {
    Order {
        action: action(spec.side),
        total_quantity: spec.contracts as f64,
        account: account.to_string(),
        order_ref: spec.order_ref.clone(),
        order_type: "LMT".into(),
        limit_price: Some(spec.limit),
        tif: TimeInForce::Day,
        outside_rth: false,
        transmit: true,
        ..Order::default()
    }
}

pub(crate) async fn preview_option(
    c: &Client,
    account: &str,
    spec: &OptionOrderSpec,
    t: Duration,
) -> BrokerResult<Preview> {
    if let Some(e) = option_spec_refusal(spec) {
        return Err(e);
    }
    let mut order = option_order(account, spec);
    order.what_if = true;
    let id = c.next_order_id();
    let mut sub = c
        .place_order(id, &by_con_id(spec.con_id), &order)
        .await
        .map_err(|e| berr("option what-if", e))?;
    let deadline = Instant::now() + t;
    let mut notices = vec![];
    loop {
        match timeout_at(deadline, sub.next()).await {
            Err(_) => return Err(BrokerError::Timeout("option what-if".into())),
            Ok(None) => return Err(BrokerError::Broker("option what-if: no answer".into())),
            Ok(Some(Ok(SubscriptionItem::Data(PlaceOrder::OpenOrder(d))))) => {
                let st = d.order_state;
                return Ok(Preview {
                    status: format!("{:?}", st.status),
                    commission: st.commission,
                    initial_margin_change: st.initial_margin_change,
                    warning: st.warning_text,
                    reject_reason: st.reject_reason,
                    notices,
                });
            }
            Ok(Some(Ok(SubscriptionItem::Notice(n)))) => notices.push(n.to_string()),
            Ok(Some(Ok(SubscriptionItem::Data(_)))) => {}
            Ok(Some(Err(e))) => return Err(berr("option what-if", e)),
        }
    }
}

pub(crate) async fn place_option(
    c: &Client,
    account: &str,
    spec: &OptionOrderSpec,
    t: Duration,
) -> BrokerResult<Placed> {
    if let Some(e) = option_spec_refusal(spec) {
        return Err(e);
    }
    let order = option_order(account, spec);
    let id = c.next_order_id();
    let mut sub = c
        .place_order(id, &by_con_id(spec.con_id), &order)
        .await
        .map_err(|e| berr("option place", e))?;
    let (status, detail) = first_status(&mut sub, id, Instant::now() + t).await?;
    Ok(Placed {
        order_id: id,
        stop_order_id: None,
        status,
        detail,
    })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BrokerContract {
    pub con_id: i32,
    pub sec_type: String,
    pub symbol: String,
    pub currency: String,
    pub expiry: String,
    pub strike: f64,
    pub right: String,
    pub multiplier: String,
    pub local_symbol: String,
    pub trading_class: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PositionWithContract {
    pub position: BrokerPosition,
    pub contract: BrokerContract,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExecutionWithContract {
    pub execution: BrokerExecution,
    pub contract: BrokerContract,
    pub exercise: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OrderWithContract {
    pub order: OpenOrder,
    pub contract: BrokerContract,
}

#[derive(Debug, Clone, PartialEq)]
pub struct OptionInfo {
    pub contract: BrokerContract,
    pub min_tick: f64,
}

pub fn contract_of(c: &Contract) -> BrokerContract {
    let expiry = if c.last_trade_date_or_contract_month.is_empty() {
        c.last_trade_date
            .map(|d| format!("{:04}{:02}{:02}", d.year(), u8::from(d.month()), d.day()))
            .unwrap_or_default()
    } else {
        c.last_trade_date_or_contract_month.clone()
    };
    BrokerContract {
        con_id: c.contract_id,
        sec_type: sec_type_code(&c.security_type),
        symbol: c.symbol.to_string(),
        currency: c.currency.to_string(),
        expiry,
        strike: c.strike,
        right: c.right.map(|r| r.as_str().to_string()).unwrap_or_default(),
        multiplier: c.multiplier.clone(),
        local_symbol: c.local_symbol.clone(),
        trading_class: c.trading_class.clone(),
    }
}

pub fn exercise_code(t: OptionExerciseType) -> String {
    use OptionExerciseType as E;
    match t {
        E::None => String::new(),
        E::Exercise => "Exercise".into(),
        E::Lapse => "Lapse".into(),
        E::DoNothing => "DoNothing".into(),
        E::Assigned => "Assigned".into(),
        E::AutoexerciseClearing => "AutoexerciseClearing".into(),
        E::Expired => "Expired".into(),
        E::AutoexerciseTrading => "AutoexerciseTrading".into(),
        E::Netting => "Netting".into(),
        E::Unknown(n) => format!("Unknown({n})"),
    }
}

pub(crate) fn position_row(p: &ibapi::accounts::Position) -> PositionWithContract {
    PositionWithContract {
        position: position_of(p),
        contract: contract_of(&p.contract),
    }
}

pub(crate) fn execution_row(d: &ExecutionData) -> ExecutionWithContract {
    ExecutionWithContract {
        execution: execution_of(d),
        contract: contract_of(&d.contract),
        exercise: exercise_code(d.execution.option_exercise_type),
    }
}

pub(crate) fn order_row(d: &OrderData) -> OrderWithContract {
    OrderWithContract {
        order: order_of(d),
        contract: contract_of(&d.contract),
    }
}

pub fn option_contract(
    underlying: &str,
    expiry: &str,
    strike: f64,
    right: &str,
) -> Result<Contract, String> {
    let ok_symbol = !underlying.is_empty()
        && underlying.len() <= 12
        && underlying
            .chars()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '.');
    if !ok_symbol {
        return Err(format!("'{underlying}' is not an underlying's symbol"));
    }
    if expiry.len() != 8 || !expiry.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("expiry '{expiry}' is not YYYYMMDD"));
    }
    if !strike.is_finite() || strike <= 0.0 {
        return Err(format!("strike {strike} is not a price"));
    }
    let right = match right {
        "C" => OptionRight::Call,
        "P" => OptionRight::Put,
        other => return Err(format!("right '{other}' is not C or P")),
    };
    Ok(Contract::option(underlying, expiry, strike, right))
}

pub(crate) fn by_con_id(con_id: i32) -> Contract {
    Contract {
        contract_id: con_id,
        security_type: SecurityType::Option,
        exchange: "SMART".into(),
        currency: "USD".into(),
        ..Default::default()
    }
}

pub(crate) async fn positions_full(
    h: Held<OnPositions>,
    c: &Client,
    account: &str,
) -> Read<Vec<PositionWithContract>> {
    positions_held(&h, c, account, position_row).await
}

pub(crate) async fn executions_full(
    c: &Client,
    t: Duration,
) -> BrokerResult<Vec<ExecutionWithContract>> {
    let mut sub = c
        .executions(ibapi::orders::ExecutionFilter::default())
        .await
        .map_err(|e| berr("executions", e))?;
    let items = sub
        .collect_to_end_within(t)
        .await
        .map_err(|e| read_err("executions", e))?;
    let mut out: Vec<ExecutionWithContract> = vec![];
    let mut commissions: Vec<(String, f64)> = vec![];
    for item in items {
        match item {
            ibapi::orders::Executions::ExecutionData(d) => out.push(execution_row(&d)),
            ibapi::orders::Executions::CommissionReport(r) => {
                commissions.push((r.execution_id, r.commission));
            }
        }
    }
    for e in &mut out {
        e.execution.commission = commissions
            .iter()
            .find(|(id, _)| *id == e.execution.exec_id)
            .map(|(_, c)| *c);
    }
    Ok(out)
}

pub(crate) async fn open_orders_full(
    h: Held<OnOpenOrders>,
    c: &Client,
) -> Read<Vec<OrderWithContract>> {
    orders_held(&h, "open orders", c.all_open_orders())
        .await
        .map(open_order_rows)
}

fn open_order_rows(items: Vec<Orders>) -> Vec<OrderWithContract> {
    let mut out: Vec<OrderWithContract> = vec![];
    for item in items {
        match item {
            Orders::OrderData(d) => {
                out.retain(|o| o.order.order_id != d.order_id);
                out.push(order_row(&d));
            }
            Orders::OrderStatus(s) => {
                if let Some(o) = out.iter_mut().find(|o| o.order.order_id == s.order_id) {
                    o.order.status = format!("{:?}", s.status);
                }
            }
        }
    }
    out
}

pub(crate) async fn completed_orders_full(
    h: Held<OnCompleted>,
    c: &Client,
) -> Read<Vec<OrderWithContract>> {
    orders_held(&h, "completed orders", c.completed_orders(true))
        .await
        .map(|items| {
            items
                .into_iter()
                .filter_map(|i| match i {
                    Orders::OrderData(d) => Some(order_row(&d)),
                    Orders::OrderStatus(_) => None,
                })
                .collect()
        })
}

pub(crate) async fn option_details(
    c: &Client,
    ask: &Contract,
    t: Duration,
) -> BrokerResult<Vec<OptionInfo>> {
    let found = timeout(t, c.contract_details(ask))
        .await
        .map_err(|_| BrokerError::Timeout("option details".into()))?
        .map_err(|e| berr("option details", e))?;
    Ok(found
        .into_iter()
        .map(|d| OptionInfo {
            contract: contract_of(&d.contract),
            min_tick: d.min_tick,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ibapi::orders::{Action, Execution, Order, OrderState};

    fn option(right: OptionRight) -> Contract {
        Contract {
            contract_id: 756733123,
            symbol: "SPY".into(),
            security_type: SecurityType::Option,
            last_trade_date_or_contract_month: "20261218".into(),
            strike: 600.0,
            right: Some(right),
            multiplier: "100".into(),
            currency: "USD".into(),
            local_symbol: "SPY   261218C00600000".into(),
            trading_class: "SPY".into(),
            ..Default::default()
        }
    }

    fn stock() -> Contract {
        Contract {
            contract_id: 756733,
            symbol: "SPY".into(),
            security_type: SecurityType::Stock,
            currency: "USD".into(),
            local_symbol: "SPY".into(),
            trading_class: "SPY".into(),
            ..Default::default()
        }
    }

    #[test]
    fn an_option_position_keeps_its_contract() {
        let p = ibapi::accounts::Position {
            account: "DU1".into(),
            contract: option(OptionRight::Call),
            position: 2.0,
            average_cost: 310.0,
        };
        let row = position_row(&p);
        assert_eq!(
            row.position,
            BrokerPosition {
                symbol: "SPY".into(),
                shares: 2.0,
                average_cost: 310.0,
                sec_type: "OPT".into(),
                currency: "USD".into(),
            }
        );
        assert!(!row.position.is_us_stock());
        assert_eq!(
            row.contract,
            BrokerContract {
                con_id: 756733123,
                sec_type: "OPT".into(),
                symbol: "SPY".into(),
                currency: "USD".into(),
                expiry: "20261218".into(),
                strike: 600.0,
                right: "C".into(),
                multiplier: "100".into(),
                local_symbol: "SPY   261218C00600000".into(),
                trading_class: "SPY".into(),
            }
        );
        let put = position_row(&ibapi::accounts::Position {
            contract: option(OptionRight::Put),
            ..p
        });
        assert_eq!(put.contract.right, "P");
    }

    #[test]
    fn a_stock_position_reads_as_before() {
        let p = ibapi::accounts::Position {
            account: "DU1".into(),
            contract: stock(),
            position: 7.0,
            average_cost: 512.25,
        };
        let row = position_row(&p);
        assert_eq!(
            row.position,
            BrokerPosition {
                symbol: "SPY".into(),
                shares: 7.0,
                average_cost: 512.25,
                sec_type: "STK".into(),
                currency: "USD".into(),
            }
        );
        assert!(row.position.is_us_stock());
        assert_eq!(row.contract.con_id, 756733);
        assert_eq!(
            (row.contract.right.as_str(), row.contract.expiry.as_str()),
            ("", "")
        );
        assert_eq!(row.contract.strike, 0.0);
    }

    #[test]
    fn the_expiry_falls_back_to_the_last_trade_date() {
        let mut c = option(OptionRight::Call);
        c.last_trade_date_or_contract_month = String::new();
        c.last_trade_date =
            Some(time::Date::from_calendar_date(2026, time::Month::December, 18).unwrap());
        assert_eq!(contract_of(&c).expiry, "20261218");
    }

    fn execution(contract: Contract, kind: OptionExerciseType) -> ExecutionData {
        ExecutionData {
            request_id: 0,
            contract,
            execution: Execution {
                order_id: 41,
                execution_id: "0001f4e8.01".into(),
                time: "20261202 10:31:00 US/Eastern".into(),
                side: ExecutionSide::Bought,
                shares: 2.0,
                price: 3.10,
                order_reference: "meopt-20261202-756733123-BUY".into(),
                option_exercise_type: kind,
                ..Default::default()
            },
        }
    }

    #[test]
    fn an_option_execution_keeps_its_contract_and_exercise_type() {
        let row = execution_row(&execution(
            option(OptionRight::Call),
            OptionExerciseType::None,
        ));
        assert_eq!(
            row.execution,
            BrokerExecution {
                exec_id: "0001f4e8.01".into(),
                order_id: 41,
                order_ref: "meopt-20261202-756733123-BUY".into(),
                symbol: "SPY".into(),
                side: Side::Buy,
                shares: 2.0,
                price: 3.10,
                commission: None,
                time: "20261202 10:31:00 US/Eastern".into(),
            }
        );
        assert_eq!(row.contract.sec_type, "OPT");
        assert_eq!(row.contract.con_id, 756733123);
        assert_eq!(row.contract.strike, 600.0);
        assert_eq!(row.contract.right, "C");
        assert_eq!(row.contract.multiplier, "100");
        assert_eq!(row.exercise, "");
        for (kind, word) in [
            (OptionExerciseType::Exercise, "Exercise"),
            (OptionExerciseType::Lapse, "Lapse"),
            (OptionExerciseType::DoNothing, "DoNothing"),
            (OptionExerciseType::Assigned, "Assigned"),
            (
                OptionExerciseType::AutoexerciseClearing,
                "AutoexerciseClearing",
            ),
            (OptionExerciseType::Expired, "Expired"),
            (
                OptionExerciseType::AutoexerciseTrading,
                "AutoexerciseTrading",
            ),
            (OptionExerciseType::Netting, "Netting"),
            (OptionExerciseType::Unknown(7), "Unknown(7)"),
        ] {
            let row = execution_row(&execution(option(OptionRight::Put), kind));
            assert_eq!(row.exercise, word);
            assert_eq!(row.contract.right, "P");
        }
        assert_eq!(
            exercise_code(OptionExerciseType::from(100)),
            "Assigned".to_string()
        );
        assert_eq!(exercise_code(OptionExerciseType::from(-1)), "");
    }

    #[test]
    fn a_stock_execution_reads_as_before() {
        let mut d = execution(stock(), OptionExerciseType::None);
        d.execution.side = ExecutionSide::Sold;
        let row = execution_row(&d);
        assert_eq!(row.contract.sec_type, "STK");
        assert_eq!(row.execution.side, Side::Sell);
        assert_eq!(row.execution.symbol, "SPY");
        assert_eq!(row.exercise, "");
    }

    #[test]
    fn an_option_open_order_keeps_its_kind_and_con_id() {
        let d = OrderData {
            order_id: 41,
            contract: option(OptionRight::Call),
            order: Order {
                order_ref: "meopt-20261202-756733123-BUY".into(),
                action: Action::Buy,
                total_quantity: 2.0,
                order_type: "LMT".into(),
                limit_price: Some(3.10),
                ..Default::default()
            },
            order_state: OrderState::default(),
        };
        let row = order_row(&d);
        assert_eq!(row.order.symbol, "SPY");
        assert_eq!(row.order.side, "BUY");
        assert_eq!(row.order.shares, 2.0);
        assert_eq!(row.order.order_type, "LMT");
        assert_eq!(row.order.order_ref, "meopt-20261202-756733123-BUY");
        assert_eq!(row.contract.sec_type, "OPT");
        assert_eq!(row.contract.con_id, 756733123);
        assert_eq!(row.contract.right, "C");
        assert_eq!(row.contract.multiplier, "100");
        let s = order_row(&OrderData {
            contract: stock(),
            ..d
        });
        assert_eq!(s.contract.sec_type, "STK");
    }

    #[test]
    fn an_option_is_asked_for_on_smart_in_dollars() {
        let c = option_contract("SPY", "20261218", 600.0, "C").unwrap();
        assert_eq!(c.security_type, SecurityType::Option);
        assert_eq!(c.exchange.to_string(), "SMART");
        assert_eq!(c.currency.to_string(), "USD");
        assert_eq!(c.right, Some(OptionRight::Call));
        assert_eq!(c.strike, 600.0);
        assert_eq!(c.last_trade_date_or_contract_month, "20261218");
        assert_eq!(
            option_contract("SPY", "20261218", 600.0, "P")
                .unwrap()
                .right,
            Some(OptionRight::Put)
        );
        for (u, e, k, r) in [
            ("", "20261218", 600.0, "C"),
            ("spy", "20261218", 600.0, "C"),
            ("SPY", "2026-12-18", 600.0, "C"),
            ("SPY", "202612", 600.0, "C"),
            ("SPY", "20261218", 0.0, "C"),
            ("SPY", "20261218", f64::NAN, "C"),
            ("SPY", "20261218", 600.0, "CALL"),
            ("SPY", "20261218", 600.0, ""),
        ] {
            assert!(option_contract(u, e, k, r).is_err(), "{u} {e} {k} {r}");
        }
    }

    #[tokio::test]
    async fn option_reads_check_the_ask_first() {
        let cfg = crate::LinkConfig {
            address: "127.0.0.1:1".into(),
            client_id: 98,
            mode: station_core::Mode::Paper,
            env_paper_account: None,
            live_pin: None,
            request_timeout: Duration::from_secs(2),
        };
        let (b, _desk) = crate::spawn_link(cfg);
        let bad = b.option_details("SPY", "2026-12-18", 600.0, "C").await;
        assert!(
            matches!(&bad, Err(BrokerError::Broker(m)) if m.contains("YYYYMMDD")),
            "{bad:?}"
        );
        let bad = b.option_quote(0).await;
        assert!(matches!(bad, Err(BrokerError::Broker(_))), "{bad:?}");
        let good = b.option_details("SPY", "20261218", 600.0, "C").await;
        assert!(
            matches!(good, Err(BrokerError::NotConnected(_))),
            "{good:?}"
        );
        let good = b.option_quote(756733123).await;
        assert!(
            matches!(good, Err(BrokerError::NotConnected(_))),
            "{good:?}"
        );
        for r in [
            b.positions_with_contracts().await.err(),
            b.open_orders_with_contracts().await.err(),
            b.completed_orders_with_contracts().await.err(),
            b.executions_with_contracts().await.err(),
        ]
        .map(|e| e.map(|e| e.to_string()))
        {
            assert!(r.is_some_and(|m| m.starts_with("not connected")));
        }
    }

    #[test]
    fn a_quote_by_con_id_asks_for_that_contract() {
        let c = by_con_id(756733123);
        assert_eq!(c.contract_id, 756733123);
        assert_eq!(c.security_type, SecurityType::Option);
        assert_eq!(c.exchange.to_string(), "SMART");
        assert_eq!(c.currency.to_string(), "USD");
    }

    fn opt_spec() -> OptionOrderSpec {
        OptionOrderSpec {
            con_id: 756733123,
            side: Side::Buy,
            contracts: 2,
            limit: 3.10,
            order_ref: "meopt-20261202-756733123-BUY-1".into(),
        }
    }

    #[test]
    fn an_option_order_is_a_day_limit_in_the_regular_session_on_whole_contracts() {
        let o = option_order("DU1", &opt_spec());
        assert_eq!(o.order_type, "LMT");
        assert_eq!(o.tif, TimeInForce::Day);
        assert_eq!(o.limit_price, Some(3.10));
        assert_eq!(o.total_quantity, 2.0);
        assert!(!o.outside_rth);
        assert!(o.transmit);
        assert!(!o.what_if);
        assert_eq!(o.action, Action::Buy);
        assert_eq!(o.order_ref, "meopt-20261202-756733123-BUY-1");
        assert_eq!(o.account, "DU1");
        assert_eq!(o.parent_id, 0);
        assert!(o.aux_price.is_none());
        let sell = option_order(
            "DU1",
            &OptionOrderSpec {
                side: Side::Sell,
                ..opt_spec()
            },
        );
        assert_eq!(sell.action, Action::Sell);
    }

    #[test]
    fn an_option_order_that_is_not_one_is_refused_before_the_link_is_asked() {
        assert!(option_spec_refusal(&opt_spec()).is_none());
        for bad in [
            OptionOrderSpec {
                con_id: 0,
                ..opt_spec()
            },
            OptionOrderSpec {
                contracts: 0,
                ..opt_spec()
            },
            OptionOrderSpec {
                limit: 0.0,
                ..opt_spec()
            },
            OptionOrderSpec {
                limit: f64::NAN,
                ..opt_spec()
            },
            OptionOrderSpec {
                order_ref: "me-20261202-SPY-BUY".into(),
                ..opt_spec()
            },
        ] {
            assert!(option_spec_refusal(&bad).is_some(), "{bad:?}");
        }
    }

    #[test]
    fn the_option_order_calls_take_no_read_line() {
        let (a, _) = tokio::sync::oneshot::channel();
        let (b, _) = tokio::sync::oneshot::channel();
        let (c, _) = tokio::sync::oneshot::channel();
        assert_eq!(Request::OptionPreview(opt_spec(), a).line(), None);
        assert_eq!(Request::OptionPlace(opt_spec(), b).line(), None);
        assert_eq!(Request::Cancel(1, c).line(), None);
    }

    #[tokio::test]
    async fn the_option_order_calls_ask_nothing_of_a_link_that_is_not_there() {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        drop(rx);
        let desk = OrderDesk { tx };
        assert!(matches!(
            desk.preview_option_order(&opt_spec()).await,
            Err(BrokerError::LinkClosed)
        ));
        assert!(matches!(
            desk.place_option_order(&opt_spec()).await,
            Err(BrokerError::LinkClosed)
        ));
        assert!(matches!(
            desk.cancel_option_order(5).await,
            Err(BrokerError::LinkClosed)
        ));
    }
}
