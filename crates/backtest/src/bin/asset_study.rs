use anyhow::Result;
use backtest::labels::LabelSettings;
use backtest::out::{num, pct, pct_opt, ratio, root, write_csv, write_json, write_text};
use backtest::study::study;
use backtest::{PriceStore, Window};
use station_core::Settings;

fn main() -> Result<()> {
    let root = root();
    let settings = Settings::load(&root)?;
    let r = &settings.research;
    let bot1 = r.bot1()?;
    let store = PriceStore::open(&settings);
    let tickers: Vec<&str> = r.study_tickers.iter().map(String::as_str).collect();
    let data = store.read(Window::Training, &tickers)?;
    let labels = LabelSettings::standard(data.dates);
    let st = study(
        &data.series,
        &r.study_tickers,
        &bot1.market,
        &bot1.cash,
        &labels,
    );

    let header = [
        "version_id",
        "ticker",
        "type",
        "labels",
        "market_days",
        "return_per_year",
        "volatility",
        "max_drawdown",
        "uptrend_share",
        "return_uptrend_days",
        "return_downtrend_days",
        "trend_gap",
        "keeps_going_excess",
        "keeps_going_events",
        "snaps_back_excess",
        "snaps_back_events",
        "snaps_back_below_line_excess",
        "snaps_back_below_line_events",
        "correlation_with_market",
        "return_on_market_downtrend_days",
        "cash_return_on_market_downtrend_days",
        "calm_day_move",
        "wild_day_move",
        "line",
    ];
    let rows: Vec<Vec<String>> = st
        .profiles
        .iter()
        .map(|p| {
            vec![
                st.version_id.clone(),
                p.ticker.clone(),
                p.kind.clone(),
                p.labels.join("; "),
                p.market_days.to_string(),
                p.return_per_year.to_string(),
                p.volatility.to_string(),
                p.max_drawdown.to_string(),
                p.uptrend_share.to_string(),
                num(p.return_uptrend),
                num(p.return_downtrend),
                num(p.trend_gap),
                num(p.keeps_going.excess),
                p.keeps_going.events.to_string(),
                num(p.snaps_back.excess),
                p.snaps_back.events.to_string(),
                num(p.snaps_back_below_line.excess),
                p.snaps_back_below_line.events.to_string(),
                num(p.correlation_with_market),
                num(p.holds_up.return_on_market_downtrend),
                num(p.holds_up.cash_return_on_market_downtrend),
                num(p.calm_move),
                num(p.wild_move),
                p.line.clone(),
            ]
        })
        .collect();
    write_csv(&root.join("results/asset_profiles.csv"), &header, &rows)?;

    let sec = root.join("results/bot1/01_assets");
    let order = [
        "stock indices",
        "sectors",
        "bonds",
        "cash",
        "metals",
        "commodities",
        "crypto",
    ];
    let mut grouped = rows.clone();
    grouped.sort_by_key(|r| {
        (
            order.iter().position(|o| *o == r[2]).unwrap_or(99),
            r[1].clone(),
        )
    });
    write_csv(&sec.join("table.csv"), &header, &grouped)?;
    let mut ch = vec!["ticker"];
    ch.extend(r.study_tickers.iter().map(String::as_str));
    let crows: Vec<Vec<String>> = r
        .study_tickers
        .iter()
        .map(|a| {
            let mut row = vec![a.clone()];
            row.extend(r.study_tickers.iter().map(|b| num(st.correlation[a][b])));
            row
        })
        .collect();
    write_csv(&sec.join("correlation.csv"), &ch, &crows)?;
    write_json(&sec.join("study.json"), &st)?;

    let count = |l: &str| {
        st.profiles
            .iter()
            .filter(|p| p.labels.iter().any(|x| x == l))
            .count()
    };
    let mut md = format!(
        "# How each asset moves (Bot 1 Prompt 1)\n\n\
         Training window {} to {}, read through the price guard; nothing after it was read. \
         Version id `{}`. Every number traces to results/asset_profiles.csv, one row per ticker \
         (the ticker column is the row key).\n\n\
         This study makes no trades, so there are no double-cost figures and no funnel stage.\n\n\
         Measures are on the market ticker's ({}) days. Labels use each ticker's own bars, so \
         BTC-USD's events count its weekend bars.\n\n",
        st.window.start, st.window.end, st.version_id, bot1.market
    );
    for label in ["KEEPS GOING", "SNAPS BACK", "HOLDS UP"] {
        md.push_str(&format!("## {label}\n\n"));
        let mut any = false;
        for p in st
            .profiles
            .iter()
            .filter(|p| p.labels.iter().any(|x| x == label))
        {
            md.push_str(&format!("- {}\n", p.line));
            any = true;
        }
        if !any {
            md.push_str("- none\n");
        }
        md.push('\n');
    }
    md.push_str("## No label\n\n");
    for p in st.profiles.iter().filter(|p| p.labels.is_empty()) {
        md.push_str(&format!("- {}\n", p.line));
    }
    md.push_str("\n## Key numbers\n\n| ticker | type | labels | return/yr | vol | max DD | trend gap | keeps going (n) | snaps back (n) | corr | return on market down days |\n|---|---|---|---|---|---|---|---|---|---|---|\n");
    for p in &st.profiles {
        md.push_str(&format!(
            "| {} | {} | {} | {}% | {}% | {}% | {}% | {}% ({}) | {}% ({}) | {} | {}% |\n",
            p.ticker,
            p.kind,
            p.labels.join(", "),
            pct(p.return_per_year),
            pct(p.volatility),
            pct(p.max_drawdown),
            pct_opt(p.trend_gap),
            pct_opt(p.keeps_going.excess),
            p.keeps_going.events,
            pct_opt(p.snaps_back.excess),
            p.snaps_back.events,
            ratio(p.correlation_with_market),
            pct_opt(p.holds_up.return_on_market_downtrend),
        ));
    }
    write_text(&root.join("reports/asset_study.md"), &md)?;

    for p in &st.profiles {
        println!("{}", p.line);
    }
    println!("version id {}", st.version_id);
    println!(
        "FINGERPRINT P1: tickers={}, keeps going={}, snaps back={}, holds up={}",
        st.profiles.len(),
        count("KEEPS GOING"),
        count("SNAPS BACK"),
        count("HOLDS UP")
    );
    Ok(())
}
