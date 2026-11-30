"""Command-line entry point."""

from __future__ import annotations

import argparse
import csv
import logging
import sys
from dataclasses import dataclass
from pathlib import Path

from .service import InventoryService, Restocker
from .store import Inspection, Store, StoreError


@dataclass(frozen=True)
class OrderLine:
    order_id: str
    sku: str
    quantity: int


class PurchaseLog:
    """Records purchase orders in a CSV file that purchasing sends to suppliers."""

    def __init__(self, path: Path) -> None:
        self._path = path

    def order(self, sku: str, quantity: int) -> None:
        with self._path.open("a", newline="") as f:
            csv.writer(f).writerow([sku, quantity])


def read_orders(path: Path) -> list[OrderLine]:
    lines = []
    with path.open(newline="") as f:
        for row_no, row in enumerate(csv.DictReader(f), start=2):
            try:
                quantity = int(row["quantity"])
            except (KeyError, ValueError):
                raise SystemExit(f"{path}:{row_no}: quantity must be a whole number") from None
            lines.append(OrderLine(row["order_id"], row["sku"], quantity))
    return lines


def cmd_stock(store: Store, args: argparse.Namespace) -> int:
    for item in store.items():
        inspection = store.inspection(item.sku)
        result = "pass" if inspection and inspection.passed else "FAIL"
        print(f"{item.sku:<12} {item.quantity:>6}  QC {result:<4}  {item.name}")
    return 0


def cmd_process(store: Store, args: argparse.Namespace) -> int:
    service = InventoryService(store)
    held = [service.hold(line.order_id, line.sku, line.quantity) for line in read_orders(args.orders)]
    for reservation in held:
        if reservation.backordered:
            continue
        try:
            service.ship(reservation)
        except StoreError as err:
            print(f"order {reservation.order_id}: {err}", file=sys.stderr)
    store.save()
    print(f"processed {len(held)} lines")
    for reservation in service.backorders:
        print(f"backordered: order {reservation.order_id} {reservation.sku} x{reservation.quantity}")
    return 0


def cmd_receive(store: Store, args: argparse.Namespace) -> int:
    item = store.add(args.sku, args.quantity)
    store.save()
    print(f"{item.sku} now has {item.quantity}")
    return 0


def cmd_inspect(store: Store, args: argparse.Namespace) -> int:
    store.record_inspection(Inspection(args.sku, args.by, passed=args.passed))
    store.save()
    return 0


def cmd_restock(store: Store, args: argparse.Namespace) -> int:
    restocker = Restocker(store, PurchaseLog(args.purchases), interval=args.interval)
    restocker.start()
    try:
        restocker.wait()
    except KeyboardInterrupt:
        restocker.stop()
    return 0


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(prog="inventory")
    parser.add_argument("--db", type=Path, default=Path("inventory.json"))
    sub = parser.add_subparsers(dest="command", required=True)

    sub.add_parser("stock").set_defaults(run=cmd_stock)

    process = sub.add_parser("process")
    process.add_argument("orders", type=Path)
    process.set_defaults(run=cmd_process)

    receive = sub.add_parser("receive")
    receive.add_argument("sku")
    receive.add_argument("quantity", type=int)
    receive.set_defaults(run=cmd_receive)

    inspect = sub.add_parser("inspect")
    inspect.add_argument("sku")
    result = inspect.add_mutually_exclusive_group(required=True)
    result.add_argument("--pass", dest="passed", action="store_true")
    result.add_argument("--fail", dest="passed", action="store_false")
    inspect.add_argument("--by", required=True)
    inspect.set_defaults(run=cmd_inspect)

    restock = sub.add_parser("restock")
    restock.add_argument("--interval", type=float, default=300.0)
    restock.add_argument("--purchases", type=Path, default=Path("purchases.csv"))
    restock.set_defaults(run=cmd_restock)
    return parser


def main(argv: list[str] | None = None) -> int:
    logging.basicConfig(level=logging.INFO, format="%(levelname)s %(message)s")
    args = build_parser().parse_args(argv)
    store = Store.open(args.db)
    try:
        return args.run(store, args)
    except StoreError as err:
        print(f"inventory: {err}", file=sys.stderr)
        return 1


if __name__ == "__main__":
    sys.exit(main())
