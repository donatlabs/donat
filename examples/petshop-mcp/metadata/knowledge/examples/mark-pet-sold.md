---
question: Mark pet 4 as sold.
tool: inventory_update
arguments:
  where: { id: { _eq: 4 } }
  set: { status: sold }
  returning: [id, name, status]
roles: [staff]
tags: [inventory]
---
