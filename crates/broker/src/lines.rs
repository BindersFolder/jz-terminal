use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::{Instant, timeout, timeout_at};

use crate::{BrokerError, BrokerResult, Line, ReadLines};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum State {
    Clean,
    Draining,
    Poisoned,
}

pub(crate) struct States([Arc<watch::Sender<State>>; 3]);

impl Default for States {
    fn default() -> Self {
        Self(std::array::from_fn(|_| {
            Arc::new(watch::channel(State::Clean).0)
        }))
    }
}

impl States {
    fn of(&self, line: Line) -> &Arc<watch::Sender<State>> {
        &self.0[line as usize]
    }
}

pub(crate) trait Kind {
    const LINE: Line;
}

pub(crate) enum OnPositions {}
pub(crate) enum OnOpenOrders {}
pub(crate) enum OnCompleted {}

impl Kind for OnPositions {
    const LINE: Line = Line::Positions;
}
impl Kind for OnOpenOrders {
    const LINE: Line = Line::OpenOrders;
}
impl Kind for OnCompleted {
    const LINE: Line = Line::Completed;
}

pub(crate) struct Held<L: Kind> {
    deadline: Instant,
    t: Duration,
    _line: PhantomData<L>,
}

impl<L: Kind> Held<L> {
    pub(crate) fn deadline(&self) -> Instant {
        self.deadline
    }
    pub(crate) fn left(&self) -> Duration {
        self.deadline.saturating_duration_since(Instant::now())
    }
    pub(crate) fn drain_time(&self) -> Duration {
        self.t
    }
}

fn margin(t: Duration) -> Duration {
    (t / 20).min(Duration::from_secs(1))
}

pub(crate) type Drain = Pin<Box<dyn Future<Output = bool> + Send>>;

pub(crate) enum Read<T> {
    Whole(T),
    Cut(BrokerError, Option<Drain>),
}

impl<T> Read<T> {
    pub(crate) fn map<U>(self, f: impl FnOnce(T) -> U) -> Read<U> {
        match self {
            Read::Whole(v) => Read::Whole(f(v)),
            Read::Cut(e, d) => Read::Cut(e, d),
        }
    }
}

/// Poisons its line when dropped armed: a read that never came to its end
/// (cut by the line's time, or its task gone).
struct Mark {
    state: Arc<watch::Sender<State>>,
    armed: bool,
}

impl Drop for Mark {
    fn drop(&mut self) {
        if self.armed {
            self.state.send_replace(State::Poisoned);
        }
    }
}

impl ReadLines {
    pub(crate) async fn read<L, T, F, Fut>(
        &self,
        line: Option<Line>,
        t: Duration,
        read: F,
    ) -> BrokerResult<T>
    where
        L: Kind,
        F: FnOnce(Held<L>) -> Fut,
        Fut: Future<Output = Read<T>>,
    {
        if line != Some(L::LINE) {
            return Err(BrokerError::Broker("a shared read without its line".into()));
        }
        let what = L::LINE.what();
        let state = self.states.of(L::LINE).clone();
        let held = Held {
            deadline: Instant::now() + t - margin(t),
            t,
            _line: PhantomData,
        };
        self.one(line, t, async move {
            let mut seen = state.subscribe();
            let now = match timeout_at(
                held.deadline,
                seen.wait_for(|s| *s != State::Draining),
            )
            .await
            {
                Err(_) => {
                    return Err(BrokerError::Timeout(format!(
                        "{what}: an earlier read's answer was still being read off"
                    )));
                }
                Ok(Err(_)) => State::Poisoned,
                Ok(Ok(s)) => *s,
            };
            drop(seen);
            if now == State::Poisoned {
                return Err(BrokerError::Broker(format!(
                    "{what}: an earlier read's answer may still come on this connection; read again on a fresh one"
                )));
            }
            let mut mark = Mark {
                state: state.clone(),
                armed: true,
            };
            match read(held).await {
                Read::Whole(v) => {
                    mark.armed = false;
                    Ok(v)
                }
                Read::Cut(e, None) => Err(e),
                Read::Cut(e, Some(drain)) => {
                    mark.armed = false;
                    state.send_replace(State::Draining);
                    tokio::spawn(async move {
                        let mut mark = Mark {
                            state: state.clone(),
                            armed: true,
                        };
                        if let Ok(true) = timeout(t, drain).await {
                            mark.armed = false;
                            state.send_replace(State::Clean);
                        }
                    });
                    Err(e)
                }
            }
        })
        .await
    }

    pub(crate) fn poisoned(&self, line: Line) -> bool {
        *self.states.of(line).borrow() == State::Poisoned
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Frames, position_of, positions_to_end};
    use ibapi::prelude::*;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
    use tokio::sync::{broadcast, mpsc};

    type Wire = Option<(&'static str, f64)>;

    struct Shared(broadcast::Receiver<Wire>);

    impl Frames<PositionUpdate> for Shared {
        async fn next_frame(&mut self) -> Frame<PositionUpdate> {
            match self.0.recv().await {
                Ok(Some((symbol, shares))) => Some(Ok(SubscriptionItem::Data(
                    PositionUpdate::Position(ibapi::accounts::Position {
                        account: "DU1".into(),
                        contract: Contract {
                            symbol: symbol.into(),
                            security_type: ibapi::contracts::SecurityType::Stock,
                            currency: "USD".into(),
                            ..Default::default()
                        },
                        position: shares,
                        average_cost: 10.0,
                    }),
                ))),
                Ok(None) => Some(Ok(SubscriptionItem::Data(PositionUpdate::PositionEnd))),
                Err(_) => None,
            }
        }
    }

    fn send(gw: &broadcast::Sender<Wire>, frames: &[Wire]) {
        for f in frames {
            gw.send(*f).unwrap();
        }
    }

    fn shares(rows: &[crate::BrokerPosition]) -> Vec<(&str, f64)> {
        rows.iter().map(|p| (p.symbol.as_str(), p.shares)).collect()
    }

    type PositionsRead = Pin<Box<dyn Future<Output = Read<Vec<crate::BrokerPosition>>> + Send>>;

    fn stand_in_read(
        gw: &broadcast::Sender<Wire>,
        asked: &mpsc::UnboundedSender<()>,
    ) -> impl FnOnce(Held<OnPositions>) -> PositionsRead + use<> {
        let (gw, asked) = (gw.clone(), asked.clone());
        move |h| {
            Box::pin(async move {
                let mut sub = Shared(gw.subscribe());
                asked.send(()).unwrap();
                match positions_to_end(&mut sub, "DU1", h.left(), position_of).await {
                    Ok(rows) => Read::Whole(rows),
                    Err(e) => {
                        let t = h.drain_time();
                        let drain =
                            async move { positions_to_end(&mut sub, "", t, |_| ()).await.is_ok() };
                        Read::Cut(e, Some(Box::pin(drain)))
                    }
                }
            })
        }
    }

    #[tokio::test]
    async fn after_a_cut_read_the_next_read_never_ends_on_its_answer() {
        let t = Duration::from_millis(100);
        let (gw, _keep) = broadcast::channel::<Wire>(64);
        let mut a = Shared(gw.subscribe());
        let cut = positions_to_end(&mut a, "DU1", t, position_of).await;
        assert!(matches!(cut, Err(BrokerError::Timeout(_))), "{cut:?}");
        drop(a);
        send(&gw, &[Some(("SPY", 7.0))]);
        let mut b = Shared(gw.subscribe());
        send(&gw, &[Some(("TLT", 2.0)), None]);
        send(&gw, &[Some(("SPY", 7.0)), Some(("TLT", 2.0)), None]);
        let taken = positions_to_end(&mut b, "DU1", t, position_of)
            .await
            .unwrap();
        assert_eq!(
            shares(&taken),
            vec![("TLT", 2.0)],
            "the stand-in shows the danger"
        );

        let lines = Arc::new(ReadLines::default());
        let (gw, _keep) = broadcast::channel::<Wire>(64);
        let (asked_tx, mut asked) = mpsc::unbounded_channel();
        let line = Some(Line::Positions);
        let first = lines.read(line, t, stand_in_read(&gw, &asked_tx)).await;
        assert!(matches!(first, Err(BrokerError::Timeout(_))), "{first:?}");
        asked.recv().await.unwrap();
        send(&gw, &[Some(("SPY", 7.0))]);
        let next = {
            let (lines, read) = (lines.clone(), stand_in_read(&gw, &asked_tx));
            tokio::spawn(async move { lines.read(line, Duration::from_secs(2), read).await })
        };
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(
            asked.try_recv().is_err(),
            "the next read asked while the answer was owed"
        );
        send(&gw, &[Some(("TLT", 2.0)), None]);
        asked.recv().await.unwrap();
        send(&gw, &[Some(("SPY", 7.0)), Some(("TLT", 2.0)), None]);
        let whole = next.await.unwrap().unwrap();
        assert_eq!(shares(&whole), vec![("SPY", 7.0), ("TLT", 2.0)]);
        assert!(!lines.poisoned(Line::Positions));
    }

    fn counted<T: Send + 'static>(
        n: &Arc<AtomicUsize>,
        end: impl FnOnce() -> Read<T> + Send + 'static,
    ) -> impl FnOnce(Held<OnPositions>) -> Pin<Box<dyn Future<Output = Read<T>> + Send>> {
        let n = n.clone();
        move |_| {
            n.fetch_add(1, SeqCst);
            Box::pin(async move { end() })
        }
    }

    #[tokio::test]
    async fn a_line_whose_answer_may_still_come_is_refused() {
        let t = Duration::from_millis(60);
        let line = Some(Line::Positions);
        let calls = Arc::new(AtomicUsize::new(0));
        let refused = |out: &BrokerResult<u8>| matches!(out, Err(BrokerError::Broker(m)) if m.contains("fresh one"));

        let lines = ReadLines::default();
        let out = lines
            .read(
                line,
                t,
                counted(&calls, || {
                    Read::<u8>::Cut(BrokerError::Timeout("send".into()), None)
                }),
            )
            .await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))));
        assert!(lines.poisoned(Line::Positions));
        let out = lines
            .read(line, t, counted(&calls, || Read::Whole(1u8)))
            .await;
        assert!(refused(&out), "{out:?}");
        assert_eq!(calls.load(SeqCst), 1);
        assert!(!lines.poisoned(Line::OpenOrders) && !lines.poisoned(Line::Completed));

        let lines = ReadLines::default();
        let out: BrokerResult<u8> = lines
            .read(line, t, |_: Held<OnPositions>| std::future::pending())
            .await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))));
        assert!(lines.poisoned(Line::Positions));

        let lines = Arc::new(ReadLines::default());
        let never: Drain = Box::pin(std::future::pending());
        let out: BrokerResult<u8> = lines
            .read(line, t, move |_: Held<OnPositions>| async move {
                Read::Cut(BrokerError::Timeout("cut".into()), Some(never))
            })
            .await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))));
        assert!(
            !lines.poisoned(Line::Positions),
            "read on, not yet poisoned"
        );
        let began = Instant::now();
        let out = lines
            .read(
                line,
                Duration::from_millis(20),
                counted(&calls, || Read::Whole(1u8)),
            )
            .await;
        assert!(matches!(out, Err(BrokerError::Timeout(_))), "{out:?}");
        assert!(began.elapsed() < Duration::from_millis(60));
        tokio::time::sleep(t * 2).await;
        assert!(lines.poisoned(Line::Positions));
        let out = lines
            .read(line, t, counted(&calls, || Read::Whole(1u8)))
            .await;
        assert!(refused(&out), "{out:?}");
        assert_eq!(calls.load(SeqCst), 1, "a refused line read");
    }

    #[tokio::test]
    async fn a_read_runs_only_on_its_own_line() {
        let lines = ReadLines::default();
        let calls = Arc::new(AtomicUsize::new(0));
        let t = Duration::from_millis(100);
        for _ in 0..2 {
            let out = lines
                .read(
                    Some(Line::Positions),
                    t,
                    counted(&calls, || Read::Whole(5u8)),
                )
                .await;
            assert_eq!(out.unwrap(), 5);
        }
        assert!(!lines.poisoned(Line::Positions));
        for wrong in [None, Some(Line::OpenOrders), Some(Line::Completed)] {
            let out = lines
                .read(wrong, t, counted(&calls, || Read::Whole(5u8)))
                .await;
            assert!(matches!(out, Err(BrokerError::Broker(_))), "{out:?}");
        }
        assert_eq!(calls.load(SeqCst), 2);
    }

    const SHARED_CALLS: [&str; 7] = [
        ".positions(",
        ".positions_multi(",
        ".open_orders(",
        ".all_open_orders(",
        ".auto_open_orders(",
        ".completed_orders(",
        ".account_updates(",
    ];

    fn signature_before(code: &str, at: usize) -> &str {
        let mut end = at;
        while let Some(k) = code[..end].rfind("fn ") {
            let word = code[..k]
                .chars()
                .next_back()
                .is_none_or(|c| !crate::exercise_scan::is_ident(c));
            if word {
                let open = code[k..].find('{').map_or(code.len(), |e| k + e);
                return &code[k..open];
            }
            end = k;
        }
        ""
    }

    fn unheld(src: &str) -> (usize, Vec<usize>) {
        let code = crate::exercise_scan::code_only(src);
        let (mut calls, mut lines) = (0, vec![]);
        for call in SHARED_CALLS {
            let mut from = 0;
            while let Some(k) = code[from..].find(call) {
                let at = from + k;
                calls += 1;
                if !signature_before(&code, at).contains("Held<") {
                    lines.push(code[..at].matches('\n').count() + 1);
                }
                from = at + call.len();
            }
        }
        lines.sort();
        (calls, lines)
    }

    #[test]
    fn a_shared_stream_call_without_its_held_is_caught() {
        let caught = [
            "async fn f(c: &Client) { let s = c.positions().await; }",
            "async fn f(c: &Client) {\n    c\n        .all_open_orders()\n        .await;\n}",
            "async fn f(c: &Client) { c.completed_orders(true).await; }",
            "fn f(h: &Held<OnPositions>) {}\nasync fn g(c: &Client) { c.positions().await; }",
            "async fn f(c: &Client) { let r = |x| x; c.account_updates(&a).await; }",
        ];
        for src in caught {
            let (n, lines) = unheld(src);
            assert_eq!(n, 1, "{src}");
            assert_eq!(lines.len(), 1, "not caught: {src}");
        }
        assert_eq!(unheld(caught[1]).1, vec![3]);
        let held = [
            "async fn f(h: Held<OnPositions>, c: &Client) { c.positions().await; }",
            "async fn f<L: Kind>(h: &Held<L>, c: &Client) {\n    c.all_open_orders().await;\n}",
            "fn f() { let s = \"c.positions()\"; }",
            "// c.positions()",
            "fn f(l: &ReadLines) { l.positions.lock(); }",
            "async fn open_orders(&self) {}",
        ];
        for src in held {
            assert!(unheld(src).1.is_empty(), "caught wrongly: {src}");
        }
    }

    #[test]
    fn every_shared_stream_call_in_the_broker_takes_its_held() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![];
        let mut dirs = vec![dir];
        while let Some(d) = dirs.pop() {
            for e in std::fs::read_dir(&d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    dirs.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    files.push(p);
                }
            }
        }
        for must in ["lib.rs", "options.rs", "lines.rs"] {
            assert!(
                files.iter().any(|f| f.ends_with(must)),
                "{must} not scanned"
            );
        }
        let (mut calls, mut hits) = (0, vec![]);
        for f in &files {
            let (n, lines) = unheld(&std::fs::read_to_string(f).unwrap());
            calls += n;
            hits.extend(lines.iter().map(|l| format!("{}:{l}", f.display())));
        }
        assert!(hits.is_empty(), "a shared read without its line: {hits:?}");
        assert!(calls >= 6, "only {calls} shared-stream calls found");
    }
}
