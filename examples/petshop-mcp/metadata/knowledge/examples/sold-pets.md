---
question: Which pets have we sold?
tool: inventory_lookup
arguments:
  columns: [id, name, price]
  where: { status: { _eq: sold } }
  order_by: { id: asc }
roles: [staff]
tags: [inventory, sales]
source: analyst
---
