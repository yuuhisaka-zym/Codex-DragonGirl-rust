//! Track desktop notifications and accepted local question cards. Only the display name, event type,
//! arrival time and an opaque process-local number cross into the pet view.
use super::{now, stamp, text, Context, Tailer, Tasks};
use crate::codex_state::{databases, read_only, uuid};
use chrono::{DateTime, Local, Utc};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::LazyLock,
    time::SystemTime,
};

// Task polling can be configured up to one minute. This bound applies to
// arriving events and queued sounds only, never to an unanswered request.
const MAX_AGE: i64 = 65_000;
const MAX_BYTES: u64 = 512 * 1024;

fn request_id(value: &str) -> bool {
    !matches!(value, "" | "null" | "undefined" | "none")
        && value.len() <= 180
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b))
}

fn question_id(encoded: &str) -> Option<String> {
    let row: Value = serde_json::from_str(encoded).ok()?;
    let call = row.get(1)?.as_str()?;
    // Question index intentionally omitted. Multiple questions form one card.
    (row[0] == "request_user_input_async" && request_id(call)).then(|| call.to_owned())
}

fn dispatch(line: &str) -> Option<Value> {
    static PREFIX: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(\S+) (?:[A-Za-z0-9_]+ )?(?:\[[A-Za-z0-9_.-]+\] )?\[desktop-notifications\] (show notification|forward show) (.+)$").unwrap()
    });
    let matched = PREFIX.captures(line)?;
    let time = DateTime::parse_from_rfc3339(&matched[1])
        .ok()?
        .timestamp_millis();
    let fields = &matched[3];
    let field = |prefix: &str| {
        fields
            .split_ascii_whitespace()
            .find_map(|part| part.strip_prefix(prefix))
    };
    let event = match field("kind=")? {
        "permission" => "approval",
        "question" => "question",
        _ => return None,
    };
    if &matched[2] == "show notification" {
        let thread = field("conversationId=")?;
        let request = field("requestId=")?;
        if !uuid(thread) || !request_id(request) {
            return None;
        }
        return Some(
            json!({"status":"wait","time":time,"thread":thread,"request":request,"event":event}),
        );
    }
    if event != "question" {
        return None;
    }
    let encoded = fields
        .strip_prefix("notificationId=async-question-")
        .or_else(|| {
            fields
                .split_once(" notificationId=async-question-")
                .map(|(_, v)| v)
        })?;
    let end = encoded.rfind(']')? + 1;
    if end < encoded.len() && !encoded[end..].starts_with(' ') {
        return None;
    }
    let parts: Vec<Value> = serde_json::from_str(&encoded[..end]).ok()?;
    let [.., host, thread, turn, item] = parts.as_slice() else {
        return None;
    };
    if host != "local" || !uuid(thread.as_str()?) || !uuid(turn.as_str()?) {
        return None;
    }
    let request = question_id(item.as_str()?)?;
    Some(
        json!({"status":"wait","event":event,"time":time,"thread":thread,"turn":turn,"request":request}),
    )
}

// Only use the explicit conversation name. The title, preview, and first
// message can be private content, even when the name is missing.
fn lookup(home: &Path, thread: &str) -> Option<String> {
    let path = databases(home).into_iter().next()?;
    let db = read_only(&path).ok()?;
    let mut stmt = db.prepare("PRAGMA table_info(threads)").ok()?;
    let columns = stmt
        .query_map([], |r| r.get::<_, String>(1))
        .ok()?
        .collect::<Result<HashSet<_>, _>>()
        .ok()?;
    let mut sql = String::from(
        "SELECT name FROM threads WHERE id=?1 AND archived=0 AND source IN ('vscode','appServer')",
    );
    for (field, clause) in [
        ("thread_source", " AND thread_source='user'"),
        (
            "attached_thread_parent_id",
            " AND attached_thread_parent_id IS NULL",
        ),
        ("agent_role", " AND agent_role IS NULL"),
    ] {
        if columns.contains(field) {
            sql.push_str(clause);
        }
    }
    let name = db
        .query_row(&sql, [thread], |row| row.get::<_, Option<String>>(0))
        .ok()?
        .unwrap_or_default();
    let label = name.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(if label.is_empty() {
        "未命名对话".to_owned()
    } else {
        label.chars().take(80).collect()
    })
}

fn owner(instances: &[Value], thread: &str) -> Option<(String, String)> {
    let mut matches = instances.iter().filter_map(|item| {
        let name = lookup(Path::new(item["home"].as_str()?), thread)?;
        Some((item["id"].as_str()?.to_owned(), name))
    });
    let first = matches.next()?;
    matches.next().is_none().then_some(first)
}

#[derive(Clone, Copy)]
struct Cursor {
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
    size: u64,
    offset: u64,
}

pub(super) struct Reader {
    since: i64,
    roots: Vec<PathBuf>,
    cursors: HashMap<PathBuf, Cursor>,
}
impl Reader {
    pub(super) fn new(since: i64) -> Self {
        let local = if cfg!(test) {
            None
        } else {
            std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        };
        Self::from_local_app_data(since, local.as_deref())
    }

    fn from_local_app_data(since: i64, local: Option<&Path>) -> Self {
        // Store-distributed Codex writes through MSIX path redirection. Our
        // standalone process sees the redirected folder at its real path.
        let mut roots = Vec::new();
        if let Some(local) = local.filter(|p| p.is_absolute()) {
            roots.push(local.join("Codex/Logs"));
            roots.push(
                local.join("Packages/OpenAI.Codex_2p2nqsd0c76g0/LocalCache/Local/Codex/Logs"),
            );
        }
        Self {
            since,
            roots,
            cursors: HashMap::new(),
        }
    }

    fn directories(&self, at: i64) -> HashSet<PathBuf> {
        let mut result = HashSet::new();
        for root in &self.roots {
            result.insert(root.clone());
            for t in [at, at - 86_400_000] {
                if let Some(time) = DateTime::<Utc>::from_timestamp_millis(t) {
                    for date in [time.date_naive(), time.with_timezone(&Local).date_naive()] {
                        result.insert(root.join(date.format("%Y/%m/%d").to_string()));
                    }
                }
            }
        }
        result
    }

    fn read(&mut self, path: &Path, at: i64, out: &mut Vec<Value>) -> io::Result<()> {
        let mut file = File::open(path)?;
        // On Windows the directory entry can lag writes under a retained handle.
        let meta = file.metadata()?;
        let size = meta.len();
        let created = meta.created().ok();
        let modified = meta.modified().ok();
        let old = self
            .cursors
            .get(path)
            .filter(|c| c.created == created && size >= c.size);
        if old.is_some_and(|c| size == c.size && modified == c.modified) {
            return Ok(());
        }
        let mut offset = old.filter(|c| size > c.size).map_or(0, |c| c.offset);
        let start = offset.max(size.saturating_sub(MAX_BYTES));
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = Vec::with_capacity((size - start) as usize);
        file.take(size - start).read_to_end(&mut bytes)?;
        let mut pos = start;
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            if !line.ends_with(b"\n") {
                break;
            }
            let partial = offset < start;
            pos += line.len() as u64;
            offset = pos;
            if partial {
                continue;
            }
            let Ok(s) = std::str::from_utf8(line) else {
                continue;
            };
            if !s.contains("[desktop-notifications]") {
                continue;
            }
            if let Some(wait) = dispatch(s.trim_end()) {
                let time = wait["time"].as_i64().unwrap_or_default();
                if time > self.since && (at - MAX_AGE..=at + 1000).contains(&time) {
                    out.push(wait);
                }
            }
        }
        self.cursors.insert(
            path.to_owned(),
            Cursor {
                created,
                modified,
                size,
                offset,
            },
        );
        Ok(())
    }

    pub(super) fn scan(&mut self, instances: &[Value], at: i64) -> Vec<Value> {
        let mut current = HashSet::new();
        let mut waits = Vec::new();
        for dir in self.directories(at) {
            let Ok(entries) = fs::read_dir(dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if !name.starts_with("codex-desktop-")
                    || !name.ends_with(".log")
                    || !entry.file_type().is_ok_and(|f| f.is_file())
                {
                    continue;
                }
                let path = entry.path();
                if current.insert(path.clone()) {
                    let _ = self.read(&path, at, &mut waits);
                }
            }
        }
        self.cursors.retain(|path, _| current.contains(path));
        bind_waits(&mut waits, instances);
        waits
    }
}

// Desktop dispatches and session rows must pass the same ownership and privacy checks.
pub(super) fn bind_waits(rows: &mut Vec<Value>, instances: &[Value]) {
    let mut owners = HashMap::new();
    rows.retain_mut(|wait| {
        if wait["status"] != "wait" || wait["name"].is_string() {
            return true;
        }
        let thread = text(&wait["thread"]);
        let Some((home, name)) = owners
            .entry(thread.to_owned())
            .or_insert_with(|| owner(instances, thread))
            .as_ref()
        else {
            return false;
        };
        if wait["home"].as_str().is_some_and(|id| id != home) {
            return false;
        }
        wait["home"] = json!(home);
        wait["name"] = json!(name);
        true
    });
}

pub(super) type Approvals = HashMap<String, HashSet<String>>;

pub(super) fn track(approvals: &mut HashMap<String, Approvals>, wait: &Value) {
    if wait["event"] == "approval" {
        approvals
            .entry(text(&wait["home"]).to_owned())
            .or_default()
            .entry(text(&wait["thread"]).to_owned())
            .or_default()
            .insert(text(&wait["request"]).to_owned());
    }
}

impl Tailer {
    pub fn sync_approvals(&mut self, tasks: &Tasks) {
        self.approvals.clear();
        for wait in tasks.waits.items.values() {
            track(&mut self.approvals, wait);
        }
    }
}

pub(super) fn session_candidate(line: &str, approvals: bool) -> bool {
    line.contains("<send_user_message_question_reply>")
        || (line.contains("\"function_call_output\"") && line.contains("accepted"))
        || (approvals
            && line.contains("\"item_completed\"")
            && (line.contains("\"CommandExecution\"") || line.contains("\"FileChange\"")))
}

pub(super) fn session_events(
    event: &Value,
    ctx: &mut Context,
    home: &str,
    approvals: &Approvals,
    since: i64,
    out: &mut Vec<Value>,
) {
    let p = &event["payload"];
    if ctx.sub
        || ctx.thread.is_empty()
        || !matches!(
            text(&p["type"]),
            "message" | "item_completed" | "function_call" | "function_call_output"
        )
    {
        return;
    }
    let Some(time) = stamp(&event["timestamp"]) else {
        return;
    };
    if time <= since || ctx.inherited(event, time) {
        return;
    }
    // A question accepted while Codex is focused can appear in the sidebar
    // without any desktop notification. Require the exact call AND its positive
    // acknowledgement. Never infer approval requests from tool arguments.
    if event["type"] == "response_item"
        && matches!(text(&p["type"]), "function_call" | "function_call_output")
    {
        let id = text(&p["call_id"]);
        if ctx.finished || !uuid(&ctx.thread) || !request_id(id) {
            return;
        }
        if p["type"] == "function_call" {
            if p["name"] == "request_user_input_async" {
                ctx.questions.retain(|_, at| *at >= time - MAX_AGE);
                ctx.questions.insert(id.to_owned(), time);
            }
            return;
        }
        let Some(opened) = ctx.questions.remove(id) else {
            return;
        };
        if !(opened..=opened.saturating_add(MAX_AGE)).contains(&time)
            || !serde_json::from_str::<Value>(text(&p["output"]))
                .is_ok_and(|v| v["accepted"] == true)
        {
            return;
        }
        out.push(
            json!({"status":"wait","time":time,"thread":ctx.thread,"turn":ctx.turn,
            "home":home,"event":"question","request":id}),
        );
        return;
    }
    let mut resolve = |kind: &str, request: &str| {
        out.push(json!({"status":"resolved","time":time,"thread":ctx.thread,"home":home,"event":kind,"request":request}));
    };
    if event["type"] == "event_msg" && p["type"] == "item_completed" && p["thread_id"] == ctx.thread
    {
        let item = &p["item"];
        let id = text(&item["id"]);
        if matches!(text(&item["type"]), "CommandExecution" | "FileChange")
            && matches!(
                text(&item["status"]),
                "completed" | "failed" | "declined" | "cancelled"
            )
            && approvals
                .get(&ctx.thread)
                .is_some_and(|ids| ids.contains(id))
        {
            resolve("approval", id);
        }
    } else if event["type"] == "response_item" && p["type"] == "message" && p["role"] == "user" {
        for part in p["content"].as_array().into_iter().flatten() {
            if part["type"] != "input_text" {
                continue;
            }
            let Some(raw) = text(&part["text"])
                .trim()
                .strip_prefix("<send_user_message_question_reply>")
                .and_then(|s| s.strip_suffix("</send_user_message_question_reply>"))
            else {
                continue;
            };
            let Ok(answers) = serde_json::from_str::<Vec<Value>>(raw) else {
                continue;
            };
            for answer in answers {
                if let Some(id) = question_id(text(&answer["questionItemId"])) {
                    resolve("question", &id);
                }
            }
        }
    }
}

fn card_key(v: &Value) -> String {
    // The same call can arrive from both sources, one without a turn ID.
    json!([v["home"], v["thread"], v["event"], v["request"]]).to_string()
}

fn ends(wait: &Value, boundary: &Value) -> bool {
    if wait["home"] != boundary["home"] || wait["thread"] != boundary["thread"] {
        return false;
    }
    let time = boundary["time"].as_i64().unwrap_or_default();
    let opened = wait["time"].as_i64().unwrap_or_default();
    let same_turn = wait["turn"] == boundary["turn"];
    let comparable = !text(&wait["turn"]).is_empty() && !text(&boundary["turn"]).is_empty();
    if boundary["status"] == "resolved" {
        return wait["event"] == boundary["event"]
            && wait["request"] == boundary["request"]
            && (!comparable || same_turn)
            && (wait["event"] == "question" || time >= opened);
    }
    if boundary["status"] == "start" {
        return !same_turn && time > opened;
    }
    if comparable {
        same_turn
    } else {
        time >= opened
    }
}

#[derive(Default)]
pub(super) struct Pending {
    items: BTreeMap<u64, Value>,
    seen: HashMap<String, i64>,
    boundaries: Vec<Value>,
    seq: u64,
}

impl Pending {
    pub(super) fn mark_announced(&mut self, id: u64) {
        if let Some(item) = self.items.get_mut(&id) {
            item["announced"] = json!(true);
        }
    }

    pub(super) fn retain_instances(&mut self, instances: &[Value]) {
        self.items
            .retain(|_, item| instances.iter().any(|inst| inst["id"] == item["home"]));
    }
}

impl Tasks {
    pub fn dismiss_wait(&mut self, id: u64) -> bool {
        self.main.retain(|v| v["waitId"] != id);
        self.waits.items.remove(&id).is_some()
    }

    pub fn waits(&self, instances: &[Value]) -> Value {
        let mut items: Vec<_> = self.waits.items.iter().filter_map(|(&id, item)| {
            let (index, user) = instances.iter().enumerate().find(|(_, i)| i["id"] == item["home"])?;
            let name = text(&user["name"]);
            let label = if instances.len() < 2 {
                String::new()
            } else if instances.iter().filter(|i| text(&i["name"]) == name).count() > 1 {
                format!("#{} · {}", index+1, name)
            } else { name.to_owned() };
            Some(json!({"id":id,"event":item["event"],"name":item["name"],"time":item["time"],"instance":label}))
        }).collect();
        items.sort_by_key(|v| std::cmp::Reverse((v["time"].as_i64(), v["id"].as_u64())));
        Value::Array(items)
    }

    pub fn update_waits(
        &mut self,
        events: &mut Vec<Value>,
        silent: bool,
        question_sound: bool,
        approval_sound: bool,
    ) -> bool {
        self.update_waits_at(events, silent, question_sound, approval_sound, now())
    }

    fn update_waits_at(
        &mut self,
        events: &mut Vec<Value>,
        silent: bool,
        question_sound: bool,
        approval_sound: bool,
        at: i64,
    ) -> bool {
        let oldest = at - MAX_AGE;
        let state = &mut self.waits;
        let enabled = |v: &Value| {
            !silent
                && match text(&v["event"]) {
                    "question" => question_sound,
                    "approval" => approval_sound,
                    _ => false,
                }
        };
        state.seen.retain(|_, t| *t >= oldest);
        state
            .boundaries
            .retain(|v| v["time"].as_i64().is_some_and(|t| t >= oldest));
        let before = state.items.len();
        // Answers can be read after their turn ends in the same poll. Apply
        // them first so an answered question never silences a real completion.
        for row in events.iter().filter(|v| v["status"] == "resolved") {
            state.items.retain(|_, item| !ends(item, row));
        }
        // Only a dispatched, still unanswered question from this exact turn
        // replaces its completion sound. Keep the terminal event for accounting.
        if !state.items.is_empty() {
            for row in events.iter_mut().filter(|v| {
                v["source"] == "主任务" && v["status"] == "complete" && !text(&v["turn"]).is_empty()
            }) {
                if state.items.values().any(|item| {
                    item["event"] == "question"
                        && item["announced"] == true
                        && item["turn"] == row["turn"]
                        && ends(item, row)
                }) {
                    row["muteCompletion"] = json!(true);
                }
            }
        }
        // The two independent logs can arrive out of order, including an
        // answer before its dispatch record. Remember all recent boundaries.
        for row in events.iter().filter(|v| {
            v["status"] == "resolved"
                || (v["source"] == "主任务" && (v["status"] == "start" || v["terminal"] == true))
        }) {
            if row["status"] != "resolved" {
                state.items.retain(|_, item| !ends(item, row));
            }
            if row["time"].as_i64().is_some_and(|time| time >= oldest) {
                state.boundaries.push(json!({"time":row["time"],"status":row["status"],"home":row["home"],
                    "thread":row["thread"],"turn":row["turn"],"event":row["event"],"request":row["request"]}));
            }
        }
        let mut changed = before != state.items.len();
        self.main.retain(|n| {
            n["waitId"].as_u64().is_none_or(|id| {
                state.items.contains_key(&id)
                    && n["time"].as_i64().is_some_and(|t| t >= oldest)
                    && enabled(n)
            })
        });
        events.retain(|wait| {
            match text(&wait["status"]) {
                "resolved" => return false,
                "wait" => (),
                _ => return true,
            }
            let time = wait["time"].as_i64().unwrap_or_default();
            if !(oldest..=at + 1000).contains(&time)
                || !matches!(text(&wait["event"]), "question" | "approval")
            {
                return false;
            }
            let key = card_key(wait);
            if state.seen.contains_key(&key) || state.items.values().any(|v| card_key(v) == key) {
                return false;
            }
            if state.boundaries.iter().any(|row| ends(wait, row)) {
                return false;
            }
            state.seen.insert(key, time);
            if silent {
                return false;
            }
            state.seq += 1;
            let id = state.seq;
            state.items.insert(id, wait.clone());
            changed = true;
            if enabled(wait) {
                self.main.push_back(
                    json!({"waitId":id,"home":wait["home"],"time":time,"event":wait["event"]}),
                );
            }
            false
        });
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rusqlite::Connection;
    use std::io::Write;

    const THREAD: &str = "11111111-1111-7111-8111-111111111111";
    const TURN: &str = "22222222-2222-7222-8222-222222222222";
    fn iso(time: i64) -> String {
        DateTime::from_timestamp_millis(time).unwrap().to_rfc3339()
    }
    fn question(time: i64, index: u8) -> String {
        let item = json!(["request_user_input_async", "call_a", index]).to_string();
        let id = json!(["profile", "user", "local", THREAD, TURN, item]);
        format!("{} info [notifications-service] [desktop-notifications] forward show kind=question notificationId=async-question-{id}",iso(time))
    }
    fn approval(time: i64) -> String {
        format!("{} info [electron-message-handler] [desktop-notifications] show notification conversationId={THREAD} kind=permission requestId=42", iso(time))
    }
    fn make_home(root: &Path) -> Connection {
        fs::create_dir_all(root.join("sessions")).unwrap();
        let db = Connection::open(root.join("state_5.sqlite")).unwrap();
        db.execute_batch("CREATE TABLE threads(id TEXT,name TEXT,title TEXT,source TEXT,archived INTEGER,thread_source TEXT,agent_role TEXT,attached_thread_parent_id TEXT);").unwrap();
        db.execute(
            "INSERT INTO threads VALUES(?1,' 项目  进度 ','私密正文','vscode',0,'user',NULL,NULL)",
            [THREAD],
        )
        .unwrap();
        db
    }
    fn card(t: i64, req: &str) -> Value {
        json!({"status":"wait","event":"question","time":t,"request":req,"turn":TURN,"thread":THREAD,"name":"项目","home":"one"})
    }

    #[test]
    fn accepts_only_actual_local_dispatch_and_matches_whole_cards() {
        let time = now();
        let q = question(time, 0);
        let a = approval(time);
        assert_eq!(dispatch(&q), dispatch(&question(time, 3)));
        assert_eq!(dispatch(&q).unwrap()["request"], "call_a");
        assert_eq!(dispatch(&a).unwrap()["event"], "approval");
        assert_eq!(
            dispatch(&a.replace("permission", "question")).unwrap()["event"],
            "question"
        );
        for line in [
            q.replace("\"local\"", "\"remote\""),
            q.replace("forward show", "notification click open"),
            q[..q.len() - 1].to_owned(),
            a.replace("show notification", "suppressed notification"),
            a.replace("requestId=42", "requestId=undefined"),
            a.replace("kind=permission", "kind=agent"),
            format!("command result {a}"),
        ] {
            assert!(dispatch(&line).is_none());
        }
    }

    #[test]
    fn store_log_alone_reports_questions_and_approvals_and_mirrors_do_not_replay() {
        let dir = tempfile::tempdir().unwrap();
        let local = dir.path();
        let home = local.join("home");
        make_home(&home);
        let instances = [json!({"home":home,"id":"one"})];
        let time = now();
        let day = DateTime::from_timestamp_millis(time)
            .unwrap()
            .format("%Y/%m/%d")
            .to_string();
        let store = local
            .join("Packages/OpenAI.Codex_2p2nqsd0c76g0/LocalCache/Local/Codex/Logs")
            .join(day);
        let name = "codex-desktop-test.log";
        fs::create_dir_all(&store).unwrap();
        let lines = format!("{}\r\n{}\r\n", question(time, 0), approval(time));
        fs::write(store.join(name), &lines).unwrap();
        let mut reader = Reader::from_local_app_data(time - 1000, Some(local));
        let mut tasks = Tasks::default();
        let mut rows = reader.scan(&instances, time);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["event"], "question");
        assert_eq!(rows[1]["event"], "approval");
        assert!(tasks.update_waits_at(&mut rows, false, true, true, time));
        let shown = tasks.waits(&instances);
        assert_eq!(shown.as_array().unwrap().len(), 2);
        assert!(!shown.to_string().contains("私密正文"));
        assert!(reader.scan(&instances, time).is_empty());

        let classic = local.join("Codex/Logs");
        fs::create_dir_all(&classic).unwrap();
        fs::write(classic.join(name), lines).unwrap();
        let mut mirror = reader.scan(&instances, time);
        assert_eq!(mirror.len(), 2);
        assert!(!tasks.update_waits_at(&mut mirror, false, true, true, time));
        assert_eq!(tasks.main.len(), 2);
        assert_eq!(tasks.waits(&instances), shown);
    }

    #[test]
    fn reads_only_new_complete_lines_and_unique_main_threads() {
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("a");
        let db = make_home(&home);
        let time = now();
        let logs = dir.path().join("logs");
        let day = logs.join(
            DateTime::from_timestamp_millis(time - 86_400_000)
                .unwrap()
                .format("%Y/%m/%d")
                .to_string(),
        );
        fs::create_dir_all(&day).unwrap();
        let path = day.join("codex-desktop-test.log");
        let mut reader = Reader::new(time - 1000);
        reader.roots.push(logs);
        let instances = [json!({"home":home,"id":"one"})];
        fs::write(
            &path,
            format!("{}\n{}", approval(time - 2000), question(time, 0)),
        )
        .unwrap();
        assert!(reader.scan(&instances, time).is_empty());
        let append = |line: &str| {
            writeln!(
                fs::OpenOptions::new().append(true).open(&path).unwrap(),
                "{line}"
            )
            .unwrap();
        };
        append("");
        let hits = reader.scan(&instances, time);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["name"], "项目 进度");
        assert!(!hits[0].to_string().contains("私密"));
        assert!(reader.scan(&instances, time).is_empty());
        fs::write(&path, format!("{}\n", approval(time))).unwrap();
        assert_eq!(reader.scan(&instances, time).len(), 1);
        let other = dir.path().join("b");
        make_home(&other);
        append(&approval(time));
        assert!(reader
            .scan(
                &[instances[0].clone(), json!({"home":other,"id":"two"})],
                time
            )
            .is_empty());
        for name in ["' '", "NULL"] {
            db.execute_batch(&format!("UPDATE threads SET name={name}"))
                .unwrap();
            append(&approval(time));
            let hits = reader.scan(&instances, time);
            assert_eq!(hits[0]["name"], "未命名对话");
            assert!(!json!(hits).to_string().contains("私密正文"));
        }
        for update in [
            "archived=1",
            "source='cli'",
            "agent_role='child'",
            "thread_source='subagent'",
            "attached_thread_parent_id='a'",
        ] {
            db.execute_batch(&format!("UPDATE threads SET name='合法', archived=0, source='vscode',agent_role=NULL,thread_source='user',attached_thread_parent_id=NULL; UPDATE threads SET {update}")).unwrap();
            append(&approval(time));
            assert!(reader.scan(&instances, time).is_empty());
        }
    }

    #[test]
    fn accepted_question_without_notification_reaches_inbox_once_and_clears_on_reply() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path();
        let _db = make_home(dir);
        let sources = [json!({"home":dir,"id":"local","name":"实例"})];
        let mut log = File::create(dir.join("sessions/live.jsonl")).unwrap();
        let mut tail = Tailer::new(now() - 1000);
        tail.desktop.roots.push(dir.to_owned());
        let mut tasks = Tasks::default();
        let time = now() - 20;
        let mut tick = |tasks: &mut Tasks| {
            let mut rows = tail.poll(&sources, 2, true);
            tasks.update_waits(&mut rows, false, true, true);
            tasks.waits(&sources)
        };
        writeln!(
            log,
            "{}",
            json!({"type":"session_meta","payload":{"id":THREAD,"source":"vscode"}})
        )
        .unwrap();
        writeln!(
            log,
            "{}",
            json!({"type":"turn_context","timestamp":iso(time),"payload":{"turn_id":TURN}})
        )
        .unwrap();
        writeln!(log, "{}", json!({"type":"response_item","timestamp":iso(time+1),"payload":{
            "type":"function_call","name":"request_user_input_async","call_id":"call_a","arguments":"不应显示"}})).unwrap();
        assert_eq!(tick(&mut tasks), json!([]));
        // A tool result from another call must not open the card.
        let result = |id: &str| {
            json!({"type":"response_item","timestamp":iso(time+2),"payload":{
            "type":"function_call_output","call_id":id,"output":"{\"accepted\":true}"}})
        };
        writeln!(log, "{}", result("unrelated")).unwrap();
        assert_eq!(tick(&mut tasks), json!([]));
        write!(log, "{}", result("call_a")).unwrap();
        assert_eq!(tick(&mut tasks), json!([]));
        writeln!(log).unwrap();
        let shown = tick(&mut tasks);
        assert_eq!(
            shown,
            json!([{"id":1,"name":"项目 进度","event":"question","time":time+2,"instance":""}])
        );
        assert_eq!(tasks.main.len(), 1);
        // A second notification for the same card must not add a sound or row.
        fs::write(
            dir.join("codex-desktop-test.log"),
            format!("{}\n", question(time + 3, 1)),
        )
        .unwrap();
        assert_eq!(tick(&mut tasks), shown);
        assert_eq!(tasks.main.len(), 1);
        let item = json!(["request_user_input_async", "call_a", 0]).to_string();
        let answers = json!([{"questionItemId":item,"answer":"不应显示"}]);
        writeln!(log,"{}",json!({"timestamp":iso(time+4),"type":"response_item","payload":{
            "type":"message","role":"user","content":[{"type":"input_text","text":
            format!("<send_user_message_question_reply>\n{answers}\n</send_user_message_question_reply>")}]}})).unwrap();
        assert_eq!(tick(&mut tasks), json!([]));
        assert!(tasks.main.is_empty());
    }

    #[test]
    fn fallback_needs_a_new_accepted_question_in_the_same_main_thread() {
        let time = now();
        for (name, accepted, sub, old, turn_changed) in [
            ("request_user_input_async", false, false, false, false),
            ("request_user_input_async", true, true, false, false),
            ("request_user_input_async", true, false, true, false),
            ("request_user_input_async", true, false, false, true),
            ("exec_command", true, false, false, false),
        ] {
            let mut ctx = Context {
                thread: THREAD.to_owned(),
                turn: TURN.to_owned(),
                sub,
                ..Default::default()
            };
            let mut rows = vec![];
            let call = json!({"type":"response_item","timestamp":iso(if old {time-1500} else {time}),
                "payload":{"type":"function_call","name":name,"call_id":"call_a"}});
            let output = json!({"type":"response_item","timestamp":iso(time+1),"payload":{
                "type":"function_call_output","call_id":"call_a","output":json!({"accepted":accepted}).to_string()}});
            session_events(
                &call,
                &mut ctx,
                "home",
                &Approvals::new(),
                time - 1000,
                &mut rows,
            );
            if turn_changed {
                ctx.parse(&json!({"type":"turn_context","timestamp":iso(time+1),"payload":{"turn_id":"next"}}),"home");
            }
            session_events(
                &output,
                &mut ctx,
                "home",
                &Approvals::new(),
                time - 1000,
                &mut rows,
            );
            assert!(rows.is_empty());
        }
    }

    #[test]
    fn session_replies_and_matching_approvals_clear_only_their_card() {
        let root = tempfile::tempdir().unwrap();
        let time = now() - 100;
        let dir = root.path();
        make_home(dir);
        let sources = [json!({"home":dir,"id":"one","name":"测试"})];
        let mut tail = Tailer::new(time - 1000);
        tail.desktop.roots.push(dir.to_owned());
        let mut tasks = Tasks::default();
        let mut log = File::create(dir.join("sessions/test.jsonl")).unwrap();
        writeln!(
            log,
            "{}",
            json!({"type":"session_meta","payload":{"id":THREAD,"source":"vscode"}})
        )
        .unwrap();
        writeln!(log,"{}",json!({"timestamp":iso(time),"type":"response_item","payload":{"type":"function_call_output","call_id":"call_a","output":"{\"accepted\":true}"}})).unwrap();
        fs::write(
            dir.join("codex-desktop-test.log"),
            format!(
                "{}\n{}\n{}\n",
                question(time, 0),
                question(time, 1),
                approval(time)
            ),
        )
        .unwrap();
        let mut tick = |tasks: &mut Tasks| {
            tail.sync_approvals(tasks);
            let mut events = tail.poll(&sources, 2, true);
            let raw = json!(events).to_string();
            assert!(!raw.contains("不可转发") && !raw.contains("unrelated"));
            tasks.update_waits(&mut events, false, true, true);
            assert!(events.is_empty());
            tasks.waits(&sources)
        };
        let open = tick(&mut tasks);
        assert_eq!(open.as_array().unwrap().len(), 2);
        assert!(!open.to_string().contains("call_a"));
        assert_eq!(tasks.main.len(), 2);
        let complete = |id: &str| {
            json!({"timestamp":iso(time+1),"type":"event_msg","payload":{"type":"item_completed","thread_id":THREAD,
            "item":{"id":id,"status":"completed","type":"CommandExecution","aggregated_output":"不可转发"}}})
        };
        let item = json!(["request_user_input_async", "call_a", 0]).to_string();
        let answer = json!([{"questionItemId":item,"answer":"不可转发"}]);
        let reply = |role: &str| {
            json!({"type":"response_item","timestamp":iso(time+1),"payload":{"type":"message","role":role,
            "content":[{"type":"input_text","text":format!("<send_user_message_question_reply>\n{answer}\n</send_user_message_question_reply>")}]}})
        };
        writeln!(log, "{}\n{}", complete("unrelated"), reply("assistant")).unwrap();
        assert_eq!(tick(&mut tasks), open);
        writeln!(log, "{}", reply("user")).unwrap();
        let remaining = tick(&mut tasks);
        assert_eq!(remaining.as_array().unwrap().len(), 1);
        assert_eq!(remaining[0]["event"], "approval");
        writeln!(log, "{}", complete("42")).unwrap();
        assert_eq!(tick(&mut tasks), json!([]));
        assert!(tasks.main.is_empty());
    }

    #[test]
    fn multi_home_labels_and_task_boundaries_do_not_cross_instances() {
        let mut tasks = Tasks::default();
        let at = now();
        let instances = [
            json!({"id":"one","name":"实例"}),
            json!({"id":"two","name":"实例"}),
        ];
        let mut other = card(at, "a");
        other["home"] = json!("two");
        let end = json!({"status":"complete","terminal":true,"source":"主任务","time":at,"thread":THREAD,"turn":TURN,"home":"one"});
        let mut events = vec![card(at, "a"), other, end.clone()];
        assert!(tasks.update_waits_at(&mut events, false, true, true, at));
        assert_eq!(events, vec![end]);
        let shown = tasks.waits(&instances);
        assert_eq!(shown[0]["instance"], "#2 · 实例");
        assert_eq!(shown.as_array().unwrap().len(), 1);
        assert!(!tasks.update_waits_at(&mut vec![card(at, "late")], false, true, true, at + 1));
        let mut start = json!({"status":"start","source":"主任务","time":at+100,"thread":THREAD,"turn":TURN,"home":"two"});
        assert!(!tasks.update_waits_at(&mut vec![start.clone()], false, true, true, at + 100));
        start["turn"] = json!("new");
        assert!(tasks.update_waits_at(&mut vec![start], false, true, true, at + 100));
        assert_eq!(tasks.waits(&instances), json!([]));
        assert!(tasks.main.is_empty());
    }

    #[test]
    fn unanswered_question_does_not_also_sound_completion() {
        let mut tasks = Tasks::default();
        let at = now() - 37_455;
        let wait = card(at, "a");
        tasks.update_waits_at(&mut vec![wait.clone()], false, true, true, at);
        assert_eq!(tasks.notice(false, false).unwrap()["event"], "question");
        // The desktop notification arrived as well, but represents the same card.
        tasks.update_waits_at(&mut vec![wait], false, true, true, at + 1);
        let mut rows = vec![
            json!({"status":"complete","terminal":true,"source":"主任务",
            "time":at+37_455,"thread":THREAD,"turn":TURN,"home":"one","turnUsage":{"input":42}}),
        ];
        tasks.update_waits_at(&mut rows, false, true, true, at + 37_455);
        assert!(tasks.waits.items.is_empty());
        let (_, ends) = tasks.update(rows, false, false);
        assert_eq!(ends.len(), 1);
        tasks.available = 0;
        let notice = tasks.notice(false, false).unwrap();
        assert_eq!(notice["dialogueKind"], "complete");
        assert_eq!(notice["turnUsage"]["input"], 42);
        assert!(notice["event"].is_null(), "{notice}");
        assert!(tasks.main.is_empty());
    }

    #[test]
    fn completion_still_sounds_unless_its_own_unanswered_question_was_announced() {
        for case in [
            "answered",
            "disabled",
            "queued",
            "dismissed",
            "other-thread",
            "other-home",
            "other-turn",
            "approval",
        ] {
            let mut tasks = Tasks::default();
            let at = now() - 100;
            let mut wait = card(at, "a");
            if case == "approval" {
                wait["event"] = json!("approval");
            }
            tasks.update_waits_at(&mut vec![wait.clone()], false, case != "disabled", true, at);
            if case != "queued" && case != "disabled" {
                assert_eq!(tasks.notice(false, false).unwrap()["event"], wait["event"]);
            }
            let mut done = json!({"status":"complete","terminal":true,"source":"主任务",
                "time":at+100,"thread":THREAD,"turn":TURN,"home":"one"});
            match case {
                "other-thread" => done["thread"] = json!("another"),
                "other-home" => done["home"] = json!("two"),
                "other-turn" => done["turn"] = json!("another"),
                "dismissed" => assert!(tasks.dismiss_wait(1)),
                _ => {}
            }
            let mut rows = vec![done];
            if case == "answered" {
                // Polling can deliver the answer after the terminal record in the same batch.
                wait["status"] = json!("resolved");
                wait["time"] = json!(at + 90);
                rows.push(wait);
            }
            tasks.update_waits_at(&mut rows, false, true, true, at + 100);
            tasks.update(rows, false, false);
            tasks.available = 0;
            assert_eq!(
                tasks.notice(false, false).unwrap()["event"],
                "complete",
                "{case}"
            );
        }
    }

    #[test]
    fn pending_outlives_sound_and_suppression_and_dismissal_do_not_replay() {
        let mut tasks = Tasks::default();
        let at = now();
        assert!(!tasks.update_waits_at(&mut vec![card(at, "quiet")], true, true, true, at));
        assert!(!tasks.update_waits_at(
            &mut vec![card(at, "quiet"), card(at - 70000, "expired")],
            false,
            true,
            true,
            at
        ));
        assert!(tasks.update_waits_at(
            &mut vec![card(at, "live"), card(at, "live"), card(at, "gone")],
            false,
            true,
            false,
            at
        ));
        assert_eq!(tasks.main.len(), 2);
        assert!(tasks.dismiss_wait(2));
        assert!(!tasks.dismiss_wait(2));
        assert!(!tasks.update_waits_at(&mut vec![card(at, "gone")], false, true, true, at));
        assert_eq!(tasks.main.len(), 1);
        assert!(!tasks.update_waits_at(&mut vec![], false, true, true, at + 100000));
        assert!(tasks.main.is_empty());
        assert_eq!(tasks.waits.items.len(), 1);
        tasks.retain_instances(&[]);
        assert!(tasks.waits.items.is_empty());
    }
}
