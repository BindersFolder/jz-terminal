mod support;

const IDS: [&str; 21] = [
    "elder",
    "bop",
    "rvgi",
    "dmi",
    "adx",
    "aroon",
    "vortex",
    "chop",
    "chopzone",
    "trendstrength",
    "mass",
    "psar",
    "supertrend",
    "vstop",
    "cks",
    "ichimoku",
    "alligator",
    "pivots",
    "pdhl",
    "pivotshl",
    "zigzag",
];

#[test]
fn trend_match_node() {
    let report = support::run_indicator_cases("trend");
    println!("trend: {}", report.summary());
    report.assert_clean();
}

#[test]
fn every_trend_id_has_a_calc() {
    for id in IDS {
        assert!(
            qtmath::maths::registry::builtin(id).unwrap().calc.is_some(),
            "{id}"
        );
    }
    let cases = support::read_json(&support::vectors().join("cases-trend.json"));
    for id in IDS {
        assert!(
            cases["cases"][id].as_array().is_some_and(|c| !c.is_empty()),
            "{id} has cases"
        );
    }
}
