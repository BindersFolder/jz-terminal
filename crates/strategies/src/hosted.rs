use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde_json::json;
use station_core::Bar;

use crate::account::{AccountRules, AccountSpec, Holdings, OpenStep, Signals, open_step};
use crate::ai_layer::{Call, CoreWithCalls};
use crate::{MarketView, Strategy};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Schedule {
    DailyCloseToOpen,
}

#[derive(Debug, Clone)]
pub struct Plan {
    pub signals: Signals,
    pub step: OpenStep,
    pub after: Holdings,
}

pub trait HostedStrategy: Send + Sync {
    fn name(&self) -> &str;

    fn version(&self) -> &str;

    fn schedule(&self) -> Schedule;

    fn tickers(&self) -> Vec<String>;

    fn held(&self) -> Vec<(String, Option<usize>)>;

    fn sleeves(&self) -> usize;

    fn sleeve_names(&self) -> Vec<String>;

    fn signals(
        &self,
        dates: &[NaiveDate],
        bars: &BTreeMap<String, Vec<Bar>>,
        start: usize,
        holdings: &mut Holdings,
    ) -> Result<Signals>;

    fn plan(
        &self,
        signals: &Signals,
        holdings: &Holdings,
        session_day: NaiveDate,
        price: &dyn Fn(&str) -> f64,
    ) -> Result<Plan>;

    fn sleeve_stop(&self, sleeve: usize) -> Option<f64>;
}

pub struct Bot1 {
    name: String,
    version: String,
    pub spec: AccountSpec,
    ai: Option<(String, Vec<Call>)>,
}

impl Bot1 {
    pub fn plain(spec: AccountSpec) -> Result<Self> {
        let version = spec.version_id()?;
        Ok(Self {
            name: "bot1".into(),
            version,
            spec,
            ai: None,
        })
    }

    pub fn bot1_ai(spec: AccountSpec, cash: &str, calls: Vec<Call>) -> Result<Self> {
        let version = station_core::version_id(&json!({
            "account": serde_json::to_value(&spec)?,
            "ai_layer": true,
            "cash": cash,
        }));
        Ok(Self {
            name: "bot1_ai".into(),
            version,
            spec,
            ai: Some((cash.to_string(), calls)),
        })
    }

    fn core_rule(&self) -> Box<dyn Strategy> {
        match &self.ai {
            None => Box::new(self.spec.core_rule()),
            Some((cash, calls)) => Box::new(CoreWithCalls::new(
                self.spec.core_rule(),
                cash,
                calls.clone(),
            )),
        }
    }

    fn rules(&self, bars: &BTreeMap<String, Vec<Bar>>) -> Result<AccountRules> {
        AccountRules::from_spec(&self.spec, self.core_rule(), bars)
    }
}

impl HostedStrategy for Bot1 {
    fn name(&self) -> &str {
        &self.name
    }

    fn version(&self) -> &str {
        &self.version
    }

    fn schedule(&self) -> Schedule {
        Schedule::DailyCloseToOpen
    }

    fn tickers(&self) -> Vec<String> {
        let (mut sig, held) = self.spec.tickers();
        sig.extend(held);
        if let Some((cash, _)) = &self.ai
            && !sig.contains(cash)
        {
            sig.push(cash.clone());
        }
        sig.sort();
        sig.dedup();
        sig
    }

    fn held(&self) -> Vec<(String, Option<usize>)> {
        let mut out = vec![
            (self.spec.held(&self.spec.engine), None),
            (self.spec.held(&self.spec.safe), None),
        ];
        if let Some((cash, _)) = &self.ai {
            out.push((self.spec.held(cash), None));
        }
        for (k, (_, r)) in self.spec.sleeves.iter().enumerate() {
            out.push((self.spec.held(&r.ticker), Some(k)));
        }
        out
    }

    fn sleeves(&self) -> usize {
        self.spec.sleeves.len()
    }

    fn sleeve_names(&self) -> Vec<String> {
        self.spec.sleeves.iter().map(|(n, _)| n.clone()).collect()
    }

    fn signals(
        &self,
        dates: &[NaiveDate],
        bars: &BTreeMap<String, Vec<Bar>>,
        start: usize,
        holdings: &mut Holdings,
    ) -> Result<Signals> {
        if dates.is_empty() || start >= dates.len() {
            bail!("no close to decide on");
        }
        for t in self.tickers() {
            let b = bars.get(&t).with_context(|| format!("no bars for {t}"))?;
            if b.len() != dates.len() {
                bail!("{t} has {} bars for {} days", b.len(), dates.len());
            }
        }
        let mut acct = self.rules(bars)?;
        let last = dates.len() - 1;
        let close = |t: &str| bars[t][last].close;
        let mut equity = holdings.cash;
        if let Some((t, sh)) = &holdings.core {
            equity += sh * close(t);
        }
        for (sl, l) in acct.sleeves.iter().zip(&holdings.lots) {
            if let Some(l) = l {
                equity += l.shares * close(&sl.held);
            }
        }
        let core_value = holdings
            .core
            .as_ref()
            .map(|(t, sh)| sh * close(t))
            .unwrap_or(0.0);
        if !equity.is_finite() {
            bail!("equity is not a number at the last close: a held ticker has no price");
        }
        let mut s = None;
        for c in start..=last {
            let v = MarketView::new(dates, bars, c + 1);
            s = Some(acct.signals(&v, &|_| true, &mut holdings.blocked, equity, core_value));
        }
        s.context("no signals")
    }

    fn plan(
        &self,
        signals: &Signals,
        holdings: &Holdings,
        session_day: NaiveDate,
        price: &dyn Fn(&str) -> f64,
    ) -> Result<Plan> {
        let bars: BTreeMap<String, Vec<Bar>> = self
            .spec
            .sleeves
            .iter()
            .map(|(_, r)| (r.ticker.clone(), vec![]))
            .collect();
        let acct = self.rules(&bars)?;
        let mut after = holdings.clone();
        let step = open_step(
            &self.spec,
            &acct.sleeves,
            signals,
            &mut after,
            session_day,
            price,
        );
        Ok(Plan {
            signals: signals.clone(),
            step,
            after,
        })
    }

    fn sleeve_stop(&self, sleeve: usize) -> Option<f64> {
        let (_, r) = self.spec.sleeves.get(sleeve)?;
        r.build().ok()?.stop(&r.ticker)
    }
}
