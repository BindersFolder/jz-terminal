use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Paced reads, all of them together, go out at most this often: four a
/// second, a fifth of Kalshi's twenty.
pub const GAP: Duration = Duration::from_millis(250);
pub const CLEAR: Duration = Duration::from_secs(1);
const LOOK_AGAIN: Duration = Duration::from_millis(50);

#[derive(Default)]
struct State {
    first: u32,
    quiet_until: Option<Instant>,
    look_at: Option<Instant>,
    last: Option<Instant>,
}

#[derive(Default)]
pub struct Pace {
    st: Mutex<State>,
}

fn times() -> (Duration, Duration) {
    if cfg!(any(test, feature = "fake")) {
        (Duration::ZERO, Duration::ZERO)
    } else {
        (GAP, CLEAR)
    }
}

pub struct First(Arc<Pace>, bool);

impl Drop for First {
    fn drop(&mut self) {
        let mut s = self.0.lock();
        s.first = s.first.saturating_sub(1);
        if !self.1 {
            return;
        }
        let until = Instant::now() + times().1;
        s.quiet_until = Some(s.quiet_until.map_or(until, |q| q.max(until)));
    }
}

impl Pace {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.st.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn first(self: &Arc<Self>) -> First {
        self.lock().first += 1;
        First(self.clone(), true)
    }

    /// First, with no quiet second after it: for the tries of a hit stop, which come so often that
    /// a page would never be read.
    pub fn first_no_rest(self: &Arc<Self>) -> First {
        self.lock().first += 1;
        First(self.clone(), false)
    }

    pub fn look_due(&self, at: Option<Instant>) {
        self.lock().look_at = at;
    }

    pub(crate) fn wait(&self, deadline: Option<Instant>) -> bool {
        let (gap, clear) = times();
        loop {
            let now = Instant::now();
            let Some(at) = next(&mut self.lock(), now, gap, clear) else {
                return true;
            };
            if deadline.is_some_and(|d| at >= d) {
                return false;
            }
            std::thread::sleep((at - now).min(Duration::from_millis(100)));
        }
    }
}

fn next(s: &mut State, now: Instant, gap: Duration, clear: Duration) -> Option<Instant> {
    if s.first > 0 {
        return Some(now + LOOK_AGAIN);
    }
    let mut at = now;
    if let Some(q) = s.quiet_until {
        at = at.max(q);
    }
    if let Some(l) = s.look_at
        && at + clear >= l
        && at <= l + clear
    {
        at = l + clear;
    }
    if let Some(p) = s.last {
        at = at.max(p + gap);
    }
    if at <= now {
        s.last = Some(now);
        None
    } else {
        Some(at)
    }
}

thread_local! {
    static PACED: std::cell::RefCell<Option<Arc<Pace>>> = const { std::cell::RefCell::new(None) };
}

pub fn paced<T>(p: &Arc<Pace>, f: impl FnOnce() -> T) -> T {
    paced_as(Some(p.clone()), f)
}

pub(crate) fn paced_as<T>(p: Option<Arc<Pace>>, f: impl FnOnce() -> T) -> T {
    struct Back(Option<Option<Arc<Pace>>>);
    impl Drop for Back {
        fn drop(&mut self) {
            let old = self.0.take().flatten();
            PACED.with(|x| x.replace(old));
        }
    }
    let _back = Back(Some(PACED.with(|x| x.replace(p))));
    f()
}

pub fn unpaced<T>(f: impl FnOnce() -> T) -> T {
    paced_as(None, f)
}

pub(crate) fn current() -> Option<Arc<Pace>> {
    PACED.with(|x| x.borrow().clone())
}

pub struct GiveWay {
    pace: Arc<Pace>,
    gave: std::sync::atomic::AtomicBool,
}

impl GiveWay {
    pub(crate) fn now(&self) -> bool {
        let first = self.pace.lock().first > 0;
        if first {
            self.gave.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        first
    }
}

thread_local! {
    static GIVES: std::cell::RefCell<Option<Arc<GiveWay>>> = const { std::cell::RefCell::new(None) };
}

pub fn giving_way<T>(p: &Arc<Pace>, f: impl FnOnce() -> T) -> (T, bool) {
    struct Back(Option<Option<Arc<GiveWay>>>);
    impl Drop for Back {
        fn drop(&mut self) {
            let old = self.0.take().flatten();
            GIVES.with(|x| x.replace(old));
        }
    }
    let g = Arc::new(GiveWay {
        pace: p.clone(),
        gave: false.into(),
    });
    let _back = Back(Some(GIVES.with(|x| x.replace(Some(g.clone())))));
    let out = f();
    (out, g.gave.load(std::sync::atomic::Ordering::SeqCst))
}

pub(crate) fn gives_way() -> Option<Arc<GiveWay>> {
    GIVES.with(|x| x.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    const MS: Duration = Duration::from_millis(1);

    #[test]
    fn paced_reads_go_one_a_quarter_second_whatever_asks() {
        let mut s = State::default();
        let t = Instant::now();
        assert_eq!(next(&mut s, t, GAP, CLEAR), None);
        assert_eq!(next(&mut s, t + 10 * MS, GAP, CLEAR), Some(t + GAP));
        assert_eq!(next(&mut s, t + GAP, GAP, CLEAR), None);
    }

    #[test]
    fn none_goes_while_a_look_a_send_or_a_cancel_runs_nor_a_second_after() {
        let mut s = State {
            first: 1,
            ..State::default()
        };
        let t = Instant::now();
        assert!(next(&mut s, t, GAP, CLEAR).is_some());
        s.first = 0;
        s.quiet_until = Some(t + CLEAR);
        assert_eq!(next(&mut s, t, GAP, CLEAR), Some(t + CLEAR));
        assert_eq!(next(&mut s, t + CLEAR, GAP, CLEAR), None);
    }

    #[test]
    fn none_goes_in_the_second_before_a_due_look_nor_the_second_after_it() {
        let t = Instant::now();
        let look = t + Duration::from_secs(10);
        let mut s = State {
            look_at: Some(look),
            ..State::default()
        };
        assert_eq!(next(&mut s, t, GAP, CLEAR), None);
        for at in [look - 900 * MS, look, look + 500 * MS] {
            assert_eq!(next(&mut s, at, GAP, CLEAR), Some(look + CLEAR), "{at:?}");
        }
        assert_eq!(next(&mut s, look + CLEAR, GAP, CLEAR), None);
        s.look_at = None;
        assert_eq!(next(&mut s, look + 2 * CLEAR, GAP, CLEAR), None);
    }

    #[test]
    fn a_page_read_that_panics_leaves_its_thread_unpaced() {
        let p = Arc::new(Pace::default());
        let crashed = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            paced(&p, || panic!("a page read crashed"))
        }));
        assert!(crashed.is_err());
        assert!(current().is_none());
        let _first = p.first();
        assert!(current().is_none_or(|q| q.wait(Some(Instant::now() + 50 * MS))));
    }

    #[test]
    fn a_job_that_panics_leaves_no_end_on_its_thread() {
        let crashed =
            std::panic::catch_unwind(|| crate::until(Instant::now(), || panic!("a job crashed")));
        assert!(crashed.is_err());
        assert!(crate::UNTIL.with(|u| u.get()).is_none());
    }

    #[test]
    fn a_read_whose_turn_comes_past_its_deadline_is_not_sent() {
        let p = Arc::new(Pace::default());
        let g = p.first();
        let began = Instant::now();
        assert!(!p.wait(Some(Instant::now() + 120 * MS)));
        assert!(began.elapsed() < Duration::from_secs(1));
        drop(g);
        assert!(p.wait(Some(Instant::now() + 120 * MS)));
    }
}
