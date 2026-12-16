// SPDX-License-Identifier: Apache-2.0
//! OliviaDB/oliviadb#290: `oliviadb load` with an input file that is not there fails without
//! creating the store directory.

#[test]
fn a_missing_input_file_leaves_no_store_directory() {
    let dir = std::env::temp_dir().join(format!("oliviadb-load-missing-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let store = dir.join("store");
    let argv: Vec<String> =
        ["load", "--store", store.to_str().unwrap(), "--in", dir.join("nope.txt").to_str().unwrap()].iter().map(|s| s.to_string()).collect();
    let mut out = vec![];
    let code = oliviadb_ops::cli::run(&argv, &mut out);
    assert_ne!(code, 0, "{}", String::from_utf8_lossy(&out));
    assert!(!store.exists(), "the store directory was created");
    let _ = std::fs::remove_dir_all(&dir);
}
