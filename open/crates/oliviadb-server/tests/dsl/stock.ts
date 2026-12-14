// SPDX-License-Identifier: Apache-2.0
// Typed sum, min and max in the generated TypeScript (spec/sdk-dsl.md 3): the field handles of
// `ShelfFields`, over HTTP and over the native protocol. The masked field has no handle. Expected
// values are worked out by hand from the writes.
import { Db, Decimal, Shelf, ShelfFields } from "./stock_stk.ts";
import { OliviaDbClient } from "@olivia-db/client";
import { NativeClient } from "@olivia-db/client/native";

declare const process: { env: Record<string, string | undefined> };

function eq(a: unknown, b: unknown, what: string): void {
  const s = (x: unknown) => JSON.stringify(x, (_k, v: unknown) => (typeof v === "bigint" ? `${v}n` : v));
  if (s(a) !== s(b)) throw new Error(`${what}: ${s(a)} != ${s(b)}`);
}

async function run(db: Db, label: string): Promise<void> {
  // The totals are the same over both transports, and none for no value.
  const total = await db.sum(Shelf.all(), ShelfFields.count);
  eq(total, 2_000_000_002n, `${label} sum of count`);
  eq(String(await db.sum(Shelf.all(), ShelfFields.price)), "11.85", `${label} sum of price`);
  eq(await db.min(Shelf.all(), ShelfFields.count), -3, `${label} min of count`);
  eq(await db.max(Shelf.all(), ShelfFields.count), 2_000_000_000, `${label} max of count`);
  eq(String(await db.max(Shelf.all(), ShelfFields.price)), "10.50", `${label} max of price`);
  // One node examined per request: three pages, one total.
  eq(await db.sum(Shelf.all(), ShelfFields.count, { limit: 1 }), 2_000_000_002n, `${label} paged sum`);
  eq(await db.sum(Shelf.all(), ShelfFields.count, { where: { label: "none" } }), undefined, `${label} no value`);
}

const key = process.env.OLIVIADB_KEY!;
const [host, port] = process.env.OLIVIADB_NATIVE_ADDR!.split(":");
const http = new Db(new OliviaDbClient({ baseUrl: process.env.OLIVIADB_URL!, apiKey: key }));
const native = await NativeClient.connectTcp(host, Number(port), "token", key);
const rows = new Db(native);
eq(await http.sum(Shelf.all(), ShelfFields.count), undefined, "an empty listing has no sum");
await http.insert(Shelf.all(), { id: "A", label: "x", count: 5, price: Decimal.parse("1.25"), secret: Decimal.parse("7.00") });
await http.insert(Shelf.all(), { id: "B", label: "x", count: -3, price: Decimal.parse("10.50"), secret: Decimal.parse("7.00") });
await http.insert(Shelf.all(), { id: "C", label: "x", count: 2_000_000_000, price: Decimal.parse("0.10"), secret: Decimal.parse("7.00") });
await run(http, "http");
await run(rows, "native");
native.close();
console.log("dsl stock: all tasks passed over HTTP and the native protocol");
