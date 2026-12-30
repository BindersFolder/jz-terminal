use anyhow::{Context, Result, bail};
use backtest::Window;
use backtest::bot1::Ctx;
use backtest::out::write_json;
use backtest::repick::{RepickSettings, repick};
use chrono::NaiveDate;

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let as_of: NaiveDate = match args.as_slice() {
        [_, flag, d] if flag == "--as-of" => d.parse().context("date as YYYY-MM-DD")?,
        _ => bail!("usage: bot1_repick --as-of YYYY-MM-DD"),
    };
    let ctx = Ctx::load()?;
    let w = &ctx.settings.research.windows;
    let window = if as_of <= w.training.end {
        Window::Training
    } else if as_of <= w.gate_test.end {
        Window::GateTest
    } else if as_of <= w.locked_test.end {
        bail!(
            "{as_of} is inside the locked test, which was read once; see results/repick/ for the saved quarterly rosters"
        );
    } else {
        bail!(
            "{as_of} is after the research end date: live bars (data/live_prices.parquet) come with the bot in Prompt 8"
        );
    };
    let sleeves = ctx.settings.research.sleeve_tickers()?;
    let read: Vec<&str> = sleeves.iter().map(String::as_str).collect();
    let data = ctx.store.read(window, &read)?;
    let r = repick(
        &data.series,
        data.unlock,
        &sleeves,
        as_of,
        &ctx.sleeve_cfg(),
        &RepickSettings::default(),
    )?;
    write_json(&ctx.path(&format!("results/repick/{as_of}.json")), &r)?;
    println!("roster as of {as_of}:");
    for (n, _) in &r.roster {
        println!("  {n}");
    }
    if r.roster.is_empty() {
        println!("  (empty)");
    }
    Ok(())
}
