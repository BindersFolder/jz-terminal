CREATE TABLE IF NOT EXISTS replays (
    id INTEGER PRIMARY KEY,
    symbol TEXT NOT NULL,
    title TEXT NOT NULL DEFAULT '',
    capture_mode TEXT NOT NULL CHECK (capture_mode IN ('snapshot', 'live')),
    bar_size TEXT NOT NULL DEFAULT '1m',
    source TEXT NOT NULL DEFAULT '',
    started_at TEXT NOT NULL,
    ended_at TEXT NOT NULL,
    grade TEXT NOT NULL DEFAULT '' CHECK (grade IN ('', 'A', 'B', 'C', 'D')),
    tags_json TEXT NOT NULL DEFAULT '[]',
    trade_id INTEGER,
    bars_json TEXT NOT NULL DEFAULT '[]',
    ticks_json TEXT NOT NULL DEFAULT '[]',
    executions_json TEXT NOT NULL DEFAULT '[]',
    drawings_json TEXT NOT NULL DEFAULT '[]',
    news_json TEXT NOT NULL DEFAULT '[]',
    bar_count INTEGER NOT NULL DEFAULT 0,
    tick_count INTEGER NOT NULL DEFAULT 0,
    execution_count INTEGER NOT NULL DEFAULT 0,
    brokers_json TEXT NOT NULL DEFAULT '[]',
    warnings_json TEXT NOT NULL DEFAULT '[]',
    executions_truncated INTEGER NOT NULL DEFAULT 0 CHECK (executions_truncated IN (0, 1)),
    stream_safe INTEGER NOT NULL DEFAULT 0 CHECK (stream_safe IN (0, 1)),
    created_by TEXT NOT NULL DEFAULT 'jeszie',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);
CREATE INDEX IF NOT EXISTS replays_by_symbol ON replays (symbol, started_at, deleted_at);
CREATE INDEX IF NOT EXISTS replays_by_trade ON replays (trade_id, deleted_at);

CREATE TABLE IF NOT EXISTS replay_notes (
    id INTEGER PRIMARY KEY,
    replay_id INTEGER NOT NULL REFERENCES replays(id),
    at_ms INTEGER NOT NULL,
    bar_time TEXT NOT NULL DEFAULT '',
    price REAL CHECK (price IS NULL OR price > 0),
    kind TEXT NOT NULL DEFAULT 'note' CHECK (kind IN ('note', 'level')),
    tag TEXT NOT NULL DEFAULT '' CHECK (tag IN ('', 'entry', 'exit', 'good', 'mistake', 'idea')),
    text TEXT NOT NULL,
    author TEXT NOT NULL DEFAULT 'jeszie' CHECK (author IN ('jeszie', 'ai')),
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    deleted_at TEXT
);
CREATE INDEX IF NOT EXISTS replay_notes_by_replay ON replay_notes (replay_id, at_ms, deleted_at);
