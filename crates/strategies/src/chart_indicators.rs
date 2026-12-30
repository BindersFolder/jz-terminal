use serde::Serialize;

use super::indicators::ema;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct MacdSeries {
    pub macd: Vec<Option<f64>>,
    pub signal: Vec<Option<f64>>,
    pub hist: Vec<Option<f64>>,
}

pub fn macd(closes: &[f64], fast: usize, slow: usize, signal: usize) -> MacdSeries {
    let n = closes.len();
    if fast == 0 || slow == 0 || signal == 0 {
        return MacdSeries {
            macd: vec![None; n],
            signal: vec![None; n],
            hist: vec![None; n],
        };
    }
    let f = ema(closes, fast);
    let s = ema(closes, slow);
    let m: Vec<Option<f64>> = (0..n)
        .map(|i| match (f[i], s[i]) {
            (Some(fv), Some(sv)) => Some(fv - sv),
            _ => None,
        })
        .collect();
    let mut sig = vec![None; n];
    if let Some(first) = m.iter().position(Option::is_some) {
        let tail: Vec<f64> = m[first..].iter().flatten().copied().collect();
        for (j, x) in ema(&tail, signal).into_iter().enumerate() {
            sig[first + j] = x;
        }
    }
    let hist = (0..n)
        .map(|i| match (m[i], sig[i]) {
            (Some(mv), Some(sv)) => Some(mv - sv),
            _ => None,
        })
        .collect();
    MacdSeries {
        macd: m,
        signal: sig,
        hist,
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct VwapInput<K> {
    pub session: K,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: Option<f64>,
}

pub fn session_vwap<K: PartialEq>(bars: &[VwapInput<K>]) -> Vec<Option<f64>> {
    let mut out = Vec::with_capacity(bars.len());
    let mut cur: Option<&K> = None;
    let (mut pv, mut vol) = (0.0, 0.0);
    for b in bars {
        if cur != Some(&b.session) {
            cur = Some(&b.session);
            (pv, vol) = (0.0, 0.0);
        }
        if let Some(v) = b.volume.filter(|v| v.is_finite() && *v > 0.0)
            && b.high.is_finite()
            && b.low.is_finite()
            && b.close.is_finite()
        {
            pv += (b.high + b.low + b.close) / 3.0 * v;
            vol += v;
        }
        out.push((vol > 0.0).then(|| pv / vol));
    }
    out
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ChartIndicators {
    pub ema9: Vec<Option<f64>>,
    pub ema20: Vec<Option<f64>>,
    pub ema200: Vec<Option<f64>>,
    pub macd: Vec<Option<f64>>,
    pub macd_signal: Vec<Option<f64>>,
    pub macd_hist: Vec<Option<f64>>,
}

impl ChartIndicators {
    pub fn from_closes(closes: &[f64]) -> Self {
        let m = macd(closes, 12, 26, 9);
        Self {
            ema9: ema(closes, 9),
            ema20: ema(closes, 20),
            ema200: ema(closes, 200),
            macd: m.macd,
            macd_signal: m.signal,
            macd_hist: m.hist,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-11
    }

    #[test]
    fn ema_9_20_200_match_known_values() {
        let mut c9 = vec![10.0; 8];
        c9.extend([20.0, 25.0]);
        let e9 = ema(&c9, 9);
        assert!(e9[..8].iter().all(Option::is_none));
        assert!(near(e9[8].unwrap(), 100.0 / 9.0));
        assert!(near(e9[9].unwrap(), 125.0 / 9.0));

        let mut c20 = vec![10.0; 19];
        c20.extend([30.0, 31.0]);
        let e20 = ema(&c20, 20);
        assert!(e20[..19].iter().all(Option::is_none));
        assert!(near(e20[19].unwrap(), 11.0));
        assert!(near(e20[20].unwrap(), 271.0 / 21.0));

        let mut c200 = vec![5.0; 199];
        c200.extend([205.0, 306.0]);
        let e200 = ema(&c200, 200);
        assert!(e200[..199].iter().all(Option::is_none));
        assert!(near(e200[199].unwrap(), 6.0));
        assert!(near(e200[200].unwrap(), 1806.0 / 201.0));

        let ramp: Vec<f64> = (0..220).map(|i| 10.0 + 0.5 * i as f64).collect();
        let all = ChartIndicators::from_closes(&ramp);
        for (e, c) in all.ema9[8..].iter().zip(&ramp[8..]) {
            assert!(near(e.unwrap(), c - 2.0));
        }
        for (e, c) in all.ema20[19..].iter().zip(&ramp[19..]) {
            assert!(near(e.unwrap(), c - 4.75));
        }
        for (e, c) in all.ema200[199..].iter().zip(&ramp[199..]) {
            assert!(near(e.unwrap(), c - 49.75));
        }
    }

    #[test]
    fn macd_12_26_9_matches_known_values() {
        let small = macd(&[1.0, 2.0, 3.0, 5.0, 8.0], 2, 3, 2);
        assert_eq!(small.macd[..2], [None, None]);
        assert!(near(small.macd[2].unwrap(), 0.5));
        assert!(near(small.macd[3].unwrap(), 2.0 / 3.0));
        assert!(near(small.macd[4].unwrap(), 35.0 / 36.0));
        assert_eq!(small.signal[..3], [None, None, None]);
        assert!(near(small.signal[3].unwrap(), 7.0 / 12.0));
        assert!(near(small.signal[4].unwrap(), 91.0 / 108.0));
        assert!(near(small.hist[3].unwrap(), 1.0 / 12.0));
        assert!(near(small.hist[4].unwrap(), 14.0 / 108.0));

        let mut closes: Vec<f64> = (0..34).map(|i| 20.0 + 0.2 * i as f64).collect();
        closes.push(5.0);
        let m = macd(&closes, 12, 26, 9);
        assert!(m.macd[..25].iter().all(Option::is_none));
        for v in &m.macd[25..=33] {
            assert!(near(v.unwrap(), 1.4));
        }
        assert!(m.signal[..33].iter().all(Option::is_none));
        assert!(near(m.signal[33].unwrap(), 1.4));
        assert!(near(m.hist[33].unwrap(), 0.0));

        let want_m34 = 290.5 / 13.0 - 612.5 / 27.0;
        let want_s34 = 0.2 * want_m34 + 0.8 * 1.4;
        assert!(want_m34 < 0.0, "1-minute MACD turns negative on the drop");
        assert!(near(m.macd[34].unwrap(), want_m34));
        assert!(near(m.signal[34].unwrap(), want_s34));
        assert!(near(m.hist[34].unwrap(), want_m34 - want_s34));

        assert_eq!(macd(&[1.0, 2.0], 0, 26, 9).macd, vec![None, None]);
    }

    #[test]
    fn session_vwap_matches_known_values_and_resets_on_new_session() {
        fn b(
            session: &'static str,
            high: f64,
            low: f64,
            close: f64,
            volume: Option<f64>,
        ) -> VwapInput<&'static str> {
            VwapInput {
                session,
                high,
                low,
                close,
                volume,
            }
        }
        let v = session_vwap(&[
            b("2026-12-06", 5.0, 5.0, 5.0, Some(0.0)),
            b("2026-12-06", 6.0, 4.0, 5.0, Some(100.0)),
            b("2026-12-06", 8.0, 5.0, 8.0, Some(300.0)),
            b("2026-12-06", 9.0, 9.0, 9.0, None),
            b("2026-12-07", 9.0, 9.0, 9.0, Some(0.0)),
            b("2026-12-07", 12.0, 9.0, 9.0, Some(50.0)),
        ]);
        assert_eq!(v[0], None);
        assert!(near(v[1].unwrap(), 5.0));
        assert!(near(v[2].unwrap(), 6.5));
        assert!(near(v[3].unwrap(), 6.5));
        assert_eq!(v[4], None);
        assert!(near(v[5].unwrap(), 10.0));
    }
}
