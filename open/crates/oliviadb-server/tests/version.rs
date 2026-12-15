// SPDX-License-Identifier: Apache-2.0
//! `oliviadb-server --version` and `-V` print `oliviadb-server <version>` and exit 0
//! (OliviaDB/oliviadb#238).

use std::process::Command;

#[test]
fn version_flags_print_the_version_and_exit_zero() {
    for flag in ["--version", "-V"] {
        let o = Command::new(env!("CARGO_BIN_EXE_oliviadb-server")).arg(flag).output().unwrap();
        assert!(o.status.success(), "{flag}: {:?}", o.status);
        assert_eq!(String::from_utf8_lossy(&o.stdout), format!("oliviadb-server {}\n", env!("CARGO_PKG_VERSION")));
    }
}
