//! Resolve just the conversation open in the selected desktop instance.
//! Nothing here writes Codex state, the shared usage ledger or chat content.
use crate::codex_state::{databases, read_only, uuid};
use chrono::{DateTime, Local};
use dragon_girl_rust::ledger::Conversation;
pub(crate) use dragon_girl_rust::ledger::Usage;
use rusqlite::{types::ValueRef, Connection, OptionalExtension};
use serde::Deserialize;
use serde_json::value::RawValue;
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const OWNER: &str = "electron-renderer-content-owner";
const ROUTE: &str = "desktop-last-route-v1";
const GLOBAL_DB: &str = ".codex-global-state.sqlite";
const LEGACY_JSON: &str = ".codex-global-state.json";

fn local_thread(data: &[u8]) -> Option<String> {
    // The optional sibling "row" may contain private metadata. Do not decode it.
    #[derive(Deserialize)]
    struct Page {
        route: String,
    }
    let route = serde_json::from_slice::<String>(data)
        .or_else(|_| serde_json::from_slice::<Page>(data).map(|p| p.route))
        .ok()?;
    let id = route
        .strip_prefix("/local/")?
        .split(['/', '?', '#'])
        .next()?;
    uuid(id).then(|| id.to_ascii_lowercase())
}

fn setting(
    db: &Connection,
    scope: &str,
    key: &str,
    decode: impl FnOnce(&[u8]) -> Option<String>,
) -> rusqlite::Result<Option<String>> {
    db.query_row(
        "SELECT value FROM settings WHERE scope=? AND key=?",
        [scope, key],
        |row| match row.get_ref(0)? {
            ValueRef::Text(data) | ValueRef::Blob(data) => Ok(decode(data)),
            _ => Ok(None),
        },
    )
    .optional()
    .map(Option::flatten)
}

fn owner(data: &[u8]) -> Option<String> {
    serde_json::from_slice(data).ok()
}

fn scope(owner: Option<String>, legacy: &str) -> String {
    match owner.filter(|id| !id.is_empty()) {
        Some(id) => format!("electron-owner-atoms:{id}"),
        None => legacy.into(),
    }
}

// Err means the settings store is temporarily unreadable. Ok(None) is a
// confirmed non-chat or remote route and must clear the display immediately.
fn desktop_thread(home: &Path) -> Result<Option<String>, ()> {
    let path = home.join(GLOBAL_DB);
    if path.try_exists().map_err(|_| ())? {
        let mut db = read_only(&path).map_err(|_| ())?;
        // One snapshot prevents account changes between these two queries.
        let tx = db.transaction().map_err(|_| ())?;
        let id = setting(&tx, "global", OWNER, owner).map_err(|_| ())?;
        return setting(&tx, &scope(id, "atom"), ROUTE, local_thread).map_err(|_| ());
    }
    let mut bytes = Vec::new();
    fs::File::open(home.join(LEGACY_JSON))
        .map_err(|_| ())?
        .take(8 * 1024 * 1024)
        .read_to_end(&mut bytes)
        .map_err(|_| ())?;
    // Borrow untouched JSON slices so drafts and unrelated account data
    // never turn into parsed fields, even when using the legacy settings file.
    let state: HashMap<String, &RawValue> = serde_json::from_slice(&bytes).map_err(|_| ())?;
    let id = state.get(OWNER).and_then(|raw| owner(raw.get().as_bytes()));
    let key = scope(id, "electron-persisted-atom-state");
    let Some(atoms) = state.get(&key) else {
        return Ok(None);
    };
    let atoms: HashMap<String, &RawValue> = serde_json::from_str(atoms.get()).map_err(|_| ())?;
    Ok(atoms
        .get(ROUTE)
        .and_then(|raw| local_thread(raw.get().as_bytes())))
}

fn session_path(home: &Path, path: &Path) -> bool {
    path.starts_with(home.join("sessions")) || path.starts_with(home.join("archived_sessions"))
}

fn verified(home: &Path, thread: &str, path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    let file = path.canonicalize().ok()?;
    let name = file.file_name()?.to_str()?.to_ascii_lowercase();
    let stem = name
        .strip_suffix(".zst")
        .unwrap_or(&name)
        .strip_suffix(".jsonl")?;
    (session_path(home, &file) && stem.ends_with(thread) && file.is_file()).then_some(file)
}

fn find_log(home: &Path, thread: &str) -> Option<PathBuf> {
    if !uuid(thread) {
        return None;
    }
    let home = home.canonicalize().ok()?;
    for path in databases(&home) {
        let Ok(db) = read_only(&path) else { continue };
        let Ok(rollout) = db.query_row(
            "SELECT rollout_path FROM threads WHERE id=?",
            [thread],
            |r| r.get::<_, String>(0),
        ) else {
            continue;
        };
        if let Some(file) = verified(&home, thread, Path::new(&rollout))
            .or_else(|| verified(&home, thread, Path::new(&format!("{rollout}.zst"))))
        {
            return Some(file);
        }
    }

    // Older clients may not index rollouts yet. A UUIDv7 contains the start
    // time, so check only its day and timezone neighbours, never the whole tree.
    let mut folders = Vec::new();
    if thread.as_bytes().get(14) == Some(&b'7') {
        let millis = i64::from_str_radix(&thread[..13].replace('-', ""), 16).ok()?;
        for offset in [0, -86_400_000, 86_400_000] {
            if let Some(ts) = DateTime::from_timestamp_millis(millis + offset) {
                let day = ts.with_timezone(&Local).format("%Y/%m/%d").to_string();
                folders.push(home.join("sessions").join(day));
            }
        }
    }
    folders.extend([home.join("sessions"), home.join("archived_sessions")]);
    let suffix = format!("{thread}.jsonl");
    let compressed = format!("{suffix}.zst");
    for folder in folders {
        let Ok(folder) = folder.canonicalize() else {
            continue;
        };
        if !session_path(&home, &folder) {
            continue;
        }
        let Ok(entries) = fs::read_dir(folder) else {
            continue;
        };
        let mut archive = None;
        for item in entries.flatten() {
            let name = item.file_name().to_string_lossy().to_ascii_lowercase();
            if name.ends_with(&suffix) {
                if let Some(file) = verified(&home, thread, &item.path()) {
                    return Some(file);
                }
            } else if name.ends_with(&compressed) {
                archive = verified(&home, thread, &item.path());
            }
        }
        if archive.is_some() {
            return archive;
        }
    }
    None
}

#[derive(Default)]
pub(crate) struct Reader {
    home: PathBuf,
    thread: String,
    book: Option<Conversation>,
    last: Option<(Instant, Usage)>,
    retry_at: Option<Instant>,
}

impl Reader {
    pub(crate) fn refresh_while(
        &mut self,
        home: &Path,
        mut active: impl FnMut() -> bool,
    ) -> Option<Usage> {
        if !home.is_absolute() || !active() {
            *self = Self::default();
            return None;
        }
        if self.home != home {
            *self = Self {
                home: home.to_owned(),
                ..Default::default()
            };
        }
        let thread = match desktop_thread(home) {
            Ok(Some(thread)) => thread,
            Ok(None) => {
                *self = Self::default();
                return None;
            }
            Err(()) => {
                return self
                    .last
                    .as_ref()
                    .filter(|(at, _)| at.elapsed() < Duration::from_millis(2500))
                    .map(|(_, u)| u.clone())
            }
        };
        if self.thread != thread {
            self.last = None;
            self.book = None;
            self.retry_at = None;
            self.thread.clone_from(&thread);
        }
        if self.retry_at.is_some_and(|at| Instant::now() < at) {
            return None;
        }
        let started = Instant::now();
        if self.book.is_none() {
            self.book = find_log(home, &thread).and_then(Conversation::new);
        }
        let mut checked = started;
        let usage = self.book.as_mut().and_then(|book| {
            book.refresh(&thread, || {
                if checked.elapsed() < Duration::from_millis(150) {
                    return true;
                }
                checked = Instant::now();
                active() && desktop_thread(home) == Ok(Some(thread.clone()))
            })
        });
        // Re-check before publishing new values, including fast route changes.
        if !active()
            || ((self.last.is_none() || started.elapsed() >= Duration::from_millis(100))
                && desktop_thread(home) != Ok(Some(thread)))
        {
            *self = Self::default();
            return None;
        }
        if let Some(value) = usage {
            self.retry_at = None;
            self.last = Some((Instant::now(), value.clone()));
            Some(value)
        } else {
            self.book = None;
            self.last = None;
            self.retry_at = Some(Instant::now() + Duration::from_secs(1));
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const A: &str = "01a2a111-1111-7111-8111-111111111111";
    const B: &str = "01a2a222-2222-7222-8222-222222222222";

    fn routes(home: &Path) -> Connection {
        let db = Connection::open(home.join(GLOBAL_DB)).unwrap();
        db.execute_batch(
            "PRAGMA journal_mode=WAL;
            CREATE TABLE settings(scope TEXT,key TEXT,value TEXT,PRIMARY KEY(scope,key));",
        )
        .unwrap();
        db.execute(
            "INSERT INTO settings VALUES ('global',?1,?2)",
            [OWNER, &json!("active").to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO settings VALUES ('atom',?1,?2)",
            [ROUTE, &json!(format!("/local/{B}")).to_string()],
        )
        .unwrap();
        db
    }

    fn select(db: &Connection, route: &str) {
        let data = json!({"route":route}).to_string().into_bytes();
        db.execute(
            "INSERT OR REPLACE INTO settings VALUES ('electron-owner-atoms:active',?1,?2)",
            rusqlite::params![ROUTE, data],
        )
        .unwrap();
    }

    #[test]
    fn reads_only_the_active_account_and_recognizes_legacy_routes() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        fs::write(
            home.join(LEGACY_JSON),
            json!({
                "electron-renderer-content-owner":"other",
                "electron-owner-atoms:other":{"desktop-last-route-v1":format!("/local/{A}")}
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(desktop_thread(home), Ok(Some(A.into())));
        let db = routes(home);
        assert_eq!(desktop_thread(home), Ok(None));
        select(&db, &format!("/local/{}?view=chat", A.to_uppercase()));
        assert_eq!(desktop_thread(home), Ok(Some(A.into())));
        for route in ["/", "/local/invalid", &format!("/remote/{A}")] {
            select(&db, route);
            assert_eq!(desktop_thread(home), Ok(None));
        }
        db.execute("DELETE FROM settings WHERE scope='global'", [])
            .unwrap();
        assert_eq!(desktop_thread(home), Ok(Some(B.into())));
    }

    #[test]
    fn rolls_over_to_new_route_without_reusing_previous_usage() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path();
        let db = routes(home);
        let folder = home.join("sessions/2026/12/23");
        fs::create_dir_all(&folder).unwrap();
        let idx = Connection::open(home.join("state_10.sqlite")).unwrap();
        idx.execute_batch("CREATE TABLE threads(id TEXT PRIMARY KEY,rollout_path TEXT)")
            .unwrap();
        for (id, input) in [(A, 100), (B, 50)] {
            let path = folder.join(format!("rollout-{id}.jsonl"));
            let meta = json!({"type":"session_meta","payload":{"id":id}});
            let row = json!({"type":"event_msg","timestamp":"2026-12-23T04:00:01Z",
                "payload":{"type":"token_count","info":{"total_token_usage":{"input_tokens":input}}}});
            fs::write(&path, format!("{meta}\n{row}\n")).unwrap();
            idx.execute(
                "INSERT INTO threads VALUES(?,?)",
                [id, path.to_str().unwrap()],
            )
            .unwrap();
        }
        let mut reader = Reader::default();
        select(&db, &format!("/local/{A}"));
        assert_eq!(reader.refresh_while(home, || true).unwrap().total, 100);
        select(&db, &format!("/local/{B}"));
        let next = reader.refresh_while(home, || true).unwrap();
        assert_eq!((next.thread.as_str(), next.total), (B, 50));
        select(&db, "/");
        assert!(reader.refresh_while(home, || true).is_none());
        assert!(reader.book.is_none());
    }

    #[test]
    fn verifies_root_name_and_finds_unindexed_archives() {
        let tmp = tempfile::tempdir().unwrap();
        let home = tmp.path().canonicalize().unwrap();
        let path = home.join(format!("{A}.jsonl"));
        fs::write(&path, "").unwrap();
        assert!(verified(&home, A, &path).is_none());
        assert!(find_log(&home, "../not-a-thread").is_none());
        let folder = home.join("archived_sessions");
        fs::create_dir(&folder).unwrap();
        let archive = folder.join(format!("{A}.jsonl.zst"));
        fs::write(&archive, "").unwrap();
        assert!(verified(&home, B, &archive).is_none());
        assert_eq!(find_log(&home, A), Some(archive.canonicalize().unwrap()));
    }
}
