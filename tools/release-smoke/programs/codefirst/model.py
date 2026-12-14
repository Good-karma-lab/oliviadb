# SPDX-License-Identifier: Apache-2.0
"""Code-first schema of the release smoke (docs/code-first.md, Python): the model whose emitted
text must equal model.olv."""

from dataclasses import dataclass
from datetime import date

from oliviadb import schema as olv


@olv.aggregate()
@dataclass
class Customer:
    id: str = olv.key("string(12)")
    name: str = olv.field(1, "string(80)", label="Full name")
    joined: date = olv.field(2)


@olv.child(Customer, unique=True)
@dataclass
class Account:
    number: str = olv.key("string(20)")
    currency: str = olv.field(1, "string(3)")
    balance: str = olv.field(2, "decimal(18,2)")


SCHEMA = olv.Schema("codefirst", 1, Customer, Account, indexes=[olv.Index("customer_by_name", Customer, ["name"])])
