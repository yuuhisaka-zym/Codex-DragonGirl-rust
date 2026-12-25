//! Explicit offline import into a new directory. Only private copies of the
//! SQLite database and WAL are opened, so the source never gets a new -shm.
use dragon_girl_rust::{settings, storage};
use regex::Regex;
use rusqlite::{Connection, OpenFlags};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    process::ExitCode,
    time::SystemTime,
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const DB: &str = "usage.sqlite";
const WAL: &str = "usage.sqlite-wal";
const JOURNAL: &str = "usage.sqlite-journal";
const PREFS: [&str; 4] = [
    "settings.json",
    "preferences.json",
    "reset-tracker.json",
    "meal-reminders.json",
];
const LIMIT: u64 = 4 * 1024 * 1024;
const HELP:&str="请退出两个版本，再运行 import-legacy.exe --from <旧版数据绝对路径> --to <全新数据绝对路径>。目标父目录必须存在。只导入设置、外观、提醒状态和账本，API 凭据需要重新配置。";

#[derive(PartialEq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    created: Option<SystemTime>,
    id: u64,
}
type Manifest = BTreeMap<&'static str, Stamp>;

#[cfg(windows)]
fn identity(file: &File) -> io::Result<u64> {
    use std::os::windows::io::AsRawHandle;
    use windows::Win32::{
        Foundation::HANDLE,
        Storage::FileSystem::{GetFileInformationByHandle, BY_HANDLE_FILE_INFORMATION},
    };
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: file owns this live handle. The output buffer lives through the call.
    unsafe { GetFileInformationByHandle(HANDLE(file.as_raw_handle()), &mut info) }
        .map_err(io::Error::other)?;
    Ok((info.nFileIndexHigh as u64) << 32 | info.nFileIndexLow as u64)
}
#[cfg(unix)]
fn identity(file: &File) -> io::Result<u64> {
    use std::os::unix::fs::MetadataExt;
    Ok(file.metadata()?.ino())
}

fn open_source(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT.0);
    }
    if !fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("源文件类型异常，不能导入链接或设备"));
    }
    let file = opts.open(path)?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if file.metadata()?.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other("不能导入重解析点"));
        }
    }
    Ok(file)
}

fn inspect(dir: &Path) -> Result<Manifest> {
    let mut result = Manifest::new();
    for name in PREFS.into_iter().chain([DB, WAL, JOURNAL]) {
        let file = match open_source(&dir.join(name)) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
            f => f?,
        };
        let meta = file.metadata()?;
        if name.ends_with(".json") && meta.len() > LIMIT {
            return Err("偏好文件过大".into());
        }
        if name == JOURNAL && meta.len() > 0 {
            return Err("发现未完成的账本事务，请关闭原版后重试".into());
        }
        result.insert(
            name,
            Stamp {
                size: meta.len(),
                modified: meta.modified()?,
                created: meta.created().ok(),
                id: identity(&file)?,
            },
        );
    }
    Ok(result)
}

fn keep_last(v: &Value, filter: &str, limit: usize) -> Result<Value> {
    let re = Regex::new(filter)?;
    let mut items: Vec<_> = v
        .as_array()
        .into_iter()
        .flatten()
        .rev()
        .filter(|v| v.as_str().is_some_and(|s| re.is_match(s)))
        .take(limit)
        .cloned()
        .collect();
    items.reverse();
    Ok(Value::Array(items))
}

fn read_pref(from: &Path, name: &str) -> Result<Value> {
    let mut data = Vec::new();
    open_source(&from.join(name))?
        .take(LIMIT + 1)
        .read_to_end(&mut data)?;
    if data.len() as u64 > LIMIT {
        return Err("偏好文件过大".into());
    }
    let raw: Value = serde_json::from_slice(&data)?;
    match name {
        "meal-reminders.json" if raw.is_array() => {
            keep_last(&raw, r"^[0-9]{4}-[0-9]{1,2}-[0-9]{1,2}-(710|1110)$", 8)
        }
        "reset-tracker.json" if raw.is_object() => Ok(json!({
            "remindersSince":raw["remindersSince"].as_number(),
            "seen":keep_last(&raw["seen"],r"^[A-Za-z0-9_-]{1,64}$",1500)?,
        })),
        "settings.json" if raw.is_object() => Ok(settings::normalize_legacy(&raw)),
        "preferences.json" if raw.is_object() => Ok(settings::appearance(&raw, &Value::Null)),
        _ => Err("原版偏好文件格式不正确".into()),
    }
}

fn verify(db: &Connection) -> Result<i64> {
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON; BEGIN;")?;
    let mut expected = BTreeSet::from(["files", "events", "tasks", "origins", "meta"]);
    let mut stmt = db.prepare("SELECT type,name FROM sqlite_schema WHERE type<>'index'")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if row.get::<_, String>(0)? != "table"
            || !expected.remove(row.get::<_, String>(1)?.as_str())
        {
            return Err("此 SQLite 文件不符合大肥龙账本结构".into());
        }
    }
    if !expected.is_empty()
        || db.query_row("PRAGMA quick_check", [], |r| r.get::<_, String>(0))? != "ok"
    {
        return Err("备份账本校验失败".into());
    }
    if !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM meta WHERE key='parserRevision' AND value='2')",
        [],
        |r| r.get::<_, bool>(0),
    )? {
        return Err("仅支持解析版本 2 的账本，请先在旧版完成索引升级。".into());
    }
    Ok(db.query_row("SELECT count(*) FROM events", [], |r| r.get(0))?)
}

fn copy_ledger(from: &Path, scratch: &Path, output: &Path, manifest: &Manifest) -> Result<i64> {
    for name in [DB, WAL] {
        if manifest.contains_key(name) {
            let mut copy = File::create_new(scratch.join(name))?;
            let bytes = io::copy(&mut open_source(&from.join(name))?, &mut copy)?;
            if bytes != manifest[name].size {
                return Err("原版账本在复制时发生变化".into());
            }
        }
    }
    let db = Connection::open_with_flags(scratch.join(DB), OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let count = verify(&db)?;
    let copy = scratch.join("verified.sqlite");
    db.backup(rusqlite::MAIN_DB, &copy, None)?;
    let verified = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if verify(&verified)? != count {
        return Err("备份账本校验失败".into());
    }
    drop(verified);
    // Never publish the temporary shared-memory and WAL files.
    fs::rename(copy, output)?;
    Ok(count)
}

#[cfg(windows)]
fn install(staged: &Path, to: &Path) -> Result<()> {
    use windows::{core::HSTRING, Win32::Storage::FileSystem::MoveFileW};
    // SAFETY: both buffers live until the call returns. Unlike a replacing
    // rename, MoveFileW fails if the destination was created during import.
    unsafe {
        MoveFileW(
            &HSTRING::from(staged.as_os_str()),
            &HSTRING::from(to.as_os_str()),
        )
    }?;
    Ok(())
}
#[cfg(not(windows))]
fn install(staged: &Path, to: &Path) -> Result<()> {
    fs::create_dir(to)?;
    for entry in fs::read_dir(staged)? {
        let entry = entry?;
        fs::hard_link(entry.path(), to.join(entry.file_name()))?;
    }
    Ok(())
}

fn migrate(source: &Path, destination: &Path) -> Result<Value> {
    if !source.is_absolute() || !destination.is_absolute() {
        return Err("请同时指定 --from 和 --to 的绝对路径".into());
    }
    let from = fs::canonicalize(source)?;
    let parent = fs::canonicalize(destination.parent().ok_or("无效的目标父目录")?)?;
    let to = parent.join(destination.file_name().ok_or("无效的目标路径")?);
    if to.starts_with(&from) {
        return Err("目标目录不能位于原版目录内".into());
    }
    match fs::symlink_metadata(&to) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
        Ok(_) => return Err("目标已存在，请选择尚未创建的新版目录".into()),
    }
    let manifest = inspect(&from)?;
    if ![DB, "settings.json", "preferences.json"]
        .iter()
        .any(|name| manifest.contains_key(name))
    {
        return Err("找不到可迁移的大肥龙配置或账本".into());
    }
    let scratch = tempfile::Builder::new()
        .prefix(".dragon-migration-")
        .tempdir_in(&parent)?;
    let staged = scratch.path().join("ready");
    fs::create_dir(&staged)?;
    let mut names = Vec::new();
    for name in PREFS {
        if manifest.contains_key(name) {
            storage::write(&staged.join(name), &read_pref(&from, name)?)?;
            names.push(name);
        }
    }
    let entries = if manifest.contains_key(DB) {
        let count = copy_ledger(&from, scratch.path(), &staged.join(DB), &manifest)?;
        names.push(DB);
        Some(count)
    } else {
        None
    };
    if inspect(&from)? != manifest {
        return Err("原版数据在导入时发生变化，请退出原版后再试".into());
    }
    install(&staged, &to)?;
    Ok(json!({"ok":true,"files":names,"ledgerEntries":entries}))
}

fn run() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (mut from, mut to) = (None, None);
    while let Some(arg) = args.next() {
        let dest = match arg.to_str() {
            Some("--help") => {
                println!("{HELP}");
                return Ok(());
            }
            Some("--from") if from.is_none() => &mut from,
            Some("--to") if to.is_none() => &mut to,
            _ => return Err(HELP.into()),
        };
        *dest = Some(PathBuf::from(args.next().ok_or(HELP)?));
    }
    let report = migrate(&from.ok_or(HELP)?, &to.ok_or(HELP)?)?;
    println!("{report}");
    Ok(())
}

fn main() -> ExitCode {
    if let Err(e) = run() {
        eprintln!("离线导入失败，{e}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dragon_girl_rust::ledger::Ledger;

    #[test]
    fn keeps_committed_wal_entries_and_only_supported_preferences() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("source");
        let dest = tmp.path().join("新版 独立副本");
        drop(Ledger::open(&src, false).unwrap());
        let db = Connection::open(src.join(DB)).unwrap();
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0; INSERT INTO events(key,total_tokens) VALUES('k',123);").unwrap();
        assert!(src.join(WAL).exists());
        storage::write(&src.join("settings.json"),&json!({"multiplePets":true,"launchAtLogin":true,"unknown":"secret","refreshSeconds":60})).unwrap();
        storage::write(
            &src.join("preferences.json"),
            &json!({"version":1,"scale":1.5}),
        )
        .unwrap();
        storage::write(
            &src.join("reset-tracker.json"),
            &json!({"seen":["id","invalid!"]}),
        )
        .unwrap();
        storage::write(
            &src.join("meal-reminders.json"),
            &json!(["2026-1-8-710", "extra"]),
        )
        .unwrap();
        fs::write(src.join("secrets.json"), "private").unwrap();
        let before = inspect(&src).unwrap();
        assert_eq!(migrate(&src, &dest).unwrap()["ledgerEntries"], 1);
        assert!(inspect(&src).unwrap() == before);
        assert!(!dest.join("secrets.json").exists());
        assert!(!dest.join(WAL).exists());
        let prefs = storage::read(&dest.join("settings.json"));
        assert_eq!(prefs["multiplePets"], false);
        assert_eq!(prefs["startupMode"], "manual");
        assert_eq!(prefs["launchAtLogin"], false);
        assert_eq!(prefs["refreshSeconds"], 60);
        assert!(prefs.get("unknown").is_none());
        assert_eq!(
            storage::read(&dest.join("reset-tracker.json"))["seen"],
            json!(["id"])
        );
        assert_eq!(
            storage::read(&dest.join("meal-reminders.json")),
            json!(["2026-1-8-710"])
        );
        assert_eq!(storage::read(&dest.join("preferences.json"))["scale"], 1.5);
        assert!(migrate(&src, &dest).is_err());
        assert!(migrate(&src, &src.join("inside")).is_err());
    }

    #[test]
    fn electron_autostart_does_not_transfer_to_a_new_installation() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("source");
        fs::create_dir(&src).unwrap();
        for mode in ["login", "codex"] {
            let original = json!({"startupMode":mode,"launchAtLogin":true,"refreshSeconds":73});
            storage::write(&src.join("settings.json"), &original).unwrap();
            let dest = tmp.path().join(mode);
            migrate(&src, &dest).unwrap();
            let saved = storage::read(&dest.join("settings.json"));
            assert_eq!(saved["startupMode"], "manual");
            assert_eq!(saved["launchAtLogin"], false);
            assert_eq!(saved["refreshSeconds"], 73);
            assert_eq!(storage::read(&src.join("settings.json")), original);
        }
    }

    #[test]
    fn bad_sqlite_never_leaves_a_partial_copy() {
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("source");
        let dest = tmp.path().join("destination");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("settings.json"), "{}").unwrap();
        let db = Connection::open(src.join(DB)).unwrap();
        db.execute_batch("CREATE TABLE not_a_ledger(k TEXT)")
            .unwrap();
        drop(db);
        assert!(migrate(&src, &dest).is_err());
        assert!(!dest.exists());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), 1);
    }
}
