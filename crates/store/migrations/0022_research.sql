-- The research desk (F9). Every try is kept and never deleted: a trading
-- idea (words, the rule ASKJ read from them, the run's numbers) or a
-- question (its report, sources and cost). Nothing here trades, sends an
-- order or changes a bot, a mode, a limit or an autonomy. No existing table
-- changes.
--
-- state, for an idea: draft (a rule not run yet), refused (the words gave no
-- rule the program can test), queued, running, passed, failed, not_finished
-- (stopped by a restart or the time limit), error; for a question: queued,
-- running, done, not_finished, error.
CREATE TABLE research_tries (
    id           INTEGER PRIMARY KEY,
    kind         TEXT NOT NULL CHECK (kind IN ('idea', 'question')),
    words        TEXT NOT NULL,
    family       TEXT NOT NULL DEFAULT '',
    ticker       TEXT NOT NULL DEFAULT '',
    settings     TEXT NOT NULL DEFAULT '{}',
    filled       TEXT NOT NULL DEFAULT '{}',
    version_id   TEXT NOT NULL DEFAULT '',
    parent_id    INTEGER,
    state        TEXT NOT NULL,
    step         TEXT NOT NULL DEFAULT '',
    stage        INTEGER,
    stopped_at   TEXT NOT NULL DEFAULT '',
    result       TEXT NOT NULL DEFAULT '{}',
    trades       TEXT NOT NULL DEFAULT '[]',
    report       TEXT NOT NULL DEFAULT '',
    sources      TEXT NOT NULL DEFAULT '[]',
    cost_usd     REAL NOT NULL DEFAULT 0,
    idea_id      INTEGER,
    created_at   TEXT NOT NULL,
    queued_at    TEXT,
    started_at   TEXT,
    finished_at  TEXT
);
CREATE INDEX research_tries_by_state ON research_tries (state);

-- Gate 6 for the desk's rules: run once per version id, as
-- results/bot1/gate_log.jsonl keeps it for the research programs.
CREATE TABLE research_gate_log (
    version_id  TEXT PRIMARY KEY,
    try_id      INTEGER NOT NULL,
    result      TEXT NOT NULL,
    created_at  TEXT NOT NULL
);
