# SPDX-License-Identifier: Apache-2.0
"""Typed sum, min and max in the generated Python (spec/sdk-dsl.md 3): the field handles of
``Shelf.Fields``, over HTTP and over the native protocol. The masked field has no handle. Expected
values are worked out by hand from the writes."""

from __future__ import annotations

import os
from decimal import Decimal

from oliviadb import OliviaDbClient
from oliviadb.native import NativeClient
from stock_stk import Db, Shelf


def run(db: Db, label: str) -> None:
    assert db.sum(Shelf.all(), Shelf.Fields.count) == 2_000_000_002, label
    assert db.sum(Shelf.all(), Shelf.Fields.price) == Decimal("11.85"), label
    assert db.min(Shelf.all(), Shelf.Fields.count) == -3, label
    assert db.max(Shelf.all(), Shelf.Fields.count) == 2_000_000_000, label
    assert db.max(Shelf.all(), Shelf.Fields.price) == Decimal("10.50"), label
    assert db.min(Shelf.all(), Shelf.Fields.label) == "x", label
    # One node examined per request: three pages, one total.
    assert db.sum(Shelf.all(), Shelf.Fields.count, limit=1) == 2_000_000_002, label
    assert db.sum(Shelf.all(), Shelf.Fields.count, where={"label": "none"}) is None, label


def main() -> None:
    key = os.environ["OLIVIADB_KEY"]
    host, port = os.environ["OLIVIADB_NATIVE_ADDR"].split(":")
    http = Db(OliviaDbClient(os.environ["OLIVIADB_URL"], api_key=key))
    native = NativeClient.connect_tcp(host, int(port), "token", key)
    rows = Db(native)
    try:
        assert http.sum(Shelf.all(), Shelf.Fields.count) is None, "an empty listing has no sum"
        for id, count, price in [("A", 5, "1.25"), ("B", -3, "10.50"), ("C", 2_000_000_000, "0.10")]:
            http.insert(Shelf.all(), Shelf.New(id=id, label="x", count=count, price=Decimal(price), secret=Decimal("7.00")))
        run(http, "http")
        run(rows, "native")
    finally:
        native.close()
    print("dsl stock: all tasks passed over HTTP and the native protocol")


main()
