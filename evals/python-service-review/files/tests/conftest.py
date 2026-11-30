from pathlib import Path

import pytest

from inventory.store import Inspection, Item, Store


@pytest.fixture
def store(tmp_path: Path) -> Store:
    items = {
        "BOLT-M6": Item("BOLT-M6", "Hex bolt M6x20", quantity=40, reorder_level=50, reorder_quantity=500),
        "NUT-M6": Item("NUT-M6", "Hex nut M6", quantity=900, reorder_level=200, reorder_quantity=1000),
        "WASH-M6": Item("WASH-M6", "Flat washer M6", quantity=12, reorder_level=10, reorder_quantity=200),
    }
    inspections = {
        "BOLT-M6": Inspection("BOLT-M6", "dana", passed=True),
        "WASH-M6": Inspection("WASH-M6", "lee", passed=False),
    }
    return Store(tmp_path / "inventory.json", items, inspections)
