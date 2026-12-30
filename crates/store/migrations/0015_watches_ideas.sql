-- Watches (F8): standing instructions the service checks later, on fresh
-- data only, and Ideas for you: one inbox where scans, watches and Claude
-- put what they found. Nothing in either table places, changes or cancels
-- an order; a watch may only prepare a ticket for the me book (a row in
-- ticket_drafts that Jeszie previews and sends herself).
--
-- kind: price (spec {cond: above|below, level} or {cond, line: {p1, p2}}),
-- scan (spec {scan: candles|volume, target, when: after_close|before_open}),
-- news (spec {condition, words, guard?: {symbol, cond, level}}).
-- action: notify, or ticket (spec.ticket {side, shares, order_type,
-- limit_price?}); "act" is refused until Claude's own book and live mode.
CREATE TABLE watches (
    id              INTEGER PRIMARY KEY,
    owner           TEXT NOT NULL CHECK (owner IN ('jeszie', 'claude')),
    kind            TEXT NOT NULL CHECK (kind IN ('price', 'scan', 'news')),
    symbol          TEXT NOT NULL DEFAULT '',
    spec            TEXT NOT NULL,
    action          TEXT NOT NULL CHECK (action IN ('notify', 'ticket')),
    label           TEXT NOT NULL,
    expires_at      TEXT NOT NULL,
    cooldown_mins   INTEGER NOT NULL,
    muted           INTEGER NOT NULL DEFAULT 0,
    drawing_id      INTEGER,
    state           TEXT NOT NULL DEFAULT 'new',
    state_detail    TEXT NOT NULL DEFAULT '',
    last_checked_at TEXT,
    last_fired_at   TEXT,
    created_by      TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    deleted_at      TEXT
);

-- A watch's full history: every firing, every change of state (cannot be
-- checked, checked again), every judgment of a news watch.
CREATE TABLE watch_events (
    id          INTEGER PRIMARY KEY,
    watch_id    INTEGER NOT NULL,
    at          TEXT NOT NULL,
    what        TEXT NOT NULL,
    seen        TEXT NOT NULL DEFAULT '',
    why         TEXT NOT NULL DEFAULT '',
    evidence    TEXT NOT NULL DEFAULT '{}'
);
CREATE INDEX watch_events_by_watch ON watch_events (watch_id);

-- Ideas for you. kind: finding (a scan's or a watch's), idea (Claude's own,
-- unasked), instruction (an instruction to a bot Claude proposes; nothing
-- happens until Jeszie confirms it with one tap).
CREATE TABLE ideas (
    id           INTEGER PRIMARY KEY,
    source       TEXT NOT NULL CHECK (source IN ('scan', 'watch', 'claude', 'bot')),
    kind         TEXT NOT NULL DEFAULT 'finding',
    symbol       TEXT NOT NULL DEFAULT '',
    title        TEXT NOT NULL,
    why          TEXT NOT NULL DEFAULT '',
    evidence     TEXT NOT NULL DEFAULT '{}',
    watch_id     INTEGER,
    status       TEXT NOT NULL DEFAULT 'new',
    created_at   TEXT NOT NULL,
    decided_at   TEXT
);
