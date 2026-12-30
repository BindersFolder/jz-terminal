-- The 5 Pillars scanner. New tables only; no existing table changes.
--
-- scanner_trades: Jeszie's trade log, one row per round trip. The entry and
-- exit fills are rows of `fills`, named by id; every number of the row is
-- worked out from them when the row is made and never written back to a
-- fill, a book, a position or an order. Jeszie's own picks: the time frame
-- of the trade, the candle pattern, notes and the chart picture's file.
-- scan_at_entry: the scan's values for the symbol at the entry (JSON), or
-- '' for no scan at entry.
CREATE TABLE IF NOT EXISTS scanner_trades (
    id                INTEGER PRIMARY KEY,
    strategy          TEXT NOT NULL,
    mode              TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    symbol            TEXT NOT NULL,
    side              TEXT NOT NULL CHECK (side IN ('long', 'short')),
    entry_fill_ids    TEXT NOT NULL,
    exit_fill_ids     TEXT NOT NULL,
    entry_at          TEXT NOT NULL,
    exit_at           TEXT NOT NULL,
    hold_secs         INTEGER,
    shares            REAL NOT NULL,
    entry_price       REAL NOT NULL,
    exit_price        REAL NOT NULL,
    gross_usd         REAL NOT NULL,
    commission_usd    REAL NOT NULL,
    pnl_usd           REAL NOT NULL,
    cents_per_share   REAL NOT NULL,
    scan_at_entry     TEXT NOT NULL DEFAULT '',
    time_frame        TEXT NOT NULL DEFAULT '' CHECK (time_frame IN ('', '10 sec', '1 min', '5 min')),
    candle_pattern    TEXT NOT NULL DEFAULT '',
    notes             TEXT NOT NULL DEFAULT '',
    chart_picture     TEXT NOT NULL DEFAULT '',
    created_by        TEXT NOT NULL,
    created_at        TEXT NOT NULL,
    updated_at        TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS scanner_trades_by_entry ON scanner_trades (entry_at);

-- Which row each fill is in. The unique index is what keeps one fill out of
-- two round trips.
CREATE TABLE IF NOT EXISTS scanner_trade_fills (
    fill_id   INTEGER NOT NULL,
    trade_id  INTEGER NOT NULL
);
CREATE UNIQUE INDEX IF NOT EXISTS scanner_trade_fills_one_row ON scanner_trade_fills (fill_id);

-- The scanner's settings: its switch (off unless a row says on), the
-- preset, the relative volume's days and the MY OWN numbers.
CREATE TABLE IF NOT EXISTS scanner_settings (
    key         TEXT PRIMARY KEY,
    value       TEXT NOT NULL,
    by          TEXT NOT NULL,
    updated_at  TEXT NOT NULL
);
