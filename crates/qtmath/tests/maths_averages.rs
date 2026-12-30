mod support;

const IDS: [&str; 28] = [
    "sma", "ema", "wma", "vwma", "hma", "dema", "tema", "smma", "alma", "lsma", "mcginley",
    "macross", "ribbon", "guppy", "vwap", "avwap", "twap", "bb", "bbpb", "bbw", "bbtrend", "kc",
    "donchian", "envelope", "atr", "stdev", "hv", "rvi",
];

#[test]
fn averages_match_node() {
    let report = support::run_indicator_cases("averages");
    println!("averages: {}", report.summary());
    report.assert_clean();
}

#[test]
fn every_averages_id_has_a_calc() {
    for id in IDS {
        assert!(
            qtmath::maths::registry::builtin(id).unwrap().calc.is_some(),
            "{id}"
        );
    }
    let cases = support::read_json(&support::vectors().join("cases-averages.json"));
    for id in IDS {
        assert!(
            cases["cases"][id].as_array().is_some_and(|c| !c.is_empty()),
            "{id} has cases"
        );
    }
}
