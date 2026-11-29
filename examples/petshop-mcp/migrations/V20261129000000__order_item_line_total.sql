-- What one order line earned: the units sold times the price each sold at.
--
-- A quantity a metric adds up is declared here, where the rest of the schema
-- is, and not as an expression inside the metric: the `order_lines` cube
-- (metadata/cubes/order_lines.yaml) sums this column and writes no SQL.
-- Generated and stored, so it cannot disagree with the two columns it is
-- computed from, and no writer can set it.

ALTER TABLE order_item
    ADD COLUMN line_total numeric(12, 2)
        GENERATED ALWAYS AS (quantity * unit_price) STORED;
