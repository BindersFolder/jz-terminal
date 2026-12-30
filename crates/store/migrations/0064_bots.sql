-- Bots typed in words. New tables only: an older program opens the store and never sees them.
-- A bot of mode watch sends no order: its trades are pretend ones, at prices really seen. A bot
-- keeps the mode it was made with. Prices and dollars are decimals in text.

-- asked: the questions back, as JSON, while state is asking. rule_version 0: no rule yet.
-- left_out: the typed words its rule does not hold, as JSON.
CREATE TABLE IF NOT EXISTS bots (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    said TEXT NOT NULL CHECK (said <> ''),
    state TEXT NOT NULL CHECK (state IN ('asking', 'draft', 'on', 'paused', 'ended')),
    mode TEXT NOT NULL CHECK (mode <> ''),
    rule_version INTEGER NOT NULL DEFAULT 0,
    message_id INTEGER,
    asked TEXT NOT NULL DEFAULT '[]',
    left_out TEXT NOT NULL DEFAULT '[]',
    day TEXT NOT NULL,
    started_at TEXT,
    ended_at TEXT,
    end_words TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_bots_state ON bots (state);
CREATE TRIGGER IF NOT EXISTS bots_keep_their_mode BEFORE UPDATE OF mode ON bots
BEGIN SELECT RAISE(ABORT, 'a bot keeps its mode'); END;

CREATE TABLE IF NOT EXISTS bot_rules (
    bot_id INTEGER NOT NULL,
    version INTEGER NOT NULL,
    rule TEXT NOT NULL,
    filled_in TEXT NOT NULL,
    at TEXT NOT NULL,
    PRIMARY KEY (bot_id, version)
);

-- One row for each mode: the user's four numbers for all its bots together.
CREATE TABLE IF NOT EXISTS bot_numbers (
    mode TEXT PRIMARY KEY,
    money TEXT NOT NULL,
    risk TEXT NOT NULL,
    day_loss TEXT NOT NULL,
    at_once INTEGER NOT NULL,
    at TEXT NOT NULL
);

-- did is NULL while a signal waits for a clear price.
CREATE TABLE IF NOT EXISTS bot_signals (
    id INTEGER PRIMARY KEY,
    bot_id INTEGER NOT NULL,
    rule_version INTEGER NOT NULL,
    signal_key TEXT NOT NULL,
    at TEXT NOT NULL,
    symbol TEXT NOT NULL,
    price TEXT,
    did TEXT CHECK (did IN ('bought', 'told', 'no_buy', 'missed')),
    words TEXT NOT NULL,
    UNIQUE (bot_id, signal_key)
);

-- in_price is the ask seen and out_price the bid seen, never the rule's own level. high: what a
-- trailing stop follows. kept_at: the rule is over and its stop goes on. wish_at: the user ended it.
-- day, day_from: the trading day its result counts in, and the price it counts from: the buy, or for
-- one kept overnight the last bid of the day before. last_bid: written each minute while it is open.
CREATE TABLE IF NOT EXISTS bot_trades (
    id INTEGER PRIMARY KEY,
    signal_id INTEGER NOT NULL UNIQUE,
    bot_id INTEGER NOT NULL,
    rule_version INTEGER NOT NULL,
    mode TEXT NOT NULL CHECK (mode <> ''),
    symbol TEXT NOT NULL,
    shares INTEGER NOT NULL CHECK (shares > 0),
    limit_price TEXT NOT NULL,
    stop TEXT,
    target TEXT,
    in_price TEXT NOT NULL,
    in_at TEXT NOT NULL,
    high TEXT NOT NULL,
    out_price TEXT,
    out_at TEXT,
    out_why TEXT,
    state TEXT NOT NULL CHECK (state IN ('open', 'over')),
    kept_at TEXT,
    wish_at TEXT,
    words TEXT NOT NULL DEFAULT '',
    day TEXT NOT NULL,
    day_from TEXT NOT NULL,
    last_bid TEXT
);
CREATE INDEX IF NOT EXISTS idx_bot_trades_state ON bot_trades (state);
CREATE INDEX IF NOT EXISTS idx_bot_trades_bot ON bot_trades (bot_id);

-- The day's loss was reached: no new buy that day, also after a recovery.
CREATE TABLE IF NOT EXISTS bot_days (
    mode TEXT NOT NULL,
    day TEXT NOT NULL,
    limit_hit_at TEXT NOT NULL,
    PRIMARY KEY (mode, day)
);
