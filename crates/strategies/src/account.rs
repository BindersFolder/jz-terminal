use std::collections::BTreeMap;

use anyhow::Result;
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use station_core::{Bar, CostModel, Funding};

use crate::filter::{FilterSpec, MarketFilter};
use crate::indicators::wild_days;
use crate::rules::RuleSpec;
use crate::trend::{Line, TrendSwitch};
use crate::{MarketView, Strategy};

pub const DRIFT_POINTS: f64 = 0.05;
pub const BARS_PER_YEAR: f64 = 252.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountSpec {
    pub engine: String,
    pub safe: String,
    pub line_days: usize,
    pub sleeves: Vec<(String, RuleSpec)>,
    pub funding: Funding,
    pub slot: f64,
    pub margin_rate: f64,
    pub size_rule: bool,
    pub trade_as: BTreeMap<String, String>,
    pub starting_money: f64,
    pub costs: CostModel,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub filter: Option<FilterSpec>,
}

impl AccountSpec {
    pub fn held(&self, signal: &str) -> String {
        self.trade_as
            .get(signal)
            .cloned()
            .unwrap_or_else(|| signal.to_string())
    }

    pub fn tickers(&self) -> (Vec<String>, Vec<String>) {
        let mut sig = vec![self.engine.clone(), self.safe.clone()];
        sig.extend(self.sleeves.iter().map(|(_, s)| s.ticker.clone()));
        sig.sort();
        sig.dedup();
        let mut held: Vec<String> = sig.iter().map(|t| self.held(t)).collect();
        held.retain(|h| !sig.contains(h));
        held.sort();
        held.dedup();
        (sig, held)
    }

    pub fn version_id(&self) -> Result<String> {
        Ok(station_core::version_id(&serde_json::to_value(self)?))
    }

    pub fn core_rule(&self) -> TrendSwitch {
        TrendSwitch::new(&self.engine, &self.safe, Line::Sma(self.line_days))
    }
}

pub fn fit(want: f64, price: f64, room: f64, costs: &CostModel) -> f64 {
    let mut s = want.floor().max(0.0);
    while s > 0.0 && s * price + costs.cost(s, price) > room + 1e-9 {
        s -= 1.0;
    }
    s
}

pub fn slot_dollars(spec: &AccountSpec, equity: f64, wild: bool) -> (f64, bool) {
    let half = spec.size_rule && wild;
    (spec.slot * equity * if half { 0.5 } else { 1.0 }, half)
}

pub fn whole_shares(dollars: f64, price: f64) -> f64 {
    (dollars / price).floor()
}

pub fn core_target_dollars(
    spec: &AccountSpec,
    has_target: bool,
    equity: f64,
    open_slots: f64,
) -> f64 {
    match (has_target, spec.funding) {
        (false, _) => 0.0,
        (true, Funding::OnTop) => equity,
        (true, Funding::Inside) => (equity - open_slots).max(0.0),
    }
}

pub fn core_drifted(equity: f64, core_value: f64, target_dollars: f64) -> bool {
    equity > 0.0 && ((core_value - target_dollars) / equity).abs() > DRIFT_POINTS
}

pub fn core_floor(funding: Funding, sleeve_value: f64) -> f64 {
    match funding {
        Funding::Inside => 0.0,
        Funding::OnTop => -sleeve_value,
    }
}

pub fn stop_price(entry: f64, frac: f64) -> f64 {
    entry * (1.0 - frac)
}

pub fn stop_fill(bar: &Bar, stop: f64) -> Option<f64> {
    (bar.low <= stop).then(|| bar.open.min(stop))
}

pub struct Sleeve {
    pub name: String,
    pub signal: String,
    pub held: String,
    pub rule: Box<dyn Strategy>,
    prev_raw: bool,
    prev_active: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Signals {
    pub core: Option<String>,
    pub want: Vec<bool>,
    pub wild: Vec<bool>,
    pub equity: f64,
    pub core_value: f64,
}

pub struct AccountRules {
    spec: AccountSpec,
    core_rule: Box<dyn Strategy>,
    filter: Option<MarketFilter>,
    pub sleeves: Vec<Sleeve>,
    wild: Vec<Vec<Option<bool>>>,
}

impl AccountRules {
    pub fn new(
        spec: &AccountSpec,
        core_rule: Box<dyn Strategy>,
        rules: Vec<(String, String, Box<dyn Strategy>)>,
        bars: &BTreeMap<String, Vec<Bar>>,
    ) -> Self {
        let sleeves: Vec<Sleeve> = rules
            .into_iter()
            .map(|(name, signal, rule)| Sleeve {
                held: spec.held(&signal),
                name,
                signal,
                rule,
                prev_raw: false,
                prev_active: false,
            })
            .collect();
        let wild = sleeves
            .iter()
            .map(|sl| {
                let c: Vec<f64> = bars[&sl.signal].iter().map(|b| b.close).collect();
                wild_days(&c, BARS_PER_YEAR)
            })
            .collect();
        Self {
            spec: spec.clone(),
            core_rule,
            filter: spec.filter.map(MarketFilter::new),
            sleeves,
            wild,
        }
    }

    pub fn from_spec(
        spec: &AccountSpec,
        core_rule: Box<dyn Strategy>,
        bars: &BTreeMap<String, Vec<Bar>>,
    ) -> Result<Self> {
        let rules = spec
            .sleeves
            .iter()
            .map(|(n, r)| Ok((n.clone(), r.ticker.clone(), r.build()?)))
            .collect::<Result<Vec<_>>>()?;
        Ok(Self::new(spec, core_rule, rules, bars))
    }

    pub fn signals(
        &mut self,
        view: &MarketView,
        active: &dyn Fn(usize) -> bool,
        blocked: &mut [bool],
        equity: f64,
        core_value: f64,
    ) -> Signals {
        let c = view.index();
        let mut core = self.core_rule.targets(view).keys().next().cloned();
        if let Some(f) = self.filter.as_mut()
            && !f.targets(view).is_empty()
        {
            core = Some(self.spec.safe.clone());
        }
        let want = self
            .sleeves
            .iter_mut()
            .enumerate()
            .map(|(k, sl)| {
                let raw = !sl.rule.targets(view).is_empty();
                let on = active(k);
                if on && !sl.prev_active && raw && sl.prev_raw {
                    blocked[k] = true;
                }
                sl.prev_raw = raw;
                sl.prev_active = on;
                raw && on
            })
            .collect();
        let wild = self.wild.iter().map(|w| w[c] == Some(true)).collect();
        Signals {
            core,
            want,
            wild,
            equity,
            core_value,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lot {
    pub shares: f64,
    pub entry_price: f64,
    pub entry_cost: f64,
    pub entry_date: NaiveDate,
    pub stop_price: Option<f64>,
    pub slot_dollars: f64,
    pub half: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Holdings {
    pub cash: f64,
    pub core: Option<(String, f64)>,
    pub lots: Vec<Option<Lot>>,
    pub blocked: Vec<bool>,
}

impl Holdings {
    pub fn new(cash: f64, sleeves: usize) -> Self {
        Self {
            cash,
            core: None,
            lots: vec![None; sleeves],
            blocked: vec![false; sleeves],
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn trade(
        &mut self,
        costs: &CostModel,
        out: &mut Vec<Trade>,
        book: &str,
        sleeve: Option<usize>,
        ticker: &str,
        shares: f64,
        price: f64,
        reason: &'static str,
    ) -> f64 {
        let commission = costs.commission(shares.abs(), price);
        let slippage = costs.slippage(shares.abs(), price);
        self.cash -= shares * price + commission + slippage;
        out.push(Trade {
            book: book.into(),
            sleeve,
            ticker: ticker.into(),
            shares,
            price,
            commission,
            slippage,
            reason,
        });
        commission + slippage
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Trade {
    pub book: String,
    pub sleeve: Option<usize>,
    pub ticker: String,
    pub shares: f64,
    pub price: f64,
    pub commission: f64,
    pub slippage: f64,
    pub reason: &'static str,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Closed {
    pub sleeve: usize,
    pub lot: Lot,
    pub price: f64,
    pub cost: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Skipped {
    pub sleeve: usize,
    pub slot_dollars: f64,
    pub price: f64,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct OpenStep {
    pub trades: Vec<Trade>,
    pub closed: Vec<Closed>,
    pub skipped: Vec<Skipped>,
    pub core_switched: bool,
}

pub fn open_step(
    spec: &AccountSpec,
    sleeves: &[Sleeve],
    p: &Signals,
    h: &mut Holdings,
    date: NaiveDate,
    price: &dyn Fn(&str) -> f64,
) -> OpenStep {
    let costs = spec.costs;
    let mut out = OpenStep::default();

    let mut events = false;
    for (k, sl) in sleeves.iter().enumerate() {
        if !p.want[k] {
            h.blocked[k] = false;
        }
        if let Some(lot) = h.lots[k].as_ref()
            && !p.want[k]
        {
            let px = price(&sl.held);
            let lot_shares = lot.shares;
            let cost = h.trade(
                &costs,
                &mut out.trades,
                &sl.name,
                Some(k),
                &sl.held,
                -lot_shares,
                px,
                "sleeve exit",
            );
            let lot = h.lots[k].take().expect("lot");
            out.closed.push(Closed {
                sleeve: k,
                lot,
                price: px,
                cost,
            });
            events = true;
        }
    }

    let mut entries: Vec<(usize, f64, f64, bool)> = vec![];
    for (k, sl) in sleeves.iter().enumerate() {
        if !p.want[k] || h.lots[k].is_some() || h.blocked[k] {
            continue;
        }
        let (slot, half) = slot_dollars(spec, p.equity, p.wild[k]);
        let px = price(&sl.held);
        let shares = whole_shares(slot, px);
        if shares < 1.0 {
            out.skipped.push(Skipped {
                sleeve: k,
                slot_dollars: slot,
                price: px,
            });
            h.blocked[k] = true;
            continue;
        }
        entries.push((k, shares, slot, half));
    }
    if !entries.is_empty() {
        events = true;
    }

    let target_ticker = p.core.as_ref().map(|c| spec.held(c));
    let open_slots: f64 = h
        .lots
        .iter()
        .filter_map(|l| l.as_ref().map(|l| l.slot_dollars))
        .sum::<f64>()
        + entries.iter().map(|x| x.2).sum::<f64>();
    let target_dollars = core_target_dollars(spec, target_ticker.is_some(), p.equity, open_slots);
    let switch = h.core.as_ref().map(|c| &c.0) != target_ticker.as_ref();
    let drift = core_drifted(p.equity, p.core_value, target_dollars);
    let inside_event = events && spec.funding == Funding::Inside;
    let act = switch || drift || inside_event;

    if act {
        if switch {
            if let Some((tk, sh)) = h.core.take() {
                let px = price(&tk);
                h.trade(
                    &costs,
                    &mut out.trades,
                    "core",
                    None,
                    &tk,
                    -sh,
                    px,
                    "core switch",
                );
                out.core_switched = true;
            }
        } else if let (Some((tk, sh)), Some(_)) = (h.core.clone(), &target_ticker) {
            let px = price(&tk);
            let want = whole_shares(target_dollars, px);
            if want < sh {
                let sell = sh - want;
                h.core = Some((tk.clone(), want));
                h.trade(
                    &costs,
                    &mut out.trades,
                    "core",
                    None,
                    &tk,
                    -sell,
                    px,
                    "core set back to target",
                );
            }
        }
    }

    for (k, shares, slot, half) in entries {
        let sl = &sleeves[k];
        let px = price(&sl.held);
        let room = match spec.funding {
            Funding::Inside => h.cash,
            Funding::OnTop => f64::INFINITY,
        };
        let sh = fit(shares, px, room, &costs);
        if sh < 1.0 {
            out.skipped.push(Skipped {
                sleeve: k,
                slot_dollars: slot,
                price: px,
            });
            h.blocked[k] = true;
            continue;
        }
        let cost = h.trade(
            &costs,
            &mut out.trades,
            &sl.name,
            Some(k),
            &sl.held,
            sh,
            px,
            "sleeve entry",
        );
        let stop = sl.rule.stop(&sl.signal);
        h.lots[k] = Some(Lot {
            shares: sh,
            entry_price: px,
            entry_cost: cost,
            entry_date: date,
            stop_price: stop.map(|f| stop_price(px, f)),
            slot_dollars: slot,
            half,
        });
    }

    if act && let Some(tk) = &target_ticker {
        let px = price(tk);
        let have = h.core.as_ref().map(|c| c.1).unwrap_or(0.0);
        let want = whole_shares(target_dollars, px);
        if want > have {
            let sleeve_value: f64 = sleeves
                .iter()
                .zip(&h.lots)
                .filter_map(|(sl, l)| l.as_ref().map(|l| l.shares * price(&sl.held)))
                .sum();
            let floor = core_floor(spec.funding, sleeve_value);
            let buy = fit(want - have, px, h.cash - floor, &costs);
            if buy > 0.0 {
                h.trade(
                    &costs,
                    &mut out.trades,
                    "core",
                    None,
                    tk,
                    buy,
                    px,
                    if switch {
                        "core switch"
                    } else {
                        "core set back to target"
                    },
                );
                h.core = Some((tk.clone(), have + buy));
            } else if have == 0.0 {
                h.core = None;
            }
        }
    }
    out
}
