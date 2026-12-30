use anyhow::Result;
use rusqlite::{OptionalExtension, params};

use super::{Store, insert_change_in, now};

/// Contracts a futures order may carry, and contracts an account may hold open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FuturesCap {
    pub per_order: i64,
    pub open: i64,
}

impl Default for FuturesCap {
    fn default() -> Self {
        Self {
            per_order: 1,
            open: 2,
        }
    }
}

impl FuturesCap {
    /// Below 1 reads as 0 (no futures order passes); above 100 reads as 100.
    pub fn clamped(self) -> Self {
        let c = |v: i64| if v < 1 { 0 } else { v.min(100) };
        Self {
            per_order: c(self.per_order),
            open: c(self.open),
        }
    }
}

impl Store {
    /// The cap for one broker and mode, clamped; the seed when none was set.
    pub fn futures_cap(&self, broker: &str, mode: &str) -> Result<FuturesCap> {
        let row = self
            .conn()
            .query_row(
                "SELECT per_order, open_max FROM futures_caps WHERE broker = ?1 AND mode = ?2",
                params![broker, mode],
                |r| {
                    Ok(FuturesCap {
                        per_order: r.get(0)?,
                        open: r.get(1)?,
                    })
                },
            )
            .optional()?;
        Ok(row.unwrap_or_default().clamped())
    }

    pub fn set_futures_cap(
        &self,
        broker: &str,
        mode: &str,
        cap: FuturesCap,
        by: &str,
    ) -> Result<()> {
        let before = self.futures_cap(broker, mode)?;
        let mut c = self.conn();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT INTO futures_caps (broker, mode, per_order, open_max, set_by, set_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) ON CONFLICT (broker, mode) DO UPDATE SET \
             per_order = ?3, open_max = ?4, set_by = ?5, set_at = ?6",
            params![broker, mode, cap.per_order, cap.open, by, now()],
        )?;
        let words = |c: FuturesCap| format!("{} per order, {} open", c.per_order, c.open);
        insert_change_in(
            &tx,
            (
                &format!("futures_caps.{broker}.{mode}"),
                &words(before),
                &words(cap),
                by,
            ),
        )?;
        tx.commit()?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn futures_caps_start_at_one_per_order_and_two_open() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(
            s.futures_cap("broker", "live").unwrap(),
            FuturesCap {
                per_order: 1,
                open: 2
            }
        );
        let cap = FuturesCap {
            per_order: 3,
            open: 5,
        };
        s.set_futures_cap("broker", "live", cap, "t").unwrap();
        assert_eq!(s.futures_cap("broker", "live").unwrap(), cap);
        assert_eq!(
            s.futures_cap("broker", "paper").unwrap(),
            FuturesCap::default()
        );
    }

    #[test]
    fn a_futures_cap_reads_clamped_to_zero_and_a_hundred() {
        let s = Store::open_in_memory().unwrap();
        for (set, read) in [(0, 0), (-3, 0), (1, 1), (100, 100), (500, 100)] {
            let cap = FuturesCap {
                per_order: set,
                open: set,
            };
            s.set_futures_cap("broker", "paper", cap, "t").unwrap();
            assert_eq!(
                s.futures_cap("broker", "paper").unwrap(),
                FuturesCap {
                    per_order: read,
                    open: read
                },
                "{set}"
            );
        }
    }
}
