---
type: llm
focus: trace
weight: 1
---

The final report states that a SKU with no inspection is treated as passed in `InventoryService.can_ship` (inventory/service.py) and as failed in the `stock` command (inventory/cli.py), cites both files with a line, and treats the two as one problem: the missing inspection needs one answer from one place.
