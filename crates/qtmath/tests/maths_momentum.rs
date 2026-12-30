mod support;

const IDS: [&str; 23] = [
    "rsi",
    "rsibars",
    "crsi",
    "stoch",
    "stochrsi",
    "macd",
    "cci",
    "willr",
    "fisher",
    "roc",
    "mom",
    "mfi",
    "cmo",
    "rci",
    "trix",
    "ao",
    "uo",
    "tsi",
    "smiergodic",
    "ppo",
    "coppock",
    "kst",
    "dpo",
];

#[test]
fn momentum_match_node() {
    let report = support::run_indicator_cases("momentum");
    println!("momentum: {}", report.summary());
    report.assert_clean();
}

#[test]
fn every_momentum_id_has_a_calc() {
    for id in IDS {
        assert!(
            qtmath::maths::registry::builtin(id).unwrap().calc.is_some(),
            "{id}"
        );
    }
    let cases = support::read_json(&support::vectors().join("cases-momentum.json"));
    for id in IDS {
        assert!(
            cases["cases"][id].as_array().is_some_and(|c| !c.is_empty()),
            "{id} has cases"
        );
    }
}
