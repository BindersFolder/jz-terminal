use anyhow::Result;
use rusqlite::{Connection, OptionalExtension, params};

use super::{Store, insert_change_in};
use crate::asset::OrderAsset;

/// The ticket a crypto switch belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CryptoTicket {
    Webull,
    Alpaca,
}

impl CryptoTicket {
    /// The ticket as its switch row keeps it.
    pub fn word(self) -> &'static str {
        match self {
            CryptoTicket::Webull => "webull_ticket",
            CryptoTicket::Alpaca => "alpaca_ticket",
        }
    }

    fn name(self) -> &'static str {
        match self {
            CryptoTicket::Webull => "Webull",
            CryptoTicket::Alpaca => "Alpaca",
        }
    }
}

/// A switch row as kept: on, by, at, signature.
pub type SwitchRow = Option<(bool, String, String, String)>;

/// The check of a crypto switch's row, made inside the transaction that holds, arms or takes a
/// crypto row.
pub type CryptoGate<'a> = &'a dyn Fn(SwitchRow) -> bool;

fn mode_word(live: bool) -> &'static str {
    if live { "live" } else { "paper" }
}

fn switch_in(c: &Connection, t: CryptoTicket, live: bool) -> Result<SwitchRow> {
    Ok(c.query_row(
        "SELECT is_on, set_by, set_at, sig FROM alpaca_webull_crypto WHERE ticket = ?1 AND mode = ?2",
        params![t.word(), mode_word(live)],
        |r| Ok((r.get::<_, i64>(0)? != 0, r.get(1)?, r.get(2)?, r.get(3)?)),
    )
    .optional()?)
}

/// Whether an order of `asset` may be held, armed or taken under the crypto switch, read on `c`:
/// a stock always may; a crypto order only when `gate` is given, and then a buy only while it
/// reads the switch on. A coin is never shorted, so a coin sale only reduces: it goes with the
/// switch off, unread or unsigned.
pub(crate) fn passes(
    c: &Connection,
    t: CryptoTicket,
    live: bool,
    asset: OrderAsset,
    sells: bool,
    gate: Option<CryptoGate>,
) -> Result<bool> {
    if asset != OrderAsset::Crypto {
        return Ok(true);
    }
    match gate {
        Some(_) if sells => Ok(true),
        Some(g) => Ok(g(switch_in(c, t, live)?)),
        None => Ok(false),
    }
}

/// The asset of the row a Preview ref names in `table`, and whether it sells; a stock buy when
/// there is no such row.
pub(crate) fn asset_of(
    c: &Connection,
    table: &str,
    preview_ref: &str,
) -> Result<(OrderAsset, bool)> {
    Ok(c.query_row(
        &format!("SELECT asset, side FROM {table} WHERE preview_ref = ?1"),
        [preview_ref],
        |r| Ok((r.get(0)?, r.get::<_, String>(1)? == "sell")),
    )
    .optional()?
    .unwrap_or_default())
}

impl Store {
    pub fn crypto_trading(&self, t: CryptoTicket, live: bool) -> Result<SwitchRow> {
        switch_in(&self.conn(), t, live)
    }

    pub fn set_crypto_trading(
        &self,
        t: CryptoTicket,
        live: bool,
        on: bool,
        by: &str,
        at: &str,
        sig: &str,
    ) -> Result<()> {
        let mut c = self.conn();
        let tx = c.transaction()?;
        let before = switch_in(&tx, t, live)?.map(|r| r.0);
        tx.execute(
            "INSERT INTO alpaca_webull_crypto (ticket, mode, is_on, set_by, set_at, sig) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
             ON CONFLICT (ticket, mode) DO UPDATE SET is_on = ?3, set_by = ?4, set_at = ?5, sig = ?6",
            params![t.word(), mode_word(live), on as i64, by, at, sig],
        )?;
        let word = |b: bool| if b { "on" } else { "off" };
        let what = format!("{} crypto {}", t.name(), mode_word(live));
        insert_change_in(
            &tx,
            (
                "alpaca_webull_crypto",
                &format!("{what} trading {}", word(before == Some(true))),
                &format!("{what} trading {}", word(on)),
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
    fn each_crypto_switch_is_its_own_row_and_none_is_off() {
        let s = Store::open_in_memory().unwrap();
        for t in [CryptoTicket::Webull, CryptoTicket::Alpaca] {
            for live in [false, true] {
                assert_eq!(s.crypto_trading(t, live).unwrap(), None);
            }
        }
        s.set_crypto_trading(CryptoTicket::Webull, false, true, "screen", "t1", "sig")
            .unwrap();
        let (on, by, at, sig) = s
            .crypto_trading(CryptoTicket::Webull, false)
            .unwrap()
            .unwrap();
        assert!(on && by == "screen" && at == "t1" && sig == "sig");
        assert_eq!(s.crypto_trading(CryptoTicket::Webull, true).unwrap(), None);
        assert_eq!(s.crypto_trading(CryptoTicket::Alpaca, false).unwrap(), None);
        s.set_crypto_trading(CryptoTicket::Webull, false, false, "screen", "t2", "")
            .unwrap();
        assert!(
            !s.crypto_trading(CryptoTicket::Webull, false)
                .unwrap()
                .unwrap()
                .0
        );
    }

    #[test]
    fn a_stock_passes_and_a_crypto_order_needs_its_gate_on() {
        let s = Store::open_in_memory().unwrap();
        let c = s.conn();
        let on: CryptoGate = &|r| r.is_some_and(|r| r.0);
        let t = CryptoTicket::Alpaca;
        assert!(passes(&c, t, false, OrderAsset::Stock, false, None).unwrap());
        assert!(!passes(&c, t, false, OrderAsset::Crypto, false, None).unwrap());
        assert!(!passes(&c, t, false, OrderAsset::Crypto, false, Some(on)).unwrap());
        drop(c);
        s.set_crypto_trading(t, false, true, "screen", "t1", "sig")
            .unwrap();
        let c = s.conn();
        assert!(passes(&c, t, false, OrderAsset::Crypto, false, Some(on)).unwrap());
        assert!(!passes(&c, t, false, OrderAsset::Crypto, false, None).unwrap());
        assert!(!passes(&c, t, true, OrderAsset::Crypto, false, Some(on)).unwrap());
    }

    // Order rule B1, its crypto note: a switch that is off stops coin buys only.
    #[test]
    fn a_coin_sale_passes_with_its_switch_off_or_unread_and_a_buy_does_not() {
        let s = Store::open_in_memory().unwrap();
        let read = std::cell::Cell::new(0);
        let off: CryptoGate = &|_| {
            read.set(read.get() + 1);
            false
        };
        for t in [CryptoTicket::Webull, CryptoTicket::Alpaca] {
            for live in [false, true] {
                let c = s.conn();
                assert!(passes(&c, t, live, OrderAsset::Crypto, true, Some(off)).unwrap());
                assert!(!passes(&c, t, live, OrderAsset::Crypto, false, Some(off)).unwrap());
                assert!(
                    !passes(&c, t, live, OrderAsset::Crypto, true, None).unwrap(),
                    "an un-gated writer never takes a coin row"
                );
                assert!(passes(&c, t, live, OrderAsset::Stock, true, None).unwrap());
                drop(c);
                s.set_crypto_trading(t, live, false, "screen", "t", "not signed")
                    .unwrap();
            }
        }
        assert_eq!(read.get(), 4, "only the buys read the switch");
    }
}
