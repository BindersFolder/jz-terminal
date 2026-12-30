CREATE TABLE IF NOT EXISTS ticket_guard_daily (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    giveback_on INTEGER NOT NULL DEFAULT 0,
    giveback_pct TEXT DEFAULT '50',
    giveback_min_peak TEXT DEFAULT '100',
    strikes_on INTEGER NOT NULL DEFAULT 0,
    strikes INTEGER DEFAULT 3,
    morning_check_on INTEGER NOT NULL DEFAULT 0,
    morning_check_day TEXT,
    trading_hours_on INTEGER NOT NULL DEFAULT 0,
    no_buys_before TEXT DEFAULT '09:45',
    no_buys_after TEXT DEFAULT '15:30',
    updated_at TEXT NOT NULL
);
