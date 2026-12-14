<!-- SPDX-License-Identifier: Apache-2.0 -->
# Cross-language conformance cases

Language-neutral case files that every client runs in its own CI, so that the four clients
(Rust, Java, TypeScript, Python) cannot drift apart on what the specification fixes
(OliviaDB/oliviadb#150). A case file has a `version`; a client that does not know the version
fails instead of skipping.

| File | What it fixes | Client functions |
|---|---|---|
| `value-text.json` | The text of a decimal (`unscaled`, `scale`), a date (days since 1970-01-01) and a timestamp (microseconds since the epoch) as `Rows.to_json` renders them (`native-protocol.md`) | Rust `native::{decimal_text, date_text, timestamp_text}`; Python `oliviadb.native.{decimal_text, date_text, timestamp_text}`; TypeScript `decimalText`, `dateText`, `timestampText`; Java `NativeClient.{decimalText, dateText, timestampText}` |

The expected values come from outside OliviaDB (Python's `decimal` and `datetime`), never from a
client's output.

**How a client uses them.** Client CI has no checkout of this repository. A client keeps a copy
of the case file in its tests (`conformance/value-text.json`) and records the SHA-256 of this
repository's file in the test; the test fails when the copy's hash is not the recorded one, and
a client's maintainers update copy and hash together when a case changes here (the file's SHA-256
at the commit that added it: see the client tests). A client that cannot read the file or its
`version` fails; it never skips.

**Adding a case.** Add it to the file (compute the expected value outside OliviaDB), bump nothing
unless the meaning of an existing case changed (then `version`), and update each client's copy.
