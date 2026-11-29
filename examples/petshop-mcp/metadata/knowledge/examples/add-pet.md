---
question: Add a canary named Milo for 80 dollars.
tool: inventory_create
arguments:
  objects:
    - { name: Milo, category_id: 3, price: 80, status: available }
  returning: [id, name]
roles: [staff]
tags: [inventory]
---
