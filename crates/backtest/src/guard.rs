use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use strategies::{INDICATORS_SOURCE, MarketView, Strategy, Targets};

use crate::engine::Market;
use crate::fixtures::Rng;

pub const GUARD_DAYS: usize = 30;
pub const GUARD_SEED: u64 = 7;
pub const FUTURE_DATA: &str = "signal uses future data";

pub type Factory<'a> = &'a dyn Fn(&Market) -> Box<dyn Strategy>;

fn series(factory: Factory, market: &Market) -> Vec<Targets> {
    let mut s = factory(market);
    (1..=market.dates.len())
        .map(|len| s.targets(&MarketView::new(&market.dates, &market.bars, len)))
        .collect()
}

fn same(a: &Targets, b: &Targets) -> bool {
    let keys: std::collections::BTreeSet<&String> = a.keys().chain(b.keys()).collect();
    keys.into_iter().all(|k| {
        let x = a.get(k).copied().unwrap_or(0.0);
        let y = b.get(k).copied().unwrap_or(0.0);
        (x - y).abs() < 1e-12
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GuardResult {
    pub rule: String,
    pub version_id: String,
    pub code_hash: String,
    pub days_checked: Vec<String>,
    pub passed: bool,
}

pub fn check(factory: Factory, market: &Market) -> Result<GuardResult> {
    let (s, e) = market.span()?;
    let full = series(factory, market);
    let mut rng = Rng::new(GUARD_SEED);
    let mut days = Vec::new();
    let mut picked = std::collections::BTreeSet::new();
    while picked.len() < GUARD_DAYS.min(e - s + 1) {
        picked.insert(rng.range(s, e));
    }
    let probe = factory(market);
    for &i in &picked {
        let cut = market.truncate(i)?;
        let part = series(factory, &cut);
        days.push(market.dates[i].to_string());
        if !same(&part[i], &full[i]) {
            bail!(
                "{FUTURE_DATA}: {} on {} gives {:?} with data up to that day and {:?} with all the data",
                probe.name(),
                market.dates[i],
                part[i],
                full[i]
            );
        }
    }
    Ok(GuardResult {
        rule: probe.name().to_string(),
        version_id: probe.version_id(),
        code_hash: code_hash(probe.source()),
        days_checked: days,
        passed: true,
    })
}

pub fn code_hash(source: &str) -> String {
    if source.is_empty() {
        return String::new();
    }
    let d = Sha256::digest(format!("{source}\n{INDICATORS_SOURCE}").as_bytes());
    d.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

pub fn ensure(factory: Factory, market: &Market, cache: &Path) -> Result<bool> {
    let probe = factory(market);
    let key = format!("{}:{}", probe.version_id(), code_hash(probe.source()));
    let mut passed: BTreeMap<String, GuardResult> = if cache.exists() {
        serde_json::from_str(&std::fs::read_to_string(cache)?)?
    } else {
        BTreeMap::new()
    };
    if !code_hash(probe.source()).is_empty() && passed.contains_key(&key) {
        return Ok(false);
    }
    let r = check(factory, market)?;
    if !r.code_hash.is_empty() {
        passed.insert(key, r);
        crate::out::write_json(cache, &passed)?;
    }
    Ok(true)
}
