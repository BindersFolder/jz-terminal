-- The store's seal (Fix 6 audit, finding 1): a keyed hash of the limits,
-- the paper autonomy and the password's row, set by the program's own
-- writers and checked by the service at every run. `snapshot` holds the
-- sealed lines (the password only as a short hash of its hash), so a
-- change made around the program can be said in words.
CREATE TABLE store_seal (
    id          INTEGER PRIMARY KEY CHECK (id = 1),
    digest      TEXT NOT NULL,
    snapshot    TEXT NOT NULL,
    why         TEXT NOT NULL,
    sealed_at   TEXT NOT NULL
);
