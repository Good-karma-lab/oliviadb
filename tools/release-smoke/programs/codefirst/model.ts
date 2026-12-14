// SPDX-License-Identifier: Apache-2.0
// Code-first schema of the release smoke (docs/code-first.md, TypeScript): the model whose
// emitted text must equal model.olv.
import { aggregate, child, f, k, schema, t } from "@olivia-db/client/schema";

const Account = child("Account", {
  key: [k("number", t.string(20))],
  unique: true,
  fields: { currency: f(1, t.string(3)), balance: f(2, t.decimal(18, 2)) },
});
const Customer = aggregate("Customer", {
  key: [k("id", t.string(12))],
  fields: { name: f(1, t.string(80), { label: "Full name" }), joined: f(2, t.date) },
  children: [Account],
});
export default schema("codefirst", 1, {
  aggregates: [Customer],
  indexes: [{ name: "customer_by_name", on: Customer, fields: ["name"] }],
});
