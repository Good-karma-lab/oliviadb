# oliviadb-dli-serve

Internal crate of OliviaDB; no stability guarantee. Use `oliviadb-embedded` (Rust) or a client library.

This crate is one of the parts `oliviadb-embedded` is built from; it is published so that crate can be installed, and its API changes without notice between releases. For a Rust test that needs OliviaDB's native aggregates in process, depend on [`oliviadb-embedded`](https://crates.io/crates/oliviadb-embedded). For an application, use a client library (Rust, Java, JavaScript or Python) against a running server.
