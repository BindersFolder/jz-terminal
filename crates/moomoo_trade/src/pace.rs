//! Each mode's own pace: exits are counted and never refused; sends and reads always leave room
//! for them, and reads give way before sends.

use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// Sends and reads together in any 60 seconds (a builder default, under Moomoo's 100).
pub const SENDS_AND_READS_A_MINUTE: usize = 60;
/// Every request in any 60 seconds, exits included, past which sends and reads wait: 20 of it is
/// kept for exits (a builder default).
pub const ALL_A_MINUTE: usize = 80;
/// Reads stop here, so the last of the sends' and reads' room is for sends (a builder default).
pub const READS_A_MINUTE: usize = 50;
/// Orders that open or add, in any 30 seconds (a builder default).
pub const OPENS_IN_30_S: usize = 15;

const MINUTE: Duration = Duration::from_secs(60);
const HALF: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lane {
    /// A sale, a cancel, or the lookup a cancel needs: counted, never refused.
    Exit,
    /// An order that opens or adds.
    Send,
    /// Looks, money, lists, read-backs.
    Read,
}

#[derive(Default)]
struct State {
    exits: VecDeque<Instant>,
    sends: VecDeque<Instant>,
    reads: VecDeque<Instant>,
    cool_until: Option<Instant>,
}

fn prune(q: &mut VecDeque<Instant>, now: Instant) {
    while q
        .front()
        .is_some_and(|t| now.saturating_duration_since(*t) >= MINUTE)
    {
        q.pop_front();
    }
}

impl State {
    fn prune_all(&mut self, now: Instant) {
        prune(&mut self.exits, now);
        prune(&mut self.sends, now);
        prune(&mut self.reads, now);
    }
}

#[derive(Default)]
pub struct Pace {
    state: Mutex<State>,
}

impl Pace {
    pub fn new() -> Self {
        Self::default()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn take_room(&self, lane: Lane) -> Result<(), String> {
        self.take_at(lane, Instant::now())
    }

    pub fn take_at(&self, lane: Lane, now: Instant) -> Result<(), String> {
        let mut s = self.lock();
        s.prune_all(now);
        if lane == Lane::Exit {
            s.exits.push_back(now);
            return Ok(());
        }
        if let Some(left) = s.cool_until.filter(|t| *t > now).map(|t| t - now) {
            return Err(format!(
                "held back by Moomoo's last answer: nothing but sales and cancels is asked for {} more seconds",
                left.as_secs().max(1)
            ));
        }
        let ours = s.sends.len() + s.reads.len();
        let all = ours + s.exits.len();
        if ours >= SENDS_AND_READS_A_MINUTE || all >= ALL_A_MINUTE {
            let n = if all >= ALL_A_MINUTE { all } else { ours };
            return Err(format!(
                "{n} requests to Moomoo within 60 seconds already, the rest kept for sales and cancels; nothing more was asked, try again shortly"
            ));
        }
        match lane {
            Lane::Read => {
                if ours >= READS_A_MINUTE {
                    return Err(format!(
                        "{ours} requests to Moomoo within 60 seconds already; reads wait so orders have room, try again shortly"
                    ));
                }
                s.reads.push_back(now);
            }
            Lane::Send => {
                let recent = s
                    .sends
                    .iter()
                    .filter(|t| now.saturating_duration_since(**t) < HALF)
                    .count();
                if recent >= OPENS_IN_30_S {
                    return Err(format!(
                        "{recent} orders to Moomoo within 30 seconds already; nothing more was sent, try again shortly"
                    ));
                }
                s.sends.push_back(now);
            }
            Lane::Exit => unreachable!("taken above"),
        }
        Ok(())
    }

    /// Moomoo asked for a pause: sends and reads wait; exits do not.
    pub fn cool_for(&self, d: Duration) {
        self.cool_at(Instant::now(), d)
    }

    pub fn cool_at(&self, now: Instant, d: Duration) {
        let d = d.min(Duration::from_secs(crate::MOST_COOL_S));
        let Some(until) = now.checked_add(d) else {
            return;
        };
        let mut s = self.lock();
        if s.cool_until.is_none_or(|t| t < until) {
            s.cool_until = Some(until);
        }
    }

    /// Requests in the last minute (exits, sends, reads), for the screen.
    pub fn used(&self) -> (usize, usize, usize) {
        let now = Instant::now();
        let mut s = self.lock();
        s.prune_all(now);
        (s.exits.len(), s.sends.len(), s.reads.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_give_way_first_then_sends_and_exits_never_wait() {
        let p = Pace::new();
        let t = Instant::now();
        for _ in 0..READS_A_MINUTE {
            p.take_at(Lane::Read, t).unwrap();
        }
        assert!(p.take_at(Lane::Read, t).unwrap_err().contains("reads wait"));
        for _ in 0..(SENDS_AND_READS_A_MINUTE - READS_A_MINUTE) {
            p.take_at(Lane::Send, t).unwrap();
        }
        let late = t + Duration::from_secs(59);
        assert!(p.take_at(Lane::Send, late).is_err());
        for _ in 0..200 {
            p.take_at(Lane::Exit, late).unwrap();
        }
        assert!(p.take_at(Lane::Read, t + Duration::from_secs(61)).is_err());
        p.take_at(Lane::Read, late + MINUTE).unwrap();
    }

    #[test]
    fn exits_fill_the_kept_room_and_then_sends_and_reads_wait() {
        let p = Pace::new();
        let t = Instant::now();
        for _ in 0..ALL_A_MINUTE {
            p.take_at(Lane::Exit, t).unwrap();
        }
        let e = p.take_at(Lane::Read, t).unwrap_err();
        assert!(e.starts_with(&format!("{ALL_A_MINUTE} requests")), "{e}");
        assert!(p.take_at(Lane::Send, t).is_err());
        p.take_at(Lane::Exit, t).unwrap();
        p.take_at(Lane::Send, t + MINUTE).unwrap();
    }

    #[test]
    fn a_huge_back_off_is_capped_and_never_panics() {
        let p = Pace::new();
        let t = Instant::now();
        p.cool_at(t, Duration::MAX);
        assert!(p.take_at(Lane::Read, t).is_err());
        p.take_at(Lane::Read, t + Duration::from_secs(crate::MOST_COOL_S + 1))
            .unwrap();
    }

    #[test]
    fn at_most_fifteen_opens_in_thirty_seconds() {
        let p = Pace::new();
        let t = Instant::now();
        for _ in 0..OPENS_IN_30_S {
            p.take_at(Lane::Send, t).unwrap();
        }
        assert!(p.take_at(Lane::Send, t).unwrap_err().contains("30 seconds"));
        p.take_at(Lane::Read, t).unwrap();
        p.take_at(Lane::Exit, t).unwrap();
        p.take_at(Lane::Send, t + HALF).unwrap();
    }

    #[test]
    fn a_back_off_holds_sends_and_reads_but_never_an_exit_and_is_never_shortened() {
        let p = Pace::new();
        let t = Instant::now();
        p.cool_at(t, Duration::from_secs(60));
        p.cool_at(t, Duration::from_secs(2));
        let mid = t + Duration::from_secs(30);
        assert!(p.take_at(Lane::Read, mid).is_err());
        assert!(p.take_at(Lane::Send, mid).is_err());
        p.take_at(Lane::Exit, mid).unwrap();
        p.take_at(Lane::Read, t + Duration::from_secs(61)).unwrap();
        const { assert!(ALL_A_MINUTE < 100 && READS_A_MINUTE < SENDS_AND_READS_A_MINUTE) };
    }
}
