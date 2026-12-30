CREATE TABLE IF NOT EXISTS askj_eval_runs (
    id INTEGER PRIMARY KEY,
    batch_id TEXT NOT NULL DEFAULT '',
    role TEXT NOT NULL,
    prompt_title TEXT NOT NULL,
    prompt_text TEXT NOT NULL,
    context_symbol TEXT NOT NULL DEFAULT '',
    replay_id INTEGER,
    model TEXT NOT NULL,
    provider TEXT NOT NULL,
    ok INTEGER NOT NULL DEFAULT 1,
    error TEXT NOT NULL DEFAULT '',
    ttft_ms INTEGER NOT NULL DEFAULT 0,
    latency_ms INTEGER NOT NULL DEFAULT 0,
    input_tokens INTEGER NOT NULL DEFAULT 0,
    output_tokens INTEGER NOT NULL DEFAULT 0,
    cache_read INTEGER NOT NULL DEFAULT 0,
    cost_usd REAL NOT NULL DEFAULT 0.0,
    tool_calls_ok INTEGER NOT NULL DEFAULT 0,
    tool_calls_err INTEGER NOT NULL DEFAULT 0,
    response_text TEXT NOT NULL DEFAULT '',
    rating INTEGER,
    tags TEXT NOT NULL DEFAULT '',
    notes TEXT NOT NULL DEFAULT '',
    created_at TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_askj_eval_runs_role_model ON askj_eval_runs(role, model, created_at);

CREATE TABLE IF NOT EXISTS askj_threads (
    conversation_id INTEGER PRIMARY KEY,
    title TEXT NOT NULL DEFAULT '',
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS askj_model_favorites (
    model TEXT PRIMARY KEY,
    pinned_at TEXT NOT NULL
);
