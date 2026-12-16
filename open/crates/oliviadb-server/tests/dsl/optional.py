# SPDX-License-Identifier: Apache-2.0
"""Optional fields in the generated Python (spec/sdk-dsl.md 2): ``T | None`` in the model, ``None``
in a patch clears (the patch's fields default to ``UNSET``), over HTTP and over the native
protocol. Expected values are worked out by hand from the writes."""

from __future__ import annotations

import os

from oliviadb import OliviaDbClient
from oliviadb.native import NativeClient
from people import Db, Person, PersonTier


def run(db: Db, id: str) -> None:
    db.insert(Person.all(), Person.New(id=id, name="Ann", phone="555"))
    p = db.get(Person.key(id))
    assert (p.phone, p.note, p.age, p.tier) == ("555", None, None, None), p
    # A value, an empty string and a zero are not absent.
    db.update(Person.key(id), Person.Patch(note="", age=0))
    p = db.get(Person.key(id))
    assert (p.note, p.age, p.phone) == ("", 0, "555"), p
    # None clears; a field the patch does not name keeps its value.
    db.update(Person.key(id), Person.Patch(note=None, age=None, tier=PersonTier.GOLD))
    p = db.get(Person.key(id))
    assert (p.note, p.age, p.phone, p.tier) == (None, None, "555", PersonTier.GOLD), p
    db.update(Person.key(id), Person.Patch(phone=None, tier=None))
    p = db.get(Person.key(id))
    assert (p.phone, p.tier, p.name) == (None, None, "Ann"), p
    # Issue 256: a put of a node that exists writes the whole node: None clears an optional field.
    db.update(Person.key(id), Person.Patch(phone="777", note="keep?", age=9))
    w = db.put(Person.all(), Person.New(id=id, name="Ann2", phone=None, note="n"))
    assert w.op == "update", w
    p = db.get(Person.key(id))
    assert (p.name, p.phone, p.note, p.age, p.tier) == ("Ann2", None, "n", None, None), p


def main() -> None:
    key = os.environ["OLIVIADB_KEY"]
    host, port = os.environ["OLIVIADB_NATIVE_ADDR"].split(":")
    http = Db(OliviaDbClient(os.environ["OLIVIADB_URL"], api_key=key))
    native = NativeClient.connect_tcp(host, int(port), "token", key)
    rows = Db(native)
    try:
        run(http, "H1")
        run(rows, "N1")
        assert http.get(Person.key("N1")) == rows.get(Person.key("N1"))
        # A required field refuses None before anything is sent.
        try:
            http.update(Person.key("H1"), Person.Patch(name=None))  # type: ignore[arg-type]
        except ValueError:
            pass
        else:
            raise AssertionError("a required field accepted None")
    finally:
        native.close()
    print("dsl optional: all tasks passed over HTTP and the native protocol")


main()
