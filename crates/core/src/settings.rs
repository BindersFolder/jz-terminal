use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};

use crate::costs::CostModel;
use crate::exclusions::Exclusions;
use crate::live::{LiveSwitch, read_live_file};
use crate::secrets::Env;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Paper,
    Live,
}

impl Mode {
    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Paper => "paper",
            Mode::Live => "live",
        }
    }
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Limits {
    pub per_order: f64,
    pub per_day: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaudeMoney {
    OwnBook,
    SharedPool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Autonomy {
    Auto,
    Alerts,
    Approve,
}

impl Autonomy {
    pub fn as_str(self) -> &'static str {
        match self {
            Autonomy::Auto => "auto",
            Autonomy::Alerts => "alerts",
            Autonomy::Approve => "approve",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct ModeAutonomy {
    pub paper: Autonomy,
    pub live: Autonomy,
}

#[derive(Debug, Clone, Deserialize)]
pub struct SystemSettings {
    pub mode: Mode,
    pub claude_money: ClaudeMoney,
    pub autonomy: BTreeMap<String, ModeAutonomy>,
    pub paper_money: BTreeMap<String, f64>,
    #[serde(default)]
    pub limits: BTreeMap<String, Limits>,
    #[serde(default)]
    pub borrow: BTreeMap<String, Borrow>,
    #[serde(default)]
    pub bot1: Option<Bot1System>,
    #[serde(default)]
    pub bot1_ai: Option<Bot1AiSystem>,
    #[serde(default)]
    pub moomoo: Option<MoomooSettings>,
    #[serde(default)]
    pub moomoo_trade: Option<MoomooSettings>,
    #[serde(default)]
    pub price_history: Option<PriceHistorySettings>,
}

/// The folder of recorded futures prices for Replay (default ~/datasets/price-history).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PriceHistorySettings {
    #[serde(default)]
    pub dir: Option<PathBuf>,
}

/// A Moomoo key folder: market data's AppKey (default ~/moomoo-key), or, under `moomoo_trade`,
/// the folder that holds the trade keys' paper/ and live/ (default ~/moomoo-trade-key).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoomooSettings {
    #[serde(default)]
    pub key_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Borrow {
    SleeveSlots,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Bot1AiSystem {
    pub rules: String,
    pub ai_layer: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Bot1Core {
    pub engine: String,
    pub safe: String,
    pub line_days: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Funding {
    OnTop,
    Inside,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize, Serialize)]
pub struct Bot1Cost {
    pub slippage: f64,
    pub per_share: f64,
    pub min_per_order: f64,
    pub max_share_of_trade: f64,
}

impl Bot1Cost {
    pub fn model(&self) -> CostModel {
        CostModel {
            slippage_pct: self.slippage * 100.0,
            per_share: self.per_share,
            min_commission: self.min_per_order,
            max_commission_pct: self.max_share_of_trade * 100.0,
            multiplier: 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Bot1Sleeve {
    pub name: String,
    pub ticker: String,
    pub family: String,
    pub enabled: bool,
    #[serde(flatten)]
    pub params: BTreeMap<String, f64>,
}

#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct Bot1System {
    pub core: Bot1Core,
    pub funding: Option<Funding>,
    pub slot: Option<f64>,
    pub margin_rate: Option<f64>,
    pub size_rule: Option<bool>,
    pub ai_layer: Option<bool>,
    pub cash: Option<String>,
    #[serde(default)]
    pub trade_as: BTreeMap<String, String>,
    pub starting_money: Option<f64>,
    pub live_money: Option<f64>,
    pub cost: Option<Bot1Cost>,
    #[serde(default)]
    pub sleeves: Vec<Bot1Sleeve>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct WindowDates {
    pub start: NaiveDate,
    pub end: NaiveDate,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DataSettings {
    pub file: PathBuf,
    pub start: NaiveDate,
    pub end: NaiveDate,
}

#[derive(Debug, Clone, Deserialize)]
pub struct Windows {
    pub training: WindowDates,
    pub gate_test: WindowDates,
    pub locked_test: WindowDates,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Bot1Research {
    pub market: String,
    pub cash: String,
    pub engine_candidates: Vec<String>,
    pub safe_candidates: Vec<String>,
    pub never_traded: Vec<String>,
    pub trade_as: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ResearchSettings {
    pub data: DataSettings,
    pub windows: Windows,
    pub access_log: PathBuf,
    pub study_tickers: Vec<String>,
    pub costs: CostModel,
    pub slot_fraction: f64,
    #[serde(default)]
    pub bot1: Option<Bot1Research>,
}

const BUILT_IN_RESEARCH: &str = include_str!("../../../config/research.yaml");

impl ResearchSettings {
    pub fn read(root: &Path) -> Result<Self> {
        let r: Self = read_yaml(&root.join("config/research.yaml"))?;
        r.check()?;
        Ok(r)
    }

    /// Research alone goes by this file, and it reads the file itself: a slip in it must not keep
    /// the whole program down.
    fn read_or_built_in(root: &Path) -> Result<Self> {
        Self::read(root)
            .or_else(|_| serde_yaml::from_str(BUILT_IN_RESEARCH).context("built-in research"))
    }

    pub fn bot1(&self) -> Result<&Bot1Research> {
        self.bot1
            .as_ref()
            .context("config/research.yaml has no bot1 section")
    }

    pub fn sleeve_tickers(&self) -> Result<Vec<String>> {
        let b = self.bot1()?;
        Ok(self
            .study_tickers
            .iter()
            .filter(|t| **t != b.cash && !b.never_traded.contains(t))
            .cloned()
            .collect())
    }

    pub fn check(&self) -> Result<()> {
        let w = &self.windows;
        let ordered = self.data.start <= w.training.start
            && w.training.start <= w.training.end
            && w.training.end < w.gate_test.start
            && w.gate_test.start <= w.gate_test.end
            && w.gate_test.end < w.locked_test.start
            && w.locked_test.start <= w.locked_test.end
            && w.locked_test.end <= self.data.end;
        if !ordered {
            bail!("research windows must be in order inside the data dates");
        }
        if self.costs.multiplier != 1.0 {
            bail!("costs.multiplier is not a setting");
        }
        if self.study_tickers.iter().any(|t| t.ends_with("=F")) {
            bail!("futures tickers are not allowed in this project");
        }
        if let Some(b) = &self.bot1 {
            let all = b
                .engine_candidates
                .iter()
                .chain(&b.safe_candidates)
                .chain(&b.never_traded)
                .chain(b.trade_as.keys())
                .chain([&b.market, &b.cash]);
            for t in all {
                if !self.study_tickers.contains(t) {
                    bail!("bot1 ticker {t} is not a study ticker");
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Settings {
    pub root: PathBuf,
    pub system: SystemSettings,
    pub research: ResearchSettings,
    pub exclusions: Exclusions,
    pub env: Env,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScreenOverrides {
    #[serde(default)]
    pub limits: BTreeMap<String, Limits>,
    #[serde(default)]
    pub autonomy_paper: BTreeMap<String, Autonomy>,
    #[serde(default, skip)]
    pub autonomy_live: BTreeMap<String, Autonomy>,
    #[serde(default)]
    pub me_money: Option<f64>,
}

impl ScreenOverrides {
    pub fn path(root: &Path) -> PathBuf {
        root.join("config/limits.yaml")
    }

    pub fn load_file(root: &Path) -> Result<Self> {
        let path = Self::path(root);
        if !path.exists() {
            return Ok(Self::default());
        }
        read_yaml(&path)
    }

    pub fn from_rows<'a>(rows: impl IntoIterator<Item = (&'a str, &'a str)>) -> Result<Self> {
        let mut out = Self::default();
        for (k, v) in rows {
            if let Some(s) = k.strip_prefix("limits.") {
                out.limits.insert(
                    s.to_string(),
                    serde_json::from_str(v).with_context(|| format!("limit_settings {k}"))?,
                );
            } else if let Some(s) = k.strip_prefix("autonomy_paper.") {
                out.autonomy_paper.insert(
                    s.to_string(),
                    serde_json::from_str(v).with_context(|| format!("limit_settings {k}"))?,
                );
            } else {
                bail!("limit_settings: unknown key {k}");
            }
        }
        Ok(out)
    }

    pub fn rows_of(s: &SystemSettings) -> Vec<(String, String)> {
        let mut out = vec![];
        for (k, l) in &s.limits {
            out.push((
                format!("limits.{k}"),
                serde_json::to_string(l).expect("limits to JSON"),
            ));
        }
        for (k, a) in &s.autonomy {
            out.push((
                format!("autonomy_paper.{k}"),
                serde_json::to_string(&a.paper).expect("autonomy to JSON"),
            ));
        }
        out
    }

    pub fn apply(&self, s: &mut SystemSettings) {
        for (k, l) in &self.limits {
            s.limits.insert(k.clone(), *l);
        }
        for e in s.autonomy.values_mut() {
            e.live = Autonomy::Alerts;
        }
        for (k, a) in &self.autonomy_live {
            let e = s.autonomy.entry(k.clone()).or_insert(ModeAutonomy {
                paper: Autonomy::Alerts,
                live: Autonomy::Alerts,
            });
            e.live = *a;
        }
        for (k, a) in &self.autonomy_paper {
            let e = s.autonomy.entry(k.clone()).or_insert(ModeAutonomy {
                paper: Autonomy::Alerts,
                live: Autonomy::Alerts,
            });
            e.paper = *a;
        }
        if let Some(m) = self.me_money {
            s.paper_money.insert("me".into(), m);
        }
    }
}

impl SystemSettings {
    pub fn read(root: &Path) -> Result<Self> {
        Self::parse(
            &std::fs::read_to_string(root.join("config/system.yaml")).with_context(|| {
                format!("reading {}", root.join("config/system.yaml").display())
            })?,
        )
    }

    pub fn parse(text: &str) -> Result<Self> {
        serde_yaml::from_str(text).context("parsing config/system.yaml")
    }

    pub fn autonomy_for(&self, strategy: &str, mode: Mode) -> Autonomy {
        self.autonomy
            .get(strategy)
            .map(|a| match mode {
                Mode::Paper => a.paper,
                Mode::Live => a.live,
            })
            .unwrap_or(Autonomy::Alerts)
    }

    pub fn strategy_settings(&self, strategy: &str) -> Result<serde_json::Value> {
        let v = match strategy {
            "bot1" => serde_json::json!({ "bot1": self.bot1 }),
            "bot1_ai" => serde_json::json!({ "bot1": self.bot1, "bot1_ai": self.bot1_ai }),
            "claude" => serde_json::json!({ "claude_money": self.claude_money }),
            "me" => serde_json::json!({ "me": "manual trades from the order ticket" }),
            other => bail!("no settings section for strategy {other}"),
        };
        Ok(v)
    }

    pub fn version_of(&self, strategy: &str) -> Result<String> {
        Ok(crate::version::version_id(
            &self.strategy_settings(strategy)?,
        ))
    }
}

impl Settings {
    pub fn load(root: &Path) -> Result<Self> {
        Self::load_with(root, None, ResearchSettings::read)
    }

    pub fn load_or_last_good(
        root: &Path,
        last_good: Option<&str>,
    ) -> Result<(Self, Option<String>)> {
        let research = ResearchSettings::read_or_built_in;
        match SystemSettings::read(root) {
            Ok(_) => Ok((Self::load_with(root, None, research)?, None)),
            Err(e) => match last_good {
                Some(t) => Ok((
                    Self::load_with(root, Some(t), research)?,
                    Some(format!("{e:#}")),
                )),
                None => Err(e),
            },
        }
    }

    fn load_with(
        root: &Path,
        system_text: Option<&str>,
        research: fn(&Path) -> Result<ResearchSettings>,
    ) -> Result<Self> {
        let system = match system_text {
            Some(t) => SystemSettings::parse(t)?,
            None => SystemSettings::read(root)?,
        };
        let research = research(root)?;
        // A broken checklist never stops a start: no order uses this copy
        // (the engine reads the file, or its last good copy, at every order
        // and says so).
        let exclusions = Exclusions::load(root).unwrap_or(Exclusions { items: vec![] });
        let env = Env::load(root)?;
        Ok(Self {
            root: root.to_path_buf(),
            system,
            research,
            exclusions,
            env,
        })
    }

    pub fn live_switch(&self) -> LiveSwitch {
        let mut said = vec![];
        if read_live_file(&self.root).is_some() {
            said.push("a LIVE file exists");
        }
        if self.system.mode == Mode::Live {
            said.push("config/system.yaml says mode: live");
        }
        LiveSwitch {
            mode: Mode::Paper,
            mismatch: (!said.is_empty()).then(|| {
                format!(
                    "{}: both are retired and change nothing; paper or live is set per strategy on the Strategies page",
                    said.join(" and ")
                )
            }),
        }
    }

    pub fn bot1_slot(&self) -> Option<f64> {
        self.system
            .paper_money
            .get("bot1")
            .map(|m| m * self.research.slot_fraction)
    }
}

fn read_yaml<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    serde_yaml::from_str(&text).with_context(|| format!("parsing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    #[test]
    fn loads_project_settings() {
        let s = Settings::load(&root()).unwrap();
        assert_eq!(s.research.study_tickers.len(), 24);
        assert_eq!(s.research.costs, CostModel::ibkr_pro());
        assert_eq!(s.bot1_slot(), Some(1000.0));
        let b = s.research.bot1().unwrap();
        assert_eq!(b.market, "SPY");
        assert_eq!(b.cash, "BIL");
        assert_eq!(s.research.sleeve_tickers().unwrap().len(), 22);
        assert!(s.system.bot1.is_some());
        let ai = s.system.bot1_ai.as_ref().unwrap();
        assert_eq!((ai.rules.as_str(), ai.ai_layer), ("bot1", true));
        assert_eq!(s.system.bot1.as_ref().unwrap().ai_layer, Some(false));
        assert_eq!(s.system.paper_money.get("bot1_ai"), Some(&5000.0));
        assert!(s.system.autonomy.contains_key("bot1_ai"));
        assert_eq!(
            s.research.windows.locked_test.start,
            NaiveDate::from_ymd_opt(2025, 7, 1).unwrap()
        );
        for b in ["bot1", "bot1_ai", "claude", "me"] {
            assert!(s.system.limits.contains_key(b), "limits for {b}");
            assert_eq!(s.system.version_of(b).unwrap().len(), 16);
        }
        assert_ne!(
            s.system.version_of("bot1").unwrap(),
            s.system.version_of("bot1_ai").unwrap()
        );
        assert!(s.system.version_of("nobody").is_err());
        assert!(s.exclusions.blocking("MSFT").is_some());
        assert!(s.system.paper_money.contains_key("me"));
        assert_eq!(s.system.autonomy_for("me", Mode::Paper), Autonomy::Auto);
        assert_eq!(s.system.autonomy_for("me", Mode::Live), Autonomy::Alerts);
    }

    #[test]
    fn screen_overrides_change_only_their_fields() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        std::fs::copy(
            root().join("config/system.yaml"),
            dir.path().join("config/system.yaml"),
        )
        .unwrap();
        let before = SystemSettings::read(dir.path()).unwrap();
        std::fs::write(
            ScreenOverrides::path(dir.path()),
            "limits:\n  bot1: {per_order: 100, per_day: 200}\n",
        )
        .unwrap();
        assert_eq!(
            format!("{:?}", SystemSettings::read(dir.path()).unwrap()),
            format!("{before:?}")
        );
        let rows = [
            ("limits.bot1", r#"{"per_order":100.0,"per_day":200.0}"#),
            ("autonomy_paper.bot1", r#""alerts""#),
        ];
        let over = ScreenOverrides::from_rows(rows).unwrap();
        let mut after = before.clone();
        over.apply(&mut after);
        assert_eq!(after.limits["bot1"].per_order, 100.0);
        assert_eq!(after.limits["bot1_ai"], before.limits["bot1_ai"]);
        assert_eq!(after.autonomy_for("bot1", Mode::Paper), Autonomy::Alerts);
        assert_eq!(after.autonomy_for("bot1", Mode::Live), Autonomy::Alerts);
        assert_eq!(after.mode, before.mode);
        for b in ["bot1", "bot1_ai"] {
            assert_eq!(after.version_of(b).unwrap(), before.version_of(b).unwrap());
        }
        for bad in ["mode", "borrow.bot1", "bot1.core"] {
            assert!(ScreenOverrides::from_rows([(bad, "1")]).is_err(), "{bad}");
        }
        for bad in ["mode: live\n", "borrow: {}\n", "bot1: {}\n"] {
            std::fs::write(ScreenOverrides::path(dir.path()), bad).unwrap();
            assert!(ScreenOverrides::load_file(dir.path()).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_broken_or_missing_system_yaml_falls_back_to_the_last_good_text() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("config")).unwrap();
        for f in ["system.yaml", "research.yaml", "exclusions.yaml"] {
            std::fs::copy(
                root().join("config").join(f),
                dir.path().join("config").join(f),
            )
            .unwrap();
        }
        let good = std::fs::read_to_string(dir.path().join("config/system.yaml")).unwrap();
        let (s, why) = Settings::load_or_last_good(dir.path(), Some(&good)).unwrap();
        assert!(why.is_none());
        std::fs::write(dir.path().join("config/system.yaml"), "mode: [broken\n").unwrap();
        let (s2, why) = Settings::load_or_last_good(dir.path(), Some(&good)).unwrap();
        assert!(why.unwrap().contains("system.yaml"));
        assert_eq!(format!("{:?}", s2.system), format!("{:?}", s.system));
        std::fs::remove_file(dir.path().join("config/system.yaml")).unwrap();
        let (s3, why) = Settings::load_or_last_good(dir.path(), Some(&good)).unwrap();
        assert!(why.is_some());
        assert_eq!(format!("{:?}", s3.system), format!("{:?}", s.system));
        assert!(Settings::load_or_last_good(dir.path(), None).is_err());
        std::fs::write(dir.path().join("config/system.yaml"), &good).unwrap();
        std::fs::write(
            dir.path().join("config/exclusions.yaml"),
            "items: [broken\n",
        )
        .unwrap();
        assert!(Settings::load_or_last_good(dir.path(), None).is_ok());
    }
}
