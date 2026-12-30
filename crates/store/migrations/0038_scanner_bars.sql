-- Intraday bars read by the scanner (5-minute candles), kept for the
-- scanner rank-decile audit's later returns (+5 min, +30 min, close).
-- New table only; no existing table changes.
CREATE TABLE IF NOT EXISTS scanner_bars (
    symbol   TEXT NOT NULL,
    day      TEXT NOT NULL,
    at       TEXT NOT NULL,
    open     REAL NOT NULL,
    high     REAL NOT NULL,
    low      REAL NOT NULL,
    close    REAL NOT NULL,
    volume   REAL NOT NULL,
    PRIMARY KEY (symbol, at)
);
CREATE INDEX IF NOT EXISTS scanner_bars_by_day ON scanner_bars (day, symbol);
