---
question: Mark pet 4 as sold.
tool: mark_pet_sold
arguments:
  pet_id: 4
  price: 120.00
roles: [staff]
tags: [inventory]
---
Name the pet by its id, and the price it is listed at: look it up with `inventory_lookup` first. A sale that names another price is refused and nothing changes. A sale at 400 dollars or more is not made at once: it waits for a manager, and `list_my_calls` says what became of it.
