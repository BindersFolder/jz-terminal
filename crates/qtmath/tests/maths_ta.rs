mod support;

use qtmath::maths::{JsVal, ta};
use support::{bar_set, sha, to_canon};

fn closes(set: &str) -> Vec<f64> {
    bar_set(set).iter().map(|b| b.close).collect()
}

#[test]
fn alma_matches_node_bit_for_bit() {
    let hashes: [(&str, usize, f64, f64, &str); 24] = [
        ("btc-1d", 9, 0.85, 6.0, "c2ae8f52cba1a6e687dd9f31"),
        ("btc-1d", 21, 0.85, 6.0, "0e8791ccf102a403e5e059ef"),
        ("btc-1d", 50, 0.5, 3.0, "67e004e07ecb79cabdbcf71e"),
        ("btc-1d", 1, 0.85, 6.0, "690b5782eaa6c7c3682918ed"),
        ("btc-1d", 2, 0.85, 6.0, "8d8f87d11c1ef8eb2c61066b"),
        ("btc-1d", 200, 0.85, 6.0, "5de2bf39848e61204dac84b8"),
        ("btc-1d", 14, 0.0, 6.0, "a680737a28933c8b4be980a4"),
        ("btc-1d", 14, 1.0, 10.0, "25af964572166164d57077bf"),
        ("walk-1500", 9, 0.85, 6.0, "9bd437786cdeb1bf29e425d2"),
        ("walk-1500", 21, 0.85, 6.0, "4695a216da1dc8b18bf741c8"),
        ("walk-1500", 50, 0.5, 3.0, "b959c975c6e5213291ec21da"),
        ("walk-1500", 1, 0.85, 6.0, "20e8594061ef5c7367a09a5a"),
        ("walk-1500", 2, 0.85, 6.0, "534cc962e6140e267678de7b"),
        ("walk-1500", 200, 0.85, 6.0, "dacbcbb9ef49931cd80fcf46"),
        ("walk-1500", 14, 0.0, 6.0, "905d681a279b530cdf21b8f6"),
        ("walk-1500", 14, 1.0, 10.0, "64f6e37b2ce066772f54fe76"),
        ("plateaus-400", 9, 0.85, 6.0, "2788a1fa1e336a773224d6a3"),
        ("plateaus-400", 21, 0.85, 6.0, "727a41b1e3e89b08ebf0f20e"),
        ("plateaus-400", 50, 0.5, 3.0, "97a3739b60c91fb7132ffb0f"),
        ("plateaus-400", 1, 0.85, 6.0, "f4baf3acb48d4ab5a3384e3f"),
        ("plateaus-400", 2, 0.85, 6.0, "7654ea6b096030158db3c277"),
        ("plateaus-400", 200, 0.85, 6.0, "e6e191e6a8fdcde87761a9a0"),
        ("plateaus-400", 14, 0.0, 6.0, "3325404627db33c58799ba42"),
        ("plateaus-400", 14, 1.0, 10.0, "38c4d6ce6fd6a17b9d6eee42"),
    ];
    let mut bad = vec![];
    for (set, n, o, sg, want) in hashes {
        let got = sha(&to_canon(&JsVal::Nums(ta::alma(&closes(set), n, o, sg))));
        if got != want {
            bad.push(format!(
                "alma({set}, {n}, {o}, {sg}): {got} != Node's {want}"
            ));
        }
    }
    let small = [
        10.0, 11.5, 12.25, 11.0, 13.75, 14.0, 13.5, 15.125, 16.0, 15.5, 17.25, 18.0,
    ];
    let node: [(usize, f64, f64, [&str; 12]); 2] = [
        (
            5,
            0.85,
            6.0,
            [
                "7ff8000000000000",
                "7ff8000000000000",
                "7ff8000000000000",
                "7ff8000000000000",
                "4028884917f5a15f",
                "402afa5801a6db1a",
                "402b7c487e0fec5b",
                "402c6f447cc8b931",
                "402e8574c12b1940",
                "402f55c9d1f037f0",
                "4030432d583b5587",
                "4031518a26b18958",
            ],
        ),
        (
            4,
            0.3,
            2.5,
            [
                "7ff8000000000000",
                "7ff8000000000000",
                "7ff8000000000000",
                "402669a7c844ce11",
                "4027da0432a81c2a",
                "4028f1030f2e4259",
                "402a070502a82455",
                "402be9d0bdafd0bf",
                "402cce47610ce51a",
                "402de61bc7586ea9",
                "402f997b53fafb67",
                "40306f62aeccd26e",
            ],
        ),
    ];
    for (n, o, sg, want) in node {
        let got = ta::alma(&small, n, o, sg);
        for (i, w) in want.iter().enumerate() {
            let w = f64::from_bits(u64::from_str_radix(w, 16).unwrap());
            if !((got[i].is_nan() && w.is_nan()) || got[i].to_bits() == w.to_bits()) {
                bad.push(format!(
                    "alma(small, {n}, {o}, {sg})[{i}]: {:e} != Node's {:e}",
                    got[i], w
                ));
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
