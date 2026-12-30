use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    Pause,
    BooksMismatch,
    ModeMismatch,
    AutonomyAlerts,
    AwaitingApproval,
    Excluded,
    OverOrderLimit,
    OverDayLimit,
    NoMoney,
    NoShares,
    WorkingOrder,
    PreviewFailed,
    MarketClosed,
}

impl SkipReason {
    pub const ALL: [SkipReason; 13] = [
        SkipReason::Pause,
        SkipReason::BooksMismatch,
        SkipReason::ModeMismatch,
        SkipReason::AutonomyAlerts,
        SkipReason::AwaitingApproval,
        SkipReason::Excluded,
        SkipReason::OverOrderLimit,
        SkipReason::OverDayLimit,
        SkipReason::NoMoney,
        SkipReason::NoShares,
        SkipReason::WorkingOrder,
        SkipReason::PreviewFailed,
        SkipReason::MarketClosed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SkipReason::Pause => "pause",
            SkipReason::BooksMismatch => "books_mismatch",
            SkipReason::ModeMismatch => "mode_mismatch",
            SkipReason::AutonomyAlerts => "autonomy_alerts",
            SkipReason::AwaitingApproval => "awaiting_approval",
            SkipReason::Excluded => "excluded",
            SkipReason::OverOrderLimit => "over_order_limit",
            SkipReason::OverDayLimit => "over_day_limit",
            SkipReason::NoMoney => "no_money",
            SkipReason::NoShares => "no_shares",
            SkipReason::WorkingOrder => "working_order",
            SkipReason::PreviewFailed => "preview_failed",
            SkipReason::MarketClosed => "market_closed",
        }
    }
}

impl std::fmt::Display for SkipReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}
