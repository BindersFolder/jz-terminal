-- ASKJ's daily data pack: built by the service (after the evening run,
-- before the open, and on demand from Setup), never by Claude. Sent as a
-- cached block of every chat request until the next build. Holds no secret
-- and no account number beyond the shortened one.
CREATE TABLE askj_pack (
    id          INTEGER PRIMARY KEY,
    built_at    TEXT NOT NULL,
    why         TEXT NOT NULL,
    text        TEXT NOT NULL,
    tokens      INTEGER NOT NULL,
    holds       TEXT NOT NULL,
    left_out    TEXT NOT NULL
);
