mod support;

use qtmath::json::{Map, Number, Value, parse};
use qtmath::maths::backtest::EquityPoint;
use qtmath::maths::{Candle, JsVal, MathsError, NoCustoms, quant};
use std::collections::BTreeMap;
use support::{
    Kind, candle, candles_from_json, canon_diff, run_strategy_cases, to_canon, uses_custom,
};

fn num(v: &Value) -> f64 {
    let s = v
        .as_str()
        .unwrap_or_else(|| panic!("a number argument, got {v}"));
    f64::from_bits(u64::from_str_radix(s.strip_prefix('#').expect("#hex"), 16).expect("hex bits"))
}
fn nums(v: &Value) -> Vec<f64> {
    v.as_array()
        .expect("an array of numbers")
        .iter()
        .map(num)
        .collect()
}
fn json(v: &Value) -> Value {
    match v {
        Value::String(s) if s.starts_with('#') => {
            let x = num(v);
            if x.fract() == 0.0
                && x.abs() < 9007199254740992.0
                && !(x == 0.0 && x.is_sign_negative())
            {
                Value::from(x as i64)
            } else {
                Value::Number(Number::from_f64(x).expect("a finite number in a JSON argument"))
            }
        }
        Value::Array(a) => Value::Array(a.iter().map(json).collect()),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, x)| (k.clone(), json(x)))
                .collect::<Map<String, Value>>(),
        ),
        other => other.clone(),
    }
}

fn rust_answer(f: &str, args: &[Value]) -> Result<String, String> {
    let env = NoCustoms;
    let arg = |i: usize| args.get(i);
    let canon = |v: JsVal| -> Result<String, String> { Ok(to_canon(&v)) };
    let fb = |e: MathsError| match e {
        MathsError::Fallback(why) => Err(why),
        other => Ok(format!("throws:{other}")),
    };
    match f {
        "const" => canon(JsVal::Num(match args[0].as_str().unwrap() {
            "SQRT2" => std::f64::consts::SQRT_2,
            "E" => std::f64::consts::E,
            other => panic!("constant {other}"),
        })),
        "normCdf" => canon(JsVal::Num(quant::norm_cdf(num(&args[0])))),
        "normInv" => canon(JsVal::Num(quant::norm_inv(num(&args[0])))),
        "moments" => canon(quant::moments(&nums(&args[0])).to_val()),
        "sharpe" => canon(quant::sharpe(&nums(&args[0])).into()),
        "psr" => canon(quant::psr(&nums(&args[0]), arg(1).map(num).unwrap_or(0.0)).into()),
        "expectedMaxSharpe" => canon(JsVal::Num(quant::expected_max_sharpe(
            num(&args[0]),
            num(&args[1]),
        ))),
        "pbo" => {
            let m: Vec<Vec<f64>> = args[0].as_array().unwrap().iter().map(nums).collect();
            let blocks = arg(1).map(|b| num(b) as usize).unwrap_or(8);
            match quant::pbo(&m, blocks) {
                Ok(p) => canon(p.map(|p| p.to_val()).unwrap_or(JsVal::Null)),
                Err(e) => fb(e),
            }
        }
        "monteCarlo" => {
            let runs = arg(1).map(num).unwrap_or(2000.0);
            let seed = arg(2).map(num).unwrap_or(7.0);
            match quant::monte_carlo(&nums(&args[0]), runs, seed) {
                Ok(o) => canon(o.map(JsVal::Obj).unwrap_or(JsVal::Null)),
                Err(e) => fb(e),
            }
        }
        "rng" => {
            let mut r = quant::rng(num(&args[0]));
            let n = num(&args[1]) as usize;
            canon(JsVal::Nums((0..n).map(|_| r.next()).collect()))
        }
        "perBar" => {
            let eq: Vec<EquityPoint> = args[0]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| EquityPoint {
                    time: num(&p["time"]),
                    value: num(&p["value"]),
                })
                .collect();
            canon(JsVal::Nums(quant::per_bar(&eq)))
        }
        "periodsPerYear" => {
            let bars: Vec<Candle> = json(&args[0])
                .as_array()
                .expect("bars")
                .iter()
                .map(|b| candle(b).expect("a bar"))
                .collect();
            canon(JsVal::Num(quant::periods_per_year(&bars)))
        }
        "tunables" => match quant::tunables(&json(&args[0]), &env) {
            Ok(t) => canon(JsVal::Arr(t.iter().map(|t| t.to_val()).collect())),
            Err(e) => fb(e),
        },
        "withParams" => {
            let settings: Vec<(String, String, f64)> = args[1]
                .as_array()
                .unwrap()
                .iter()
                .map(|s| {
                    (
                        s["key"].as_str().unwrap().to_string(),
                        s["param"].as_str().unwrap().to_string(),
                        num(&s["value"]),
                    )
                })
                .collect();
            let refs: Vec<(&str, &str, f64)> = settings
                .iter()
                .map(|(k, p, v)| (k.as_str(), p.as_str(), *v))
                .collect();
            match quant::with_params(&json(&args[0]), &refs) {
                Ok(v) => canon(JsVal::from_json(&v)),
                Err(e) => fb(e),
            }
        }
        other => panic!("no Rust function for {other}"),
    }
}

#[test]
fn pure_functions_match_node() {
    let node = parse(include_str!("vectors/maths/quant-pure.json")).expect("quant-pure.json");
    let node = node.as_array().expect("a list of cases");
    let mut tally: BTreeMap<String, (usize, usize, usize, usize)> = BTreeMap::new();
    let mut problems: Vec<String> = vec![];
    for (i, n) in node.iter().enumerate() {
        let f = n["fn"].as_str().unwrap();
        let t = tally.entry(f.to_string()).or_default();
        t.0 += 1;
        let label = format!(
            "#{i} {f}({})",
            qtmath::jsjson::stringify(&n["args"])
                .chars()
                .take(160)
                .collect::<String>()
        );
        if uses_custom(&n["args"]) {
            t.3 += 1;
            continue;
        }
        let expect_refusal = n["fb"].as_bool().unwrap_or(false);
        let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            rust_answer(f, n["args"].as_array().unwrap())
        }));
        let Ok(r) = r else {
            problems.push(format!("{label}: panicked"));
            continue;
        };
        let mine = match (r, expect_refusal) {
            (Err(_), true) => {
                t.2 += 1;
                continue;
            }
            (Ok(_), true) => {
                problems.push(format!("{label}: expected a refusal, the port answered"));
                continue;
            }
            (Err(why), false) => {
                problems.push(format!("{label}: unexpected refusal: {why}"));
                continue;
            }
            (Ok(text), false) => text,
        };
        let node_out = n["out"].as_str().unwrap();
        if mine == node_out {
            t.1 += 1;
        } else {
            let d = canon_diff(&mine, node_out);
            problems.push(format!(
                "{label}: differs from Node: {:?}; Rust {} Node {}",
                d,
                &mine[..mine.len().min(200)],
                &node_out[..node_out.len().min(200)]
            ));
        }
    }
    let mut report = String::new();
    for (f, (cases, same, refused, skipped)) in &tally {
        report.push_str(&format!("\n  {f}: {cases} cases: {same} same as Node, {refused} refused as expected, {skipped} skipped (custom JavaScript indicator)"));
    }
    eprintln!("pure functions:{report}");
    for p in problems.iter().take(40) {
        eprintln!("  PROBLEM {p}");
    }
    assert!(
        problems.is_empty(),
        "{} problems (first: {})",
        problems.len(),
        problems[0]
    );
    assert!(
        tally.values().map(|t| t.1).sum::<usize>() > 1500,
        "the cases ran"
    );
}

#[test]
fn quant_checks_match_node() {
    let report = run_strategy_cases("quant", Kind::Quant);
    println!("quantChecks: {}", report.summary());
    report.assert_clean();
}

#[test]
fn monte_carlo_and_pbo_refuse_unbounded_arguments() {
    fn fb<T>(r: Result<T, MathsError>) -> bool {
        matches!(r, Err(MathsError::Fallback(_)))
    }
    let pcts = [0.0; 5];
    assert!(fb(quant::monte_carlo(&pcts, f64::INFINITY, 7.0)));
    assert!(fb(quant::monte_carlo(&pcts, f64::NAN, 7.0)));
    assert!(fb(quant::monte_carlo(&pcts, 1e12, 7.0)));
    assert!(fb(quant::monte_carlo(&vec![0.0; 100_000], 100_000.0, 7.0)));
    assert!(quant::monte_carlo(&pcts, 2000.0, 7.0).unwrap().is_some());
    let m = vec![vec![0.0; 64 * 5]; 3];
    assert!(fb(quant::pbo(&m, 64)));
    assert!(fb(quant::pbo(&m, quant::MAX_PBO_BLOCKS + 1)));
    assert!(quant::pbo(&m, 8).is_ok());
}

#[test]
fn bars_from_json() {
    let bars = candles_from_json(r#"[{"time":1,"open":2,"high":3.5,"low":1,"close":null},{"time":2,"open":0.1,"high":0.3,"low":0.1,"close":0.2,"volume":7}]"#).unwrap();
    assert_eq!(bars.len(), 2);
    assert!(bars[0].close.is_nan() && bars[0].volume == 0.0);
    assert_eq!(bars[1].high, 0.3);
    assert!(candles_from_json(r#"[{"time":1}]"#).is_err());
    assert!(candles_from_json(r#"[{"time":1,"open":"2","high":3,"low":1,"close":2}]"#).is_err());
}

#[test]
fn canon_writer() {
    let mut o = qtmath::maths::Obj::new();
    o.set("value", vec![f64::NAN, 1.5, -0.0, f64::INFINITY]);
    o.set("flags", vec![true, false]);
    o.set("10", 1.0);
    o.set("2", "x");
    o.set("skip", JsVal::Undef);
    o.set(
        "mixed",
        vec![
            JsVal::Undef,
            JsVal::Null,
            JsVal::Str("a\"b".into()),
            JsVal::Num(f64::NAN),
        ],
    );
    let v = JsVal::Obj(o);
    assert_eq!(
        to_canon(&v),
        r##"{"2":"x","10":#3ff0000000000000,"value":[#NaN,#3ff8000000000000,#8000000000000000,#7ff0000000000000],"flags":[true,false],"mixed":[#NaN,null,"a\"b",#NaN]}"##
    );
}

#[test]
fn canon_diff_counts_numbers() {
    let a = r##"{"v":[#NaN,#3ff0000000000000,#4000000000000000],"s":"#x"}"##;
    assert_eq!(canon_diff(a, a).differing, 0);
    let b = r##"{"v":[#NaN,#3ff0000000000001,#4000000000000000],"s":"#x"}"##;
    let d = canon_diff(a, b);
    assert_eq!(
        (d.numbers, d.differing, d.structure.is_none()),
        (3, 1, true)
    );
    assert!(d.max_rel < 1e-15 && d.max_rel > 0.0);
    let c = r##"{"v":[#NaN,#3ff0000000000000],"s":"#x"}"##;
    assert!(canon_diff(a, c).structure.is_some());
    let d = canon_diff(r##"[#3ff0000000000000]"##, r##"[#7ff0000000000000]"##);
    assert_eq!((d.differing, d.max_rel), (1, f64::INFINITY));
}
