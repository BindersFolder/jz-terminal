//! The two lines under a stock's book and trades, written by the program alone.

use strategies::setups::{Book, Settings, dollars};
use strategies::typed::ONE;

use crate::schwab_stream::Traded;

/// Two books this far apart both show a wall, or it is none.
pub const APART_MS: i64 = 5_000;
/// Trades heard for less than this say nothing yet.
const HEARD_S: i64 = 10;

/// The asks of a book, price and shares, as the setups read them.
pub fn book(at: i64, asks: impl IntoIterator<Item = (f64, f64)>) -> Book {
    // No price is finer than a hundredth of a cent.
    let price = |p: f64| (p * 10_000.0).round() as i128 * (ONE / 10_000);
    Book {
        at,
        bids: vec![],
        asks: asks
            .into_iter()
            .map(|(p, n)| (price(p), n as i64))
            .collect(),
    }
}

/// "12,000" and "0.5".
pub fn shares(n: f64) -> String {
    let text = format!("{:.4}", n.max(0.0));
    let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
    let mut out = String::new();
    for (i, c) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    match part.trim_end_matches('0') {
        "" => out,
        part => format!("{out}.{part}"),
    }
}

/// The nearest sell wall up to 2% over the ask, or up to where there is none. Nothing while one
/// was only just seen: it may be gone in a moment.
pub fn sell_wall(book: &Book, earlier: Option<&Book>) -> Option<String> {
    let set = Settings::default();
    let walls = book.walls(&set);
    if walls.is_empty() {
        let top = book.looked_to(&set)?;
        return Some(format!("No sell wall up to {}", dollars(top)));
    }
    let before = earlier?.walls(&set);
    let (price, size) = (walls.iter()).find(|(p, _)| before.iter().any(|(b, _)| b == p))?;
    let size = shares(*size as f64);
    Some(format!("Sell wall {size} at {}", dollars(*price)))
}

/// What traded in the last minute and how much of it was bought at the ask. `heard_s`: for how
/// many seconds of it the trades were heard.
pub fn last_minute(t: &Traded, heard_s: i64) -> Option<String> {
    if heard_s < HEARD_S {
        return None;
    }
    if t.all <= 0.0 {
        return (heard_s >= 60).then(|| "No trades in the last minute".into());
    }
    let span = if heard_s >= 60 {
        "minute".to_string()
    } else {
        format!("{heard_s} seconds")
    };
    let part = (t.at_ask * 100.0 / t.all).floor();
    Some(format!(
        "Last {span} {}, {part}% at the ask",
        shares(t.all.round())
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(levels: &[(f64, f64)]) -> Book {
        book(0, levels.iter().copied())
    }

    /// Small offers a cent apart, from `ask` on.
    fn usual(ask: f64, n: i32) -> Vec<(f64, f64)> {
        let at = |i: i32| ((ask * 100.0).round() + f64::from(i)) / 100.0;
        (0..n).map(|i| (at(i), 300.0)).collect()
    }

    #[test]
    fn a_sell_wall_is_near_big_and_seen_twice() {
        let mut big = usual(5.0, 30);
        big[10].1 = 24_000.0;
        let wall = asks(&big);
        let words = sell_wall(&wall, Some(&wall));
        assert_eq!(words.as_deref(), Some("Sell wall 24,000 at $5.10"));
        // Seen for the first time, or not there five seconds ago: nothing is said yet.
        assert_eq!(sell_wall(&wall, None), None);
        assert_eq!(sell_wall(&wall, Some(&asks(&usual(5.0, 30)))), None);
        // Gone since: none.
        let none = Some("No sell wall up to $5.10");
        assert_eq!(
            sell_wall(&asks(&usual(5.0, 30)), Some(&wall)).as_deref(),
            none
        );
        // Over 2% away it is none, and neither is one worth less than $25,000.
        let mut far = usual(5.0, 30);
        far[11].1 = 24_000.0;
        assert_eq!(sell_wall(&asks(&far), Some(&asks(&far))).as_deref(), none);
        let mut small = usual(5.0, 30);
        small[10].1 = 4_901.0;
        assert_eq!(
            sell_wall(&asks(&small), Some(&asks(&small))).as_deref(),
            none
        );
        // 6,000 shares are worth enough, but not four times what is usual there.
        let mut thick: Vec<_> = usual(5.0, 30).iter().map(|l| (l.0, 1_501.0)).collect();
        thick[10].1 = 6_000.0;
        assert_eq!(
            sell_wall(&asks(&thick), Some(&asks(&thick))).as_deref(),
            none
        );
        thick[10].1 = 6_004.0;
        let words = sell_wall(&asks(&thick), Some(&asks(&thick)));
        assert_eq!(words.as_deref(), Some("Sell wall 6,004 at $5.10"));
    }

    #[test]
    fn the_nearest_wall_is_told_and_no_price_is_rounded_up() {
        let mut two = usual(5.0, 30);
        two[3].1 = 9_000.0;
        two[7].1 = 30_000.0;
        let words = sell_wall(&asks(&two), Some(&asks(&two)));
        assert_eq!(words.as_deref(), Some("Sell wall 9,000 at $5.03"));
        // 2% over $11.25 is $11.475.
        let to = |ask: f64| {
            let b = asks(&usual(ask, 60));
            sell_wall(&b, Some(&b)).unwrap()
        };
        assert_eq!(to(11.25), "No sell wall up to $11.47");
        assert_eq!(to(10.0), "No sell wall up to $10.20");
    }

    #[test]
    fn a_book_that_ends_sooner_says_how_far_it_was_seen() {
        let short = asks(&usual(11.25, 6));
        let words = sell_wall(&short, Some(&short));
        assert_eq!(words.as_deref(), Some("No sell wall up to $11.30"));
        assert_eq!(sell_wall(&asks(&[]), None), None);
        // A lone big offer has nothing usual beside it, and is a wall.
        let lone = asks(&[(0.5012, 90_000.0)]);
        let words = sell_wall(&lone, Some(&lone));
        assert_eq!(words.as_deref(), Some("Sell wall 90,000 at $0.5012"));
    }

    #[test]
    fn the_share_bought_at_the_ask_is_of_all_that_traded() {
        let t = |all: f64, at_ask: f64| Traded { all, at_ask };
        let said = last_minute(&t(18_400.0, 11_224.0), 60);
        assert_eq!(said.as_deref(), Some("Last minute 18,400, 61% at the ask"));
        // Never rounded up: 996 of 1,000 are not all of them.
        for (at_ask, part) in [(996.0, "99%"), (290.0, "29%"), (1_000.0, "100%")] {
            let said = last_minute(&t(1_000.0, at_ask), 60).unwrap();
            assert_eq!(said, format!("Last minute 1,000, {part} at the ask"));
        }
        let said = last_minute(&t(3_200.0, 0.0), 25);
        assert_eq!(
            said.as_deref(),
            Some("Last 25 seconds 3,200, 0% at the ask")
        );
        let said = last_minute(&t(0.0, 0.0), 60);
        assert_eq!(said.as_deref(), Some("No trades in the last minute"));
        assert_eq!(last_minute(&t(0.0, 0.0), 59), None);
        assert_eq!(last_minute(&t(500.0, 500.0), 9), None);
    }

    #[test]
    fn shares_are_written_as_people_write_them() {
        for (n, text) in [
            (40.0, "40"),
            (999.0, "999"),
            (24_000.0, "24,000"),
            (1_234_567.0, "1,234,567"),
            (0.5, "0.5"),
            (1_000.25, "1,000.25"),
        ] {
            assert_eq!(shares(n), text);
        }
    }
}
