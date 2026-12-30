-- The quote a Webull opening was priced or sized from: its own time in ms and its source,
-- kept with the hold so a Send's deadline outlives the process.

ALTER TABLE webull_orders ADD COLUMN quote_at_ms INTEGER;
ALTER TABLE webull_orders ADD COLUMN quote_src TEXT;
ALTER TABLE webull_live_orders ADD COLUMN quote_at_ms INTEGER;
ALTER TABLE webull_live_orders ADD COLUMN quote_src TEXT;
