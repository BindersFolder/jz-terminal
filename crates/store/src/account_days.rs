use anyhow::Result;
use chrono::NaiveDate;
use rusqlite::params;

use super::Store;

/// One account's day figure on one New York trading day.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountDay {
    pub account: String,
    pub day: NaiveDate,
    pub dollars: f64,
    /// Worked out by this program, not the broker's own figure.
    pub worked: bool,
    /// The account's value at the same read, where the broker gave it.
    pub value: Option<f64>,
    pub read_at: String,
}

impl Store {
    /// Keeps a day's figure in place of an older read of the same day.
    pub fn keep_account_day(&self, d: &AccountDay) -> Result<()> {
        self.conn().execute(
            "INSERT INTO account_days (account, day, dollars, worked, value, read_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT (account, day) DO UPDATE SET dollars = excluded.dollars, worked = excluded.worked,
             value = excluded.value, read_at = excluded.read_at WHERE excluded.read_at > read_at",
            params![d.account, d.day.to_string(), d.dollars, d.worked, d.value, d.read_at],
        )?;
        Ok(())
    }

    /// Every account's kept days from `from` on, oldest first.
    pub fn account_days(&self, from: NaiveDate) -> Result<Vec<AccountDay>> {
        let c = self.conn();
        let mut st = c.prepare_cached(
            "SELECT account, day, dollars, worked, value, read_at FROM account_days WHERE day >= ?1 ORDER BY day, account",
        )?;
        let rows = st
            .query_map([from.to_string()], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    AccountDay {
                        account: r.get(0)?,
                        day: from,
                        dollars: r.get(2)?,
                        worked: r.get(3)?,
                        value: r.get(4)?,
                        read_at: r.get(5)?,
                    },
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.into_iter()
            .map(|(day, d)| {
                Ok(AccountDay {
                    day: day.parse()?,
                    ..d
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_later_read_replaces_the_day_and_an_older_one_does_not() {
        let s = Store::open_in_memory().unwrap();
        let day = |d: u32| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        let row = |account: &str, d: u32, dollars: f64, read_at: &str| AccountDay {
            account: account.into(),
            day: day(d),
            dollars,
            worked: false,
            value: Some(1000.0),
            read_at: read_at.into(),
        };
        let evening = row("a", 24, 25.5, "2026-12-25T00:55:00.000Z");
        s.keep_account_day(&row("a", 24, 10.0, "2026-12-24T15:00:00.000Z"))
            .unwrap();
        s.keep_account_day(&evening).unwrap();
        s.keep_account_day(&row("a", 24, 99.0, "2026-12-24T16:00:00.000Z"))
            .unwrap();
        let other = AccountDay {
            value: None,
            worked: true,
            ..row("b", 24, -3.0, "2026-12-24T15:00:00.000Z")
        };
        s.keep_account_day(&other).unwrap();
        s.keep_account_day(&row("a", 23, 1.0, "2026-12-23T15:00:00.000Z"))
            .unwrap();
        assert_eq!(s.account_days(day(24)).unwrap(), vec![evening, other]);
        assert_eq!(s.account_days(day(1)).unwrap().len(), 3);
    }
}
