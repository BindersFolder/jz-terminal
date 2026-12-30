pub fn sma(closes: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; closes.len()];
    if n == 0 {
        return out;
    }
    let mut sum = 0.0;
    for (i, c) in closes.iter().enumerate() {
        sum += c;
        if i >= n {
            sum -= closes[i - n];
        }
        if i + 1 >= n {
            out[i] = Some(sum / n as f64);
        }
    }
    out
}

pub fn sma_last(closes: &[f64], n: usize) -> Option<f64> {
    (n > 0 && closes.len() >= n).then(|| closes[closes.len() - n..].iter().sum::<f64>() / n as f64)
}

pub fn ema(closes: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; closes.len()];
    if n == 0 || closes.len() < n {
        return out;
    }
    let alpha = 2.0 / (n as f64 + 1.0);
    let mut e = closes[..n].iter().sum::<f64>() / n as f64;
    out[n - 1] = Some(e);
    for i in n..closes.len() {
        e = alpha * closes[i] + (1.0 - alpha) * e;
        out[i] = Some(e);
    }
    out
}

/// RSI with Wilder's smoothing over `n` periods. The first average gain and
/// loss are the simple averages of the first `n` changes; after that
/// avg = (avg * (n - 1) + change) / n. RSI is 100 when there is no loss.
pub fn rsi(closes: &[f64], n: usize) -> Vec<Option<f64>> {
    let mut out = vec![None; closes.len()];
    if n == 0 || closes.len() <= n {
        return out;
    }
    let (mut gain, mut loss) = (0.0, 0.0);
    for i in 1..=n {
        let d = closes[i] - closes[i - 1];
        gain += d.max(0.0);
        loss += (-d).max(0.0);
    }
    gain /= n as f64;
    loss /= n as f64;
    let value = |g: f64, l: f64| {
        if l == 0.0 {
            100.0
        } else {
            100.0 - 100.0 / (1.0 + g / l)
        }
    };
    out[n] = Some(value(gain, loss));
    let k = n as f64;
    for i in n + 1..closes.len() {
        let d = closes[i] - closes[i - 1];
        gain = (gain * (k - 1.0) + d.max(0.0)) / k;
        loss = (loss * (k - 1.0) + (-d).max(0.0)) / k;
        out[i] = Some(value(gain, loss));
    }
    out
}

pub fn is_highest(closes: &[f64], n: usize) -> Vec<Option<bool>> {
    window_flag(closes, n, |c, w| w.iter().all(|x| c >= *x))
}

pub fn is_lowest(closes: &[f64], n: usize) -> Vec<Option<bool>> {
    window_flag(closes, n, |c, w| w.iter().all(|x| c <= *x))
}

fn window_flag(closes: &[f64], n: usize, f: impl Fn(f64, &[f64]) -> bool) -> Vec<Option<bool>> {
    (0..closes.len())
        .map(|i| (n >= 1 && i + 1 >= n).then(|| f(closes[i], &closes[i + 1 - n..=i])))
        .collect()
}

pub fn returns(closes: &[f64]) -> Vec<Option<f64>> {
    (0..closes.len())
        .map(|i| (i > 0).then(|| closes[i] / closes[i - 1] - 1.0))
        .collect()
}

pub fn volatility(closes: &[f64], n: usize, bars_per_year: f64) -> Vec<Option<f64>> {
    let r = returns(closes);
    (0..closes.len())
        .map(|i| {
            if n < 2 || i < n {
                return None;
            }
            let w: Vec<f64> = r[i + 1 - n..=i]
                .iter()
                .map(|x| x.expect("return"))
                .collect();
            let m = w.iter().sum::<f64>() / n as f64;
            let var = w.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (n as f64 - 1.0);
            Some(var.sqrt() * bars_per_year.sqrt())
        })
        .collect()
}

pub fn wild_days(closes: &[f64], bars_per_year: f64) -> Vec<Option<bool>> {
    const VOL_DAYS: usize = 20;
    const MEDIAN_DAYS: usize = 252;
    let v = volatility(closes, VOL_DAYS, bars_per_year);
    (0..closes.len())
        .map(|i| {
            let today = v[i]?;
            if i < MEDIAN_DAYS {
                return None;
            }
            let mut prev: Vec<f64> = v[i - MEDIAN_DAYS..i]
                .iter()
                .copied()
                .collect::<Option<_>>()?;
            prev.sort_by(|a, b| a.total_cmp(b));
            let m = MEDIAN_DAYS / 2;
            let median = 0.5 * (prev[m - 1] + prev[m]);
            Some(today > median)
        })
        .collect()
}

pub fn above(closes: &[f64], line: &[Option<f64>]) -> Vec<Option<bool>> {
    closes
        .iter()
        .zip(line)
        .map(|(c, l)| l.map(|l| *c > l))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn sma_by_hand() {
        let s = sma(&[1.0, 2.0, 3.0, 4.0], 3);
        assert_eq!(s[1], None);
        assert!(close(s[2].unwrap(), 2.0));
        assert!(close(s[3].unwrap(), 3.0));
    }

    #[test]
    fn sma_last_is_the_last_sma() {
        let c = [1.0, 2.0, 3.0, 4.0];
        assert_eq!(sma_last(&c, 3), sma(&c, 3)[3]);
        assert_eq!(sma_last(&c, 5), None);
    }

    #[test]
    fn ema_by_hand() {
        let e = ema(&[1.0, 2.0, 3.0, 5.0], 3);
        assert_eq!(e[1], None);
        assert!(close(e[2].unwrap(), 2.0));
        assert!(close(e[3].unwrap(), 3.5));
    }

    #[test]
    fn rsi2_by_hand() {
        let r = rsi(&[10.0, 12.0, 11.0, 8.0, 9.0], 2);
        assert_eq!(r[1], None);
        assert!(close(r[2].unwrap(), 200.0 / 3.0));
        assert!(close(r[3].unwrap(), 100.0 - 100.0 / (1.0 + 2.0 / 7.0)));
        assert!(close(r[4].unwrap(), 100.0 - 100.0 / (1.0 + 6.0 / 7.0)));
        assert_eq!(rsi(&[1.0, 2.0, 3.0], 2)[2], Some(100.0));
    }

    #[test]
    fn highest_and_lowest_count_the_day() {
        let c = [3.0, 1.0, 2.0, 3.0, 0.5];
        assert_eq!(is_highest(&c, 3)[3], Some(true));
        assert_eq!(is_highest(&c, 3)[2], Some(false));
        assert_eq!(is_lowest(&c, 3)[4], Some(true));
        assert_eq!(is_lowest(&c, 3)[1], None);
    }

    #[test]
    fn volatility_by_hand() {
        let v = volatility(&[100.0, 110.0, 99.0], 2, 252.0);
        assert_eq!(v[1], None);
        assert!(close(v[2].unwrap(), 0.02_f64.sqrt() * 252.0_f64.sqrt()));
    }

    #[test]
    fn wild_needs_a_year_of_volatility() {
        let mut c = vec![100.0];
        for i in 1..400 {
            let m = if i < 380 { 0.001 } else { 0.03 };
            let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
            c.push(c[i - 1] * (1.0 + sign * m));
        }
        let w = wild_days(&c, 252.0);
        assert_eq!(w[200], None);
        assert_eq!(w[300], Some(false));
        assert_eq!(w[395], Some(true));
    }
}
