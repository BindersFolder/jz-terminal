use qtmath::json::{Value, parse};
use qtmath::maths::jsnum;

fn bits(v: &Value) -> f64 {
    f64::from_bits(u64::from_str_radix(v.as_str().unwrap(), 16).unwrap())
}
fn same(a: f64, b: f64) -> bool {
    (a.is_nan() && b.is_nan()) || a.to_bits() == b.to_bits()
}

#[test]
fn math_functions_match_node_bit_for_bit() {
    let v: Value = parse(include_str!("vectors/jsnum.json")).unwrap();
    let xs: Vec<f64> = v["xs"].as_array().unwrap().iter().map(bits).collect();
    let mut report = vec![];
    let mut check = |name: &str, f: &dyn Fn(f64) -> f64, args: &[f64]| {
        let want = v[name].as_array().unwrap();
        let mut bad = 0;
        let mut worst = 0.0f64;
        let mut first = None;
        for (i, &x) in args.iter().enumerate() {
            let (got, exp) = (f(x), bits(&want[i]));
            if !same(got, exp) {
                bad += 1;
                worst = worst.max(((got - exp) / exp).abs());
                first.get_or_insert((x, got, exp));
            }
        }
        report.push(format!(
            "{name}: {bad} of {} differ, worst relative {worst:e}, first {first:?}",
            args.len()
        ));
        bad
    };
    let acos_args: Vec<f64> = v["acosArg"].as_array().unwrap().iter().map(bits).collect();
    let mut bad = 0;
    bad += check("log", &jsnum::log, &xs);
    bad += check("log10", &jsnum::log10, &xs);
    bad += check("exp", &jsnum::exp, &xs);
    bad += check("acos", &jsnum::acos, &acos_args);
    bad += check("round", &jsnum::round, &xs);
    bad += check("sign", &jsnum::sign, &xs);
    let mut pow_bad = 0;
    let mut pow_first = None;
    for row in v["pow"].as_array().unwrap() {
        let (a, b, want) = (bits(&row[0]), bits(&row[1]), bits(&row[2]));
        let got = jsnum::pow(a, b);
        if !same(got, want) {
            pow_bad += 1;
            pow_first.get_or_insert((a, b, got, want));
        }
    }
    report.push(format!(
        "pow: {pow_bad} of {} differ, first {pow_first:?}",
        v["pow"].as_array().unwrap().len()
    ));
    for (i, x) in xs.iter().enumerate() {
        assert_eq!(
            jsnum::to_string(*x),
            v["str"][i].as_str().unwrap(),
            "String({x:e})"
        );
        assert_eq!(
            jsnum::to_uint32(bits(&v["u32Arg"][i])) as u64,
            v["u32"][i].as_u64().unwrap(),
            ">>> 0 of {x:e} * 1000003"
        );
    }
    eprintln!("{}", report.join("\n"));
    assert_eq!(bad + pow_bad, 0, "\n{}", report.join("\n"));
}

#[test]
fn to_fixed_matches_node() {
    let v: Value = parse(include_str!("vectors/jsnum.json")).unwrap();
    for row in v["fixed"].as_array().unwrap() {
        let x = bits(&row[0]);
        for d in 0..4 {
            assert_eq!(
                jsnum::to_fixed(x, d),
                row[1][d].as_str().unwrap(),
                "({x:e}).toFixed({d})"
            );
        }
    }
}
