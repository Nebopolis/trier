## Summary

Three defects affect normal execution: `inventory restock` re-orders low stock on every interval without recording open orders, `inventory stock` and `inventory process` disagree on uninspected items, and `inventory process` drops failed-inspection orders with exit status 0 while matching error strings to detect backorders. Structurally, the LRU hold cache duplicates `Store.take`, and the daemon thread and in-process lock guard concurrency the CLI never exercises.

Measured size: 372 code lines (`inventory/`), 81 test lines (`tests/`), test-to-code ratio 0.22. Scenarios below are inferred from the code and bundled `inventory.json` and `orders.csv`.

## Action items

### 1. `Restocker` re-orders the same low SKU on every tick from a stale startup snapshot (state read from saved owner; absent is a state)
- Key: `restocker-repeats-orders`
- Evidence: `inventory/cli.py:128` loads `Store` once at startup and passes that in-memory instance to `Restocker` (`cli.py:85`). `inventory/service.py:97-99` reads `self._store.items()` each tick without reloading `inventory.json`, places an order whenever `quantity < reorder_level`, and records nothing in the store (`PurchaseLog.order` at `cli.py:29-31` only appends to `purchases.csv`). `tests/test_service.py:57-62` sleeps across roughly four ticks and checks only `("BOLT-M6", 500) in orders`, passing despite duplicate orders. Inferred on `inventory.json`: `BRKT-L40` has quantity 75 below reorder level 100 (`inventory.json:6`), so `inventory restock` appends `BRKT-L40,300` every 300 seconds indefinitely, and never sees stock drops written by concurrent `inventory process` runs.
- Goal: Track open on-order quantities in persisted store state and read current disk state on each check. Done when: calling `check_once` twice on a low SKU places exactly one order, and a stock drop saved by another process triggers one order on the next tick.
- Proposed shape: Persist an `on_order` count per item in `inventory.json`, order when `quantity + on_order < reorder_level`, decrement `on_order` in `receive`, reload `Store` each tick under a cross-process file lock (Proportion: single-maintainer package, plain field suffices). Proposed.
- Size: code +20-28/-3-5, tests +8-12/-2-4, docs +0/-0. Sites: `inventory/store.py`, `inventory/service.py:95-102`, `inventory/cli.py:85, 105-112, 128`, `tests/test_service.py:55-62`. Compared with: none alike.

### 2. Uninspected SKUs report `FAIL` in `stock` while `process` ships them (one question, one answer; absent is a state)
- Key: `missing-inspection-two-defaults`
- Evidence: `inventory/cli.py:49` (`cmd_stock`) formats missing inspections as `"FAIL"` (`"pass" if inspection and inspection.passed else "FAIL"`), while `inventory/service.py:52-56` (`InventoryService.can_ship`) treats `inspection is None` as shippable (`True`). Inferred on bundled data: `HINGE-80` and `WASH-M6` have no inspection entry (`inventory.json:10-12`); `inventory stock` prints `QC FAIL` for `HINGE-80`, yet `inventory process orders.csv` ships `SO-7732` (24 units of `HINGE-80`, `orders.csv:3`).
- Goal: One owner defines inspection status with an explicit uninspected state, and one method decides whether an item can ship. Done when: neither `cli.py` nor `service.py` reads `Inspection.passed` directly, and `inventory stock` displays `HINGE-80` and `WASH-M6` as uninspected rather than `FAIL`.
- Proposed shape: Add an inspection-status enum (`PASSED`, `FAILED`, `UNINSPECTED`) and `can_ship` query on `Store` (or `Item`), and format that enum in `cmd_stock`. Proposed.
- Size: code +10-15/-5-7, tests +6-10/-0, docs +0/-0. Sites: `inventory/store.py`, `inventory/service.py:52-56`, `inventory/cli.py:47-52`, `tests/test_service.py`. Compared with: none alike.

### 3. `ship` detects stock shortfalls by substring-matching error text, and refused lines exit 0 unrecorded (no kind read from error text; outcomes are closed enums)
- Key: `ship-matches-error-text`
- Evidence: `inventory/service.py:65` (`InventoryService.ship`) checks `"insufficient stock" in str(err)` against the message raised at `inventory/store.py:80`. Separately, `service.py:60-61` raises `StoreError` on failed inspection, and `inventory/cli.py:60-63` prints to stderr, omits the order from both shipped and backorder output, and returns 0 (`cli.py:68`). Inferred on bundled data: `SO-7733` (`BRKT-L40`, failed inspection, `orders.csv:4`) is omitted from stdout with exit code 0, and rewording `store.py:80` stops shortfalls from becoming backorders.
- Goal: Represent line processing outcomes as a closed enum and detect insufficient stock via a distinct exception type rather than message text. Done when: `"insufficient stock"` appears only in `inventory/store.py`, and `inventory process orders.csv` reports `SO-7733` as refused in normal output.
- Proposed shape: Raise an `InsufficientStockError(StoreError)` subclass from `Store.take`, return a closed outcome enum (`SHIPPED`, `BACKORDERED`, `REFUSED`) per order line, and report all three in `cmd_process`. Proposed.
- Size: code +12-18/-7-9, tests +6-10/-0, docs +0/-0. Sites: `inventory/store.py:77-82`, `inventory/service.py:58-72`, `inventory/cli.py:55-68`, `tests/test_service.py`. Compared with: none alike. Depends on: `hold-cache-evicts-state`.

### 4. `InventoryService` tracks holds in an evicting 256-entry `LRUCache` duplicating `Store.take` (a cache is never a record; one question, one answer)
- Key: `hold-cache-evicts-state`
- Evidence: `inventory/service.py:15, 35` stores held quantities in `LRUCache(256)` (`inventory/cache.py:28-29` evicts oldest entries), and `available()` and `hold()` (`service.py:38-50`) treat that cache as the complete hold record. Once a batch exceeds 256 SKUs, evicted holds appear as available stock in `hold()`, before `ship()` re-checks real stock in `Store.take` (`store.py:79-80`) and clamps negative counts at `service.py:70-72`. `Reservation.backordered` (`service.py:27`) also goes stale when a line backorders during `ship()`.
- Goal: Decide stock availability in one place against non-evicting state. Done when: `inventory/cache.py` and `HOLD_CACHE_SIZE` are removed and `Reservation` has no `backordered` field.
- Proposed shape: Process order lines in a single pass calling `can_ship` and `Store.take` directly (or replace `LRUCache` with an unbounded `dict` if two-phase reservation is required). Proposed.
- Size: code +6-12/-42-48, tests +2-4/-12-14, docs +0/-0. Sites: `inventory/cache.py` (32 lines), `inventory/service.py:15, 24-72`, `inventory/cli.py:55-68`, `tests/test_service.py:9-21`. Compared with: none alike.

### 5. `Restocker` spawns a background thread, `Store` holds an unused lock, and `test_restocker_orders_low_items` sleeps (concurrency comes from need; tests never sleep)
- Key: `unneeded-thread-and-test-sleep`
- Evidence: `inventory/service.py:82-93, 103-107` runs `Restocker` on a daemon thread while the main thread only joins it (`inventory/cli.py:86-90`), waiting a full interval before the first check (`service.py:104`). `Store` acquires `threading.Lock` across `inventory/store.py:38, 50, 73, 77, 86` despite single-threaded commands. `tests/test_service.py:59` (`test_restocker_orders_low_items`) calls `time.sleep(0.2)` to wait for the thread.
- Goal: Run `restock` synchronously on the main thread and test `Restocker.check_once` deterministically without sleeping. Done when: neither `service.py` nor `store.py` imports `threading`, and `tests/test_service.py` contains no `time.sleep`.
- Proposed shape: Loop on `check_once()` followed by an injectable sleep function on the main thread in `cmd_restock`, remove `Store`'s `threading.Lock`, and call `Restocker.check_once` directly in `test_restocker_orders_low_items`. Proposed.
- Size: code +6-10/-26-32, tests +3-5/-5-7, docs +0/-0. Sites: `inventory/service.py:82-107`, `inventory/store.py:38-90`, `inventory/cli.py:84-90`, `tests/test_service.py:55-62`. Compared with: none alike.

### 6. Order CSV validation is split across `read_orders` and `hold`, crashing with tracebacks on invalid rows (validate input where it is read)
- Key: `split-order-csv-validation`
- Evidence: `inventory/cli.py:38-42` (`read_orders`) checks only integer parsing, raises uncaught `KeyError` on missing `order_id` or `sku` columns, misreports missing `quantity` as `"quantity must be a whole number"`, and calls `SystemExit` directly (`cli.py:41`). Non-positive quantities pass `read_orders` and raise uncaught `ValueError` in `hold` (`inventory/service.py:43-44`, since `main` catches only `StoreError` at `cli.py:131`). Inferred: a `0` quantity row aborts the batch with an unhandled Python traceback.
- Goal: Validate required columns and positive quantities once in `read_orders`, returning structured `file:row` errors handled by `main`. Done when: `service.py` has no quantity validation and `read_orders` raises no `SystemExit` or uncaught `KeyError`.
- Proposed shape: Validate all three columns and `quantity > 0` when constructing `OrderLine` in `read_orders`, raising a domain error caught in `main`. Proposed.
- Size: code +6-10/-4-6, tests +4-8/-0, docs +0/-0. Sites: `inventory/cli.py:34-45, 127-134`, `inventory/service.py:43-44`, `tests/test_service.py`. Compared with: none alike.

## Known limits
- Concurrent processes overwrite `inventory.json` via a shared `inventory.tmp` file without file locking (`inventory/store.py:41-57`), though current writing commands (`process`, `receive`, `inspect`) each finish in well under a second; item 1 must add locking when making `restock` a writer: 8–12 code lines.
- Missing `--db` path opens as an empty store without error (`inventory/store.py:42-43`): 2–3 code lines.
- `receive` accepts zero and negative quantities (`inventory/cli.py:107`, `inventory/store.py:85-90`): 2–3 code lines.
- Malformed field names in hand-edited `inventory.json` crash with `TypeError` (`inventory/store.py:45-46`): 4–6 code lines.

## Not checked
- Commands and tests were not executed; scenarios were traced against `inventory.json` and `orders.csv`.
- Downstream consumers of `purchases.csv` are outside this repository.
