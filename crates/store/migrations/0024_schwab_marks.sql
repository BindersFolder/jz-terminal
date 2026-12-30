-- Schwab ticket: marks on its rows. Additive: new columns only, nothing
-- dropped or rebuilt.

-- A look the watcher made for an unclear send: kept as every step is, but
-- folded into one line on the ticket's Journal.
ALTER TABLE schwab_orders ADD COLUMN watcher INTEGER NOT NULL DEFAULT 0;
-- When a send's Telegram line went. A send with an answer and no mark (a
-- stop came between them) is told at start.
ALTER TABLE schwab_orders ADD COLUMN told_at TEXT;
-- Jeszie's "I looked: it is not at Schwab" on an unclear send: the same
-- order may be previewed again.
ALTER TABLE schwab_orders ADD COLUMN released_at TEXT;
-- The sends answered before this migration were told then.
UPDATE schwab_orders SET told_at = COALESCE(answered_at, created_at) WHERE kind = 'place';

-- The number kept outside the store (schwab/trading.count, schwab/limits.count) when the row was
-- written; it is signed with the row. A row put back from an older copy
-- carries an older number.
ALTER TABLE schwab_trading ADD COLUMN counter INTEGER;
ALTER TABLE schwab_limits ADD COLUMN counter INTEGER;
