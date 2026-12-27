use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::de::DeserializeOwned;
use serde::Serialize;

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolved application directories. Supports a portable layout next to the executable.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    pub root: PathBuf,
    pub config_dir: PathBuf,
    pub data_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub themes_dir: PathBuf,
    pub plugins_dir: PathBuf,
    pub lyrics_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub portable: bool,
}

impl AppPaths {
    /// Detect paths. Portable mode is used when `force_portable` is true or a `portable.txt`
    /// marker sits next to the executable.
    pub fn detect(force_portable: bool) -> Self {
        let exe_dir = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(Path::to_path_buf))
            .unwrap_or_else(|| PathBuf::from("."));
        let portable = force_portable || exe_dir.join("portable.txt").exists();
        if portable {
            let root = exe_dir.join("data");
            Self::from_root(root.clone(), root.join("cache"), true)
        } else {
            let roaming = std::env::var_os("APPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| exe_dir.clone());
            let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|| roaming.clone());
            let root = roaming.join("RustCloud");
            let cache = local.join("RustCloud").join("cache");
            Self::from_root(root, cache, false)
        }
    }

    fn from_root(root: PathBuf, cache_dir: PathBuf, portable: bool) -> Self {
        let config_dir = root.join("config");
        let data_dir = root.join("data");
        let themes_dir = data_dir.join("themes");
        let plugins_dir = data_dir.join("plugins");
        let lyrics_dir = data_dir.join("lyrics");
        let logs_dir = data_dir.join("logs");
        Self { root, config_dir, data_dir, cache_dir, themes_dir, plugins_dir, lyrics_dir, logs_dir, portable }
    }

    pub fn ensure(&self) -> io::Result<()> {
        for d in [
            &self.root,
            &self.config_dir,
            &self.data_dir,
            &self.cache_dir,
            &self.themes_dir,
            &self.plugins_dir,
            &self.lyrics_dir,
            &self.logs_dir,
        ] {
            fs::create_dir_all(d)?;
        }
        Ok(())
    }

    pub fn settings_file(&self) -> PathBuf {
        self.config_dir.join("settings.json")
    }

    pub fn state_file(&self) -> PathBuf {
        self.data_dir.join("state.json")
    }

    pub fn cache_root(&self) -> PathBuf {
        self.cache_dir.join("store")
    }
}

/// Write `bytes` to `path` atomically: temp file in the same directory, fsync, rename over target.
/// On Windows `fs::rename` uses `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING)`.
pub fn atomic_write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no parent"))?;
    fs::create_dir_all(parent)?;
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"))?;
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
    let write_result = (|| -> io::Result<()> {
        let mut f = fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.flush()?;
        f.sync_all()?;
        drop(f);
        Ok(())
    })();
    if let Err(e) = write_result {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    // Rename can transiently fail on Windows when AV/indexers hold the destination. Retry briefly.
    let mut last_err = None;
    for attempt in 0..5 {
        match fs::rename(&tmp, path) {
            Ok(()) => return Ok(()),
            Err(e) => {
                last_err = Some(e);
                std::thread::sleep(std::time::Duration::from_millis(10 * (attempt + 1)));
            }
        }
    }
    let _ = fs::remove_file(&tmp);
    Err(last_err.unwrap_or_else(|| io::Error::other("rename failed")))
}

pub fn save_json<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let bytes = serde_json::to_vec_pretty(value).map_err(io::Error::other)?;
    atomic_write(path, &bytes)
}

/// Load JSON; returns `None` when the file is missing or corrupt (corrupt files are kept as `.bad`
/// next to the original for post-mortem, never overwritten silently).
pub fn load_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let bytes = fs::read(path).ok()?;
    match serde_json::from_slice::<T>(&bytes) {
        Ok(v) => Some(v),
        Err(_) => {
            let bad = path.with_extension("json.bad");
            let _ = fs::rename(path, bad);
            None
        }
    }
}

pub fn load_or_default<T: DeserializeOwned + Default>(path: &Path) -> T {
    load_json(path).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Serialize, Deserialize, PartialEq, Default)]
    struct Probe {
        a: u32,
        b: String,
    }

    #[test]
    fn atomic_write_replaces_and_leaves_no_temp_files() {
        let dir = std::env::temp_dir().join(format!("rc-core-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("nested").join("file.json");
        atomic_write(&path, b"first").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"first");
        atomic_write(&path, b"second").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"second");
        let leftovers: Vec<_> = fs::read_dir(path.parent().unwrap())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        assert!(leftovers.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_is_quarantined() {
        let dir = std::env::temp_dir().join(format!("rc-core-test-corrupt-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        fs::write(&path, b"{not json").unwrap();
        let loaded: Option<Probe> = load_json(&path);
        assert!(loaded.is_none());
        assert!(!path.exists());
        assert!(path.with_extension("json.bad").exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
