-- The session an order was sent for (regular, extended, overnight) and, for
-- the engine's orders, the day it counts toward for Jeszie's own money
-- limits. Additive: existing rows are regular, and their limit day is their
-- session day (only the me book reads it).
ALTER TABLE orders ADD COLUMN session TEXT NOT NULL DEFAULT 'regular';
ALTER TABLE orders ADD COLUMN limit_day TEXT;
UPDATE orders SET limit_day = session_day;
ALTER TABLE alpaca_orders ADD COLUMN session TEXT NOT NULL DEFAULT 'regular';
ALTER TABLE webull_orders ADD COLUMN session TEXT NOT NULL DEFAULT 'regular';
