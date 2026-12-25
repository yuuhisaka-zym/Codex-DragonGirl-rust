//! Exercise the packaged backend's native components in a temporary profile.
//! Default mode is synthetic. --copy reads only a specified ledger, and
//! --verify-scan additionally checks the logs indexed in that ledger.
use dragon_girl_rust::{
    accounts::{home_id, Accounts},
    ledger::Ledger,
    settings::Preferences,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs, io,
    path::Path,
    process::ExitCode,
    time::{Instant, SystemTime},
};

fn run() -> Result<Value, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let base = dir.path();
    let prefs = Preferences::load(base)?;
    let mut ledger = Ledger::open(base, true)?;
    ledger.configure(&prefs.settings);
    let mut accounts = Accounts::new(base, true);
    let host = Value::Null;
    let homes = accounts.discover(&prefs.settings, &host);
    if homes.len() != 1 || accounts.refresh(&homes, &host, false)["success"] != 1 {
        return Err("离线账号探针失败".into());
    }
    let homes = accounts.discover(&prefs.settings, &host);
    let remaining = &homes[0]["quota"]["buckets"][0]["windows"][0]["remaining"];
    let snapshot = ledger.scan(&homes, "UTC")?;
    let rows = ledger.rows(&Value::Null)?;
    let total = &snapshot["summary"]["total"];
    if remaining.as_f64() != Some(73.)
        || total != 150
        || rows.as_array().map(Vec::len) != Some(1)
        || !snapshot["progress"]["errors"]
            .as_array()
            .is_some_and(Vec::is_empty)
    {
        return Err("离线额度或账本统计与样本不符".into());
    }
    // Persist the synthetic log and open a verified snapshot in a new directory.
    let backup = dir.path().join("restore");
    std::fs::create_dir(&backup).map_err(|e| e.to_string())?;
    let mut db = Ledger::open(base, false)?;
    db.scan(&homes, "UTC")?;
    db.backup(&backup.join("usage.sqlite"))?;
    let restored = Ledger::open(&backup, false)?;
    if restored.report(&Value::Null, "UTC")?["total"] != *total
        || restored.rows(&Value::Null)? != rows
    {
        return Err("账本备份校验失败".into());
    }
    Ok(json!({"ok":true,"nativeBackend":true,"offline":true,
        "remaining":remaining,"tokens":total,"backupVerified":true}))
}

type ResultCheck<T> = Result<T, Box<dyn std::error::Error>>;
const DB: &str = "usage.sqlite";
const WAL: &str = "usage.sqlite-wal";
type Stamp = Option<(SystemTime, u64)>;

fn stamp(path: &Path) -> io::Result<Stamp> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Ok(meta) if meta.is_file() => Ok(Some((meta.modified()?, meta.len()))),
        Ok(_) => Err(io::Error::other("不支持链接或特殊文件")),
        Err(e) => Err(e),
    }
}

fn indexed_homes(db: &Connection) -> ResultCheck<Vec<Value>> {
    let mut homes = BTreeMap::new();
    let mut stmt = db.prepare("SELECT home,path FROM files")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let id = row.get::<_, String>(0)?;
        if homes.contains_key(&id) {
            continue;
        }
        let path = row.get::<_, String>(1)?;
        for folder in Path::new(&path).ancestors() {
            let Some(name) = folder.file_name().and_then(|s| s.to_str()) else {
                continue;
            };
            if name != "sessions" && name != "archived_sessions" {
                continue;
            }
            let Some(parent) = folder.parent().filter(|p| p.is_absolute()) else {
                continue;
            };
            let home = parent.to_string_lossy();
            if home_id(&home) == id && parent.is_dir() {
                homes.insert(id.clone(), json!({"id":id,"home":home}));
                break;
            }
        }
    }
    if homes.is_empty() {
        return Err("找不到与检查点匹配的日志目录".into());
    }
    Ok(homes.into_values().collect())
}

fn counts(summary: &Value) -> Value {
    json!({"tokens":summary["total"],"requests":summary["requests"],"pricedTokens":summary["pricedTokens"]})
}

fn check_copy(source: &Path, scan: bool) -> ResultCheck<Value> {
    let dir = tempfile::tempdir()?;
    // Never attach SQLite directly to an active profile, even read-only.
    let state = || -> io::Result<_> { Ok((stamp(&source.join(DB))?, stamp(&source.join(WAL))?)) };
    let before = state()?;
    if before.0.is_none()
        || stamp(&source.join("usage.sqlite-journal"))?.is_some_and(|(_, n)| n > 0)
    {
        return Err("缺少账本或存在未完成事务".into());
    }
    fs::copy(source.join(DB), dir.path().join(DB))?;
    if before.1.is_some() {
        fs::copy(source.join(WAL), dir.path().join(WAL))?;
    }
    if before != state()? {
        return Err("源账本正在更新，请稍后重试".into());
    }
    let tmp = dir.path().join("snapshot");
    fs::create_dir(&tmp)?;
    let db = Connection::open_with_flags(dir.path().join(DB), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; BEGIN")?;
    if db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok" {
        return Err("副本完整性校验失败".into());
    }
    db.backup(rusqlite::MAIN_DB, tmp.join(DB), None)?;
    let mut copy = Ledger::open(&tmp, false)?;
    let start = Instant::now();
    let report = counts(&copy.report(&Value::Null, "UTC")?);
    let mut result = json!({"ok":true,"nativeBackend":true,"snapshot":report,"reportMs":start.elapsed().as_millis()});
    if scan {
        let homes = indexed_homes(&db)?;
        let mut passes = Vec::new();
        for _ in 0..2 {
            let start = Instant::now();
            let reading = copy.scan(&homes, "UTC")?;
            let mut summary = counts(&reading["summary"]);
            let errors = reading["progress"]["errors"].as_array().map_or(0, Vec::len);
            if errors > 0 {
                result["ok"] = Value::Bool(false);
            }
            summary["scanMs"] = json!(start.elapsed().as_millis());
            summary["files"] = reading["progress"]["done"].clone();
            summary["errors"] = json!(errors);
            passes.push(summary);
        }
        result["unchangedOnRepeat"] = json!(
            passes[0]["tokens"] == passes[1]["tokens"]
                && passes[0]["requests"] == passes[1]["requests"]
        );
        result["scans"] = Value::Array(passes);
    }
    Ok(result)
}

fn dispatch() -> ResultCheck<Value> {
    let mut args = std::env::args_os().skip(1);
    let mut source = None;
    let mut scan = false;
    while let Some(arg) = args.next() {
        if arg == "--copy" && source.is_none() {
            source = Some(args.next().ok_or("缺少副本目录")?);
        } else if arg == "--verify-scan" && !scan {
            scan = true;
        } else {
            return Err("用法：check-backend [--copy <账本目录> [--verify-scan]]".into());
        }
    }
    match source {
        Some(folder) => check_copy(Path::new(&folder), scan),
        None if scan => Err("增量验证需指定 --copy <账本目录>".into()),
        None => Ok(run()?),
    }
}

fn main() -> ExitCode {
    match dispatch() {
        Ok(report) => {
            println!("{report}");
            if report["ok"] == true {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(error) => {
            eprintln!("离线探针失败，{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn synthetic_probe_is_self_contained() {
        assert_eq!(super::run().unwrap()["ok"], true);
    }

    #[test]
    fn copy_mode_leaves_original_checkpoint_and_logs_untouched() {
        use super::*;
        let tmp = tempfile::tempdir().unwrap();
        let base = tmp.path();
        drop(Ledger::open(base, true).unwrap());
        let mut accounts = Accounts::new(base, true);
        let homes = accounts.discover(&Value::Null, &Value::Null);
        let mut db = Ledger::open(base, false).unwrap();
        db.scan(&homes, "UTC").unwrap();
        let log = base.join("profile/.codex/sessions/demo.jsonl");
        let before = fs::read(&log).unwrap();
        let result = check_copy(base, true).unwrap();
        assert_eq!(result["snapshot"]["tokens"], 150);
        assert_eq!(result["scans"][0]["tokens"], 150);
        assert_eq!(result["unchangedOnRepeat"], true);
        assert_eq!(fs::read(log).unwrap(), before);
        assert_eq!(db.report(&Value::Null, "UTC").unwrap()["total"], 150);
    }
}
