CREATE TABLE IF NOT EXISTS ticket_guard_risk (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    daily_loss_on INTEGER NOT NULL DEFAULT 0,
    daily_loss_dollars TEXT,
    max_trades_on INTEGER NOT NULL DEFAULT 0,
    max_trades_per_day INTEGER,
    cooldown_on INTEGER NOT NULL DEFAULT 0,
    cooldown_minutes INTEGER,
    fat_finger_on INTEGER NOT NULL DEFAULT 0,
    fat_finger_pct TEXT,
    fat_finger_dollars TEXT,
    stale_quote_on INTEGER NOT NULL DEFAULT 0,
    stale_quote_seconds INTEGER,
    updated_at TEXT NOT NULL
);
