mod support;

const IDS: [&str; 17] = [
    "volume",
    "obv",
    "cmf",
    "ad",
    "chaikinosc",
    "pvt",
    "eom",
    "efi",
    "kvo",
    "volosc",
    "netvol",
    "markov",
    "vpvr",
    "svp",
    "frvp",
    "patterns",
    "fractals",
];

#[test]
fn volume_match_node() {
    let report = support::run_indicator_cases("volume");
    println!("volume: {}", report.summary());
    report.assert_clean();
}

#[test]
fn every_volume_id_has_a_calc() {
    for id in IDS {
        assert!(
            qtmath::maths::registry::builtin(id).unwrap().calc.is_some(),
            "{id}"
        );
    }
    let cases = support::read_json(&support::vectors().join("cases-volume.json"));
    for id in IDS {
        assert!(
            cases["cases"][id].as_array().is_some_and(|c| !c.is_empty()),
            "{id} has cases"
        );
    }
}
