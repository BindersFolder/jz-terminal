#![forbid(unsafe_code)]

pub mod config;
pub mod engine;
pub mod patterns;
pub mod reversal;
pub mod ring_buffer;
pub mod types;

pub use config::ScannerConfig;
pub use engine::ScannerEngine;
pub use patterns::{PatternHit, PatternKind, detect_latest_patterns, detect_on_bars};
pub use reversal::{
    OhlcBar, ReversalIndicators, ReversalInput, ReversalTracker, aggregate_bars,
    consecutive_candles, rsi_2m_from_1m, wilder_rsi,
};
pub use types::{
    AlertEvent, CollapsedAlert, CollapsedReversalAlert, EngineError, NewsCatalyst, NewsFreshness,
    RankedScannerKind, RankedScannerMeta, ReversalAlert, ReversalEventKind, ReversalStrategyKind,
    StrategyKind, StrategyMeta, SymbolReference, SymbolSnapshot, TradeTick,
};
