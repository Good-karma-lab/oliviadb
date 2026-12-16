// SPDX-License-Identifier: Apache-2.0
// The JSON Schemas of the generated TypeScript (`New<Type>Schema`, OliviaDB/oliviadb#270) accept
// the values the server accepts and refuse the ones it refuses, checked with a JSON Schema
// validator (ajv). What is valid is taken from spec/sdk-dsl.md 2 and the network API's value forms
// (docs/network-api.md, "Values"): `null` for an optional field, a 64-bit integer as a decimal
// string (or a number where a JavaScript number holds it), a decimal as a string.
import { createRequire } from "node:module";
import { NewAccountSchema } from "./ledger.ts";

const require = createRequire(process.argv[2]);
const Ajv = require("ajv");
const ajv = new Ajv({ allErrors: true });
// ajv 6 knows draft-07; the schema's keywords are the common ones.
const { $schema, ...schema } = NewAccountSchema;
if (!String($schema).includes("2020-12")) throw new Error(`the dialect: ${$schema}`);
const validate = ajv.compile(schema);

const base = { id: "A1", name: "Ann", balance: "12.50" };
const accept = (what, v) => {
  if (!validate(v)) throw new Error(`${what}: refused: ${ajv.errorsText(validate.errors)}`);
};
const refuse = (what, v) => {
  if (validate(v)) throw new Error(`${what}: accepted`);
};

accept("a required-only node", base);
accept("null for an optional text", { ...base, nickname: null });
accept("a text", { ...base, nickname: "Annie" });
accept("null for an optional int64", { ...base, visits: null });
accept("an int64 as a string", { ...base, visits: "9007199254740993" });
accept("the largest int64 as a string", { ...base, visits: "9223372036854775807" });
accept("the smallest int64 as a string", { ...base, visits: "-9223372036854775808" });
accept("an int64 as a small number", { ...base, visits: 7 });
accept("a uint32 as a string", { ...base, tries: "4294967295" });
accept("an int32 as a number", { ...base, age: 2147483647 });
accept("null for an optional enum", { ...base, tier: null });

refuse("a missing required field", { id: "A1", name: "Ann" });
refuse("null for a required field", { ...base, name: null });
refuse("an unknown member", { ...base, extra: 1 });
refuse("an int64 that is not digits", { ...base, visits: "12x" });
refuse("a negative uint32 string", { ...base, tries: "-1" });
refuse("an int32 past its range", { ...base, age: 2147483648 });
refuse("an int32 as a string", { ...base, age: "7" });
refuse("a text past its characters", { ...base, name: "x".repeat(21) });

// No bound is written as a number a JavaScript number cannot hold: the schema text has none of
// the rounded 64-bit limits.
const text = JSON.stringify(NewAccountSchema);
for (const rounded of ["9223372036854776000", "-9223372036854776000", "18446744073709552000", "4294967295e"]) {
  if (text.includes(rounded)) throw new Error(`a rounded bound ${rounded} in ${text}`);
}
console.log("ts json schema: all checks passed");
