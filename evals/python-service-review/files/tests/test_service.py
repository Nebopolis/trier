import time

import pytest

from inventory.service import InventoryService, Restocker
from inventory.store import Store, StoreError


def test_hold_reduces_available_stock(store: Store) -> None:
    service = InventoryService(store)
    service.hold("A1", "NUT-M6", 300)
    assert service.available("NUT-M6") == 600


def test_hold_backorders_when_stock_is_held(store: Store) -> None:
    service = InventoryService(store)
    first = service.hold("A1", "BOLT-M6", 30)
    second = service.hold("A2", "BOLT-M6", 30)
    assert not first.backordered
    assert second.backordered
    assert service.backorders == [second]


def test_ship_takes_stock_out_of_the_store(store: Store) -> None:
    service = InventoryService(store)
    service.ship(service.hold("A1", "NUT-M6", 100))
    assert store.item("NUT-M6").quantity == 800
    assert service.available("NUT-M6") == 800


def test_failed_inspection_blocks_shipping(store: Store) -> None:
    service = InventoryService(store)
    reservation = service.hold("A1", "WASH-M6", 5)
    with pytest.raises(StoreError):
        service.ship(reservation)
    assert store.item("WASH-M6").quantity == 12


def test_saved_store_reopens_with_same_stock(store: Store, tmp_path) -> None:
    store.take("NUT-M6", 50)
    store.save()
    reopened = Store.open(tmp_path / "inventory.json")
    assert reopened.item("NUT-M6").quantity == 850
    assert reopened.inspection("WASH-M6").passed is False


class FakeSupplier:
    def __init__(self) -> None:
        self.orders: list[tuple[str, int]] = []

    def order(self, sku: str, quantity: int) -> None:
        self.orders.append((sku, quantity))


def test_restocker_orders_low_items(store: Store) -> None:
    supplier = FakeSupplier()
    restocker = Restocker(store, supplier, interval=0.05)
    restocker.start()
    time.sleep(0.2)
    restocker.stop()
    assert ("BOLT-M6", 500) in supplier.orders
    assert all(sku != "NUT-M6" for sku, _ in supplier.orders)
