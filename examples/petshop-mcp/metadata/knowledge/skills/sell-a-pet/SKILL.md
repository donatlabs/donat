---
name: sell-a-pet
description: Sell a pet to a customer, from finding it to marking it sold. Use when a customer wants to buy a pet.
metadata:
  donat-roles: staff
  donat-tools: catalogue_search mark_pet_sold list_my_calls
---
# Selling a pet

1. Find the pet with `catalogue_search`; confirm its name and listed price with the customer.
2. Mark it sold with `mark_pet_sold`, at the listed price. See [what a sale needs](references/what-a-sale-needs.md).
3. A sale at 400 dollars or more waits for a manager: tell the customer, and check later with `list_my_calls`.
