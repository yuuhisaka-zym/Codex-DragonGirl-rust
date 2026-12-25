//! Local backend state. Stage beside the destination before the atomic replacement.
use serde_json::Value;
use std::{fs, io::Write, path::Path};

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

pub fn preferences(path: &Path) -> Result<Value, String> {
    if !path.exists() {
        return Ok(Value::Null);
    }
    let bytes = fs::read(path).map_err(|e| e.to_string())?;
    match serde_json::from_slice(&bytes) {
        Ok(data) if matches!(data, Value::Object(_)) => Ok(data),
        _ => {
            fs::copy(
                path,
                path.with_extension(format!(
                    "json.recovered-{}",
                    chrono::Utc::now().timestamp_millis()
                )),
            )
            .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
