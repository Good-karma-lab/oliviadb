// SPDX-License-Identifier: Apache-2.0
//! CLI usage and flag validation tests for `oliviadb export` and `oliviadb import` (OliviaDB/oliviadb#117).

use oliviadb_ops::cli::run;

fn args(xs: &[&str]) -> Vec<String> {
    xs.iter().map(|s| s.to_string()).collect()
}

#[test]
fn export_and_import_help_and_validation() {
    let mut out = Vec::new();
    assert_eq!(run(&args(&["export", "--help"]), &mut out), 0);
    let help = String::from_utf8(out).unwrap();
    assert!(help.contains("oliviadb export"), "{help}");
    assert!(help.contains("--aggregate"), "{help}");
    assert!(help.contains("--tree"), "{help}");
    assert!(help.contains("--as-of"), "{help}");

    let mut out = Vec::new();
    assert_eq!(run(&args(&["import", "--help"]), &mut out), 0);
    let help = String::from_utf8(out).unwrap();
    assert!(help.contains("oliviadb import"), "{help}");
    assert!(help.contains("--mode insert|put"), "{help}");
    assert!(help.contains("--parallel"), "{help}");
    assert!(help.contains("--resume"), "{help}");

    // Missing required flags exit with code 3.
    assert_eq!(run(&args(&["export", "--server", "http://127.0.0.1:1"]), &mut Vec::new()), 3);
    assert_eq!(run(&args(&["import", "--server", "http://127.0.0.1:1", "--mode", "bogus"]), &mut Vec::new()), 3);
}
