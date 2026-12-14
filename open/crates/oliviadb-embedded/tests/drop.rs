// SPDX-License-Identifier: Apache-2.0
//! The temporary directory of an `Embedded` is removed when it is dropped. Its own test binary:
//! the count of directories of this process must not move under other tests' `Embedded`s.

use oliviadb_embedded::Embedded;

const SCHEMA: &str = "schema d version 1\naggregate A {\n  key id: string(4)\n  1 n: string(4)\n}\n";

#[test]
fn dropping_removes_the_temporary_directory() {
    let mine = format!("oliviadb-embedded-{}-", std::process::id());
    let count = || std::fs::read_dir(std::env::temp_dir()).unwrap().flatten().filter(|d| d.file_name().to_string_lossy().starts_with(&mine)).count();
    let before = count();
    let e = Embedded::open(SCHEMA).unwrap();
    assert_eq!(count(), before + 1);
    drop(e);
    assert_eq!(count(), before);
}
