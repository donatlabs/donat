---
description: A pet's category_id is the number of one of the shop's four catalogue sections.
roles: [staff]
applies_to:
  tools: [inventory_create]
  columns: [pet.category_id]
tags: [inventory, catalogue]
---
The sections and their numbers:

- 1 — Dogs
- 2 — Cats
- 3 — Birds
- 4 — Fish

Every pet is listed in exactly one section. When a request to add a pet does
not say which, ask; do not pick a section from the pet's name.
