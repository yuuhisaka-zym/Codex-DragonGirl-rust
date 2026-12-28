//! Native ledger. Existing revision-2 SQLite files stay usable by both backends.
//! A single owner serializes writes, reports and SQLite online backups.
mod conversation;
mod logs;
mod parser;
mod report;

pub use conversation::{Conversation, Usage};

use chrono::{NaiveDate, Utc};
use rusqlite::{Connection, OptionalExtension};
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};

const INIT: &str = r#"
PRAGMA busy_timeout=5000;
PRAGMA journal_mode=WAL;
CREATE TABLE IF NOT EXISTS files(path TEXT PRIMARY KEY,home TEXT NOT NULL,inode TEXT,offset INTEGER NOT NULL,state TEXT NOT NULL,mtime REAL,size INTEGER);
CREATE TABLE IF NOT EXISTS events(key TEXT PRIMARY KEY,home TEXT,account TEXT,thread TEXT,parent TEXT,turn TEXT,time INTEGER,model TEXT,tier TEXT,project TEXT,source TEXT,kind TEXT,input_tokens INTEGER,cached_input_tokens INTEGER,cache_write_input_tokens INTEGER,output_tokens INTEGER,reasoning_output_tokens INTEGER,total_tokens INTEGER);
CREATE INDEX IF NOT EXISTS events_time ON events(time);
CREATE INDEX IF NOT EXISTS events_turn ON events(thread,turn,kind);
CREATE INDEX IF NOT EXISTS events_home ON events(home);
CREATE INDEX IF NOT EXISTS events_canonical ON events(thread,account,kind,turn,time);
CREATE INDEX IF NOT EXISTS events_request_time ON events(thread,account,time) WHERE kind='request';
CREATE TABLE IF NOT EXISTS origins(file TEXT,key TEXT,PRIMARY KEY(file,key));
CREATE INDEX IF NOT EXISTS origins_key ON origins(key);
CREATE TABLE IF NOT EXISTS tasks(home TEXT,thread TEXT,turn TEXT,status TEXT,time INTEGER,model TEXT,project TEXT,parent TEXT,source TEXT,PRIMARY KEY(home,thread,turn));
CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY,value TEXT);
"#;

pub struct Ledger {
    db: Connection,
    file: Option<PathBuf>,
    prices: Value,
    retention: f64,
    revision: u64,
    cache: Option<(String, NaiveDate, Value)>,
    history: logs::History,
}

fn sql<T>(r: rusqlite::Result<T>) -> Result<T, String> {
    r.map_err(|e| format!("用量账本读写失败：{e}"))
}

fn seed_demo(dir: &Path) -> Result<(), String> {
    let home = dir.join("profile/.codex/sessions");
    fs::create_dir_all(&home).map_err(|e| e.to_string())?;
    let mut file = match fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(home.join("demo.jsonl"))
    {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => return Ok(()),
        Err(e) => return Err(e.to_string()),
    };
    let now = Utc::now();
    for (seconds, kind, payload) in [
        (
            80,
            "session_meta",
            json!({"id":"demo-thread","source":"cli","cwd":"Demo"}),
        ),
        (
            79,
            "turn_context",
            json!({"turn_id":"demo-turn","model":"gpt-5"}),
        ),
        (
            78,
            "event_msg",
            json!({"type":"task_started","turn_id":"demo-turn"}),
        ),
        (
            12,
            "event_msg",
            json!({"type":"token_count","info":{"total_token_usage":{
                "input_tokens":120,"cached_input_tokens":40,"output_tokens":30,"total_tokens":150
            }}}),
        ),
        (
            10,
            "event_msg",
            json!({"type":"task_complete","turn_id":"demo-turn"}),
        ),
    ] {
        let ts = now - chrono::Duration::seconds(seconds);
        writeln!(
            file,
            "{}",
            json!({"timestamp":ts.to_rfc3339(),"type":kind,"payload":payload})
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

impl Ledger {
    pub fn open(dir: &Path, fixture: bool) -> Result<Self, String> {
        let file = (!fixture).then(|| dir.join("usage.sqlite"));
        let db = if let Some(path) = &file {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            sql(Connection::open(path))?
        } else {
            seed_demo(dir)?;
            sql(Connection::open_in_memory())?
        };
        sql(db.execute_batch(INIT))?;
        let rev: Option<String> = sql(db
            .query_row(
                "SELECT value FROM meta WHERE key='parserRevision'",
                [],
                |r| r.get(0),
            )
            .optional())?;
        match rev.as_deref() {
            Some("2") => {}
            None if !sql(db.query_row(
                "SELECT EXISTS(SELECT 1 FROM files) OR EXISTS(SELECT 1 FROM events)",
                [],
                |r| r.get::<_, bool>(0),
            ))? =>
            {
                sql(db.execute(
                    "INSERT INTO meta(key,value) VALUES ('parserRevision','2')",
                    [],
                ))?;
            }
            _ => {
                return Err(
                    "此账本的解析版本不兼容，已保留原始索引，请先备份并使用相应版本迁移。".into(),
                )
            }
        }
        Ok(Self {
            db,
            file,
            prices: json!({}),
            retention: 0.,
            revision: 1,
            cache: None,
            history: logs::History::default(),
        })
    }

    pub fn configure(&mut self, settings: &Value) {
        if self.prices != settings["prices"] {
            self.prices = settings["prices"].clone();
            self.cache = None;
            self.revision += 1;
        }
        self.retention = settings["retentionDays"]
            .as_f64()
            .unwrap_or(0.)
            .clamp(0., 3650.);
    }

    pub fn backup(&self, path: &Path) -> Result<(), String> {
        let file = self.file.as_ref().ok_or("演示模式不会写出账本")?;
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("sqlite"))
            || file.canonicalize().ok() == path.canonicalize().ok()
        {
            return Err("请选择独立的 SQLite 备份路径".into());
        }
        self.copy_database(path)
    }

    fn copy_database(&self, path: &Path) -> Result<(), String> {
        let parent = path.parent().ok_or("无效的备份路径")?;
        let tmp = tempfile::NamedTempFile::new_in(parent).map_err(|e| e.to_string())?;
        sql(self.db.backup(rusqlite::MAIN_DB, tmp.path(), None))?;
        tmp.persist(path).map_err(|e| e.error.to_string())?;
        Ok(())
    }

    pub fn rebuild(&mut self, instances: &[Value], timezone: &str) -> Result<Value, String> {
        self.index_with_progress(instances, timezone, true, |_| {})
    }

    pub fn scan(&mut self, instances: &[Value], timezone: &str) -> Result<Value, String> {
        self.index_with_progress(instances, timezone, false, |_| {})
    }

    pub fn index_with_progress(
        &mut self,
        instances: &[Value],
        timezone: &str,
        rebuild: bool,
        mut progress: impl FnMut(Value),
    ) -> Result<Value, String> {
        if let Some(path) = self.file.as_ref().filter(|_| rebuild) {
            let dest =
                path.with_extension(format!("sqlite.backup-{}", Utc::now().timestamp_millis()));
            self.copy_database(&dest)?;
        }
        let now = Utc::now().timestamp_millis();
        // Count all profiles once so totals stay fixed as we cross profile boundaries.
        let mut lists = Vec::with_capacity(instances.len());
        let mut total = 0;
        let mut errors = Vec::new();
        for i in instances {
            let (Some(id), Some(home)) = (i["id"].as_str(), i["home"].as_str()) else {
                return Err("缺少账本实例目录".into());
            };
            let (files, failed) = logs::files(Path::new(home));
            if failed {
                errors.push(json!({"home":id,"file":"","message":"部分会话目录无法读取"}));
            }
            total += files.len();
            lists.push((id, files));
        }
        // Never reuse a cache built inside an aborted transaction.
        let mut history = std::mem::take(&mut self.history);
        if rebuild {
            history = logs::History::default();
        }
        let mut tx = sql(self.db.transaction())?;
        if rebuild {
            sql(tx.execute_batch(
                "DELETE FROM origins;DELETE FROM events;DELETE FROM files;DELETE FROM tasks;",
            ))?;
        }
        let building = !sql(tx.query_row("SELECT EXISTS(SELECT 1 FROM files)", [], |r| {
            r.get::<_, bool>(0)
        }))?;
        progress(json!({"done":0,"total":total,"building":building,"complete":false}));
        let mut by_home = json!({});
        let mut done = 0;
        let mut changed = rebuild;
        for (id, files) in lists {
            let mut threads: BTreeMap<String, (i64, String)> = BTreeMap::new();
            let mut latest: Option<(i64, PathBuf)> = None;
            for file in files {
                match logs::scan_file(&mut tx, &file, id, now - 600_000, &mut history) {
                    Ok(observation) => {
                        changed |= observation.changed;
                        if let Some(stamp) = observation.captured_at {
                            if latest.as_ref().is_none_or(|(t, _)| stamp > *t) {
                                latest = Some((stamp, file));
                            }
                        }
                        if let Some((thread, last_at, status)) = observation.recent {
                            let slot = threads.entry(thread).or_default();
                            if slot.0 <= last_at {
                                *slot = (last_at, status);
                            }
                        }
                    }
                    Err(_) => {
                        // Savepoint drop restores the previous rows for this file.
                        errors.push(json!({"home":id,"file":file.file_name().and_then(|s|s.to_str()).unwrap_or(""),
                            "message":"无法读取或解析日志"}));
                    }
                }
                done += 1;
                if building && done % 8 == 0 {
                    progress(json!({"done":done,"total":total,"building":true,"complete":false}));
                }
            }
            let (quota, account) = match latest {
                Some((_, path)) => sql(logs::quota(&tx, &path))?,
                None => (Value::Null, Value::Null),
            };
            let status = ["working", "error", "complete"]
                .into_iter()
                .find(|status| threads.values().any(|(_, s)| s == status))
                .unwrap_or("unknown");
            let last_at = threads.values().map(|(t, _)| *t).max().unwrap_or_default();
            by_home[id] =
                json!({"quota":quota,"account":account,"taskState":status,"lastAt":last_at});
        }
        if rebuild && !errors.is_empty() {
            progress(
                json!({"done":done,"total":total,"building":building,"complete":true,"errors":errors}),
            );
            return Err("部分会话无法读取，重建已回滚，原账本仍然保留。".into());
        }
        if self.retention > 0. {
            let cutoff = now - (self.retention * 86_400_000.) as i64;
            if sql(tx.execute("DELETE FROM events WHERE time<?", [cutoff]))? > 0 {
                sql(tx.execute(
                    "DELETE FROM origins WHERE key NOT IN (SELECT key FROM events)",
                    [],
                ))?;
                changed = true;
            }
            sql(tx.execute("DELETE FROM tasks WHERE time<?", [cutoff]))?;
        }
        sql(tx.commit())?;
        history.finish();
        self.history = history;
        if changed {
            self.revision += 1;
            self.cache = None;
        }
        let mut out = self.overview(timezone, now)?;
        out["byHome"] = by_home;
        out["progress"] =
            json!({"done":done,"total":total,"building":building,"complete":true,"errors":errors});
        out["indexedAt"] = json!(now);
        out["lastScan"] = json!(now);
        out["dataRevision"] = json!(self.revision);
        Ok(out)
    }
}

#[cfg(test)]
mod tests;
