//! Local backend state. Stage beside the destination before the atomic replacement.
use serde_json::Value;
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn read(path: &Path) -> Value {
    let Ok(bytes) = fs::read(path) else {
        return Value::Null;
    };
    serde_json::from_slice(&bytes).unwrap_or_default()
}

pub fn write(path: &Path, data: &Value) -> Result<(), String> {
    let dir = path.parent().ok_or("缺少数据目录")?;
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
    {
        // A direct serializer writes many tiny fragments to the filesystem.
        let mut writer = std::io::BufWriter::new(&mut tmp);
        serde_json::to_writer_pretty(&mut writer, data).map_err(|e| e.to_string())?;
        writer
            .write_all(b"\n")
            .and_then(|_| writer.flush())
            .map_err(|e| e.to_string())?;
    }
    tmp.as_file().sync_all().map_err(|e| e.to_string())?;
    tmp.persist(path).map_err(|e| e.error.to_string())?;
    Ok(())
}

fn optional_bytes(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn preference_error(action: &str, path: &Path, error: io::Error) -> String {
    format!(
        "无法{action}个人设置（{}）。未重置设置。请检查文件占用、目录权限和磁盘空间后重试。{error}",
        path.display()
    )
}

// The desktop lock serializes starts. Publish a whole version at once so a
// failed or interrupted backup never looks like a finished snapshot.
pub fn snapshot_preferences(base: &Path) -> Result<(), String> {
    snapshot_before(base, env!("CARGO_PKG_VERSION")).map_err(|e| preference_error("备份", base, e))
}

fn snapshot_before(base: &Path, version: &str) -> io::Result<()> {
    let backups = base.join("backups");
    let target = backups.join(format!("before-v{version}"));
    if target.try_exists()? {
        return if target.is_dir() {
            Ok(())
        } else {
            Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                target.display().to_string(),
            ))
        };
    }
    let marker = base.join("initial-version.txt");
    let initial = optional_bytes(&marker)?;
    if initial.as_deref() == Some(version.as_bytes()) {
        return Ok(());
    }

    let mut files = Vec::new();
    for name in [
        "backend/settings.json",
        "backend/preferences.json",
        "prototype.json",
    ] {
        if let Some(bytes) = optional_bytes(&base.join(name))? {
            files.push((name, bytes));
        }
    }
    if files.is_empty() {
        // A new install's second launch is still not an upgrade.
        if initial.is_none() {
            let mut tmp = tempfile::NamedTempFile::new_in(base)?;
            tmp.write_all(version.as_bytes())?;
            tmp.as_file().sync_all()?;
            tmp.persist_noclobber(marker).map_err(|e| e.error)?;
        }
        return Ok(());
    }

    fs::create_dir_all(&backups)?;
    let stage = tempfile::tempdir_in(&backups)?;
    fs::create_dir(stage.path().join("backend"))?;
    for (name, bytes) in files {
        let mut file = fs::File::create_new(stage.path().join(name))?;
        file.write_all(&bytes)?;
        file.sync_all()?;
    }
    fs::rename(stage.path(), target)
}

pub fn load_preferences<T: Default>(
    path: &Path,
    decode: impl FnOnce(&[u8]) -> Option<T>,
) -> Result<T, String> {
    let Some(bytes) = optional_bytes(path).map_err(|e| preference_error("读取", path, e))? else {
        return Ok(T::default());
    };
    if let Some(data) = decode(&bytes) {
        return Ok(data);
    }
    // Preserve the exact bytes we decoded, even when two recoveries fall
    // in the same millisecond. Only then may a later save replace the file.
    let recover = || -> io::Result<()> {
        let prefix = format!(
            "{}.recovered-{}-",
            path.file_name().unwrap_or_default().to_string_lossy(),
            chrono::Utc::now().timestamp_millis()
        );
        let mut tmp = tempfile::Builder::new()
            .prefix(&prefix)
            .tempfile_in(path.parent().unwrap_or(Path::new(".")))?;
        tmp.write_all(&bytes)?;
        tmp.as_file().sync_all()?;
        tmp.keep().map_err(|e| e.error)?;
        Ok(())
    };
    recover().map_err(|e| preference_error("保存损坏的", path, e))?;
    Ok(T::default())
}

pub fn preferences(path: &Path) -> Result<Value, String> {
    load_preferences(path, |bytes| {
        serde_json::from_slice::<Value>(bytes)
            .ok()
            .filter(Value::is_object)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrades_snapshot_only_the_original_three_files_once_per_version() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("backend")).unwrap();
        fs::write(root.join("backend/another.json"), "{}").unwrap();
        let files = [
            ("backend/settings.json", " { \"volume\": 0.27 }\r\n"),
            ("backend/preferences.json", "{\"version\":1,\"scale\":1.25}"),
            ("prototype.json", "broken{"),
        ];
        for (name, data) in files {
            fs::write(root.join(name), data).unwrap();
        }
        snapshot_before(root, "1.0.4").unwrap();
        for (name, data) in files {
            assert_eq!(fs::read(root.join(name)).unwrap(), data.as_bytes());
            fs::write(root.join(name), "{}").unwrap();
        }
        snapshot_before(root, "1.0.4").unwrap();
        snapshot_before(root, "1.0.5").unwrap();
        let first = root.join("backups/before-v1.0.4");
        assert!(!first.join("backend/another.json").exists());
        for (name, data) in files {
            assert_eq!(fs::read(first.join(name)).unwrap(), data.as_bytes());
            assert_eq!(
                fs::read(root.join("backups/before-v1.0.5").join(name)).unwrap(),
                b"{}"
            );
        }
    }

    #[test]
    fn empty_install_skips_its_own_version_but_backs_up_on_upgrade() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        snapshot_before(root, "1.0.4").unwrap();
        fs::write(root.join("prototype.json"), "{}").unwrap();
        snapshot_before(root, "1.0.4").unwrap();
        assert!(!root.join("backups").exists());
        snapshot_before(root, "1.0.5").unwrap();
        let next = root.join("backups/before-v1.0.5");
        assert_eq!(fs::read(next.join("prototype.json")).unwrap(), b"{}");
        assert!(!next.join("backend/settings.json").exists());
    }

    #[test]
    fn unreadable_preferences_stop_startup_without_publishing_a_partial_backup() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = root.join("backend/preferences.json");
        assert!(preferences(&path).unwrap().is_null());
        fs::create_dir_all(&path).unwrap();
        fs::write(root.join("backend/settings.json"), "original").unwrap();
        assert!(preferences(&path).is_err());
        assert!(snapshot_before(root, "1.0.4").is_err());
        let target = root.join("backups/before-v1.0.4");
        assert!(!target.exists());
        fs::remove_dir(&path).unwrap();
        snapshot_before(root, "1.0.4").unwrap();
        assert_eq!(
            fs::read(target.join("backend/settings.json")).unwrap(),
            b"original"
        );
    }

    #[test]
    fn durable_replacement_and_bad_config_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        for i in 0..2 {
            let data = serde_json::json!({"value":i});
            write(&path, &data).unwrap();
            assert_eq!(read(&path), data);
        }
        fs::write(&path, "{").unwrap();
        assert!(preferences(&path).unwrap().is_null());
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}
