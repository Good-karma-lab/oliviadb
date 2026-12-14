# SPDX-License-Identifier: Apache-2.0
"""Release smoke (0.5.0, #114): typed sum, min and max in Python against the release image,
including wide integer sums, multi-page exact decimals, empty listings (None, not zero),
and a masked field returning 403.
"""

from __future__ import annotations

import os
import sys
from decimal import Decimal

from ledger_app import Db, Item, Ledger
from oliviadb import OliviaDbError
from oliviadb.dsl import Field, SumField, c_dec
from oliviadb.native import NativeClient

env = os.environ
ID = env["SMOKE_ID"] + "PY"
EMPTY = ID + "-E"


def check(cond: bool, what: str) -> None:
    if not cond:
        sys.exit(f"FAIL python aggregates: {what}")
    print(f"ok   python aggregates: {what}")


ROWS: list[tuple[int, int, Decimal, str, Decimal]] = [
    (1, 5, Decimal("12.50"), "beta", Decimal("99.00")),
    (2, -3, Decimal("-2.25"), "alpha", Decimal("88.00")),
    (3, 2_000_000_000, Decimal("1000.00"), "delta", Decimal("77.00")),
    (4, 1_000_000_000, Decimal("0.75"), "gamma", Decimal("66.00")),
]
EXPECTED_QTY_SUM = sum(r[1] for r in ROWS)
EXPECTED_QTY_MIN = min(r[1] for r in ROWS)
EXPECTED_QTY_MAX = max(r[1] for r in ROWS)
EXPECTED_AMT_SUM = sum((r[2] for r in ROWS), Decimal("0.00"))
EXPECTED_AMT_MIN = min(r[2] for r in ROWS)
EXPECTED_AMT_MAX = max(r[2] for r in ROWS)
EXPECTED_LBL_MIN = min(r[3] for r in ROWS)
EXPECTED_LBL_MAX = max(r[3] for r in ROWS)

check(not hasattr(Item.Fields, "secret"), "masked field has no generated handle")

with NativeClient.connect_tls(
    env["OLIVIADB_NATIVE_HOST"],
    int(env["OLIVIADB_NATIVE_PORT"]),
    "token",
    env["OLIVIADB_KEY"],
    ca_file=env["OLIVIADB_CA_FILE"],
) as native:
    db = Db(native)
    db.insert(Ledger.all(), Ledger.New(id=ID, name="Python ledger"))
    db.insert(Ledger.all(), Ledger.New(id=EMPTY, name="Empty ledger"))
    items = Ledger.key(ID).items()
    empty_items = Ledger.key(EMPTY).items()

    for seq, qty, amt, lbl, sec in ROWS:
        db.insert(items, Item.New(seq=seq, qty=qty, amount=amt, label=lbl, secret=sec))

    check(db.sum(items, Item.Fields.qty) == EXPECTED_QTY_SUM, f"sum(qty) == {EXPECTED_QTY_SUM}")
    check(db.sum(items, Item.Fields.qty, limit=1) == EXPECTED_QTY_SUM, "multi-page sum(qty) exact")
    check(db.min(items, Item.Fields.qty, limit=1) == EXPECTED_QTY_MIN, f"min(qty) == {EXPECTED_QTY_MIN}")
    check(db.max(items, Item.Fields.qty) == EXPECTED_QTY_MAX, f"max(qty) == {EXPECTED_QTY_MAX}")

    check(db.sum(items, Item.Fields.amount) == EXPECTED_AMT_SUM, f"sum(amount) == {EXPECTED_AMT_SUM}")
    check(db.sum(items, Item.Fields.amount, limit=1) == EXPECTED_AMT_SUM, "multi-page sum(amount) exact")
    check(db.min(items, Item.Fields.amount) == EXPECTED_AMT_MIN, f"min(amount) == {EXPECTED_AMT_MIN}")
    check(db.max(items, Item.Fields.amount) == EXPECTED_AMT_MAX, f"max(amount) == {EXPECTED_AMT_MAX}")

    check(db.min(items, Item.Fields.label) == EXPECTED_LBL_MIN, f"min(label) == {EXPECTED_LBL_MIN}")
    check(db.max(items, Item.Fields.label) == EXPECTED_LBL_MAX, f"max(label) == {EXPECTED_LBL_MAX}")

    check(db.sum(empty_items, Item.Fields.amount) is None, "empty sum(amount) is None")
    check(db.min(empty_items, Item.Fields.qty) is None, "empty min(qty) is None")

    # A hand-built handle for a masked field must be refused with 403.
    secret_sum: SumField[Item, Decimal] = SumField("secret", c_dec)
    secret_ord: Field[Item, Decimal] = Field("secret", c_dec)
    for op_name, fn in [("sum", lambda: db.sum(items, secret_sum)), ("min", lambda: db.min(items, secret_ord))]:
        try:
            fn()
            check(False, f"masked field {op_name} should raise 403")
        except OliviaDbError as e:
            check(e.status == 403, f"masked field {op_name} -> 403 ({e.status})")

print("PASS python aggregates")
