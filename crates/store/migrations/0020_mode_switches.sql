-- Jeszie's choice 0 (2026-11-28): a strategy's paper/live switch takes
-- effect only once it holds nothing in the mode it leaves. A switch asked
-- while it holds shares or has working orders waits here: at the next run
-- a bot sells all it holds there (market on open); Jeszie's own me book
-- waits for her own sales. Once that book is empty and its fills are read,
-- the mode row is written and this row goes. Each row is signed with the
-- seal key and marked in gateway/live_modes, as the mode rows are: a row
-- that does not check is not acted on (and said).
CREATE TABLE mode_switches (
    strategy TEXT PRIMARY KEY,
    to_mode TEXT NOT NULL CHECK (to_mode IN ('paper', 'live')),
    sig TEXT NOT NULL,
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL,
    -- What it waits on, as last said (the screen shows it).
    why TEXT NOT NULL DEFAULT ''
);
