// SPDX-License-Identifier: Apache-2.0
//! The format mark of a memory directory (`oliviadb_memory::format`): a version that does
//! not know the level or a feature of the directory refuses it (OliviaDB/oliviadb#154).

use oliviadb_memory::*;

fn dir(name: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("oliviadb-mem-format-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    d
}

fn open(d: &std::path::Path) -> Result<Memory, MemError> {
    Memory::open(Config::new(d, oliviadb_testkit::key("master-154")))
}

fn mark(d: &std::path::Path) -> serde_json::Value {
    serde_json::from_str(&std::fs::read_to_string(d.join("FORMAT")).unwrap()).unwrap()
}

#[test]
fn a_new_directory_gets_a_mark_and_opens_again() {
    let d = dir("new");
    drop(open(&d).unwrap());
    let m = mark(&d);
    assert_eq!(m["oliviadb_format"], format::FORMAT);
    assert_eq!(m["features"], serde_json::json!([]));
    drop(open(&d).unwrap());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_directory_of_a_newer_format_is_refused_naming_its_version() {
    let d = dir("newer");
    drop(open(&d).unwrap());
    std::fs::write(d.join("FORMAT"), r#"{"oliviadb_format":99,"written_by":"9.9.9","features":["time travel"]}"#).unwrap();
    let e = open(&d).err().expect("refused").to_string();
    assert!(e.contains("9.9.9") && e.contains("time travel") && e.contains("restore the backup"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn a_feature_this_version_does_not_know_is_refused_even_at_a_known_level() {
    let d = dir("feature");
    drop(open(&d).unwrap());
    std::fs::write(d.join("FORMAT"), r#"{"oliviadb_format":1,"written_by":"1.2.0","features":["multi-valued attributes","graph facts"]}"#).unwrap();
    let e = open(&d).err().expect("refused").to_string();
    assert!(e.contains("graph facts") && e.contains("1.2.0"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn declaring_many_records_the_feature_before_the_first_use() {
    let d = dir("many");
    let m = open(&d).unwrap();
    assert_eq!(mark(&d)["features"], serde_json::json!([]));
    m.declare_cardinality("acme", "spoken language", Cardinality::Many).unwrap();
    assert_eq!(mark(&d)["features"], serde_json::json!(["multi-valued attributes"]));
    drop(m);
    drop(open(&d).unwrap());
    let _ = std::fs::remove_dir_all(&d);
}

/// Every way of opening the directory is guarded: the tools that open the trees themselves
/// (index build), and the handover of trees a replica opened, refuse a newer mark.
#[test]
fn the_other_open_paths_refuse_a_newer_mark_too() {
    let d = dir("paths");
    drop(open(&d).unwrap());
    let mark = r#"{"oliviadb_format":99,"written_by":"9.9.9","features":[]}"#;
    std::fs::write(d.join("FORMAT"), mark).unwrap();
    let cfg = || Config::new(&d, oliviadb_testkit::key("master-154"));
    let e = Memory::build_index(cfg(), |_, _| {}).expect_err("build_index refused").to_string();
    assert!(e.contains("9.9.9"), "{e}");
    let e = Memory::drop_index(cfg()).expect_err("drop_index refused").to_string();
    assert!(e.contains("9.9.9"), "{e}");
    assert_eq!(std::fs::read_to_string(d.join("FORMAT")).unwrap(), mark, "the mark is untouched");
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn opening_rewrites_the_mark_to_this_level_and_version_keeping_the_features() {
    let d = dir("rewrite");
    drop(open(&d).unwrap());
    // A directory a 0.4-era build marked: level 1, another writer, a feature this version knows.
    std::fs::write(d.join("FORMAT"), r#"{"oliviadb_format":1,"written_by":"0.4.9","features":["multi-valued attributes"]}"#).unwrap();
    // Raising the level of data is allowed only to a caller that took the backup (oliviadb-ops upgrade).
    let mut cfg = Config::new(&d, oliviadb_testkit::key("master-154"));
    cfg.allow_format_upgrade = true;
    drop(Memory::open(cfg).unwrap());
    let m = mark(&d);
    assert_eq!(m["oliviadb_format"], format::FORMAT);
    assert_eq!(m["written_by"], format::VERSION);
    assert_eq!(m["features"], serde_json::json!(["multi-valued attributes"]));
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn an_older_build_refuses_the_level_a_newer_one_raised_and_names_it() {
    let d = dir("older");
    drop(open(&d).unwrap());
    // What the next level's build leaves: this build must stop, say who wrote it and what to do.
    let next = 3; // 0.5.0 writes level 2; level 3 is a later build's
    std::fs::write(d.join("FORMAT"), format!(r#"{{"oliviadb_format":{next},"written_by":"0.5.9","features":[]}}"#)).unwrap();
    let e = open(&d).err().expect("refused").to_string();
    assert!(
        e.contains("0.5.9") && e.contains(&format!("format {next}")) && e.contains(&format!("format {})", format::FORMAT)) && e.contains("restore the backup"),
        "{e}"
    );
    // Refused means untouched: the mark still names the writer that raised the level.
    assert_eq!(mark(&d)["written_by"], "0.5.9");
    let _ = std::fs::remove_dir_all(&d);
}

/// Data of an earlier level (or none: 0.4.0 wrote no mark) is not raised by a caller that did not
/// say it has the backup; the refusal names the way and leaves everything as it was.
#[test]
fn data_of_an_earlier_level_is_not_raised_without_the_upgrade_permission() {
    for (tag, old) in [("lvl1", Some(r#"{"oliviadb_format":1,"written_by":"0.4.9","features":[]}"#)), ("nomark", None)] {
        let d = dir(tag);
        drop(open(&d).unwrap());
        match old {
            Some(m) => std::fs::write(d.join("FORMAT"), m).unwrap(),
            None => std::fs::remove_file(d.join("FORMAT")).unwrap(),
        }
        let before = std::fs::read_to_string(d.join("FORMAT")).ok();
        assert!(format::pending(&d).unwrap().is_some());
        let e = open(&d).err().expect("refused").to_string();
        assert!(e.contains("oliviadb upgrade") && e.contains("upgrade_backup") && e.contains("format 2"), "{e}");
        assert_eq!(std::fs::read_to_string(d.join("FORMAT")).ok(), before, "the mark is untouched");
        let _ = std::fs::remove_dir_all(&d);
    }
    // A new directory is not pending.
    let d = dir("fresh");
    assert_eq!(format::pending(&d).unwrap(), None);
    let _ = std::fs::remove_dir_all(&d);
}
