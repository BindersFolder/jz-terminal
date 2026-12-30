use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use serde_json::Value;

/// A price source's answers, kept so that a question asked again soon is not sent twice.
#[derive(Default)]
pub(crate) struct Kept(Mutex<HashMap<String, (Instant, Value)>>);

impl Kept {
    /// The answer under a key, while it is younger than `age`.
    pub(crate) fn get(&self, key: &str, age: Duration) -> Option<Value> {
        let k = self.0.lock().expect("kept answers");
        k.get(key)
            .filter(|(at, _)| at.elapsed() < age)
            .map(|(_, v)| v.clone())
    }

    /// When the answer kept under a key was read; now, where one has yet to be read.
    pub(crate) fn read_at(&self, key: &str, age: Duration) -> String {
        let k = self.0.lock().expect("kept answers");
        let since = k.get(key).map(|(at, _)| at.elapsed());
        (chrono::Utc::now() - since.filter(|s| *s < age).unwrap_or_default()).to_rfc3339()
    }

    /// Keeps an answer. Those older than `age` go, and with `max` the oldest beyond that many.
    pub(crate) fn put(&self, key: String, v: Value, age: Duration, max: Option<usize>) {
        let mut k = self.0.lock().expect("kept answers");
        k.retain(|_, (at, _)| at.elapsed() < age);
        if max.is_some_and(|m| k.len() >= m)
            && let Some(oldest) = k
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(s, _)| s.clone())
        {
            k.remove(&oldest);
        }
        k.insert(key, (Instant::now(), v));
    }
}
