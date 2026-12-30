mod support;

use qtmath::json::{Value, parse};
use qtmath::maths::backtest::Conditions;
use qtmath::maths::{MathsError, NoCustoms};
use support::{Kind, bar_set, run_strategy_cases};

fn json(text: &str) -> Value {
    parse(text).unwrap()
}

#[test]
fn backtests_match_node() {
    let report = run_strategy_cases("backtest", Kind::Backtest);
    println!("backtest: {}", report.summary());
    report.assert_clean();
}

#[test]
fn condition_fn_indicators_argument() {
    let bars = bar_set("short-30");
    let env = NoCustoms;
    for ok in [
        None,
        Some(Value::Null),
        Some(json("false")),
        Some(json("{}")),
    ] {
        let mut c = Conditions::new(&bars, ok.as_ref(), &env).expect("answers");
        assert_eq!(
            c.rule(&json(r#"{ "left": "close", "op": ">", "right": 0 }"#))
                .unwrap()
                .test(3),
            Ok(true)
        );
        assert_eq!(
            c.rule(&json(r#"{ "left": "x", "op": ">", "right": 0 }"#))
                .err(),
            Some(MathsError::Thrown(
                "Unknown operand \"x\". Define it under indicators or use a price field or number."
                    .into()
            ))
        );
    }
    for bad in ["0", r#""""#, "true", "[]", r#""ema""#, "3"].map(json) {
        assert!(
            matches!(
                Conditions::new(&bars, Some(&bad), &env),
                Err(MathsError::Fallback(_))
            ),
            "{bad}"
        );
    }
}
