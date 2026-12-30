use anyhow::Result;
use backtest::checks::Check;
use backtest::engine::Market;
use backtest::fake_checks::{average_trade, planted_edge, pure_noise};
use backtest::out::{pct, root, write_csv, write_json};
use backtest::{PriceStore, Window, guard};
use serde_json::json;
use station_core::Settings;
use strategies::trend::{Line, TrendSwitch};

fn main() -> Result<()> {
    let root = root();
    let (mut ec, random) = backtest::checks::run_all()?;

    let settings = Settings::load(&root)?;
    let b = settings.research.bot1()?;
    let data = PriceStore::open(&settings).read(Window::Training, &[&b.market, &b.cash])?;
    let market = Market::from_window(&data, &[&b.market, &b.cash])?;
    let (m, c) = (b.market.clone(), b.cash.clone());
    let factory = move |_: &Market| -> Box<dyn strategies::Strategy> {
        Box::new(TrendSwitch::new(&m, &c, Line::Sma(200)))
    };
    let real = guard::check(&factory, &market);
    let probe = factory(&market);
    ec.checks.push(Check {
        name: "real_signal_guard".into(),
        what: format!(
            "The trend switch ({} engine, {} safe, 200-day line) through the look-ahead guard on \
             training data. It must get through.",
            b.market, b.cash
        ),
        expected: json!({"got through": true}),
        result: match &real {
            Ok(r) => json!({"got through": true, "days checked": r.days_checked.len(),
                            "version id": probe.version_id()}),
            Err(e) => json!({"got through": false, "message": e.to_string()}),
        },
        tolerance: 0.0,
        pass: real.is_ok(),
    });
    ec.all_pass = ec.checks.iter().all(|c| c.pass);

    let path = root.join("results/engine_check.json");
    write_json(&path, &ec)?;

    let sec = root.join("results/bot1/02_engine");
    let (pc, prun) = planted_edge()?;
    let (nc, nrun) = pure_noise()?;
    for (name, run) in [("planted_edge", &prun), ("pure_noise", &nrun)] {
        let rows: Vec<Vec<String>> = run
            .dates
            .iter()
            .zip(&run.equity)
            .map(|(d, e)| vec![d.to_string(), e.to_string()])
            .collect();
        write_csv(
            &sec.join(format!("{name}_equity.csv")),
            &["date", "equity"],
            &rows,
        )?;
    }
    let rows: Vec<Vec<String>> = ec
        .checks
        .iter()
        .map(|c| {
            vec![
                c.name.clone(),
                c.expected.to_string(),
                c.result.to_string(),
                if c.pass { "pass" } else { "fail" }.into(),
            ]
        })
        .collect();
    write_csv(
        &sec.join("checks.csv"),
        &["check", "pass_range_or_expected", "result", "pass"],
        &rows,
    )?;

    for c in &ec.checks {
        println!("{:32} {}", c.name, if c.pass { "pass" } else { "FAIL" });
    }
    println!(
        "random entry: average trade {:.4}% against expected {:.4}% (tolerance {:.2}%)",
        random.mean_trade * 100.0,
        random.expected * 100.0,
        random.check.tolerance * 100.0
    );
    println!(
        "engine checks: {}",
        if ec.all_pass { "pass" } else { "FAIL" }
    );
    println!("saved results/engine_check.json and results/bot1/02_engine/");
    let pf = |c: &Check| if c.pass { "pass" } else { "fail" };
    let find = |n: &str| ec.checks.iter().find(|c| c.name == n).expect("check");
    println!(
        "FINGERPRINT P2: planted edge={}% {}, noise={}% {}, cheating signal={}, real signal={}, cost check={}",
        pct(average_trade(&prun)),
        pf(&pc),
        pct(average_trade(&nrun)),
        pf(&nc),
        if find("cheating_signal").pass {
            "stopped"
        } else {
            "not stopped"
        },
        pf(find("real_signal_guard")),
        pf(find("cost_formula")),
    );
    if !ec.all_pass {
        std::process::exit(1);
    }
    Ok(())
}
