use serde::{Deserialize, Serialize};
use std::fmt;

/// All 11 sub-strategies observed in the Small Cap - High of Day Momentum scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StrategyKind {
    LowFloatHighRelVol,
    LowFloatMedRelVol,
    LowFloatHighRelVolOver20,
    LowFloatVolatilityHunter,
    MediumFloatHighRelVolUnder20,
    MediumFloatHighRelVolOver20,
    MediumFloatMedRelVolOver20,
    SqueezeUp5In5Min,
    SqueezeUp10In10Min,
    Squeeze52WkBreakout,
    FormerMomoStock,
}

impl StrategyKind {
    pub const ALL: [StrategyKind; 11] = [
        StrategyKind::LowFloatHighRelVol,
        StrategyKind::LowFloatMedRelVol,
        StrategyKind::LowFloatHighRelVolOver20,
        StrategyKind::LowFloatVolatilityHunter,
        StrategyKind::MediumFloatHighRelVolUnder20,
        StrategyKind::MediumFloatHighRelVolOver20,
        StrategyKind::MediumFloatMedRelVolOver20,
        StrategyKind::SqueezeUp5In5Min,
        StrategyKind::SqueezeUp10In10Min,
        StrategyKind::Squeeze52WkBreakout,
        StrategyKind::FormerMomoStock,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            StrategyKind::LowFloatHighRelVol => "Low Float - High Rel Vol",
            StrategyKind::LowFloatMedRelVol => "Low Float - Med Rel Vol",
            StrategyKind::LowFloatHighRelVolOver20 => "Low Float - High Rel Vol - Price $20+",
            StrategyKind::LowFloatVolatilityHunter => "Low Float Volatility Hunter",
            StrategyKind::MediumFloatHighRelVolUnder20 => {
                "Medium Float - High Rel Vol - Price under $20"
            }
            StrategyKind::MediumFloatHighRelVolOver20 => "Medium Float - High Rel Vol - Price $20+",
            StrategyKind::MediumFloatMedRelVolOver20 => "Medium Float - Med Rel Vol - Price $20+",
            StrategyKind::SqueezeUp5In5Min => "Squeeze Alert - Up 5% in 5min",
            StrategyKind::SqueezeUp10In10Min => "Squeeze Alert - Up 10% in 10min",
            StrategyKind::Squeeze52WkBreakout => "Squeeze Alert - 52wk Breakout",
            StrategyKind::FormerMomoStock => "Former Momo Stock",
        }
    }

    pub const fn row_color_hex(self) -> &'static str {
        match self {
            StrategyKind::LowFloatHighRelVol => "#23FF0A",
            StrategyKind::LowFloatMedRelVol => "#7DFF6B",
            StrategyKind::LowFloatHighRelVolOver20 => "#00E676",
            StrategyKind::LowFloatVolatilityHunter => "#B2FF59",
            StrategyKind::MediumFloatHighRelVolUnder20 => "#4FC3F7",
            StrategyKind::MediumFloatHighRelVolOver20 => "#87D6F0",
            StrategyKind::MediumFloatMedRelVolOver20 => "#B5E7F7",
            StrategyKind::SqueezeUp5In5Min => "#FFF0BC",
            StrategyKind::SqueezeUp10In10Min => "#00F9FF",
            StrategyKind::Squeeze52WkBreakout => "#FFD54F",
            StrategyKind::FormerMomoStock => "#03FFBE",
        }
    }

    pub const fn short_label(self) -> &'static str {
        match self {
            StrategyKind::LowFloatHighRelVol => "LF High RVOL",
            StrategyKind::LowFloatMedRelVol => "LF Med RVOL",
            StrategyKind::LowFloatHighRelVolOver20 => "LF $20+",
            StrategyKind::LowFloatVolatilityHunter => "Vol Hunter",
            StrategyKind::MediumFloatHighRelVolUnder20 => "MF <$20",
            StrategyKind::MediumFloatHighRelVolOver20 => "MF High $20+",
            StrategyKind::MediumFloatMedRelVolOver20 => "MF Med $20+",
            StrategyKind::SqueezeUp5In5Min => "+5%/5m",
            StrategyKind::SqueezeUp10In10Min => "+10%/10m",
            StrategyKind::Squeeze52WkBreakout => "52wk High",
            StrategyKind::FormerMomoStock => "Former Momo",
        }
    }

    /// Higher number = higher visual priority for primary row color when multiple strategies fire together.
    pub const fn priority(self) -> u8 {
        match self {
            StrategyKind::Squeeze52WkBreakout => 110,
            StrategyKind::SqueezeUp10In10Min => 100,
            StrategyKind::LowFloatVolatilityHunter => 90,
            StrategyKind::LowFloatHighRelVol => 85,
            StrategyKind::LowFloatHighRelVolOver20 => 80,
            StrategyKind::SqueezeUp5In5Min => 75,
            StrategyKind::FormerMomoStock => 70,
            StrategyKind::LowFloatMedRelVol => 60,
            StrategyKind::MediumFloatHighRelVolUnder20 => 50,
            StrategyKind::MediumFloatHighRelVolOver20 => 40,
            StrategyKind::MediumFloatMedRelVolOver20 => 30,
        }
    }

    pub const fn csv_id(self) -> &'static str {
        match self {
            StrategyKind::LowFloatHighRelVol => "Low_Float_High_Rel_Vol",
            StrategyKind::LowFloatMedRelVol => "Low_Float_Med_Rel_Vol",
            StrategyKind::LowFloatHighRelVolOver20 => "Low_Float_High_Rel_Vol_High_Price",
            StrategyKind::LowFloatVolatilityHunter => "Low_Float_Volatility_Hunter",
            StrategyKind::MediumFloatHighRelVolUnder20 => "Medium_Float_High_Rel_Vol_Low_Price",
            StrategyKind::MediumFloatHighRelVolOver20 => "Medium_Float_High_Rel_Vol_High_Price",
            StrategyKind::MediumFloatMedRelVolOver20 => "Medium_Float_Med_Rel_Vol_High_Price",
            StrategyKind::SqueezeUp5In5Min => "Squeeze_Alert_Up_5_Percent_in_5min_v2",
            StrategyKind::SqueezeUp10In10Min => "Squeeze_Alert_Up_10_Percent_in_10min_v2",
            StrategyKind::Squeeze52WkBreakout => "Squeeze_Alert_52wk_Breakout",
            StrategyKind::FormerMomoStock => "Low_Float_Former_Momo_Stock",
        }
    }

    pub fn from_csv_id(id: &str) -> Option<Self> {
        match id.trim() {
            "Low_Float_High_Rel_Vol" => Some(Self::LowFloatHighRelVol),
            "Low_Float_Med_Rel_Vol" => Some(Self::LowFloatMedRelVol),
            "Low_Float_High_Rel_Vol_High_Price" => Some(Self::LowFloatHighRelVolOver20),
            "Low_Float_Volatility_Hunter" => Some(Self::LowFloatVolatilityHunter),
            "Medium_Float_High_Rel_Vol_Low_Price" => Some(Self::MediumFloatHighRelVolUnder20),
            "Medium_Float_High_Rel_Vol_High_Price" => Some(Self::MediumFloatHighRelVolOver20),
            "Medium_Float_Med_Rel_Vol_High_Price" => Some(Self::MediumFloatMedRelVolOver20),
            "Squeeze_Alert_Up_5_Percent_in_5min_v2" => Some(Self::SqueezeUp5In5Min),
            "Squeeze_Alert_Up_10_Percent_in_10min_v2" => Some(Self::SqueezeUp10In10Min),
            "Squeeze_Alert_52wk_Breakout" => Some(Self::Squeeze52WkBreakout),
            "Low_Float_Former_Momo_Stock" => Some(Self::FormerMomoStock),
            _ => None,
        }
    }

    pub const fn metadata(self) -> StrategyMeta {
        StrategyMeta {
            kind: self,
            name: self.display_name(),
            short_label: self.short_label(),
            csv_id: self.csv_id(),
            color_hex: self.row_color_hex(),
            priority: self.priority(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct StrategyMeta {
    pub kind: StrategyKind,
    pub name: &'static str,
    pub short_label: &'static str,
    pub csv_id: &'static str,
    pub color_hex: &'static str,
    pub priority: u8,
}

/// Incoming real-time trade or 1-second aggregate tick.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TradeTick {
    pub symbol: String,
    pub price: f64,
    pub size: u64,
    /// Unix timestamp in milliseconds (UTC).
    pub timestamp_ms: u64,
}

/// Nightly / pre-market reference data loaded per symbol.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolReference {
    pub symbol: String,
    pub prev_close: f64,
    pub session_open: Option<f64>,
    pub float_shares: Option<u64>,
    pub short_interest: Option<u64>,
    pub high_52w: Option<f64>,
    /// The day's volume against the usual one by this time.
    pub relative_volume: Option<f64>,
    pub avg_5m_volume: Option<f64>,
    /// Trailing 2-week % move (used by the Continuation scanner).
    #[serde(default)]
    pub moving_2w_pct: f64,
    /// True if the ticker had a major momentum run in the lookback window (e.g. +30% on 5x RVOL).
    pub is_former_momo: bool,
    /// True if the ticker underwent a reverse split recently (Recent Reverse Splits scanner).
    #[serde(default)]
    pub is_recent_reverse_split: bool,
    /// True if the ticker recently IPO'd (Recent IPO Top Moving scanner).
    #[serde(default)]
    pub is_recent_ipo: bool,
    /// Intraday session low (used for Pos In Range %).
    #[serde(default)]
    pub day_low: Option<f64>,
    /// True when the listing is OTC / pink sheets (excluded from quality equity scanners).
    #[serde(default)]
    pub is_otc: bool,
    /// Fallback 5-minute relative volume (%) from minute bars / readings before live ticks accumulate.
    #[serde(default)]
    pub relative_volume_5m_pct: Option<f64>,
    #[serde(default)]
    pub recent_vol_5m: Option<u64>,
    #[serde(default)]
    pub recent_vol_15m: Option<u64>,
    #[serde(default)]
    pub is_halted: bool,
}

/// Real-time ranked snapshot row computed from each symbol's live in-memory state.
/// Powers Top Gainers, Continuation, Top Gappers, 5 Pillars, Top Losers, etc.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SymbolSnapshot {
    pub symbol: String,
    pub price: f64,
    pub volume: u64,
    pub dollar_volume: f64,
    pub float_shares: Option<u64>,
    pub relative_volume_daily: Option<f64>,
    pub relative_volume_5m_pct: Option<f64>,
    pub gap_pct: f64,
    pub change_from_close_pct: f64,
    pub change_since_open_pct: f64,
    pub moving_2w_pct: f64,
    pub short_interest: Option<u64>,
    pub is_former_momo: bool,
    pub is_recent_reverse_split: bool,
    pub is_recent_ipo: bool,
    /// Position of last price within the day's high-low range (0..=100).
    #[serde(default)]
    pub pos_in_range_pct: Option<f64>,
    pub news: Option<NewsCatalyst>,
    pub news_freshness: NewsFreshness,
    pub last_timestamp_ms: u64,
    #[serde(default)]
    pub vol_5m: Option<u64>,
    #[serde(default)]
    pub avg_vol_5m: Option<f64>,
    #[serde(default)]
    pub avg_vol_15m: Option<f64>,
    #[serde(default)]
    pub vol_ratio_5m_15m: Option<f64>,
    #[serde(default)]
    pub vol_surge_2x: bool,
}

/// Ranked snapshot scanners matching the Day Trade Dash scanner suite.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RankedScannerKind {
    TopGainers,
    Continuation,
    TopGappers,
    #[serde(alias = "ross_five_pillars")]
    FivePillars,
    OutsidePillars,
    PennyTopGainers,
    LowFloatTopGainers,
    TopRelativeVolume,
    TopVolume5Min,
    TopChangeSinceOpen,
    TopLosers,
    RecentReverseSplits,
    RecentIpoTopMoving,
    LargeCapTopGainers,
}

impl RankedScannerKind {
    pub const ALL: [RankedScannerKind; 14] = [
        RankedScannerKind::TopGainers,
        RankedScannerKind::Continuation,
        RankedScannerKind::TopGappers,
        RankedScannerKind::FivePillars,
        RankedScannerKind::OutsidePillars,
        RankedScannerKind::PennyTopGainers,
        RankedScannerKind::LowFloatTopGainers,
        RankedScannerKind::TopRelativeVolume,
        RankedScannerKind::TopVolume5Min,
        RankedScannerKind::TopChangeSinceOpen,
        RankedScannerKind::TopLosers,
        RankedScannerKind::RecentReverseSplits,
        RankedScannerKind::RecentIpoTopMoving,
        RankedScannerKind::LargeCapTopGainers,
    ];

    pub const fn display_name(self) -> &'static str {
        match self {
            RankedScannerKind::TopGainers => "Top Gainers",
            RankedScannerKind::Continuation => "Continuation (2-Week)",
            RankedScannerKind::TopGappers => "Top Gappers",
            RankedScannerKind::FivePillars => "5 Pillars (Strict)",
            RankedScannerKind::OutsidePillars => "Outside the Pillars",
            RankedScannerKind::PennyTopGainers => "Penny / Micro-Cap",
            RankedScannerKind::LowFloatTopGainers => "Low Float Top Gainers",
            RankedScannerKind::TopRelativeVolume => "Top Relative Volume",
            RankedScannerKind::TopVolume5Min => "Top Volume 5 Minutes",
            RankedScannerKind::TopChangeSinceOpen => "Top Change Since Open",
            RankedScannerKind::TopLosers => "Top Losers",
            RankedScannerKind::RecentReverseSplits => "Recent Reverse Splits",
            RankedScannerKind::RecentIpoTopMoving => "Recent IPO Top Moving",
            RankedScannerKind::LargeCapTopGainers => "Large Cap - Top Gainers",
        }
    }

    pub const fn primary_metric_label(self) -> &'static str {
        match self {
            RankedScannerKind::Continuation => "Moving - 2 Week (%)",
            RankedScannerKind::TopGappers => "Gap (%)",
            RankedScannerKind::FivePillars | RankedScannerKind::TopRelativeVolume => {
                "Relative Volume (Daily)"
            }
            RankedScannerKind::TopVolume5Min => "Relative Volume (5m %)",
            RankedScannerKind::TopChangeSinceOpen => "Change From Open (%)",
            _ => "Change From Close (%)",
        }
    }

    pub const fn metadata(self) -> RankedScannerMeta {
        RankedScannerMeta {
            kind: self,
            name: self.display_name(),
            primary_metric: self.primary_metric_label(),
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize)]
pub struct RankedScannerMeta {
    pub kind: RankedScannerKind,
    pub name: &'static str,
    pub primary_metric: &'static str,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NewsCatalyst {
    pub headline: String,
    pub published_at_ms: u64,
    pub source: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NewsFreshness {
    None,
    /// Headline published within the breaking window (default <= 30 min).
    Breaking,
    /// Earlier same-day headline.
    SameDay,
}

/// Consolidated alert firing emitted by the rule evaluator.
/// When a single tick matches multiple strategies, all matches are consolidated into one event
/// with the highest-priority strategy driving the primary row color.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AlertEvent {
    pub id: u64,
    pub timestamp_ms: u64,
    pub symbol: String,
    pub price: f64,
    pub volume: u64,
    pub float_shares: Option<u64>,
    pub relative_volume_daily: Option<f64>,
    pub relative_volume_5m_pct: Option<f64>,
    pub gap_pct: f64,
    pub change_from_close_pct: f64,
    pub short_interest: Option<u64>,
    /// Highest-priority matched strategy (determines primary row color).
    pub strategy: StrategyKind,
    pub strategy_name: String,
    pub row_color: String,
    /// All distinct strategies matched on this tick (or merged across a collapsed burst),
    /// ordered highest-priority first.
    pub matched_strategies: Vec<StrategyKind>,
    pub news: Option<NewsCatalyst>,
    pub news_freshness: NewsFreshness,
}

/// Collapsed row matching the Day Trade Dash "(N in Xsec)" grouping UX.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollapsedAlert {
    /// Stable ID of this group row (matches the first event in the burst).
    pub group_id: u64,
    /// Latest alert payload shown on the parent row.
    pub latest: AlertEvent,
    /// Number of alerts grouped in this burst (1 = standalone row).
    pub burst_count: usize,
    /// Span in whole seconds from first to latest alert in this burst (minimum 1 when burst_count > 1).
    pub burst_span_secs: u64,
    /// Whether this updates an existing top row (`true`) or inserts a new row (`false`).
    pub is_group_update: bool,
    /// All individual alerts in this burst (newest first) for expandable rows.
    pub children: Vec<AlertEvent>,
}

/// Event direction for the live Reversal scanner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReversalEventKind {
    NewHigh,
    NewLow,
}

impl ReversalEventKind {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::NewHigh => "New High",
            Self::NewLow => "New Low",
        }
    }
}

/// Reversal scanner alert strategies matching Warrior Trading's Reversal stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReversalStrategyKind {
    ConsecutiveCandles5m,
    TopReversal,
    BottomReversal,
}

impl ReversalStrategyKind {
    pub const fn display_name(self) -> &'static str {
        match self {
            Self::ConsecutiveCandles5m => "Consecutive Candles (5min)",
            Self::TopReversal => "Top Reversal",
            Self::BottomReversal => "Bottom Reversal",
        }
    }

    pub const fn row_color_hex(self) -> &'static str {
        match self {
            Self::ConsecutiveCandles5m => "#4B8FCD",
            Self::TopReversal => "#FFE8B8",
            Self::BottomReversal => "#FFE4E0",
        }
    }
}

/// One reversal alert firing on an overextended New High or oversold New Low.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReversalAlert {
    pub id: u64,
    pub timestamp_ms: u64,
    pub symbol: String,
    pub event: ReversalEventKind,
    pub event_label: String,
    pub price: f64,
    pub rsi_2m: Option<f64>,
    pub consec_1m: i32,
    pub consec_5m: i32,
    pub volume: u64,
    pub float_shares: Option<u64>,
    pub short_interest: Option<u64>,
    pub relative_volume_daily: Option<f64>,
    pub relative_volume_5m_pct: Option<f64>,
    pub change_from_close_pct: f64,
    pub strategy: ReversalStrategyKind,
    pub strategy_name: String,
    pub row_color: String,
    pub news: Option<NewsCatalyst>,
    pub news_freshness: NewsFreshness,
}

/// Burst-collapsed reversal row matching the "(N in Xsec)" grouping UX.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CollapsedReversalAlert {
    pub group_id: u64,
    pub latest: ReversalAlert,
    pub burst_count: usize,
    pub burst_span_secs: u64,
    pub is_group_update: bool,
    pub children: Vec<ReversalAlert>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EngineError {
    InvalidSymbol,
    InvalidPrice,
    InvalidReference,
    SymbolCapacityReached(usize),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EngineError::InvalidSymbol => {
                write!(f, "symbol must be 1..=12 ASCII uppercase/dot/dash chars")
            }
            EngineError::InvalidPrice => write!(f, "price must be finite and > 0"),
            EngineError::InvalidReference => write!(f, "reference values must be finite and valid"),
            EngineError::SymbolCapacityReached(max) => {
                write!(f, "tracked symbol cap ({max}) reached")
            }
        }
    }
}

impl std::error::Error for EngineError {}

pub fn validate_symbol(sym: &str) -> Result<(), EngineError> {
    if sym.is_empty() || sym.len() > 12 {
        return Err(EngineError::InvalidSymbol);
    }
    if !sym
        .bytes()
        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return Err(EngineError::InvalidSymbol);
    }
    Ok(())
}

/// True for warrants, units, rights, and bankrupt tickers that clutter equity scanners.
pub fn is_non_common_symbol(sym: &str) -> bool {
    let t = sym.trim();
    if t.is_empty() {
        return true;
    }
    if t.ends_with(".WS")
        || t.ends_with(".WT")
        || t.ends_with("-WT")
        || t.ends_with("-WS")
        || t.ends_with("-W")
        || t.ends_with("-U")
        || t.ends_with("-R")
        || t.contains('+')
        || t.contains('^')
    {
        return true;
    }
    // Standard 5-letter Nasdaq fifth-letter suffixes: W=warrant, U=unit, R=right, Q=bankrupt.
    if t.len() == 5 && t.bytes().all(|b| b.is_ascii_uppercase()) {
        return matches!(t.as_bytes()[4], b'W' | b'U' | b'R' | b'Q');
    }
    false
}
