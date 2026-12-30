-- The live step. A strategy's mode and its live autonomy: no row means
-- paper and alerts. Each row is signed with the seal key by the program's
-- logged-in doors that write it (the mode switch, the Limits page); a row
-- whose signature does not check is read as paper and alerts (and said).
CREATE TABLE strategy_modes (
    strategy TEXT PRIMARY KEY,
    mode TEXT NOT NULL CHECK (mode IN ('paper', 'live')),
    live_autonomy TEXT NOT NULL CHECK (live_autonomy IN ('alerts', 'approve', 'auto')),
    sig TEXT NOT NULL,
    set_by TEXT NOT NULL,
    set_at TEXT NOT NULL
);
-- The live account id the live Gateway reported the first time it logged
-- in; every later login must report the same one.
CREATE TABLE live_account (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    account TEXT NOT NULL,
    first_seen_at TEXT NOT NULL
);
-- What the live account held outside the program the first time the live
-- side read it (Jeszie's own shares): taken off before the books are
-- compared with the broker, so her own holdings never halt a live book.
CREATE TABLE live_baseline (
    symbol TEXT PRIMARY KEY,
    shares REAL NOT NULL,
    recorded_at TEXT NOT NULL
);
