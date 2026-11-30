# inventory

Tracks stock in the warehouse, processes the day's orders, and orders more stock from suppliers when an item runs low.

Stock and quality inspections live in one JSON file, `inventory.json` by default.

## Commands

```
inventory stock                       # list items, stock on hand and inspection result
inventory process orders.csv          # hold and ship a batch of orders
inventory receive BOLT-M6 500         # add delivered stock
inventory inspect BOLT-M6 --pass --by dana
inventory restock --interval 300      # order more stock for low items until stopped
```

`process` reads a CSV with the columns `order_id,sku,quantity`. It holds stock for every line first, then ships the lines it could hold. Lines it cannot fill are backordered and listed at the end.

Items that failed their last inspection are not shipped.

## Tests

```
pip install -e '.[test]'
pytest
```
