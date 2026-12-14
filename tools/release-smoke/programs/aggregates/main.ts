// SPDX-License-Identifier: Apache-2.0
// Release smoke (0.5.0, #114): typed sum, min and max in TypeScript against the release image,
// including wide bigint sums, multi-page exact decimals, empty listings (undefined, not zero),
// and a masked field returning 403.
import { OliviaDbError } from "@olivia-db/client";
import { NativeClient } from "@olivia-db/client/native";
import { Db, Decimal, Item, ItemFields, Ledger, OrdField, SumField, V } from "./ledger_app.js";

const env = process.env;
const need = (k: string): string => {
  const v = env[k];
  if (v === undefined) throw new Error(`${k} is not set`);
  return v;
};

const ID = need("SMOKE_ID") + "JS";
const EMPTY = `${ID}-E`;

function check(cond: boolean, what: string): void {
  if (!cond) {
    console.log(`FAIL js aggregates: ${what}`);
    process.exit(1);
  }
  console.log(`ok   js aggregates: ${what}`);
}

const rows = [
  { seq: 1, qty: 5, amount: "12.50", label: "beta", secret: "99.00" },
  { seq: 2, qty: -3, amount: "-2.25", label: "alpha", secret: "88.00" },
  { seq: 3, qty: 2_000_000_000, amount: "1000.00", label: "delta", secret: "77.00" },
  { seq: 4, qty: 1_000_000_000, amount: "0.75", label: "gamma", secret: "66.00" },
] as const;

const expectedQtySum = rows.reduce((a, r) => a + BigInt(r.qty), 0n);
const expectedQtyMin = Math.min(...rows.map((r) => r.qty));
const expectedQtyMax = Math.max(...rows.map((r) => r.qty));
const expectedAmtSum = "1011.00";
const expectedAmtMin = "-2.25";
const expectedAmtMax = "1000.00";
const sortedLabels = [...rows.map((r) => r.label)].sort();
const expectedLblMin = sortedLabels[0]!;
const expectedLblMax = sortedLabels[sortedLabels.length - 1]!;

check(!("secret" in ItemFields), "masked field has no generated handle");

const native = await NativeClient.connectTls(
  need("OLIVIADB_NATIVE_HOST"),
  Number(need("OLIVIADB_NATIVE_PORT")),
  "token",
  need("OLIVIADB_KEY"),
  { caFile: need("OLIVIADB_CA_FILE") },
);

try {
  const db = new Db(native);
  await db.insert(Ledger.all(), { id: ID, name: "TS ledger" });
  await db.insert(Ledger.all(), { id: EMPTY, name: "Empty ledger" });
  const items = Ledger.key(ID).items();
  const emptyItems = Ledger.key(EMPTY).items();

  for (const r of rows) {
    await db.insert(items, {
      seq: r.seq,
      qty: r.qty,
      amount: Decimal.parse(r.amount),
      label: r.label,
      secret: Decimal.parse(r.secret),
    });
  }

  check((await db.sum(items, ItemFields.qty)) === expectedQtySum, `sum(qty) === ${expectedQtySum}`);
  check((await db.sum(items, ItemFields.qty, { limit: 1 })) === expectedQtySum, "multi-page sum(qty) exact");
  check((await db.min(items, ItemFields.qty, { limit: 1 })) === expectedQtyMin, `min(qty) === ${expectedQtyMin}`);
  check((await db.max(items, ItemFields.qty)) === expectedQtyMax, `max(qty) === ${expectedQtyMax}`);

  check((await db.sum(items, ItemFields.amount))?.toString() === expectedAmtSum, `sum(amount) === ${expectedAmtSum}`);
  check((await db.sum(items, ItemFields.amount, { limit: 1 }))?.toString() === expectedAmtSum, "multi-page sum(amount) exact");
  check((await db.min(items, ItemFields.amount))?.toString() === expectedAmtMin, `min(amount) === ${expectedAmtMin}`);
  check((await db.max(items, ItemFields.amount))?.toString() === expectedAmtMax, `max(amount) === ${expectedAmtMax}`);

  check((await db.min(items, ItemFields.label)) === expectedLblMin, `min(label) === ${expectedLblMin}`);
  check((await db.max(items, ItemFields.label)) === expectedLblMax, `max(label) === ${expectedLblMax}`);

  check((await db.sum(emptyItems, ItemFields.amount)) === undefined, "empty sum(amount) is undefined");
  check((await db.min(emptyItems, ItemFields.qty)) === undefined, "empty min(qty) is undefined");

  // A hand-built handle for a masked field must be refused with 403.
  const secretSum = new SumField<Item, Decimal, Decimal>("secret", V.dec, "dec");
  const secretOrd = new OrdField<Item, Decimal>("secret", V.dec);
  for (const [name, run] of [
    ["sum", () => db.sum(items, secretSum)],
    ["min", () => db.min(items, secretOrd)],
  ] as const) {
    try {
      await run();
      check(false, `masked field ${name} should throw 403`);
    } catch (e) {
      check(e instanceof OliviaDbError && e.status === 403, `masked field ${name} -> 403 (${String(e)})`);
    }
  }
} finally {
  native.close();
}

console.log("PASS js aggregates");
