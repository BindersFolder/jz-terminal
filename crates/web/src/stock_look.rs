//! What one look says of a stock, for whoever only watches it.

/// Prices are decimals in text, each there only while it is fresh by its own time. With none of
/// them there is no price of now.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StockLook {
    pub ask: Option<String>,
    pub bid: Option<String>,
    pub last: Option<String>,
    /// When `last` traded: one trade seen in two looks is still one trade.
    pub last_ms: Option<i64>,
    /// The time of the bid and ask, or of the trade where there is neither.
    pub at_ms: i64,
    pub src: &'static str,
    /// The price can be trusted alone.
    pub sure: bool,
    /// Bid and ask are far apart, so it is trusted for its last trade.
    pub wide: bool,
    /// An ask near enough to the bid that a stop may go by it, also without a trade.
    pub offer: Option<String>,
    /// A source answered, if only that it has no price of now.
    pub answered: bool,
    /// The close of the trading day before the one going on.
    pub prev_close: Option<String>,
    /// Words when it cannot trade now, and when that began.
    pub halted: Option<String>,
    pub halted_ms: Option<i64>,
    /// Words when it is not known whether it can. Ask this first.
    pub halts_unread: Option<String>,
}
