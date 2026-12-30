CREATE TABLE IF NOT EXISTS askj_memory (
    id INTEGER PRIMARY KEY,
    kind TEXT NOT NULL,
    title TEXT NOT NULL,
    setup_tag TEXT NOT NULL DEFAULT '',
    rules TEXT NOT NULL,
    triggers TEXT NOT NULL DEFAULT '',
    traps TEXT NOT NULL DEFAULT '',
    regime TEXT NOT NULL DEFAULT 'any',
    active INTEGER NOT NULL DEFAULT 1,
    source TEXT NOT NULL DEFAULT 'jeszie',
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_askj_memory_kind_active ON askj_memory(kind, active, updated_at);
