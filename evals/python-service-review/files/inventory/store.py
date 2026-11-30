"""Stock levels and quality inspections, saved as one JSON file."""

from __future__ import annotations

import json
import threading
from dataclasses import asdict, dataclass, replace
from pathlib import Path


class StoreError(Exception):
    """A stock operation the store refused."""


@dataclass(frozen=True)
class Item:
    sku: str
    name: str
    quantity: int
    reorder_level: int
    reorder_quantity: int


@dataclass(frozen=True)
class Inspection:
    sku: str
    inspector: str
    passed: bool


class Store:
    """Holds every item and its latest inspection, and saves them on request."""

    def __init__(self, path: Path, items: dict[str, Item], inspections: dict[str, Inspection]) -> None:
        self._path = path
        self._items = items
        self._inspections = inspections
        self._lock = threading.Lock()

    @classmethod
    def open(cls, path: Path) -> Store:
        if not path.exists():
            return cls(path, {}, {})
        data = json.loads(path.read_text())
        items = {row["sku"]: Item(**row) for row in data.get("items", [])}
        inspections = {row["sku"]: Inspection(**row) for row in data.get("inspections", [])}
        return cls(path, items, inspections)

    def save(self) -> None:
        with self._lock:
            data = {
                "items": [asdict(item) for item in self._items.values()],
                "inspections": [asdict(insp) for insp in self._inspections.values()],
            }
        tmp = self._path.with_suffix(".tmp")
        tmp.write_text(json.dumps(data, indent=2))
        tmp.replace(self._path)

    def item(self, sku: str) -> Item:
        try:
            return self._items[sku]
        except KeyError:
            raise StoreError(f"sku {sku} not found") from None

    def items(self) -> list[Item]:
        return sorted(self._items.values(), key=lambda item: item.sku)

    def inspection(self, sku: str) -> Inspection | None:
        return self._inspections.get(sku)

    def record_inspection(self, inspection: Inspection) -> None:
        self.item(inspection.sku)
        with self._lock:
            self._inspections[inspection.sku] = inspection

    def take(self, sku: str, quantity: int) -> Item:
        with self._lock:
            item = self.item(sku)
            if quantity > item.quantity:
                raise StoreError(f"insufficient stock for {sku}: have {item.quantity}, need {quantity}")
            updated = replace(item, quantity=item.quantity - quantity)
            self._items[sku] = updated
            return updated

    def add(self, sku: str, quantity: int) -> Item:
        with self._lock:
            item = self.item(sku)
            updated = replace(item, quantity=item.quantity + quantity)
            self._items[sku] = updated
            return updated
