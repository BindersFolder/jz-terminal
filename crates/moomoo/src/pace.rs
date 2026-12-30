use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// REST requests a minute, half of Moomoo's 100 a minute per address (a builder default).
pub const REST_PER_MINUTE: usize = 50;
/// After HTTP 429 or -12011, nothing is asked for this long (a builder default).
pub const BLOCKED_COOL_S: u64 = 60;
/// After -13 (Moomoo's quota service down), nothing is asked for this long (a builder default).
pub const UNAVAILABLE_COOL_S: u64 = 10;

const WINDOW: Duration = Duration::from_secs(60);

pub struct Pace {
    most: usize,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    sent: VecDeque<Instant>,
    cool_until: Option<Instant>,
}

impl Pace {
    pub fn new(most: usize) -> Self {
        Self {
            most,
            state: Mutex::new(State::default()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn take(&self) -> Result<(), String> {
        self.take_at(Instant::now())
    }

    pub(crate) fn take_at(&self, now: Instant) -> Result<(), String> {
        let mut s = self.lock();
        if let Some(left) = s.cool_until.filter(|t| *t > now).map(|t| t - now) {
            return Err(format!(
                "held back by Moomoo's last answer: nothing is asked for {} more seconds",
                left.as_secs().max(1)
            ));
        }
        s.sent
            .retain(|t| now.saturating_duration_since(*t) < WINDOW);
        if s.sent.len() >= self.most {
            return Err(format!(
                "{} requests to Moomoo within 60 seconds already; nothing more was asked, try again shortly",
                self.most
            ));
        }
        s.sent.push_back(now);
        Ok(())
    }

    pub fn cool_for(&self, d: Duration) {
        self.cool_at(Instant::now(), d)
    }

    pub(crate) fn cool_at(&self, now: Instant, d: Duration) {
        let until = now + d;
        let mut s = self.lock();
        if s.cool_until.is_none_or(|t| t < until) {
            s.cool_until = Some(until);
        }
    }

    pub fn used(&self) -> (usize, usize) {
        let now = Instant::now();
        let mut s = self.lock();
        s.sent
            .retain(|t| now.saturating_duration_since(*t) < WINDOW);
        (s.sent.len(), self.most)
    }

    pub fn cooling_s(&self) -> Option<u64> {
        let now = Instant::now();
        self.lock()
            .cool_until
            .filter(|t| *t > now)
            .map(|t| (t - now).as_secs().max(1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_minute_holds_at_most_the_ceiling_and_frees_as_it_ages() {
        let p = Pace::new(3);
        let t0 = Instant::now();
        for _ in 0..3 {
            p.take_at(t0).unwrap();
        }
        assert!(p.take_at(t0).unwrap_err().contains("3 requests"));
        p.take_at(t0 + Duration::from_secs(61)).unwrap();
    }

    #[test]
    fn a_back_off_holds_everything_until_it_ends_and_a_shorter_one_never_shortens_it() {
        let p = Pace::new(50);
        let t0 = Instant::now();
        p.cool_at(t0, Duration::from_secs(60));
        p.cool_at(t0, Duration::from_secs(2));
        assert!(p.take_at(t0 + Duration::from_secs(30)).is_err());
        p.take_at(t0 + Duration::from_secs(61)).unwrap();
        const { assert!(REST_PER_MINUTE < 100) };
    }
}
