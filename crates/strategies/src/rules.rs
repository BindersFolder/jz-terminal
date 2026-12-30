use std::collections::BTreeMap;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::Strategy;
use crate::sleeves::{Breakout, DipBuy};

pub type Params = BTreeMap<String, f64>;

pub fn param(p: &Params, k: &str) -> Result<f64> {
    p.get(k)
        .copied()
        .with_context(|| format!("missing setting {k}"))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RuleSpec {
    pub family: String,
    pub ticker: String,
    pub params: Params,
}

impl RuleSpec {
    pub fn new(family: &str, ticker: &str, params: Params) -> Self {
        Self {
            family: family.into(),
            ticker: ticker.into(),
            params,
        }
    }

    pub fn with(&self, key: &str, value: f64) -> Self {
        let mut s = self.clone();
        s.params.insert(key.into(), value);
        s
    }

    pub fn build(&self) -> Result<Box<dyn Strategy>> {
        build(self)
    }

    pub fn version_id(&self) -> Result<String> {
        Ok(self.build()?.version_id())
    }
}

pub fn build(spec: &RuleSpec) -> Result<Box<dyn Strategy>> {
    let t = spec.ticker.as_str();
    let p = &spec.params;
    Ok(match spec.family.as_str() {
        DipBuy::FAMILY => Box::new(DipBuy::from_params(t, p)?),
        Breakout::FAMILY => Box::new(Breakout::from_params(t, p)?),
        other => match crate::ideas::build(other, t, p)? {
            Some(s) => s,
            None => bail!("unknown rule family {other}"),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_float_settings_share_a_version_id() {
        let a = RuleSpec::new(DipBuy::FAMILY, "SPY", DipBuy::defaults());
        let id = a.version_id().unwrap();
        assert_eq!(id.len(), 16);
        assert_ne!(id, a.with("rsi_below", 5.0).version_id().unwrap());
        assert_eq!(id, a.with("max_days", 10.0).version_id().unwrap());
    }
}
