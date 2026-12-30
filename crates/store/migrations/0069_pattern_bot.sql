-- Post-scanner candlestick pattern paper bot config and trade journal.
CREATE TABLE IF NOT EXISTS scanner_pattern_bot_config (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    enabled INTEGER NOT NULL DEFAULT 0,
    scanners_json TEXT NOT NULL,
    patterns_json TEXT NOT NULL,
    timeframe TEXT NOT NULL DEFAULT '5m',
    brokers_json TEXT NOT NULL,
    size_dollars REAL NOT NULL DEFAULT 500.0,
    stop_mode TEXT NOT NULL DEFAULT 'pattern_low',
    stop_pct REAL NOT NULL DEFAULT 3.0,
    target_r REAL NOT NULL DEFAULT 2.0,
    max_open INTEGER NOT NULL DEFAULT 3,
    daily_loss_dollars REAL NOT NULL DEFAULT 200.0,
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS scanner_pattern_bot_trades (
    id INTEGER PRIMARY KEY,
    day TEXT NOT NULL,
    symbol TEXT NOT NULL,
    scanner TEXT NOT NULL,
    pattern TEXT NOT NULL,
    timeframe TEXT NOT NULL,
    broker_tag TEXT NOT NULL DEFAULT 'internal',
    status TEXT NOT NULL DEFAULT 'open',
    shares INTEGER NOT NULL,
    entry_price REAL NOT NULL,
    stop_price REAL NOT NULL,
    target_price REAL NOT NULL,
    exit_price REAL,
    exit_reason TEXT,
    pnl_dollars REAL,
    r_multiple REAL,
    mfe_pct REAL NOT NULL DEFAULT 0.0,
    mae_pct REAL NOT NULL DEFAULT 0.0,
    opened_at TEXT NOT NULL,
    closed_at TEXT,
    bar_at_secs INTEGER NOT NULL
);

CREATE UNIQUE INDEX IF NOT EXISTS scanner_idx_pattern_bot_dedupe
    ON scanner_pattern_bot_trades(day, symbol, pattern, timeframe, bar_at_secs);
CREATE INDEX IF NOT EXISTS scanner_idx_pattern_bot_status_day
    ON scanner_pattern_bot_trades(status, day DESC, id DESC);
