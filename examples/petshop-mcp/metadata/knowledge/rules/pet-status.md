---
description: A pet can be bought only while its status is available.
roles: [customer, staff]
applies_to:
  tools: [catalogue_search]
  tables: [pet]
  columns: [pet.status]
tags: [catalogue, availability]
---
A pet's `status` is one of three values:

- **available** — for sale; a customer may order it.
- **pending** — reserved in somebody's cart; do not offer it.
- **sold** — gone; never offer it, even when it is asked for by name.

A shopper is shown only available pets, so a pet that `catalogue_search` does
not return for a shopper is not for sale. Answer "is Rex still for sale?" from
the status and from nothing else.
