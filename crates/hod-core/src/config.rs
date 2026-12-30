use serde::{Deserialize, Serialize};

/// Tunable thresholds for all 11 strategies and operational safety limits.
/// Defaults are empirically calibrated against real Day Trade Dash `Momo` CSV exports
/// (e.g., `20261217_Momo.csv`, 1,205 alerts across 102 symbols).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScannerConfig {
    /// Hard cap on tracked symbols in memory (prevents unbounded memory growth).
    pub max_symbols: usize,
    /// Rolling window in seconds to collapse repeated alerts for the same symbol.
    pub burst_window_secs: u64,
    /// Maximum child events kept inside a single collapsed burst.
    pub max_burst_children: usize,
    /// Maximum age (seconds) for a headline to display the red "Breaking" ring.
    pub breaking_news_max_age_secs: u64,
    /// Minimum price to participate in small-cap HOD scans (filters sub-dollar noise).
    pub min_price: f64,
    /// Price threshold dividing under-$20 and $20+ strategies.
    pub mid_price_split: f64,
    /// Max float for "Low Float" strategies (empirically 10M; the 5 Pillars scan uses 10M too).
    pub low_float_max: u64,
    /// Max float for "Low Float Volatility Hunter" (empirically <= 5M).
    pub ultra_low_float_max: u64,
    /// Max float for "Medium Float" strategies (empirically observed up to 236M).
    pub medium_float_max: u64,
    /// Max float for "Former Momo Stock" & Squeeze alerts (empirically <= 50M).
    pub momo_and_squeeze_float_max: u64,
    /// Daily RVOL floor for Low/Medium Float Rel Vol strategies (empirically ~2.0x).
    pub low_float_high_rvol: f64,
    pub low_float_med_rvol: f64,
    pub med_float_high_rvol: f64,
    pub med_float_med_rvol: f64,
    /// 5-minute Relative Volume (%) floors (primary velocity gate in Day Trade Dash).
    pub high_rvol_5m_pct: f64,
    pub med_rvol_5m_pct: f64,
    pub vol_hunter_5m_rvol_pct: f64,
    pub former_momo_5m_rvol_pct: f64,
    pub squeeze_5m_rvol_pct: f64,
    /// Cumulative daily volume gates separating early thin movers from liquid runners.
    pub former_momo_min_vol: u64,
    pub vol_hunter_min_vol: u64,
    pub vol_hunter_max_vol: u64,
    pub low_float_rvol_min_vol: u64,
    #[serde(default = "default_low_float_med_rvol_min_vol")]
    pub low_float_med_rvol_min_vol: u64,
    pub med_float_low_price_min_vol: u64,
    pub med_float_high_price_med_min_vol: u64,
    pub med_float_high_price_high_min_vol: u64,
    /// Minimum daily change (%) for Former Momo Stock (empirically >= 5.0%).
    pub former_momo_min_change_pct: f64,
    /// Minimum price for Squeeze Alert strategies (empirically $1.50).
    pub squeeze_min_price: f64,
    /// Whether Squeeze alerts require a New All Day High (100% of Day Trade Dash CSV rows do).
    pub squeeze_require_hod: bool,
    /// Squeeze 5-minute gain percentage threshold (default 5.0%).
    pub squeeze_5m_pct: f64,
    /// Squeeze 10-minute gain percentage threshold (default 10.0%).
    pub squeeze_10m_pct: f64,
    /// Minimum cumulative volume required for 5% and 10% squeeze alerts (empirically >= 25K).
    pub squeeze_5m_min_vol: u64,
    pub squeeze_10m_min_vol: u64,
    /// Cooldown in seconds before re-firing a non-HOD squeeze alert unless price jumps >= 1%.
    pub squeeze_cooldown_secs: u64,
    /// Minimum fractional increment above prior squeeze price to bypass cooldown (default 0.01 = +1%).
    pub squeeze_retrigger_step: f64,
    /// Minimum price for strict 5 Pillars scan ($2.00).
    #[serde(default = "default_five_pillars_min_price")]
    pub five_pillars_min_price: f64,
    /// Minimum price for Top Gainers and Penny/Micro-Cap ($0.50).
    #[serde(default = "default_top_gainers_min_price")]
    pub top_gainers_min_price: f64,
    /// Maximum price (exclusive) for Penny/Micro-Cap ($2.00).
    #[serde(default = "default_penny_max_price")]
    pub penny_max_price: f64,
    /// Minimum cumulative share volume for Penny/Micro-Cap (500K).
    #[serde(default = "default_penny_min_vol")]
    pub penny_min_vol: u64,
    /// Minimum dollar volume for Penny/Micro-Cap ($1M).
    #[serde(default = "default_penny_min_dollar_vol")]
    pub penny_min_dollar_vol: f64,
    /// Minimum dollar volume for Outside the Pillars ($500K).
    #[serde(default = "default_outside_pillars_min_dollar_vol")]
    pub outside_pillars_min_dollar_vol: f64,
    /// Ignore symbols with 5-minute volume at or below this threshold (default 1,000 shares).
    #[serde(default = "default_dead_vol_5m_max")]
    pub dead_vol_5m_max: u64,
    /// Minimum 5m-avg to 15m-avg ratio from 10:00 AM+ ET indicating a fresh catalyst surge (default 2.0).
    #[serde(default = "default_vol_surge_ratio_min")]
    pub vol_surge_ratio_min: f64,
    /// NY minute-of-day when 5m/15m volume surge logic starts (default 10:00 AM = 600).
    #[serde(default = "default_vol_surge_start_ny_min")]
    pub vol_surge_start_ny_min: u32,
}

fn default_low_float_med_rvol_min_vol() -> u64 {
    500_000
}
fn default_five_pillars_min_price() -> f64 {
    2.0
}
fn default_top_gainers_min_price() -> f64 {
    0.50
}
fn default_penny_max_price() -> f64 {
    2.0
}
fn default_penny_min_vol() -> u64 {
    500_000
}
fn default_penny_min_dollar_vol() -> f64 {
    1_000_000.0
}
fn default_outside_pillars_min_dollar_vol() -> f64 {
    500_000.0
}
fn default_dead_vol_5m_max() -> u64 {
    1_000
}
fn default_vol_surge_ratio_min() -> f64 {
    2.0
}
fn default_vol_surge_start_ny_min() -> u32 {
    10 * 60
}

impl Default for ScannerConfig {
    fn default() -> Self {
        Self {
            max_symbols: 12_000,
            burst_window_secs: 6,
            max_burst_children: 32,
            breaking_news_max_age_secs: 30 * 60,
            min_price: 1.0,
            mid_price_split: 20.0,
            low_float_max: 10_000_000,
            ultra_low_float_max: 5_000_000,
            medium_float_max: 250_000_000,
            momo_and_squeeze_float_max: 50_000_000,
            low_float_high_rvol: 2.0,
            low_float_med_rvol: 2.0,
            med_float_high_rvol: 2.0,
            med_float_med_rvol: 2.0,
            high_rvol_5m_pct: 2_000.0,
            med_rvol_5m_pct: 400.0,
            vol_hunter_5m_rvol_pct: 500.0,
            former_momo_5m_rvol_pct: 100.0,
            squeeze_5m_rvol_pct: 200.0,
            former_momo_min_vol: 25_000,
            vol_hunter_min_vol: 50_000,
            vol_hunter_max_vol: 500_000,
            low_float_rvol_min_vol: 1_000_000,
            low_float_med_rvol_min_vol: default_low_float_med_rvol_min_vol(),
            med_float_low_price_min_vol: 500_000,
            med_float_high_price_med_min_vol: 250_000,
            med_float_high_price_high_min_vol: 1_000_000,
            former_momo_min_change_pct: 5.0,
            squeeze_min_price: 1.50,
            squeeze_require_hod: false,
            squeeze_5m_pct: 5.0,
            squeeze_10m_pct: 10.0,
            squeeze_5m_min_vol: 25_000,
            squeeze_10m_min_vol: 25_000,
            squeeze_cooldown_secs: 30,
            squeeze_retrigger_step: 0.01,
            five_pillars_min_price: default_five_pillars_min_price(),
            top_gainers_min_price: default_top_gainers_min_price(),
            penny_max_price: default_penny_max_price(),
            penny_min_vol: default_penny_min_vol(),
            penny_min_dollar_vol: default_penny_min_dollar_vol(),
            outside_pillars_min_dollar_vol: default_outside_pillars_min_dollar_vol(),
            dead_vol_5m_max: default_dead_vol_5m_max(),
            vol_surge_ratio_min: default_vol_surge_ratio_min(),
            vol_surge_start_ny_min: default_vol_surge_start_ny_min(),
        }
    }
}
