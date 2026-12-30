//! The positions the Alpaca and Webull views send, as Holdings' screen tests read them.

use chrono::{TimeZone, Utc};
use serde_json::Value;
use web::broker::{Shelf, ShelfRow};

const SHARE: i128 = 1_000_000_000;

#[test]
fn the_views_positions_match_the_screens_fixture() {
    let fixture: Value =
        serde_json::from_str(include_str!("../../../screen/tests/holdings-view.json")).unwrap();
    let at = Utc.with_ymd_and_hms(2026, 12, 11, 15, 0, 0).unwrap();
    let mut shelf = Shelf::default();
    shelf.read(
        at,
        [
            ("ABC", 10 * SHARE, Some("2"), Some("25")),
            ("FRA", SHARE / 2, Some("100"), Some("52")),
            ("SHT", -5 * SHARE, Some("20"), Some("-90")),
            ("NOP", 3 * SHARE, None, None),
            ("DUP", 3 * SHARE, Some("10"), Some("33")),
            ("DUP", 2 * SHARE, Some("10"), Some("22")),
        ]
        .into_iter()
        .map(|(symbol, qty, avg, value)| ShelfRow {
            symbol: symbol.into(),
            qty,
            avg,
            value,
            last: None,
            per: Some(1.0),
        }),
    );
    shelf.add_sell("ABC", 4 * SHARE);
    let positions = shelf.json("Alpaca's paper positions less its working sells");
    assert_eq!(Value::Array(positions), fixture["positions"]);
    assert_eq!(Value::String(store::stamp(at)), fixture["read_at"]);
}
