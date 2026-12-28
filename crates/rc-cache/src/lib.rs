//! Persistent cache: SQLite key/value metadata plus integrity-checked LRU blobs.
//!
//! Blob layout on disk: `RCB1` magic, little-endian u64 payload length, little-endian u32 CRC32,
//! then the payload. Files are written to `*.part`, flushed with `sync_all`, then renamed into
//! place, so a crash can leave a `.part` file but never a half-written committed blob. [`Cache::recover`]
//! deletes leftover temp files and quarantines corrupt entries at startup.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::{Mutex, RwLock};
use rusqlite::{params, Connection, OptionalExtension};
use serde::de::DeserializeOwned;
use serde::Serialize;
use sha2::{Digest, Sha256};
use thiserror::Error;

const MAGIC: &[u8; 4] = b"RCB1";
const HEADER_LEN: usize = 4 + 8 + 4;

#[derive(Debug, Error)]
pub enum CacheError {
    #[error("io error: {0}")]
    Io(#[from] io::Error),
    #[error("sqlite error: {0}")]
    Sqlite(#[from] rusqlite::Error),
    #[error("serialization error: {0}")]
    Json(#[from] serde_json::Error),
    #[error("blob too large: {0} bytes")]
    TooLarge(u64),
    #[error("corrupt blob: {0}")]
    Corrupt(String),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    pub removed_temp: u64,
    pub removed_corrupt: u64,
    pub removed_orphans: u64,
    pub bytes_reclaimed: u64,
    pub blobs_kept: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub blobs: u64,
    pub bytes: u64,
    pub budget_bytes: u64,
    pub keys: u64,
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn hex16(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(32);
    for b in bytes.iter().take(16) {
        use std::fmt::Write as _;
        let _ = write!(s, "{b:02x}");
    }
    s
}

fn is_content_hash(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

pub fn encode_blob(payload: &[u8]) -> Vec<u8> {
    let len = payload.len() as u64;
    let crc = crc32fast::hash(payload);
    let mut out = Vec::with_capacity(HEADER_LEN + payload.len());
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(&crc.to_le_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn decode_blob(raw: &[u8]) -> Result<Vec<u8>, CacheError> {
    if raw.len() < HEADER_LEN {
        return Err(CacheError::Corrupt("blob shorter than header".into()));
    }
    if &raw[0..4] != MAGIC {
        return Err(CacheError::Corrupt("bad magic".into()));
    }
    let len = u64::from_le_bytes(raw[4..12].try_into().unwrap_or([0; 8]));
    let crc = u32::from_le_bytes(raw[12..16].try_into().unwrap_or([0; 4]));
    let payload = &raw[HEADER_LEN..];
    if payload.len() as u64 != len {
        return Err(CacheError::Corrupt(format!("length mismatch: header {len}, actual {}", payload.len())));
    }
    let actual_crc = crc32fast::hash(payload);
    if actual_crc != crc {
        return Err(CacheError::Corrupt(format!("crc mismatch: header {crc:08x}, actual {actual_crc:08x}")));
    }
    Ok(payload.to_vec())
}

struct Inner {
    root: PathBuf,
    blobs_dir: PathBuf,
    db: Mutex<Connection>,
    /// Prevent a targeted clear from racing a prepared but not yet indexed file.
    admin_gate: RwLock<()>,
    budget: AtomicU64,
}

#[derive(Clone)]
pub struct Cache {
    inner: Arc<Inner>,
}

impl Cache {
    /// Open (creating if needed) the cache rooted at `root`.
    pub fn open(root: &Path, budget_bytes: u64) -> Result<Self, CacheError> {
        let blobs_dir = root.join("blobs");
        fs::create_dir_all(&blobs_dir)?;
        let db_path = root.join("metadata.sqlite");
        let conn = Connection::open(&db_path)?;
        conn.busy_timeout(std::time::Duration::from_millis(2500))?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             PRAGMA synchronous=NORMAL;
             CREATE TABLE IF NOT EXISTS kv (
                 key TEXT PRIMARY KEY,
                 value TEXT NOT NULL,
                 updated_at INTEGER NOT NULL
             );
             CREATE TABLE IF NOT EXISTS blobs (
                 hash TEXT NOT NULL,
                 kind TEXT NOT NULL,
                 cache_key TEXT NOT NULL,
                 size INTEGER NOT NULL,
                 last_used INTEGER NOT NULL,
                 PRIMARY KEY(kind, cache_key)
             );
             CREATE INDEX IF NOT EXISTS idx_blobs_last_used ON blobs(last_used);
             CREATE INDEX IF NOT EXISTS idx_blobs_hash ON blobs(hash);",
        )?;
        Ok(Self {
            inner: Arc::new(Inner {
                root: root.to_path_buf(),
                blobs_dir,
                db: Mutex::new(conn),
                admin_gate: RwLock::new(()),
                budget: AtomicU64::new(budget_bytes),
            }),
        })
    }

    pub fn root(&self) -> &Path {
        &self.inner.root
    }

    pub fn set_budget(&self, budget_bytes: u64) {
        self.inner.budget.store(budget_bytes, Ordering::Relaxed);
    }

    pub fn budget(&self) -> u64 {
        self.inner.budget.load(Ordering::Relaxed)
    }

    fn blob_path(&self, hash: &str) -> PathBuf {
        self.inner.blobs_dir.join(format!("{hash}.bin"))
    }

    /// Delete leftover `.part`/`.tmp` files and validate every committed blob.
    /// Safe to call on every startup.
    pub fn recover(&self) -> Result<RecoveryReport, CacheError> {
        let mut report = RecoveryReport::default();
        // 1. Temp files from interrupted writes.
        if let Ok(entries) = fs::read_dir(&self.inner.blobs_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if name.ends_with(".part") || name.ends_with(".tmp") {
                    if let Ok(meta) = entry.metadata() {
                        report.bytes_reclaimed += meta.len();
                    }
                    if fs::remove_file(&path).is_ok() {
                        report.removed_temp += 1;
                    }
                }
            }
        }
        // 2. Validate rows.
        let rows: Vec<(String, String, String, i64)> = {
            let db = self.inner.db.lock();
            let mut stmt = db.prepare("SELECT hash, kind, cache_key, size FROM blobs")?;
            let mapped = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
            mapped.collect::<Result<Vec<_>, _>>()?
        };
        let mut valid_hashes = std::collections::HashSet::new();
        for (hash, kind, key, size) in rows {
            let path = self.blob_path(&hash);
            let ok = match fs::read(&path) {
                Ok(raw) => match decode_blob(&raw) {
                    Ok(payload) => payload.len() as i64 == size,
                    Err(_) => false,
                },
                Err(_) => false,
            };
            if ok {
                valid_hashes.insert(hash);
                report.blobs_kept += 1;
            } else {
                if let Ok(meta) = fs::metadata(&path) {
                    report.bytes_reclaimed += meta.len();
                }
                let _ = fs::remove_file(&path);
                let db = self.inner.db.lock();
                db.execute("DELETE FROM blobs WHERE hash = ?1", params![hash])?;
                let _ = (kind, key);
                report.removed_corrupt += 1;
            }
        }
        // 3. Orphan files that have no row (e.g. crash between rename and DB commit).
        if let Ok(entries) = fs::read_dir(&self.inner.blobs_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("bin") {
                    continue;
                }
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
                if !valid_hashes.contains(&stem) {
                    if let Ok(meta) = entry.metadata() {
                        report.bytes_reclaimed += meta.len();
                    }
                    if fs::remove_file(&path).is_ok() {
                        report.removed_orphans += 1;
                    }
                }
            }
        }
        Ok(report)
    }

    /// Store a blob under `(kind, key)`. Returns the content hash.
    pub fn put_blob(&self, kind: &str, key: &str, payload: &[u8]) -> Result<String, CacheError> {
        let _gate = self.inner.admin_gate.read();
        let budget = self.inner.budget.load(Ordering::Relaxed);
        if budget > 0 && payload.len() as u64 > budget {
            return Err(CacheError::TooLarge(payload.len() as u64));
        }
        let hash = hex16(&Sha256::digest(payload));
        let path = self.blob_path(&hash);
        let encoded = encode_blob(payload);
        let tmp = self.inner.blobs_dir.join(format!("{hash}.{}.{}.part", std::process::id(), now_secs()));
        let write_res = (|| -> io::Result<()> {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(&encoded)?;
            f.flush()?;
            f.sync_all()?;
            Ok(())
        })();
        if let Err(e) = write_res {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        if path.exists() {
            let _ = fs::remove_file(&tmp);
        } else if let Err(e) = fs::rename(&tmp, &path) {
            let _ = fs::remove_file(&tmp);
            return Err(e.into());
        }
        // DB commit after the file is durable. If the row existed for this key with different
        // content, remove the old file once no other key references it.
        {
            let db = self.inner.db.lock();
            let old: Option<String> = db
                .query_row(
                    "SELECT hash FROM blobs WHERE kind = ?1 AND cache_key = ?2",
                    params![kind, key],
                    |r| r.get(0),
                )
                .optional()?;
            db.execute(
                "INSERT INTO blobs(hash, kind, cache_key, size, last_used) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(kind, cache_key) DO UPDATE SET hash = excluded.hash, size = excluded.size, last_used = excluded.last_used",
                params![hash, kind, key, payload.len() as i64, now_secs() as i64],
            )?;
            if let Some(old_hash) = old {
                if old_hash != hash {
                    let still_used: i64 =
                        db.query_row("SELECT COUNT(*) FROM blobs WHERE hash = ?1", params![old_hash], |r| r.get(0))?;
                    if still_used == 0 {
                        let _ = fs::remove_file(self.blob_path(&old_hash));
                    }
                }
            }
        }
        let _ = self.evict_to_budget();
        Ok(hash)
    }

    /// Fetch a blob, verifying length and CRC. Corrupt entries are removed and treated as a miss.
    pub fn get_blob(&self, kind: &str, key: &str) -> Option<Vec<u8>> {
        let _gate = self.inner.admin_gate.read();
        let hash: String = {
            let db = self.inner.db.lock();
            db.query_row(
                "SELECT hash FROM blobs WHERE kind = ?1 AND cache_key = ?2",
                params![kind, key],
                |r| r.get::<_, String>(0),
            )
            .optional()
            .ok()
            .flatten()
        }?;
        let path = self.blob_path(&hash);
        match fs::read(&path).map_err(CacheError::from).and_then(|raw| decode_blob(&raw)) {
            Ok(payload) => {
                let db = self.inner.db.lock();
                let _ = db.execute("UPDATE blobs SET last_used = ?1 WHERE hash = ?2", params![now_secs() as i64, hash]);
                Some(payload)
            }
            Err(_) => {
                let _ = fs::remove_file(&path);
                let db = self.inner.db.lock();
                let _ = db.execute("DELETE FROM blobs WHERE hash = ?1", params![hash]);
                None
            }
        }
    }

    pub fn has_blob(&self, kind: &str, key: &str) -> bool {
        let db = self.inner.db.lock();
        db.query_row(
            "SELECT 1 FROM blobs WHERE kind = ?1 AND cache_key = ?2",
            params![kind, key],
            |_| Ok(()),
        )
        .optional()
        .ok()
        .flatten()
        .is_some()
    }

    pub fn remove_blob(&self, kind: &str, key: &str) -> Result<(), CacheError> {
        let hash: Option<String> = {
            let db = self.inner.db.lock();
            let h = db
                .query_row(
                    "SELECT hash FROM blobs WHERE kind = ?1 AND cache_key = ?2",
                    params![kind, key],
                    |r| r.get(0),
                )
                .optional()?;
            db.execute("DELETE FROM blobs WHERE kind = ?1 AND cache_key = ?2", params![kind, key])?;
            h
        };
        if let Some(hash) = hash {
            let db = self.inner.db.lock();
            let used: i64 = db.query_row("SELECT COUNT(*) FROM blobs WHERE hash = ?1", params![hash], |r| r.get(0))?;
            drop(db);
            if used == 0 {
                let _ = fs::remove_file(self.blob_path(&hash));
            }
        }
        Ok(())
    }

    /// Evict least-recently-used blobs until the total size fits the budget.
    pub fn evict_to_budget(&self) -> Result<u64, CacheError> {
        let budget = self.inner.budget.load(Ordering::Relaxed);
        if budget == 0 {
            return Ok(0);
        }
        let mut freed = 0u64;
        let db = self.inner.db.lock();
        loop {
            let total: i64 = db.query_row("SELECT COALESCE(SUM(size), 0) FROM blobs", [], |r| r.get(0))?;
            if total as u64 <= budget {
                break;
            }
            // Keep the most recent entry even if it alone exceeds the budget? put_blob already
            // rejects payloads larger than the budget, so eviction always terminates.
            let victim: Option<(String, String)> = db
                .query_row(
                    "SELECT hash, cache_key FROM blobs ORDER BY last_used ASC, rowid ASC LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((hash, _key)) = victim else { break };
            let size: i64 = db.query_row("SELECT COALESCE(SUM(size), 0) FROM blobs WHERE hash = ?1", params![hash], |r| r.get(0))?;
            db.execute("DELETE FROM blobs WHERE hash = ?1", params![hash])?;
            let _ = fs::remove_file(self.blob_path(&hash));
            freed += size as u64;
        }
        Ok(freed)
    }

    pub fn stats(&self) -> Result<CacheStats, CacheError> {
        let db = self.inner.db.lock();
        let (blobs, bytes): (i64, i64) = db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(size), 0) FROM blobs",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let keys: i64 = db.query_row("SELECT COUNT(*) FROM kv", [], |r| r.get(0))?;
        Ok(CacheStats {
            blobs: blobs as u64,
            bytes: bytes as u64,
            budget_bytes: self.inner.budget.load(Ordering::Relaxed),
            keys: keys as u64,
        })
    }

    /// Remove every blob and metadata key. Files are deleted before rows.
    pub fn clear(&self) -> Result<(), CacheError> {
        {
            let db = self.inner.db.lock();
            db.execute("DELETE FROM blobs", [])?;
            db.execute("DELETE FROM kv", [])?;
        }
        if let Ok(entries) = fs::read_dir(&self.inner.blobs_dir) {
            for entry in entries.flatten() {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    }

    pub fn kv_put_raw(&self, key: &str, value: &str) -> Result<(), CacheError> {
        let db = self.inner.db.lock();
        db.execute(
            "INSERT INTO kv(key, value, updated_at) VALUES(?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            params![key, value, now_secs() as i64],
        )?;
        Ok(())
    }

    pub fn kv_get_raw(&self, key: &str) -> Result<Option<(String, u64)>, CacheError> {
        let db = self.inner.db.lock();
        let row = db
            .query_row("SELECT value, updated_at FROM kv WHERE key = ?1", params![key], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?))
            })
            .optional()?;
        Ok(row.map(|(v, t)| (v, t.max(0) as u64)))
    }

    pub fn kv_put_json<T: Serialize>(&self, key: &str, value: &T) -> Result<(), CacheError> {
        let text = serde_json::to_string(value)?;
        self.kv_put_raw(key, &text)
    }

    /// Read a JSON value if present and not older than `max_age_secs` (0 = no expiry).
    pub fn kv_get_json<T: DeserializeOwned>(&self, key: &str, max_age_secs: u64) -> Result<Option<T>, CacheError> {
        let Some((value, updated_at)) = self.kv_get_raw(key)? else {
            return Ok(None);
        };
        if max_age_secs > 0 && now_secs().saturating_sub(updated_at) > max_age_secs {
            return Ok(None);
        }
        match serde_json::from_str::<T>(&value) {
            Ok(v) => Ok(Some(v)),
            Err(_) => {
                let db = self.inner.db.lock();
                let _ = db.execute("DELETE FROM kv WHERE key = ?1", params![key]);
                Ok(None)
            }
        }
    }

    pub fn kv_delete(&self, key: &str) -> Result<(), CacheError> {
        let db = self.inner.db.lock();
        db.execute("DELETE FROM kv WHERE key = ?1", params![key])?;
        Ok(())
    }

    /// Length of encoded files (headers included). SQLite is shared: report its physical
    /// size separately rather than attributing free pages, WAL or indexes to the library.
    pub fn category_bytes(&self) -> Result<(u64, u64, u64), CacheError> {
        let db = self.inner.db.lock();
        let mut stmt = db.prepare("SELECT hash, MAX(kind='audio') FROM blobs
                                   WHERE kind IN ('audio','cover','waveform') GROUP BY hash")?;
        let mut audio = 0;
        let mut library = 0;
        for row in stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, bool>(1)?)))? {
            let (hash, is_audio) = row?;
            if !is_content_hash(&hash) { continue; }
            let size = match fs::symlink_metadata(self.blob_path(&hash)) {
                Ok(m) if m.is_file() => m.len(),
                Ok(_) => continue,
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.into()),
            };
            if is_audio { audio += size; } else { library += size; }
        }
        let plans: i64 = db.query_row("SELECT COALESCE(SUM(length(CAST(value AS BLOB))),0) FROM kv WHERE key GLOB 'sc:plan:*'", [], |r| r.get(0))?;
        let kv: i64 = db.query_row("SELECT COALESCE(SUM(length(CAST(value AS BLOB))),0) FROM kv
                                     WHERE key GLOB 'library:*' OR key GLOB 'playlist:*'", [], |r| r.get(0))?;
        let mut database = 0;
        for name in ["metadata.sqlite", "metadata.sqlite-wal", "metadata.sqlite-shm"] {
            match fs::symlink_metadata(self.inner.root.join(name)) {
                Ok(m) if m.is_file() => database += m.len(),
                Ok(_) => {},
                Err(e) if e.kind() == io::ErrorKind::NotFound => {},
                Err(e) => return Err(e.into()),
            }
        }
        Ok((audio + plans as u64, library + kv as u64, database))
    }

    /// Clear only the requested cache class. The DB, settings, client ID, and any blob
    /// still referenced by a different class are retained. Readers hold owned byte buffers.
    pub fn clear_category(&self, audio: bool) -> Result<(), CacheError> {
        let _gate = self.inner.admin_gate.write();
        let mut db = self.inner.db.lock();
        let tx = db.transaction()?;
        let predicate = if audio { "kind='audio'" } else { "kind IN ('cover','waveform')" };
        let hashes: Vec<String> = {
            let mut stmt = tx.prepare(&format!("SELECT DISTINCT hash FROM blobs WHERE {predicate}"))?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        };
        tx.execute(&format!("DELETE FROM blobs WHERE {predicate}"), [])?;
        if audio {
            tx.execute("DELETE FROM kv WHERE key GLOB 'sc:plan:*'", [])?;
        } else {
            tx.execute("DELETE FROM kv WHERE key GLOB 'library:*' OR key GLOB 'playlist:*'", [])?;
        }
        let mut unused = Vec::new();
        for h in hashes {
            if is_content_hash(&h) && !tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM blobs WHERE hash=?1)", [&h], |r| r.get::<_, bool>(0)
            )? { unused.push(h); }
        }
        tx.commit()?;
        for h in unused {
            match fs::remove_file(self.blob_path(&h)) {
                Ok(()) => {},
                Err(e) if e.kind() == io::ErrorKind::NotFound => {},
                Err(e) => return Err(e.into()),
            }
        }
        Ok(())
    }

    // ---- typed helpers for covers and audio chunks ----

    pub fn get_cover(&self, url: &str) -> Option<Vec<u8>> {
        self.get_blob("cover", url)
    }

    pub fn put_cover(&self, url: &str, bytes: &[u8]) -> Result<(), CacheError> {
        self.put_blob("cover", url, bytes).map(|_| ())
    }

    pub fn get_audio_chunk(&self, url: &str) -> Option<Vec<u8>> {
        self.get_blob("audio", url)
    }

    pub fn put_audio_chunk(&self, url: &str, bytes: &[u8]) -> Result<(), CacheError> {
        self.put_blob("audio", url, bytes).map(|_| ())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cache_with_budget(dir: &Path, bytes: u64) -> Cache {
        Cache::open(dir, bytes).unwrap()
    }

    #[test]
    fn blob_roundtrip_and_integrity() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024 * 1024);
        cache.put_blob("cover", "https://example/a.jpg", b"hello-cover").unwrap();
        assert_eq!(cache.get_blob("cover", "https://example/a.jpg").as_deref(), Some(&b"hello-cover"[..]));
        assert!(cache.get_blob("cover", "https://example/missing.jpg").is_none());
        // Same key, new content replaces the old blob.
        cache.put_blob("cover", "https://example/a.jpg", b"second-cover").unwrap();
        assert_eq!(cache.get_blob("cover", "https://example/a.jpg").as_deref(), Some(&b"second-cover"[..]));
        assert_eq!(cache.stats().unwrap().blobs, 1);
        assert_eq!(cache.stats().unwrap().bytes, 12);
    }

    #[test]
    fn corrupt_blob_is_removed_on_read() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024 * 1024);
        cache.put_blob("cover", "k", b"payload-bytes").unwrap();
        let stats = cache.stats().unwrap();
        assert_eq!(stats.blobs, 1);
        // Flip one payload byte on disk.
        let file = fs::read_dir(dir.path().join("blobs")).unwrap().next().unwrap().unwrap().path();
        let mut raw = fs::read(&file).unwrap();
        let last = raw.len() - 1;
        raw[last] ^= 0xFF;
        fs::write(&file, raw).unwrap();
        assert!(cache.get_blob("cover", "k").is_none());
        assert_eq!(cache.stats().unwrap().blobs, 0);
        assert!(!file.exists());
    }

    #[test]
    fn header_validation() {
        assert!(matches!(decode_blob(b"short"), Err(CacheError::Corrupt(_))));
        let mut raw = encode_blob(b"abc");
        raw[0] = b'X';
        assert!(matches!(decode_blob(&raw), Err(CacheError::Corrupt(_))));
        let mut raw = encode_blob(b"abc");
        raw.push(0);
        assert!(matches!(decode_blob(&raw), Err(CacheError::Corrupt(_))));
        assert_eq!(decode_blob(&encode_blob(b"abc")).unwrap(), b"abc");
        assert_eq!(decode_blob(&encode_blob(b"")).unwrap(), b"");
    }

    #[test]
    fn crash_artifacts_are_recovered_on_startup() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024 * 1024);
        cache.put_blob("cover", "a", b"good-a").unwrap();
        cache.put_blob("cover", "b", b"bad-b").unwrap();
        cache.put_blob("cover", "c", b"good-c").unwrap();
        let blobs = dir.path().join("blobs");
        // Simulate a killed process mid-write.
        fs::write(blobs.join("deadbeef.123.456.part"), b"half written data").unwrap();
        fs::write(blobs.join("another.tmp"), b"tmp").unwrap();
        // Corrupt blob b's file.
        let b_hash = {
            let raw = fs::read_dir(&blobs).unwrap().filter_map(|e| e.ok()).map(|e| e.path()).find(|p| {
                p.extension().and_then(|x| x.to_str()) == Some("bin")
                    && decode_blob(&fs::read(p).unwrap()).map(|x| x == b"bad-b").unwrap_or(false)
            });
            raw.unwrap()
        };
        let mut bytes = fs::read(&b_hash).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(&b_hash, bytes).unwrap();
        // Orphan .bin with no DB row.
        let orphan = blobs.join("00000000000000000000000000000000.bin");
        fs::write(&orphan, encode_blob(b"orphan")).unwrap();

        let cache2 = cache_with_budget(dir.path(), 1024 * 1024);
        let report = cache2.recover().unwrap();
        assert_eq!(report.removed_temp, 2);
        assert_eq!(report.removed_corrupt, 1);
        assert_eq!(report.removed_orphans, 1);
        assert_eq!(report.blobs_kept, 2);
        assert!(!orphan.exists());
        assert!(!b_hash.exists());
        assert_eq!(cache2.get_blob("cover", "a").as_deref(), Some(&b"good-a"[..]));
        assert_eq!(cache2.get_blob("cover", "c").as_deref(), Some(&b"good-c"[..]));
        assert!(cache2.get_blob("cover", "b").is_none());
        // A second recovery is a no-op.
        let report2 = cache2.recover().unwrap();
        assert_eq!(report2, RecoveryReport { blobs_kept: 2, ..Default::default() });
    }

    #[test]
    fn lru_eviction_respects_budget() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 25);
        cache.put_blob("cover", "a", b"aaaaaaaaaa").unwrap(); // 10
        std::thread::sleep(std::time::Duration::from_millis(1100));
        cache.put_blob("cover", "b", b"bbbbbbbbbb").unwrap(); // 10 => 20
        std::thread::sleep(std::time::Duration::from_millis(1100));
        // Touch "a" so "b" becomes the least recently used.
        assert!(cache.get_blob("cover", "a").is_some());
        std::thread::sleep(std::time::Duration::from_millis(1100));
        cache.set_budget(15);
        let freed = cache.evict_to_budget().unwrap();
        assert_eq!(freed, 10);
        assert!(cache.get_blob("cover", "a").is_some());
        assert!(cache.get_blob("cover", "b").is_none());
        let stats = cache.stats().unwrap();
        assert!(stats.bytes <= 15);
        assert_eq!(stats.blobs, 1);
        // Oversized payload is rejected, existing cache untouched.
        assert!(matches!(cache.put_blob("cover", "huge", &[0u8; 100]), Err(CacheError::TooLarge(_))));
        assert!(cache.get_blob("cover", "a").is_some());
    }

    #[test]
    fn putting_new_content_triggers_eviction() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 20);
        cache.put_blob("cover", "a", b"0123456789").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(1100));
        cache.put_blob("cover", "b", b"abcdefghij").unwrap();
        let stats = cache.stats().unwrap();
        assert!(stats.bytes <= 20);
        assert_eq!(stats.blobs, 2);
        std::thread::sleep(std::time::Duration::from_millis(1100));
        cache.put_blob("cover", "c", b"ABCDEFGHIJ").unwrap();
        let stats = cache.stats().unwrap();
        assert!(stats.bytes <= 20);
        assert!(!cache.has_blob("cover", "a"));
        assert!(cache.has_blob("cover", "c"));
    }

    #[test]
    fn kv_json_with_ttl_and_corruption() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024);
        #[derive(serde::Serialize, serde::Deserialize, PartialEq, Debug)]
        struct V {
            x: u32,
        }
        cache.kv_put_json("k", &V { x: 7 }).unwrap();
        assert_eq!(cache.kv_get_json::<V>("k", 0).unwrap(), Some(V { x: 7 }));
        assert_eq!(cache.kv_get_json::<V>("missing", 0).unwrap(), None);
        cache.kv_put_raw("bad", "{not json").unwrap();
        assert_eq!(cache.kv_get_json::<V>("bad", 0).unwrap(), None);
        assert!(cache.kv_get_raw("bad").unwrap().is_none());
        // Age the row artificially and check TTL.
        {
            let db = cache.inner.db.lock();
            db.execute("UPDATE kv SET updated_at = updated_at - 100 WHERE key = 'k'", []).unwrap();
        }
        assert_eq!(cache.kv_get_json::<V>("k", 10).unwrap(), None);
        assert_eq!(cache.kv_get_json::<V>("k", 1000).unwrap(), Some(V { x: 7 }));
        cache.clear().unwrap();
        assert_eq!(cache.stats().unwrap().keys, 0);
    }

    #[test]
    fn scoped_clears_preserve_accounts_other_classes_and_shared_content() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024);
        cache.put_audio_chunk("a", b"same").unwrap();
        cache.put_cover("c", b"same").unwrap();
        cache.put_blob("waveform", "w", b"wave").unwrap();
        cache.kv_put_raw("library:1", "hello").unwrap();
        cache.kv_put_raw("playlist:2", "world").unwrap();
        cache.kv_put_raw("other", "keep").unwrap();
        cache.kv_put_raw("sc:plan:1", "plan").unwrap();
        let (a, l, db) = cache.category_bytes().unwrap();
        assert_eq!((a,l), (24, 30));
        assert!(db > 0);
        cache.clear_category(true).unwrap();
        assert_eq!(cache.get_cover("c").unwrap(), b"same");
        assert!(cache.get_audio_chunk("a").is_none());
        assert!(cache.kv_get_raw("sc:plan:1").unwrap().is_none());
        assert_eq!(cache.category_bytes().unwrap().1, 50);
        cache.put_audio_chunk("a", b"same").unwrap();
        cache.clear_category(false).unwrap();
        assert_eq!(cache.get_audio_chunk("a").unwrap(), b"same");
        assert_eq!(cache.category_bytes().unwrap().1, 0);
        assert!(cache.kv_get_raw("library:1").unwrap().is_none());
        assert!(cache.kv_get_raw("playlist:2").unwrap().is_none());
        assert!(cache.kv_get_raw("other").unwrap().is_some());
    }

    #[test]
    fn shared_hash_survives_removing_one_key() {
        let dir = tempfile::tempdir().unwrap();
        let cache = cache_with_budget(dir.path(), 1024);
        let h1 = cache.put_blob("cover", "a", b"same").unwrap();
        let h2 = cache.put_blob("cover", "b", b"same").unwrap();
        assert_eq!(h1, h2);
        cache.remove_blob("cover", "a").unwrap();
        assert_eq!(cache.get_blob("cover", "b").as_deref(), Some(&b"same"[..]));
    }
}
