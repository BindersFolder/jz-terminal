-- Crypto rows beside stock rows in the Webull and Alpaca order tables, paper
-- and live apart as before. Additive: columns only. Every row already kept
-- reads as a stock. Nothing writes a crypto row yet.

ALTER TABLE webull_orders ADD COLUMN asset TEXT NOT NULL DEFAULT 'stock' CHECK (asset IN ('stock', 'crypto'));
ALTER TABLE webull_live_orders ADD COLUMN asset TEXT NOT NULL DEFAULT 'stock' CHECK (asset IN ('stock', 'crypto'));
ALTER TABLE alpaca_orders ADD COLUMN asset TEXT NOT NULL DEFAULT 'stock' CHECK (asset IN ('stock', 'crypto'));
ALTER TABLE alpaca_live_orders ADD COLUMN asset TEXT NOT NULL DEFAULT 'stock' CHECK (asset IN ('stock', 'crypto'));

-- Alpaca crypto goes gtc or ioc. NULL: a stock row, which goes day.
ALTER TABLE alpaca_orders ADD COLUMN time_in_force TEXT CHECK (time_in_force IS NULL OR time_in_force IN ('gtc', 'ioc'));
ALTER TABLE alpaca_live_orders ADD COLUMN time_in_force TEXT CHECK (time_in_force IS NULL OR time_in_force IN ('gtc', 'ioc'));
