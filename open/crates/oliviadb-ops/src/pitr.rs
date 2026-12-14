// SPDX-License-Identifier: Apache-2.0
//! Offline cuts and continuous WAL retention. The engine retains the ordinary WAL,
//! not a projection: catalog entries, tombstones, indexes and transaction markers
//! take exactly the same path as application records. No schema is needed to replay.

use crate::backup::{self, MASTER_KEY, SERVER_KEYS, SERVER_TREES};
use oliviadb_core::clock::{Clock, LOGICAL_BITS, SystemClock};
use oliviadb_core::db::WAL_RETENTION_MARKER;
use oliviadb_core::vfs::{OsVfs, Vfs};
use oliviadb_core::{Db, Error, Options, wal};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

type Result<T> = std::result::Result<T, String>;
const FORMAT: u32 = 1;
const BASE: &str = "BASE.json";
const ARCHIVE: &str = "ARCHIVE.json";
const RESTORED: &str = "RECOVERY.json";

#[derive(Clone, Debug, Default)]
pub struct Inventory {
    pub server: Option<PathBuf>,
    pub store: Option<PathBuf>,
    pub maps: Vec<(String, PathBuf)>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Layout {
    server: bool,
    dli: bool,
    /// A map name and the ordinal of its DL/I tree (zero is the system tree).
    maps: BTreeMap<String, usize>,
    dli_trees: usize,
}

impl Layout {
    fn paths(&self, root: &Path) -> Vec<PathBuf> {
        let mut paths: Vec<_> = if self.server { SERVER_TREES.iter().map(|t| root.join(t)).collect() } else { vec![] };
        paths.extend((0..self.dli_trees).map(|i| root.join("dli").join(i.to_string())));
        paths
    }

    fn dli_start(&self) -> usize {
        if self.server { SERVER_TREES.len() } else { 0 }
    }

    fn valid(&self) -> bool {
        self.dli == (self.dli_trees != 0)
            && (self.server || self.dli)
            && self.maps.values().all(|i| *i < self.dli_trees)
            && self.maps.values().copied().filter(|i| *i > 0).collect::<BTreeSet<_>>().len() == self.dli_trees.saturating_sub(1)
    }
}

impl Inventory {
    fn resolve(&self) -> Result<(Layout, Vec<PathBuf>)> {
        if self.store.is_none() && (!self.maps.is_empty() || self.server.is_none()) {
            return Err("give --server-dir and/or --store; --map needs --store".into());
        }
        let mut paths: Vec<_> = self.server.iter().flat_map(|d| SERVER_TREES.map(|t| d.join(t))).map(|d| canonical(&d)).collect::<Result<_>>()?;
        let start = paths.len();
        let mut maps = BTreeMap::new();
        if let Some(p) = &self.store {
            paths.push(canonical(p)?);
            let ordered: BTreeMap<_, _> = self.maps.iter().map(|(n, p)| (n, p)).collect();
            if ordered.len() != self.maps.len() {
                return Err("a mapped database was named twice".into());
            }
            for (name, p) in ordered {
                let p = canonical(p)?;
                let i = paths[start..].iter().position(|q| *q == p).unwrap_or_else(|| {
                    paths.push(p);
                    paths.len() - start - 1
                });
                maps.insert(name.clone(), i);
            }
        }
        if paths.iter().enumerate().any(|(i, p)| paths[..i].iter().any(|q| p.starts_with(q) || q.starts_with(p))) {
            return Err("the inventory contains overlapping stores".into());
        }
        Ok((Layout { server: self.server.is_some(), dli: self.store.is_some(), maps, dli_trees: paths.len() - start }, paths))
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Base {
    format: u32,
    id: String,
    #[serde(with = "decimal")]
    version: u64,
    layout: Layout,
    first_log: Vec<u64>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LogFile {
    bytes: u64,
    sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Archive {
    format: u32,
    base_sha256: String,
    #[serde(with = "decimal")]
    version: u64,
    stores: Vec<Vec<LogFile>>,
}

#[derive(Debug, Serialize, Deserialize)]
struct Recovery {
    format: u32,
    #[serde(with = "decimal")]
    version: u64,
    layout: Layout,
}

mod decimal {
    use serde::{Deserialize, Deserializer, Serializer, de::Error};

    pub fn serialize<S: Serializer>(value: &u64, s: S) -> std::result::Result<S::Ok, S::Error> {
        s.collect_str(value)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u64, D::Error> {
        String::deserialize(d)?.parse().map_err(D::Error::custom)
    }
}

fn path_error(p: &Path, e: impl std::fmt::Display) -> String {
    format!("{}: {e}", p.display())
}
fn utf8(p: &Path) -> Result<&str> {
    p.to_str().ok_or_else(|| path_error(p, "not UTF-8"))
}
fn canonical(p: &Path) -> Result<PathBuf> {
    fs::canonicalize(p).map_err(|e| path_error(p, e))
}
fn file(p: &Path) -> Result<File> {
    if !fs::symlink_metadata(p).map_err(|e| path_error(p, e))?.is_file() {
        return Err(path_error(p, "not a regular file"));
    }
    File::open(p).map_err(|e| path_error(p, e))
}
fn read_json<T: DeserializeOwned>(p: &Path) -> Result<T> {
    serde_json::from_reader(BufReader::new(file(p)?)).map_err(|e| path_error(p, e))
}
fn write_json(p: &Path, obj: &impl Serialize) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(obj).map_err(|e| path_error(p, e))?;
    bytes.push(b'\n');
    backup::write_private(p, &bytes).map_err(|e| path_error(p, e))
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::with_capacity(bytes.len() * 2), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}
fn digest(p: &Path) -> Result<LogFile> {
    let mut f = file(p)?;
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut bytes = 0;
    loop {
        let n = f.read(&mut buf).map_err(|e| path_error(p, e))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        bytes += n as u64;
    }
    Ok(LogFile { bytes, sha256: hex(&hash.finalize()) })
}
fn sync_dir(p: &Path) -> Result<()> {
    OsVfs.sync_dir(utf8(p)?).map_err(|e| path_error(p, e))
}
fn private_dir(p: &Path) -> Result<()> {
    #[allow(unused_mut)] // only the Unix branch changes the mode
    let mut d = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut d, 0o700);
    d.create(p).map_err(|e| path_error(p, e))
}
fn output<T>(p: &Path, f: impl FnOnce() -> Result<T>) -> Result<T> {
    private_dir(p)?;
    f().inspect_err(|_| {
        let _ = fs::remove_dir_all(p);
    })
}
fn parent(p: &Path) -> &Path {
    p.parent().filter(|d| !d.as_os_str().is_empty()).unwrap_or_else(|| Path::new("."))
}
fn open(p: &Path, sync: bool) -> Result<Db> {
    file(&p.join("CURRENT"))?;
    Db::open(OsVfs::arc(), utf8(p)?, Options { sync, ..Options::default() }, Arc::new(SystemClock)).map_err(|e| path_error(p, e))
}
fn lock_all(paths: &[PathBuf]) -> Result<Vec<Db>> {
    paths.iter().map(|p| open(p, true)).collect()
}
fn check_tree(p: &Path, db: &Db) -> Result<()> {
    let c = db.check();
    if c.problems.is_empty() { Ok(()) } else { Err(path_error(p, c.problems.join("; "))) }
}
fn check_quiescent(layout: &Layout, trees: &[Db]) -> Result<()> {
    if layout.dli {
        for db in &trees[layout.dli_start()..] {
            let mut it = db.iter(u64::MAX);
            let pre = [oliviadb_dli::system::CATALOG_NS.as_slice(), b"xtx:"].concat();
            it.seek(&pre).map_err(|e| e.to_string())?;
            if it.valid() && it.key().starts_with(&pre) {
                return Err("a DL/I unit of work needs recovery; start the owning server, open all mapped stores, then stop it".into());
            }
        }
    }
    Ok(())
}
fn cut(trees: &[Db]) -> Result<u64> {
    // Include all completed milliseconds before taking the cut. In the current
    // millisecond only include versions actually issued by one of the held trees.
    let wall = timestamp_version(SystemClock.now_millis().saturating_sub(1))?;
    let at = trees.iter().map(Db::last_ts).fold(wall, u64::max);
    if at == u64::MAX { Err("HLC version space exhausted".into()) } else { Ok(at) }
}
fn wal_name(seq: u64) -> String {
    format!("wal-{seq:08}.log")
}
fn marker(base: &Base, i: usize) -> String {
    format!("{}:{i}\n", base.id)
}
fn matching_source(layout: &Layout, paths: &[PathBuf], base: &Base, ending: bool) -> Result<()> {
    if *layout != base.layout {
        return Err("store inventory does not match the baseline".into());
    }
    for (i, p) in paths.iter().enumerate() {
        let p = p.join(WAL_RETENTION_MARKER);
        if ending && p.symlink_metadata().is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
            continue;
        }
        file(&p)?;
        if fs::read_to_string(&p).map_err(|e| path_error(&p, e))? != marker(base, i) {
            return Err(path_error(&p, "not retaining WAL for this baseline and tree"));
        }
    }
    Ok(())
}
fn read_base(path: &Path) -> Result<Base> {
    let b: Base = read_json(&path.join(BASE))?;
    if b.format != FORMAT || !b.layout.valid() || b.first_log.len() != b.layout.paths(path).len() || b.first_log.contains(&0) {
        return Err("invalid PITR baseline manifest".into());
    }
    Ok(b)
}
fn copy_tree(from: &Path, to: &Path, version: u64) -> Result<()> {
    for e in fs::read_dir(from).map_err(|e| path_error(from, e))? {
        let e = e.map_err(|e| path_error(from, e))?;
        let name = e.file_name();
        let n = name.to_string_lossy();
        if (n == "CURRENT" || n.starts_with("MANIFEST-") || n.starts_with("wal-") || n.starts_with("t-"))
            && !e.file_type().map_err(|e| path_error(from, e))?.is_file()
        {
            return Err(path_error(&e.path(), "not a regular store file"));
        }
    }
    backup::copy_tree(from, to, false)?;
    let db = open(to, true)?;
    check_tree(to, &db)?;
    if db.last_ts() != version {
        return Err(path_error(to, format!("baseline version {}, expected {version}", db.last_ts())));
    }
    for e in fs::read_dir(to).map_err(|e| path_error(to, e))? {
        let e = e.map_err(|e| path_error(to, e))?;
        let p = e.path();
        fs::OpenOptions::new().write(true).open(&p).and_then(|f| f.sync_all()).map_err(|e| path_error(&p, e))?;
    }
    sync_dir(to)
}

/// Start WAL retention on a stopped inventory and take its baseline. Existing
/// baselines are never replaced. Reopen the stores with the retention-aware engine.
pub fn begin(inventory: &Inventory, out: &Path) -> Result<u64> {
    let (layout, paths) = inventory.resolve()?;
    let mut trees = lock_all(&paths)?;
    check_quiescent(&layout, &trees)?;
    let mut token = [0; 16];
    getrandom::fill(&mut token).map_err(|e| format!("baseline ID: {e}"))?;
    let id = hex(&token);
    let version = cut(&trees)?;
    let mut base = Base { format: FORMAT, id, version, layout, first_log: vec![] };
    let out_parent = canonical(parent(out))?;
    for p in &paths {
        if out_parent.starts_with(p) {
            return Err("the baseline must be outside the stores".into());
        }
        if p.join(WAL_RETENTION_MARKER).symlink_metadata().is_ok() {
            return Err(path_error(p, "WAL retention is already enabled"));
        }
    }
    output(out, || {
        for (i, (p, db)) in paths.iter().zip(&mut trees).enumerate() {
            db.flush().and_then(|_| db.seal_version(version)).map_err(|e| path_error(p, e))?;
            base.first_log.push(db.wal_sequence());
            copy_tree(p, &out.join(i.to_string()), version)?;
        }
        let mut made = vec![];
        let result = (|| {
            for (i, p) in paths.iter().enumerate() {
                let m = p.join(WAL_RETENTION_MARKER);
                let mut opt = fs::OpenOptions::new();
                opt.write(true).create_new(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut opt, 0o600);
                let mut f = opt.open(&m).map_err(|e| path_error(&m, e))?;
                made.push(m);
                f.write_all(marker(&base, i).as_bytes()).and_then(|_| f.sync_all()).map_err(|e| path_error(p, e))?;
                sync_dir(p)?;
            }
            write_json(&out.join(BASE), &base)?;
            sync_dir(out)?;
            sync_dir(parent(out))?;
            Ok(version)
        })();
        if result.is_err() {
            for p in made {
                let _ = fs::remove_file(p);
            }
        }
        result
    })
}

/// Seal and copy WAL coverage to an independent artifact. The source must be stopped;
/// the target coverage is not inferred from a live file's observed length.
pub fn archive(inventory: &Inventory, backup: &Path, out: &Path) -> Result<(u64, u64)> {
    let base = read_base(backup)?;
    let (layout, paths) = inventory.resolve()?;
    let mut trees = lock_all(&paths)?;
    matching_source(&layout, &paths, &base, false)?;
    check_quiescent(&base.layout, &trees)?;
    let version = cut(&trees)?;
    let base_sha256 = digest(&backup.join(BASE))?.sha256;
    let mut archive = Archive { format: FORMAT, base_sha256, version, stores: vec![] };
    let out_parent = canonical(parent(out))?;
    if paths.iter().any(|p| out_parent.starts_with(p)) {
        return Err("the archive must be outside the stores".into());
    }
    output(out, || {
        let mut bytes = 0;
        for (i, (p, db)) in paths.iter().zip(&mut trees).enumerate() {
            db.seal_version(version).map_err(|e| path_error(p, e))?;
            let dir = out.join(i.to_string());
            private_dir(&dir)?;
            let mut logs = Vec::new();
            let mut last = 0;
            for seq in base.first_log[i]..=db.wal_sequence() {
                let name = wal_name(seq);
                let src = p.join(&name);
                let dest = dir.join(name);
                let mut r = file(&src)?;
                let mut f = File::create_new(&dest).map_err(|e| path_error(&dest, e))?;
                std::io::copy(&mut r, &mut f).and_then(|_| f.sync_all()).map_err(|e| path_error(&dest, e))?;
                let info = digest(&dest)?;
                bytes += info.bytes;
                visit(&dest, info.bytes, &mut last, |_| Ok(()))?;
                logs.push(info);
            }
            if logs.is_empty() || (version > base.version && last != version) {
                return Err(path_error(p, format!("incomplete WAL coverage through {version} (last record: {last})")));
            }
            sync_dir(&dir)?;
            archive.stores.push(logs);
        }
        write_json(&out.join(ARCHIVE), &archive)?;
        sync_dir(out)?;
        sync_dir(parent(out))?;
        Ok((version, bytes))
    })
}

fn visit(p: &Path, bytes: u64, last: &mut u64, mut replay: impl FnMut(wal::Record) -> oliviadb_core::Result<()>) -> Result<()> {
    let f = OsVfs.open(utf8(p)?).map_err(|e| path_error(p, e))?;
    let valid = oliviadb_core::wal::visit(f.as_ref(), |r| {
        // Equal versions are the chunks of one sorted bulk load (one atomic group).
        if r.ts < *last {
            return Err(Error::Corruption("decreasing archived versions".into()));
        }
        *last = r.ts;
        replay(r)
    })
    .map_err(|e| path_error(p, e))?;
    if valid != bytes {
        return Err(path_error(p, "damaged or truncated archived WAL"));
    }
    Ok(())
}

/// Translate an inclusive end-of-millisecond timestamp to a version without overflow.
pub fn timestamp_version(millis: u64) -> Result<u64> {
    let scale = 1u64 << LOGICAL_BITS;
    millis.checked_mul(scale).map(|t| t + (scale - 1)).ok_or_else(|| "timestamp milliseconds are outside the HLC range".into())
}

/// Restore the exact sealed cut to a new directory. Time is a way to specify a
/// version, not a way to guess coverage beyond the archive. `keys_from` supplies
/// separately held current key state, never historical keys from the baseline.
pub fn restore(backup: &Path, log: &Path, out: &Path, version: u64, keys_from: Option<&Path>) -> Result<u64> {
    let base = read_base(backup)?;
    let a: Archive = read_json(&log.join(ARCHIVE))?;
    if a.format != FORMAT || a.base_sha256 != digest(&backup.join(BASE))?.sha256 || a.stores.len() != base.first_log.len() {
        return Err("WAL archive does not match the baseline".into());
    }
    if version < base.version || version > a.version {
        return Err(format!("version {version} is outside sealed coverage {}..={}", base.version, a.version));
    }
    if base.layout.server != keys_from.is_some() {
        return Err("--keys-from is required for a server restore and is not used for a store-only restore".into());
    }
    output(out, || {
        let dest = base.layout.paths(out);
        let mut applied = 0;
        for (i, (d, logs)) in dest.iter().zip(&a.stores).enumerate() {
            let src = backup.join(i.to_string());
            if !fs::symlink_metadata(&src).map_err(|e| path_error(&src, e))?.is_dir() {
                return Err(path_error(&src, "not a baseline tree directory"));
            }
            copy_tree(&src, d, base.version)?;
            let mut db = open(d, false)?;
            let mut last = 0;
            for (offset, info) in logs.iter().enumerate() {
                let seq = base.first_log[i].checked_add(offset as u64).ok_or("WAL sequence overflow")?;
                let p = log.join(i.to_string()).join(wal_name(seq));
                let actual = digest(&p)?;
                if actual.bytes != info.bytes || actual.sha256 != info.sha256 {
                    return Err(path_error(&p, "WAL length or checksum does not match the archive"));
                }
                visit(&p, info.bytes, &mut last, |r| {
                    if r.ts > base.version && r.ts <= version {
                        if r.ts == db.last_ts() {
                            db.apply_replicated_group(r.ts, &r.ops)?;
                        } else {
                            db.apply_replicated(r.ts, &r.ops)?;
                        }
                        applied += 1;
                    }
                    Ok(())
                })?;
            }
            if logs.is_empty() || (a.version > base.version && last != a.version) {
                return Err(path_error(d, "incomplete WAL coverage"));
            }
            db.seal_version(version).and_then(|_| db.flush()).map_err(|e| path_error(d, e))?;
            check_tree(d, &db)?;
        }
        if base.layout.dli {
            let dli = &dest[base.layout.dli_start()..];
            let mut sys = oliviadb_dli::System::open(OsVfs::arc(), utf8(&dli[0])?, Options::default()).map_err(|e| e.to_string())?;
            for (name, i) in &base.layout.maps {
                if *i != 0 {
                    sys.map_database(name, utf8(&dli[*i])?).and_then(|_| sys.db_index(name)).map_err(|e| e.to_string())?;
                }
            }
            sync_dir(&out.join("dli"))?;
        }
        if let Some(source) = keys_from {
            copy_keys(source, out)?;
        }
        write_json(&out.join(RESTORED), &Recovery { format: FORMAT, version, layout: base.layout })?;
        sync_dir(out)?;
        sync_dir(parent(out))?;
        Ok(applied)
    })
}

fn copy_keys(source: &Path, out: &Path) -> Result<()> {
    let master = backup::read_master(&source.join(MASTER_KEY))?;
    let keys = backup::key_files(&source.join(SERVER_KEYS))?;
    let dest = out.join(SERVER_KEYS);
    private_dir(&dest)?;
    let destroyed: BTreeSet<_> = keys.iter().filter_map(|(name, _)| name.strip_suffix(".destroyed")).collect();
    for (name, p) in &keys {
        if !destroyed.contains(name.as_str()) {
            let b = fs::read(p).map_err(|e| path_error(p, e))?;
            backup::write_private(&dest.join(name), &b).map_err(|e| path_error(&dest, e))?;
        }
    }
    let store = oliviadb_memory::crypto::KeyStore::at(&dest, master).map_err(|e| path_error(&dest, e))?;
    for (name, _) in &keys {
        if !name.ends_with(".destroyed") && !destroyed.contains(name.as_str()) {
            let id = backup::key_id(name).ok_or_else(|| path_error(&dest, "invalid key file name"))?;
            store.kek(&id, false).map_err(|_| path_error(&dest, "a wrapped key does not open with the supplied master key"))?;
        }
    }
    backup::write_private(&out.join(MASTER_KEY), &master).map_err(|e| path_error(out, e))?;
    sync_dir(&dest)?;
    sync_dir(&out.join("memory"))
}

/// Compare each visible record, including internal indexes, with an independent
/// stopped reference at the requested cut. No values or keys are printed on mismatch.
pub fn verify(restored: &Path, reference: &Inventory) -> Result<(u64, u64)> {
    let r: Recovery = read_json(&restored.join(RESTORED))?;
    let (layout, paths) = reference.resolve()?;
    if r.format != FORMAT || r.layout != layout || !layout.valid() {
        return Err("reference inventory does not match the restored layout".into());
    }
    let want = lock_all(&paths)?;
    let got = lock_all(&layout.paths(restored))?;
    let mut records = 0;
    for (i, (got, want)) in got.iter().zip(&want).enumerate() {
        let mut a = got.iter(u64::MAX);
        let mut b = want.iter(u64::MAX);
        a.seek(b"").and_then(|_| b.seek(b"")).map_err(|e| e.to_string())?;
        while a.valid() && b.valid() && a.key() == b.key() && a.value() == b.value() {
            records += 1;
            a.next().and_then(|_| b.next()).map_err(|e| e.to_string())?;
        }
        if a.valid() || b.valid() {
            return Err(format!("store {i} differs from the reference at version {}", r.version));
        }
    }
    Ok((r.version, records))
}

/// Disable retention for this baseline on a stopped source. The next normal open
/// retires WALs no longer required by the live tree; sealed archives are independent.
pub fn end(inventory: &Inventory, backup: &Path) -> Result<()> {
    let base = read_base(backup)?;
    let (layout, paths) = inventory.resolve()?;
    let _locked = lock_all(&paths)?;
    matching_source(&layout, &paths, &base, true)?;
    for p in &paths {
        let m = p.join(WAL_RETENTION_MARKER);
        match fs::remove_file(&m) {
            Ok(()) => sync_dir(p)?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(path_error(&m, e)),
        }
    }
    Ok(())
}
