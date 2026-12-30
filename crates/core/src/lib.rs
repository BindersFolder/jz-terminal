pub mod bars;
pub mod costs;
pub mod envfile;
pub mod exclusions;
pub mod live;
pub mod live_login;
pub mod secrets;
pub mod settings;
pub mod side;
pub mod skip;
pub mod version;

pub use bars::Bar;
pub use costs::CostModel;
pub use exclusions::{ExclusionItem, Exclusions};
pub use live::{LiveSwitch, account_fits};
pub use secrets::Env;
pub use settings::{
    Autonomy, Borrow, Bot1AiSystem, Bot1Core, Bot1Cost, Bot1Research, Bot1Sleeve, Bot1System,
    Funding, Limits, Mode, ModeAutonomy, ResearchSettings, ScreenOverrides, Settings,
    SystemSettings, WindowDates,
};
pub use side::Side;
pub use skip::SkipReason;
pub use version::{canonical_json, version_id};

/// IBKR switched off by hand: the IBKR_OFF file in the station's folder.
pub fn ibkr_off(root: &std::path::Path) -> bool {
    root.join("IBKR_OFF").exists()
}
