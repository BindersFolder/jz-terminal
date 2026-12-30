-- Jeszie's (or, once she confirms, Claude's) recorded, time-boxed
-- instructions to a rule bot, inside her limits, mode and autonomy. Kept in
-- the store, never in a strategy's settings: a tested rule's code and
-- version id do not change. kind: skip_entries (no new entries), exit_sleeve
-- (sell that sleeve's shares at the next open), hold_core (keep the core's
-- fund; no switch). Sessions are New York trading days, first and last.
CREATE TABLE bot_instructions (
    id            INTEGER PRIMARY KEY,
    strategy      TEXT NOT NULL,
    mode          TEXT NOT NULL,
    kind          TEXT NOT NULL CHECK (kind IN ('skip_entries', 'exit_sleeve', 'hold_core')),
    symbol        TEXT NOT NULL DEFAULT '',
    first_session TEXT NOT NULL,
    last_session  TEXT NOT NULL,
    given_by      TEXT NOT NULL,
    given_at      TEXT NOT NULL,
    note          TEXT NOT NULL DEFAULT '',
    cancelled_at  TEXT,
    cancelled_by  TEXT
);
