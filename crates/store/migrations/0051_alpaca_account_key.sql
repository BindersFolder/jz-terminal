-- An Alpaca Preview keeps a key of the account it was made in; Send reads
-- the account again and sends only when it is the same one. NULL: made
-- before this, with no account kept.

ALTER TABLE alpaca_orders ADD COLUMN account_key TEXT;
ALTER TABLE alpaca_live_orders ADD COLUMN account_key TEXT;
