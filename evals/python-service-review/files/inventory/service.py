"""Holding and shipping orders against the store, and the background restocker."""

from __future__ import annotations

import logging
import threading
from dataclasses import dataclass
from typing import Protocol

from .cache import LRUCache
from .store import Store, StoreError

log = logging.getLogger(__name__)

HOLD_CACHE_SIZE = 256


class Supplier(Protocol):
    def order(self, sku: str, quantity: int) -> None: ...


@dataclass(frozen=True)
class Reservation:
    order_id: str
    sku: str
    quantity: int
    backordered: bool


class InventoryService:
    """Holds stock for orders, ships held orders, and keeps the backorder list."""

    def __init__(self, store: Store) -> None:
        self._store = store
        self._holds: LRUCache[str, int] = LRUCache(HOLD_CACHE_SIZE)
        self.backorders: list[Reservation] = []

    def available(self, sku: str) -> int:
        """Stock on hand that no open order holds."""
        return self._store.item(sku).quantity - self._holds.get(sku, 0)

    def hold(self, order_id: str, sku: str, quantity: int) -> Reservation:
        if quantity <= 0:
            raise ValueError(f"order {order_id}: quantity must be positive")
        if self.available(sku) >= quantity:
            self._holds.put(sku, self._holds.get(sku, 0) + quantity)
            return Reservation(order_id, sku, quantity, backordered=False)
        reservation = Reservation(order_id, sku, quantity, backordered=True)
        self.backorders.append(reservation)
        return reservation

    def can_ship(self, sku: str) -> bool:
        inspection = self._store.inspection(sku)
        if inspection is None:
            return True
        return inspection.passed

    def ship(self, reservation: Reservation) -> None:
        """Takes held stock out of the store, or backorders the line when the stock is gone."""
        if not self.can_ship(reservation.sku):
            raise StoreError(f"{reservation.sku} failed inspection")
        try:
            self._store.take(reservation.sku, reservation.quantity)
        except StoreError as err:
            if "insufficient stock" in str(err):
                log.warning("short on %s, backordering order %s", reservation.sku, reservation.order_id)
                self.backorders.append(reservation)
                return
            raise
        finally:
            held = self._holds.get(reservation.sku, 0)
            self._holds.put(reservation.sku, max(0, held - reservation.quantity))


class Restocker:
    """Orders more stock for items that fall below their reorder level."""

    def __init__(self, store: Store, supplier: Supplier, interval: float = 300.0) -> None:
        self._store = store
        self._supplier = supplier
        self._interval = interval
        self._stop = threading.Event()
        self._thread = threading.Thread(target=self._run, name="restocker", daemon=True)

    def start(self) -> None:
        self._thread.start()

    def wait(self) -> None:
        self._thread.join()

    def stop(self) -> None:
        self._stop.set()
        self._thread.join()

    def check_once(self) -> list[str]:
        ordered = []
        for item in self._store.items():
            if item.quantity < item.reorder_level:
                self._supplier.order(item.sku, item.reorder_quantity)
                ordered.append(item.sku)
        return ordered

    def _run(self) -> None:
        while not self._stop.wait(self._interval):
            ordered = self.check_once()
            if ordered:
                log.info("ordered more stock for %s", ", ".join(ordered))
