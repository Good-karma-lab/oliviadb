// SPDX-License-Identifier: Apache-2.0
//! spec/oliviadb-api.openapi.json is the generated document, and openapi/oliviadb-api.openapi.json
//! of this crate (the copy that `/v1/openapi.json` serves and that the published crate carries)
//! is the same text (OLIVIADB_WRITE_OPENAPI=1 rewrites both).

#[test]
fn openapi_is_current() {
    let want = serde_json::to_string_pretty(&oliviadb_server::openapi::document()).unwrap() + "\n";
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let spec = root.join("../../../spec/oliviadb-api.openapi.json");
    let copy = root.join("openapi/oliviadb-api.openapi.json");
    if std::env::var("OLIVIADB_WRITE_OPENAPI").is_ok() {
        std::fs::write(&spec, &want).unwrap();
        std::fs::write(&copy, &want).unwrap();
    }
    assert_eq!(
        std::fs::read_to_string(&spec).unwrap_or_default(),
        want,
        "spec/oliviadb-api.openapi.json is stale: OLIVIADB_WRITE_OPENAPI=1 cargo test -p oliviadb-server --test openapi"
    );
    assert_eq!(
        std::fs::read_to_string(&copy).unwrap_or_default(),
        want,
        "openapi/oliviadb-api.openapi.json is stale: OLIVIADB_WRITE_OPENAPI=1 cargo test -p oliviadb-server --test openapi"
    );
}
