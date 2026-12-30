use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CostModel {
    pub slippage_pct: f64,
    pub per_share: f64,
    pub min_commission: f64,
    pub max_commission_pct: f64,
    #[serde(default = "one")]
    pub multiplier: f64,
}

fn one() -> f64 {
    1.0
}

impl CostModel {
    pub fn ibkr_pro() -> Self {
        Self {
            slippage_pct: 0.03,
            per_share: 0.005,
            min_commission: 1.00,
            max_commission_pct: 1.0,
            multiplier: 1.0,
        }
    }

    pub fn times(self, m: f64) -> Self {
        Self {
            multiplier: self.multiplier * m,
            ..self
        }
    }

    pub fn commission(&self, shares: f64, price: f64) -> f64 {
        if shares <= 0.0 {
            return 0.0;
        }
        let value = shares * price;
        let c = (self.per_share * shares)
            .max(self.min_commission)
            .min(self.max_commission_pct / 100.0 * value);
        c * self.multiplier
    }

    pub fn slippage(&self, shares: f64, price: f64) -> f64 {
        if shares <= 0.0 {
            return 0.0;
        }
        self.slippage_pct / 100.0 * shares * price * self.multiplier
    }

    pub fn cost(&self, shares: f64, price: f64) -> f64 {
        self.commission(shares, price) + self.slippage(shares, price)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn minimum_commission() {
        let m = CostModel::ibkr_pro();
        assert!(close(m.commission(10.0, 100.0), 1.00));
        assert!(close(m.cost(10.0, 100.0), 1.30));
    }

    #[test]
    fn per_share_commission() {
        assert!(close(CostModel::ibkr_pro().cost(1000.0, 25.0), 12.50));
    }

    #[test]
    fn one_percent_cap() {
        let m = CostModel::ibkr_pro();
        assert!(close(m.commission(1.0, 50.0), 0.50));
        assert!(close(m.cost(1.0, 50.0), 0.515));
    }

    #[test]
    fn double_costs() {
        assert!(close(
            CostModel::ibkr_pro().times(2.0).cost(10.0, 100.0),
            2.60
        ));
    }
}
