/// Fixed 600-second (10-minute) ring buffer for zero-allocation intraday rolling metrics.
pub const RING_SECONDS: usize = 900;

#[derive(Debug, Clone, Copy, Default)]
struct SecondBucket {
    epoch_sec: u64,
    volume: u64,
    min_price: f64,
    max_price: f64,
    has_trade: bool,
}

#[derive(Debug, Clone)]
pub struct WindowMetrics {
    pub volume: u64,
    pub min_price: Option<f64>,
    pub max_price: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct RollingWindow {
    buckets: Box<[SecondBucket; RING_SECONDS]>,
    latest_sec: u64,
}

impl Default for RollingWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl RollingWindow {
    pub fn new() -> Self {
        Self {
            buckets: Box::new([SecondBucket::default(); RING_SECONDS]),
            latest_sec: 0,
        }
    }

    /// Record a validated trade in O(1) time with zero allocations.
    pub fn record(&mut self, epoch_sec: u64, price: f64, size: u64) {
        if epoch_sec > self.latest_sec {
            self.latest_sec = epoch_sec;
        }
        // Ignore stale trades older than the 10-minute window.
        if self.latest_sec.saturating_sub(epoch_sec) >= RING_SECONDS as u64 {
            return;
        }
        let idx = (epoch_sec as usize) % RING_SECONDS;
        let slot = &mut self.buckets[idx];
        if slot.epoch_sec != epoch_sec || !slot.has_trade {
            *slot = SecondBucket {
                epoch_sec,
                volume: size,
                min_price: price,
                max_price: price,
                has_trade: true,
            };
        } else {
            slot.volume = slot.volume.saturating_add(size);
            if price < slot.min_price {
                slot.min_price = price;
            }
            if price > slot.max_price {
                slot.max_price = price;
            }
        }
    }

    /// Compute volume, low, and high over the last `lookback_secs` ending at `now_sec`.
    /// Bounded O(600) scan over a contiguous L1-cache-friendly array (~19 KB per symbol).
    pub fn query(&self, now_sec: u64, lookback_secs: u64) -> WindowMetrics {
        let clamped = lookback_secs.min(RING_SECONDS as u64);
        let cutoff = now_sec.saturating_sub(clamped);

        let mut volume: u64 = 0;
        let mut min_price: Option<f64> = None;
        let mut max_price: Option<f64> = None;

        for b in self.buckets.iter() {
            if b.has_trade && b.epoch_sec >= cutoff && b.epoch_sec <= now_sec {
                volume = volume.saturating_add(b.volume);
                min_price = Some(match min_price {
                    Some(cur) => cur.min(b.min_price),
                    None => b.min_price,
                });
                max_price = Some(match max_price {
                    Some(cur) => cur.max(b.max_price),
                    None => b.max_price,
                });
            }
        }

        WindowMetrics {
            volume,
            min_price,
            max_price,
        }
    }
}
