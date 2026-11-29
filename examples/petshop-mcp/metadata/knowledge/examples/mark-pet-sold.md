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
Name the pet by its id. Two pets may share a name, and a `where` on the name would mark every one of them sold.
