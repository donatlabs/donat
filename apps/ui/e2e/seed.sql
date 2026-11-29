-- Three weeks of the pet shop's orders, for the stand e2e/stack.sh serves.
--
-- examples/petshop-mcp seeds two orders, both placed the day it is migrated,
-- so its numbers have one day and nothing to compare it with. The Numbers
-- screen draws a daily chart; this gives it days to draw. Only orders and
-- their lines: no pet changes hands, and nothing the agent screens declare is
-- touched.
INSERT INTO orders (customer_id, status, created_at)
SELECT CASE WHEN day % 3 = 0 THEN '2' ELSE '1' END,
       CASE
         WHEN day < 3 THEN 'placed'
         WHEN day < 7 THEN 'shipped'
         WHEN day % 9 = 0 THEN 'cancelled'
         ELSE 'delivered'
       END,
       date_trunc('day', now()) - make_interval(days => day) + make_interval(hours => 9 + (day * 7 + n) % 9)
FROM generate_series(1, 20) AS day,
     generate_series(1, 1 + day % 3) AS n;

-- One or two lines an order, at the price each pet is listed at.
INSERT INTO order_item (order_id, pet_id, quantity, unit_price)
SELECT o.id, p.id, CASE WHEN p.id = 5 AND o.id % 2 = 1 THEN 2 ELSE 1 END, p.price
FROM orders o
JOIN pet p ON p.id IN (1 + o.id % 5, 3 + (o.id % 2) * 2)
WHERE o.created_at < date_trunc('day', now());
