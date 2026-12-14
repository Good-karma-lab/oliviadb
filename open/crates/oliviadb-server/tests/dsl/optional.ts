// SPDX-License-Identifier: Apache-2.0
// Optional fields in the generated TypeScript (spec/sdk-dsl.md 2): `T | null` in the model, a
// patch that clears with `null`, over HTTP and over the native protocol. Expected values are
// worked out by hand from the writes.
import { Db, Person } from "./people.ts";
import { OliviaDbClient } from "@olivia-db/client";
import { NativeClient } from "@olivia-db/client/native";

declare const process: { env: Record<string, string | undefined> };

function eq(a: unknown, b: unknown, what: string): void {
  if (JSON.stringify(a) !== JSON.stringify(b)) throw new Error(`${what}: ${JSON.stringify(a)} != ${JSON.stringify(b)}`);
}

async function run(db: Db, id: string): Promise<void> {
  await db.insert(Person.all(), { id, name: "Ann", phone: "555" });
  let p = await db.get(Person.key(id));
  eq([p.phone, p.note, p.age, p.tier], ["555", null, null, null], "after insert");
  // A value, an empty string and a zero are not absent.
  await db.update(Person.key(id), { set: { note: "", age: 0 } });
  p = await db.get(Person.key(id));
  eq([p.note, p.age, p.phone], ["", 0, "555"], "after set");
  // null clears; a field the patch does not name keeps its value.
  await db.update(Person.key(id), { set: { note: null, age: null, tier: "gold" } });
  p = await db.get(Person.key(id));
  eq([p.note, p.age, p.phone, p.tier], [null, null, "555", "gold"], "after clear");
  await db.update(Person.key(id), { set: { phone: null, tier: null } });
  p = await db.get(Person.key(id));
  eq([p.phone, p.tier, p.name], [null, null, "Ann"], "after clearing the rest");
}

const key = process.env.OLIVIADB_KEY!;
const [host, port] = process.env.OLIVIADB_NATIVE_ADDR!.split(":");
const http = new Db(new OliviaDbClient({ baseUrl: process.env.OLIVIADB_URL!, apiKey: key }));
const native = await NativeClient.connectTcp(host, Number(port), "token", key);
const rows = new Db(native);
await run(http, "H1");
await run(rows, "N1");
eq(await http.get(Person.key("N1")), await rows.get(Person.key("N1")), "both transports");
// A required field refuses null before anything is sent.
let refused = false;
try {
  // @ts-expect-error name is required: null is not a value of it
  await http.update(Person.key("H1"), { set: { name: null } });
} catch {
  refused = true;
}
if (!refused) throw new Error("a required field accepted null");
native.close();
console.log("dsl optional: all tasks passed over HTTP and the native protocol");
