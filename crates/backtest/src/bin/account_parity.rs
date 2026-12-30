use anyhow::{Context, Result, bail};
use backtest::Window;
use backtest::account::{AccountSpec, account_market, run_account};
use backtest::bot1::Ctx;
use station_core::Funding;

const FINAL_VERSION: &str = "346add8c0c87020a";
const CANDIDATE_TICKERS: &[&str] = &["XLC", "XLY", "XLF"];

fn main() -> Result<()> {
    let ctx = Ctx::load()?;
    let saved: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(ctx.path("results/bot1/05_account/before_locked.json"))
            .context("results/bot1/05_account/before_locked.json")?,
    )?;
    let spec: AccountSpec = serde_json::from_value(saved["spec"].clone())?;
    if spec.version_id()? != FINAL_VERSION {
        bail!("the saved spec's version id is {}", spec.version_id()?);
    }
    let mut other = spec.clone();
    other.funding = match spec.funding {
        Funding::Inside => Funding::OnTop,
        Funding::OnTop => Funding::Inside,
    };
    let mut core_alone = spec.clone();
    core_alone.sleeves.clear();
    core_alone.funding = Funding::Inside;

    let mut sig = vec![spec.engine.clone(), spec.safe.clone()];
    sig.extend(CANDIDATE_TICKERS.iter().map(|t| t.to_string()));
    sig.sort();
    sig.dedup();
    sig.push(ctx.bot1.market.clone());
    let (_, held) = spec.tickers();
    let read: Vec<&str> = sig.iter().chain(&held).map(String::as_str).collect();
    let s: Vec<&str> = sig.iter().map(String::as_str).collect();
    let h: Vec<&str> = held.iter().map(String::as_str).collect();

    let mut bad = 0;
    for (wname, window) in [
        ("training", Window::Training),
        ("gate_test", Window::GateTest),
    ] {
        let data = ctx.store.read(window, &read)?;
        let m = account_market(&data, &s, &h)?;
        for (label, sp) in [
            ("final", &spec),
            ("other_funding", &other),
            ("core_alone", &core_alone),
        ] {
            let run = run_account(sp, &m)?;
            let now = serde_json::to_string_pretty(&run)? + "\n";
            let file = format!("results/bot1/05_account/runs/{wname}_{label}.json");
            let then = std::fs::read_to_string(ctx.path(&file)).context(file.clone())?;
            let same = now == then;
            if !same {
                bad += 1;
            }
            println!(
                "{file}: {} (version {}, {} orders, last equity {:.4})",
                if same { "same" } else { "DIFFERENT" },
                run.version_id,
                run.orders.len(),
                run.equity.last().copied().unwrap_or(f64::NAN)
            );
        }
    }
    if bad > 0 {
        bail!("{bad} runs differ from the saved files");
    }
    println!("all 6 runs match the saved files byte for byte");
    Ok(())
}
