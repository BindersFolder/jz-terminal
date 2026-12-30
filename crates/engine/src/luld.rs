//! The price bands of the Limit Up-Limit Down Plan (luldplan.com), worked out from trades where the
//! official ones are not at hand. A section or appendix named here is the Plan's.

use std::collections::VecDeque;

use chrono::{DateTime, Duration, Utc};

use crate::calendar;

/// Millionths of a dollar: a trade can be priced finer than a cent.
pub type Micros = i64;
pub const CENT: Micros = 10_000;
pub const DOLLAR: Micros = 100 * CENT;

pub fn micros(price: f64) -> Option<Micros> {
    (price.is_finite() && price > 0.0 && price < 1e8).then(|| (price * 1e6).round() as Micros)
}

/// In dollars and cents, as a band is.
pub fn text(p: Micros) -> String {
    format!("{}.{:02}", p / DOLLAR, p % DOLLAR / CENT)
}

/// Tier 1 is the S&P 500, the Russell 1000 and a list of funds; Tier 2 is every other stock (Appendix A).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    One,
    Two,
}

/// The two closes at which the percent changes (Appendix A).
pub const STEPS: [Micros; 2] = [75 * CENT, 3 * DOLLAR];

/// Which of the three sizes of band a close takes, the cheapest stocks' first.
pub fn step(close: Micros) -> usize {
    match close {
        c if c > STEPS[1] => 2,
        c if c >= STEPS[0] => 1,
        _ => 0,
    }
}

/// The step this close lies within 1% of: another feed's close can be on its other side.
pub fn near_step(close: Micros) -> Option<Micros> {
    STEPS.into_iter().find(|s| (close - s).abs() * 100 <= *s)
}

/// How far the bands lie from the reference price: a percent, and for the cheapest stocks at most so many cents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Width {
    pct: i64,
    most: Option<Micros>,
}

/// By yesterday's close, for the whole day (Appendix A). `late` doubles all but Tier 2 above $3
/// (section V.A). None where only the tier could tell and it is not known.
pub fn width(close: Micros, tier: Option<Tier>, late: bool) -> Option<Width> {
    let (pct, most, doubles) = match (step(close), tier) {
        (2, Some(Tier::One)) => (5, None, true),
        (2, Some(Tier::Two)) => (10, None, false),
        (2, None) => return None,
        (1, _) => (20, None, true),
        _ => (75, Some(15 * CENT), true),
    };
    let times = if late && doubles { 2 } else { 1 };
    Some(Width {
        pct: pct * times,
        most: most.map(|m| m * times),
    })
}

/// The last 25 minutes of regular hours, on a short day too (section V.A).
pub fn late(now: DateTime<Utc>) -> bool {
    calendar::is_open(now) && !calendar::is_open(now + Duration::minutes(25))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bands {
    pub up: Micros,
    /// None where it would lie below a cent: such a stock has no lower band.
    pub down: Option<Micros>,
}

impl Width {
    /// In hundredths of a millionth, so that a percent is exact.
    fn off(self, reference: Micros) -> i64 {
        let off = reference * self.pct;
        self.most.map_or(off, |m| off.min(m * 100))
    }

    /// To the nearest cent.
    pub fn bands(self, reference: Micros) -> Bands {
        let off = self.off(reference);
        let to_cent = |x: i64| (x + 50 * CENT).div_euclid(100 * CENT) * CENT;
        let down = to_cent(reference * 100 - off);
        Bands {
            up: to_cent(reference * 100 + off),
            down: (down >= CENT).then_some(down),
        }
    }

    pub fn percent(self, reference: Micros) -> f64 {
        (self.off(reference) as f64 / reference as f64 * 10.0).round() / 10.0
    }
}

impl Bands {
    /// The percent these were made with, where one of the Plan's fits to the cent.
    pub fn percent(self) -> Option<i64> {
        let down = self.down.filter(|d| *d >= 50 * CENT)?;
        let (apart, both) = (self.up - down, self.up + down);
        [5, 10, 20, 40]
            .into_iter()
            .map(|p| (p, (apart * 100 - both * p).abs()))
            .filter(|(_, miss)| *miss <= 150 * CENT)
            .min_by_key(|(_, miss)| *miss)
            .map(|(p, _)| p)
    }

    pub fn middle(self) -> Option<Micros> {
        self.down.map(|d| (self.up + d) / 2)
    }
}

/// Whether a trade can set the last price, as one the Plan averages must: by the sale conditions in
/// the output specifications of the two feeds. Tape C is Nasdaq's, A and B the other exchanges'.
/// A trade that sets it only as the day's first is left out.
pub fn counts<'a>(conditions: impl IntoIterator<Item = &'a str>, tape: &str) -> bool {
    !conditions
        .into_iter()
        .flat_map(str::chars)
        .any(|c| "CGHIMNPQRTUVWZ47".contains(c) || (c == 'B' && tape != "C"))
}

/// The fewest shares that set the last price, for a feed that does not mark its odd lots.
pub fn round_lot(price: Micros) -> f64 {
    match price / DOLLAR {
        0..=250 => 100.0,
        251..=1_000 => 40.0,
        1_001..=10_000 => 10.0,
        _ => 1.0,
    }
}

/// The trades averaged (section I) and how long a reference price holds at least (section V.A).
const WINDOW: i64 = 300;
const HOLDS: i64 = 30;
/// Trades missed for longer than this make the average start again.
const GAP: i64 = 60;
const KEPT: usize = 64;

/// The trades of one second.
#[derive(Debug, Clone, Copy)]
struct Second {
    at: i64,
    first: Micros,
    last: Micros,
    sum: Micros,
    n: i64,
}

#[derive(Debug, Clone, Default)]
struct Seconds(VecDeque<Second>);

impl Seconds {
    fn add(&mut self, at: i64, price: Micros) {
        match self.0.iter().rposition(|s| s.at <= at) {
            Some(i) if self.0[i].at == at => {
                let s = &mut self.0[i];
                (s.last, s.sum, s.n) = (price, s.sum + price, s.n + 1);
            }
            i => {
                let new = Second {
                    at,
                    first: price,
                    last: price,
                    sum: price,
                    n: 1,
                };
                self.0.insert(i.map_or(0, |i| i + 1), new);
            }
        }
    }

    fn drop_before(&mut self, at: i64) {
        while self.0.front().is_some_and(|s| s.at < at) {
            self.0.pop_front();
        }
    }

    fn mean(&self, from: i64, to: i64) -> Option<Micros> {
        let (sum, n) = self
            .0
            .iter()
            .filter(|s| (from..to).contains(&s.at))
            .fold((0, 0), |(sum, n), s| (sum + s.sum, n + s.n));
        (n > 0).then(|| sum / n)
    }
}

/// One stock's reference price as one feed's trades give it. Times are Unix seconds.
#[derive(Debug, Clone)]
pub struct Reference {
    /// The open, or the last reopening.
    from: i64,
    /// Every trade is known from here on, and was listened for up to there.
    known_from: i64,
    heard_to: i64,
    live_from: i64,
    live: Seconds,
    /// Trades read back, from before the listening began. They can be another feed's.
    before: Seconds,
    set: VecDeque<(i64, Micros)>,
}

impl Reference {
    pub fn new(open: i64, now: i64) -> Self {
        Self {
            from: open,
            known_from: now,
            heard_to: now,
            live_from: now,
            live: Seconds::default(),
            before: Seconds::default(),
            set: VecDeque::new(),
        }
    }

    pub fn trade(&mut self, at: i64, price: Micros) {
        if at >= self.from {
            self.live.add(at, price);
        }
    }

    /// The feed was still being listened to at this second, with a trade or without.
    pub fn heard(&mut self, open: i64, now: i64) {
        if now - self.heard_to > GAP {
            *self = Self::new(open, now);
        }
        self.heard_to = now;
        for s in [&mut self.live, &mut self.before] {
            s.drop_before(now - WINDOW);
        }
        self.settle(now);
    }

    /// Sets a new reference price where one is due.
    fn settle(&mut self, now: i64) {
        if !self.whole(now) {
            return;
        }
        // The first is the price it opened or reopened at (sections V.B and V.C), not an average.
        if self.set.is_empty() && self.first(now) == self.from {
            let opened = self.before.0.iter().chain(&self.live.0).next();
            if let Some((at, price)) = opened.filter(|s| s.at <= now).map(|s| (s.at, s.first)) {
                self.put(at, price);
            }
        }
        let Some(mean) = self.mean(now) else {
            // No trade in the window: the price before stays (section V.A).
            return;
        };
        if self.set.back().is_none_or(|(at, was)| {
            now - at >= HOLDS && (mean - was).abs().saturating_mul(100) >= *was
        }) {
            self.put(now, mean);
        }
    }

    fn put(&mut self, at: i64, price: Micros) {
        self.set.push_back((at, price));
        while self.set.len() > KEPT {
            self.set.pop_front();
        }
    }

    /// Trades read back, every one since `from`.
    pub fn fill(&mut self, from: i64, trades: impl IntoIterator<Item = (i64, Micros)>) {
        self.before = Seconds::default();
        for (at, price) in trades {
            if at >= self.from && at < self.live_from {
                self.before.add(at, price);
            }
        }
        self.known_from = self.known_from.min(from);
    }

    /// The reference price behind an official band. One from before the open, or of a time to come
    /// by more than the clocks may differ, tells nothing of now.
    pub fn official(&mut self, at: i64, price: Micros) {
        let of_now = (self.from..=self.heard_to + 5).contains(&at);
        if of_now && self.set.back().is_none_or(|(was, _)| *was <= at) {
            self.put(at, price);
        }
    }

    /// Trading began again: only trades since then count (section V.C).
    pub fn reopened(&mut self, at: i64) {
        if at > self.from {
            self.from = at;
            self.live.drop_before(at);
            self.before.drop_before(at);
            self.set.clear();
            // It is told late: what was due since is made up for.
            for now in at.max(self.heard_to - WINDOW)..=self.heard_to {
                self.settle(now);
            }
        }
    }

    pub fn traded_since(&self, at: i64) -> bool {
        self.live.0.back().is_some_and(|s| s.at >= at)
    }

    /// The newest trade heard, and its second.
    pub fn last(&self) -> Option<(i64, Micros)> {
        self.live.0.back().map(|s| (s.at, s.last))
    }

    /// Whether each minute of the window had a trade. Without that, the average of a feed with few of
    /// the trades can lie far from the true one.
    pub fn steady(&self, now: i64) -> bool {
        let first = self.first(now);
        (0..WINDOW / 60)
            .map(|m| now + 1 - 60 * m)
            .take_while(|to| to - 60 >= first)
            .all(|to| {
                [&self.live, &self.before]
                    .iter()
                    .any(|s| s.mean(to - 60, to).is_some())
            })
    }

    pub fn heard_to(&self) -> i64 {
        self.heard_to
    }

    /// How many seconds until the trades of a whole window are known.
    pub fn wait(&self, now: i64) -> i64 {
        (self.known_from - self.first(now) - 2).max(0)
    }

    pub fn whole(&self, now: i64) -> bool {
        self.wait(now) == 0
    }

    pub fn since(&self) -> i64 {
        self.from
    }

    fn first(&self, now: i64) -> i64 {
        self.from.max(now - WINDOW + 1)
    }

    /// Since the open for the first five minutes, then of the last five (section V.B). Where part of
    /// it was read back, each part weighs by its time and not by its trades: a smaller feed has fewer.
    fn mean(&self, now: i64) -> Option<Micros> {
        let (a, z) = (self.first(now), now + 1);
        let cut = self.live_from.clamp(a, z.max(a));
        match (self.before.mean(a, cut), self.live.mean(cut, z)) {
            (Some(b), Some(l)) => Some((b * (cut - a) + l * (z - cut)) / (z - a)),
            (b, l) => l.or(b),
        }
    }

    pub fn now(&self) -> Option<Micros> {
        self.set.back().map(|s| s.1)
    }

    /// The price in force at a time.
    pub fn at(&self, at: i64) -> Option<Micros> {
        self.set.iter().rfind(|s| s.0 <= at).map(|s| s.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::NaiveDate;

    fn usd(p: f64) -> Micros {
        micros(p).unwrap()
    }
    fn lines(close: f64, tier: Option<Tier>, late: bool, reference: f64) -> (String, String) {
        let b = width(usd(close), tier, late).unwrap().bands(usd(reference));
        (text(b.up), b.down.map_or("none".into(), text))
    }
    fn two(up: &str, down: &str) -> (String, String) {
        (up.into(), down.into())
    }
    const ONE: Option<Tier> = Some(Tier::One);
    const TWO: Option<Tier> = Some(Tier::Two);

    #[test]
    fn the_published_examples_come_out_to_the_cent() {
        // luldplan.com's overview.
        assert_eq!(lines(25.0, ONE, false, 25.0), two("26.25", "23.75"));
        // Cboe's questions and answers on the Plan.
        assert_eq!(lines(50.0, ONE, false, 50.0), two("52.50", "47.50"));
        assert_eq!(lines(50.0, TWO, false, 50.0), two("55.00", "45.00"));
        assert_eq!(lines(50.0, ONE, true, 50.0), two("55.00", "45.00"));
        assert_eq!(lines(33.33, ONE, false, 33.33), two("35.00", "31.66"));
        assert_eq!(lines(2.0, TWO, false, 2.0), two("2.40", "1.60"));
        assert_eq!(lines(0.5, TWO, false, 0.5), two("0.65", "0.35"));
    }

    #[test]
    fn the_step_goes_by_yesterdays_close_and_not_by_the_price_now() {
        assert_eq!(lines(3.01, TWO, false, 8.0), two("8.80", "7.20"));
        assert_eq!(lines(3.0, TWO, false, 8.0), two("9.60", "6.40"));
        assert_eq!(lines(0.75, ONE, false, 8.0), two("9.60", "6.40"));
        assert_eq!(lines(0.7499, ONE, false, 8.0), two("8.15", "7.85"));
        // Below 20 cents, 75% is the lesser.
        assert_eq!(lines(0.1, TWO, false, 0.1), two("0.18", "0.03"));
        assert_eq!(width(usd(3.01), None, false), None);
        assert!(width(usd(3.0), None, false).is_some());
    }

    #[test]
    fn the_last_25_minutes_double_all_but_tier_2_above_3_dollars() {
        assert_eq!(lines(50.0, TWO, true, 50.0), two("55.00", "45.00"));
        assert_eq!(lines(2.0, TWO, true, 2.0), two("2.80", "1.20"));
        assert_eq!(lines(0.5, TWO, true, 0.5), two("0.80", "0.20"));
        // 150% below the price is below nothing: no lower band.
        assert_eq!(lines(0.1, TWO, true, 0.1), two("0.25", "none"));
        let at = |d: u32, h, m| {
            late(calendar::ny_time(
                NaiveDate::from_ymd_opt(2026, 12, d).unwrap(),
                h,
                m,
            ))
        };
        assert_eq!(
            [
                at(23, 15, 34),
                at(23, 15, 35),
                at(23, 15, 59),
                at(23, 16, 0)
            ],
            [false, true, true, false]
        );
        assert_eq!(
            [
                at(24, 12, 34),
                at(24, 12, 35),
                at(24, 13, 0),
                at(24, 15, 40)
            ],
            [false, true, false, false],
            "a short day"
        );
    }

    #[test]
    fn official_bands_give_back_their_percent_where_it_is_plain() {
        let of = |up: f64, down: f64| {
            Bands {
                up: usd(up),
                down: micros(down),
            }
            .percent()
        };
        assert_eq!(of(26.25, 23.75), Some(5));
        assert_eq!(
            of(3.24, 2.65),
            Some(10),
            "the example in Alpaca's documentation"
        );
        assert_eq!(of(2.40, 1.60), Some(20));
        assert_eq!(of(0.65, 0.35), None);
        assert_eq!(of(13.0, 7.0), None, "a fund three times leveraged");
    }

    /// A stock heard from before the open at second 0, with a trade each at the seconds given.
    fn heard(trades: &[(i64, f64)], to: i64) -> Reference {
        let mut r = Reference::new(0, -5);
        for now in -5..=to {
            for (_, p) in trades.iter().filter(|t| t.0 == now) {
                r.trade(now, usd(*p));
            }
            r.heard(0, now);
        }
        r
    }

    #[test]
    fn a_new_reference_needs_one_percent() {
        // The Plan's administrators' example: 10.00, 10.10 and 10.20 average 10.10, one percent more.
        let trades = [(0, 10.0), (40, 10.1), (50, 10.2)];
        assert_eq!(
            heard(&trades, 49).now(),
            Some(usd(10.0)),
            "10.05 is half a percent"
        );
        assert_eq!(heard(&trades, 50).now(), Some(usd(10.1)));
    }

    #[test]
    fn a_reference_holds_for_30_seconds_whatever_the_price_does() {
        let trades = [(0, 10.0), (1, 14.0), (2, 14.0)];
        assert_eq!(heard(&trades, 29).now(), Some(usd(10.0)));
        assert_eq!(heard(&trades, 30).now(), Some(38_000_000 / 3));
    }

    #[test]
    fn trades_leave_the_average_after_five_minutes_and_with_none_the_last_price_stays() {
        let trades = [(0, 10.0), (100, 12.0)];
        assert_eq!(heard(&trades, 299).now(), Some(usd(11.0)));
        assert_eq!(heard(&trades, 300).now(), Some(usd(12.0)));
        assert_eq!(heard(&trades, 2000).now(), Some(usd(12.0)));
        assert_eq!(heard(&[], 2000).now(), None);
    }

    #[test]
    fn nothing_is_said_before_a_whole_window_was_heard() {
        let mut r = Reference::new(0, 1000);
        for now in 1000..1290 {
            r.trade(now, usd(5.0));
            r.heard(0, now);
        }
        assert_eq!((r.now(), r.whole(1289)), (None, false));
        for now in 1290..1300 {
            r.heard(0, now);
        }
        assert_eq!(r.now(), Some(usd(5.0)));
        // A minute's gap is let go, a longer one starts it again.
        r.heard(0, 1359);
        assert_eq!(r.now(), Some(usd(5.0)));
        r.heard(0, 1420);
        assert_eq!((r.now(), r.whole(1420)), (None, false));
    }

    #[test]
    fn trades_read_back_weigh_by_their_time() {
        let mut r = Reference::new(0, 1000);
        r.fill(700, [(710, usd(4.0)), (990, usd(4.0)), (1000, usd(99.0))]);
        r.heard(0, 1000);
        assert_eq!(r.now(), Some(usd(4.0)));
        // Half the window later, a thousand live trades count for half and not for nearly all.
        for _ in 0..1000 {
            r.trade(1140, usd(6.0));
        }
        for now in 1001..=1149 {
            r.heard(0, now);
        }
        assert_eq!(
            r.now(),
            Some(usd(4.94)),
            "set when it first was one percent off"
        );
        r.heard(0, 1149 + 30);
        assert_eq!(r.now(), Some(usd(5.2)));
    }

    #[test]
    fn a_small_feed_needs_a_trade_a_minute() {
        let each: Vec<(i64, f64)> = (0..10).map(|m| (m * 60, 2.0)).collect();
        assert!(heard(&each, 599).steady(599));
        assert!(!heard(&each[..8], 599).steady(599));
        assert!(heard(&each, 20).steady(20), "no whole minute yet");
        assert_eq!(heard(&each, 599).last(), Some((540, usd(2.0))));
    }

    #[test]
    fn an_official_band_sets_the_reference_only_from_today() {
        let mut r = heard(&[], 100);
        for at in [-86_400, -1, 106] {
            r.official(at, usd(5.0));
        }
        assert_eq!(r.now(), None);
        r.official(101, usd(5.0));
        r.official(90, usd(4.0));
        assert_eq!(r.now(), Some(usd(5.0)), "the newest stays");
    }

    #[test]
    fn after_a_reopening_only_trades_since_count() {
        let mut r = heard(&[(0, 10.0), (400, 10.05), (1000, 13.0), (1001, 13.2)], 1010);
        assert_eq!(
            r.at(600),
            Some(usd(10.0)),
            "what was in force when it halted"
        );
        assert!(r.traded_since(1000) && !r.traded_since(1002));
        r.reopened(1000);
        assert_eq!(r.now(), Some(usd(13.0)), "the price it reopened at");
        // Said again, it changes nothing.
        r.reopened(1000);
        assert_eq!(r.now(), Some(usd(13.0)));
    }

    #[test]
    fn a_reopening_told_late_gives_what_it_would_have_in_time() {
        let trades = [(400, 10.0), (1000, 13.0), (1000, 15.0), (1040, 14.0)];
        let mut late = heard(&trades, 1050);
        late.reopened(1000);
        assert_eq!(late.at(1029), Some(usd(13.0)), "held for 30 seconds");
        assert_eq!(late.at(1030), Some(usd(14.0)), "then the average");
        let mut long_ago = heard(&trades, 1400);
        long_ago.reopened(1000);
        assert_eq!(long_ago.now(), None, "no trade left to tell by");
    }

    #[test]
    fn closes_by_a_step_are_known() {
        assert_eq!([0.74, 0.75, 3.0, 3.01].map(|c| step(usd(c))), [0, 1, 1, 2]);
        let near = |c| near_step(usd(c)).is_some();
        assert!(near(0.7575) && near(0.7425) && near(2.97) && near(3.03));
        assert!(!near(0.76) && !near(0.74) && !near(2.96) && !near(3.04));
    }

    #[test]
    fn only_trades_that_set_the_last_price_count() {
        let ok = |c: &[&str], tape| counts(c.iter().copied(), tape);
        assert!(
            ok(&["@"], "C") && ok(&[" ", "F"], "A") && ok(&["@", "O", "X"], "C") && ok(&[], "B")
        );
        for odd in [
            "I", "T", "U", "W", "Z", "4", "7", "M", "Q", "P", "C", "H", "V",
        ] {
            assert!(!ok(&["@", odd], "C"), "{odd}");
        }
        // B is a bunched trade on one tape and an average price on the others.
        assert!(ok(&["@", "B"], "C") && !ok(&["B"], "A"));
        assert_eq!(
            [5.0, 250.0, 300.0, 5_000.0, 700_000.0].map(|p| round_lot(usd(p))),
            [100.0, 100.0, 40.0, 10.0, 1.0]
        );
    }
}
