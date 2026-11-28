---
description: Change the price only of a pet that is still available, and name the pet by its id.
roles: [staff]
applies_to:
  tools: [inventory_update]
  columns: [pet.price, pet.status]
tags: [inventory, prices]
---
A pending pet is reserved at the price its shopper saw, and the price of a
sold pet is history: change neither. Before `inventory_update` sets a `price`,
look the pet up and check that its `status` is `available`.

Name the pet by `id` in `where`. Two pets may share a name, so a `where` on
`name` can reprice the wrong animal.
