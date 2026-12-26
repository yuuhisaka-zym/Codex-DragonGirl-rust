//! Incremental session tailer and in-memory task estimates. No dialogue, command
//! lines or tool output are kept in the task cache or sent to the WebView.
use chrono::{DateTime, Local, NaiveDate, Utc};
use chrono_tz::Tz;
use notify::{RecommendedWatcher, RecursiveMode, Watcher};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{mpsc, LazyLock},
    time::{Duration, Instant, SystemTime},
};

#[path = "desktop_waits.rs"]
mod desktop_waits;

const MAX_LINE_BYTES: u64 = 2 * 1024 * 1024;
const TASK_IDLE_MS: i64 = 30 * 60 * 1000;
const MAX_SAFE_INTEGER: i64 = 9_007_199_254_740_991;

fn now() -> i64 {
    Utc::now().timestamp_millis()
}
fn stamp(v: &Value) -> Option<i64> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|d| d.timestamp_millis())
}
fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

// Shared between notice delivery and asynchronous settlement. Keep the raw
// session and turn identifiers in the native process.
pub(crate) fn turn_key(task: &Value) -> String {
    use std::fmt::Write;

    let id = if text(&task["turn"]).is_empty() {
        &task["time"]
    } else {
        &task["turn"]
    };
    let key = json!([task["home"], task["thread"], id]).to_string();
    let mut tag = String::with_capacity(64);
    for byte in Sha256::digest(key.as_bytes()) {
        let _ = write!(tag, "{byte:02x}");
    }
    tag
}

fn coding(p: &Value) -> bool {
    if !matches!(text(&p["type"]), "function_call" | "custom_tool_call") {
        return false;
    }
    match text(&p["name"]).rsplit('.').next().unwrap_or_default() {
        "apply_patch" | "edit_file" | "write_file" | "replace_in_file" => true,
        "exec" | "exec_command" | "shell" | "shell_command" | "run_command" => {
            static CODE: LazyLock<regex::Regex> = LazyLock::new(|| {
                regex::Regex::new(r"(?i)\b(apply_patch|writeFileSync|writeFile|Set-Content|pytest|tsc|msbuild|cmake|gcc|cargo|dotnet|javac|make|go\s+(test|build)|node\s+--(test|check)|(?:npm|pnpm|yarn)(?:\.cmd)?\s+(?:run\s+)?(?:test|build|check|lint))\b|[\w/-]+\.(?:[cm]?[jt]sx?|py|go|rs|cpp|cs|java|vue|css|html|sql|ps1|swift)\b").unwrap()
            });
            CODE.is_match(p["input"].as_str().unwrap_or_else(|| text(&p["arguments"])))
        }
        _ => false,
    }
}

#[derive(Default, Clone, Copy)]
struct Usage(i64, i64, i64);
impl Usage {
    fn read(v: &Value) -> Self {
        let get = |k: &str| {
            v[k].as_i64()
                .filter(|n| (0..=MAX_SAFE_INTEGER).contains(n))
                .unwrap_or(0)
        };
        Self(
            get("input_tokens"),
            get("output_tokens"),
            get("cached_input_tokens"),
        )
    }
    fn valid(self) -> bool {
        self.0 >= self.2
            && self.2 >= 0
            && self.1 >= 0
            && (1..=MAX_SAFE_INTEGER).contains(&self.0.saturating_add(self.1))
    }
    fn diff(self, base: Self) -> Option<Value> {
        let delta = Self(self.0 - base.0, self.1 - base.1, self.2 - base.2);
        delta
            .valid()
            .then(|| json!({ "input":delta.0,"output":delta.1,"cached":delta.2 }))
    }
}

#[derive(Default)]
struct Context {
    thread: String,
    // Only short-lived call IDs for explicit, asynchronous questions.
    questions: HashMap<String, i64>,
    sub: bool,
    parent: bool,
    created: i64,
    boundary: Option<i64>,
    turn: String,
    started: i64,
    finished: bool,
    recoverable: bool,
    collect_requests: bool,
    coding: bool,
    partial: bool,
    baseline: Option<Usage>,
    total: Option<Usage>,
    native: Option<Usage>,
    requests: HashMap<String, Usage>,
}
impl Context {
    fn inherited(&self, event: &Value, time: i64) -> bool {
        self.parent && time < self.created
            || self
                .boundary
                .zip(event["ordinal"].as_i64())
                .is_some_and(|(b, n)| n < b)
    }
    fn usage(&self) -> Value {
        self.native
            .and_then(|u| u.diff(Usage::default()))
            .or_else(|| self.total?.diff(self.baseline?))
            .or_else(|| {
                self.requests
                    .values()
                    .fold(Usage::default(), |a, b| {
                        Usage(
                            a.0.saturating_add(b.0),
                            a.1.saturating_add(b.1),
                            a.2.saturating_add(b.2),
                        )
                    })
                    .diff(Usage::default())
            })
            .unwrap_or_default()
    }
    fn parse(&mut self, event: &Value, home: &str) -> Option<Value> {
        let p = &event["payload"];
        let kind = text(&event["type"]);
        if kind == "session_meta" {
            if self.thread.is_empty() {
                self.thread = ["id", "thread_id", "session_id"]
                    .iter()
                    .map(|key| text(&p[*key]))
                    .find(|id| !id.is_empty())
                    .unwrap_or_default()
                    .to_owned();
                self.parent = !text(&p["parent_thread_id"]).is_empty()
                    || !text(&p["forked_from_id"]).is_empty();
                self.sub = p["source"].is_object() || p["source"].is_array();
                self.created = stamp(&p["timestamp"])
                    .or_else(|| stamp(&event["timestamp"]))
                    .unwrap_or(0);
                self.boundary = p["subagent_history_start_ordinal"].as_i64();
            }
            return None;
        }
        if self.thread.is_empty() {
            return None;
        }
        let time = stamp(&event["timestamp"])?;
        let what = text(&p["type"]);
        let turn = text(&p["turn_id"]);
        let inherited = self.inherited(event, time);
        if kind == "event_msg" && what == "token_count" {
            let raw = &p["info"]["total_token_usage"];
            if raw.is_object() {
                let next = Usage::read(raw);
                if self.total.is_some_and(|u| next.0 + next.1 < u.0 + u.1) {
                    self.baseline = None
                }
                self.total = Some(next);
            }
        }
        if inherited {
            return None;
        }
        if self.parent
            && !self.sub
            && kind == "event_msg"
            && matches!(what, "task_started" | "task_complete" | "turn_aborted")
        {
            let occurred = p["completed_at"]
                .as_i64()
                .or_else(|| p["started_at"].as_i64())
                .unwrap_or(0);
            // Codex copies the parent's interruption when a side chat forks.
            // Only the bare marker in the creation second is inherited. The
            // side chat's own later interruption may also lack a duration.
            let copied = what == "turn_aborted"
                && p["reason"] == "interrupted"
                && p["completed_at"].is_null()
                && p["duration_ms"].is_null()
                && p["error"].is_null();
            let created = self.created / 1000;
            if occurred > 0 && (occurred < created || occurred == created && copied) {
                return None;
            }
        }
        let start = kind == "event_msg" && what == "task_started";
        // Validate the source before a native record can change the current
        // turn. A late record from another thread must not reset its counters.
        if kind == "token_usage_record"
            && (self.sub
                || p["thread_id"]
                    .as_str()
                    .is_some_and(|t| !t.is_empty() && t != self.thread)
                || (!turn.is_empty()
                    && !self.turn.is_empty()
                    && !self.finished
                    && turn != self.turn))
        {
            return None;
        }
        if (start
            || kind == "turn_context"
            || (kind == "token_usage_record" && (self.turn.is_empty() || self.finished)))
            && !turn.is_empty()
            && self.turn != turn
        {
            self.baseline = if kind == "token_usage_record" {
                None
            } else {
                self.total.or_else(|| {
                    (self.turn.is_empty()
                        && !self.partial
                        && !self.parent
                        && !self.sub
                        && self.boundary.is_none())
                    .then(Usage::default)
                })
            };
            self.turn = turn.to_owned();
            self.questions.clear();
            self.started = 0;
            self.finished = false;
            self.recoverable = false;
            self.collect_requests = kind != "token_usage_record" || !self.partial;
            self.coding = false;
            self.requests.clear();
            self.native = None;
        }
        if start && turn.is_empty() {
            // A start without an ID is not the previous turn.
            self.turn.clear();
            self.questions.clear();
            self.finished = false;
            self.baseline = None;
            self.native = None;
            self.requests.clear();
            self.recoverable = false;
            self.started = 0;
            self.coding = false;
            return None;
        }
        if start && self.started == 0 {
            self.started = time;
            self.recoverable = true;
        }
        let mut status = "progress";
        let mut terminal = false;
        let mut usage = Value::Null;
        if start {
            status = "start"
        } else if kind == "response_item" {
            if self.finished || self.sub || self.turn.is_empty() || !coding(p) {
                return None;
            }
            self.coding = true;
        } else if kind == "token_usage_record" {
            if self.turn.is_empty() {
                return None;
            }
            let full = Usage::read(&p["turn_token_usage"]);
            if full.valid() {
                if self
                    .native
                    .is_none_or(|old| old.0 + old.1 <= full.0 + full.1)
                {
                    self.native = Some(full)
                }
                self.requests.clear();
            } else if self.native.is_none() && p["usage"].is_object() && self.collect_requests {
                let request = Usage::read(&p["usage"]);
                if request.valid() {
                    let key = match text(&p["response_id"]) {
                        "" => format!("record:{}", event["ordinal"].as_i64().unwrap_or(time)),
                        id => format!("response:{id}"),
                    };
                    self.requests.insert(key, request);
                }
            }
        } else if kind == "event_msg" {
            match what {
                "task_complete" | "task_failed" | "turn_aborted" | "error" => {
                    terminal = what != "error";
                    status = match what {
                        "task_complete" => "complete",
                        "turn_aborted" => "cancelled",
                        _ => "error",
                    };
                    // An old turn can finish after a new one starts. Do not
                    // give it the current token counters or stop the new timer.
                    if !turn.is_empty() && !self.turn.is_empty() && self.turn != turn {
                        return Some(json!({"thread":self.thread,"turn":turn,"home":home,
                            "source":if self.sub{"子代理"}else{"主任务"},"time":time,
                            "status":status,"terminal":terminal}));
                    }
                    if self.turn.is_empty() {
                        self.turn = turn.to_owned()
                    }
                    if self.finished && !terminal {
                        return None;
                    }
                    // A later completion may supersede a failure or carry a
                    // better token snapshot. Select the winner per poll.
                    self.recoverable = false;
                    self.finished |= matches!(what, "task_complete" | "turn_aborted");
                    if status == "complete" && !self.sub {
                        usage = self.usage()
                    }
                }
                "token_count" => {}
                _ => return None,
            }
        } else {
            return None;
        }
        if (self.turn.is_empty() || self.sub || self.finished)
            && matches!(status, "start" | "progress")
        {
            return None;
        }
        Some(
            json!({"thread":self.thread,"turn":self.turn,"home":home,"source":if self.sub{"子代理"}else{"主任务"},"time":time,"status":status,"coding":self.coding,"terminal":terminal,"turnUsage":usage,"started":self.started}),
        )
    }
}

#[derive(Default)]
struct FileState {
    len: u64,
    offset: u64,
    created: Option<SystemTime>,
    modified: Option<SystemTime>,
    context: Option<Box<Context>>,
    recent: Option<Instant>,
    oversize: bool,
}
fn each_line(
    file: &mut File,
    start: u64,
    end: u64,
    oversize: &mut bool,
    approvals: bool,
    mut f: impl FnMut(&Value) -> bool,
) -> io::Result<u64> {
    file.seek(SeekFrom::Start(start))?;
    let mut reader = BufReader::with_capacity(65536, file.take(end - start));
    let mut pos = start;
    let mut buf = Vec::new();
    loop {
        buf.clear();
        let n = reader
            .by_ref()
            .take(MAX_LINE_BYTES)
            .read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        if buf.last() != Some(&b'\n') {
            if n as u64 == MAX_LINE_BYTES {
                pos += n as u64;
                *oversize = true;
                continue;
            }
            break;
        }
        pos += n as u64;
        if std::mem::take(oversize) {
            continue;
        }
        let Ok(line) = std::str::from_utf8(&buf) else {
            continue;
        };
        if !desktop_waits::session_candidate(line, approvals)
            && ![
                "\"session_meta\"",
                "\"turn_context\"",
                "\"task_started\"",
                "\"task_complete\"",
                "\"turn_aborted\"",
                "\"task_failed\"",
                "\"error\"",
                "\"token_usage_record\"",
                "\"token_count\"",
                "\"function_call\"",
                "\"custom_tool_call\"",
            ]
            .iter()
            .any(|s| line.contains(s))
        {
            continue;
        }
        if let Ok(event) = serde_json::from_str(line) {
            if !f(&event) {
                break;
            }
        }
    }
    Ok(pos)
}
// Many recent sessions may be subagents of a single large task. Count only
// main sessions toward the history budget and never replay their old events.
fn main_session(path: &Path, len: u64) -> bool {
    let Ok(mut file) = File::open(path) else {
        return false;
    };
    let mut main = false;
    let _ = each_line(
        &mut file,
        0,
        len.min(256 * 1024),
        &mut false,
        false,
        |event| {
            if event["type"] == "session_meta" {
                let source = &event["payload"]["source"];
                main = !source.is_object() && !source.is_array();
                return false;
            }
            true
        },
    );
    main
}

fn files(root: &Path, out: &mut Vec<(PathBuf, fs::Metadata)>, depth: usize) {
    if depth > 12 {
        return;
    }
    let Ok(entries) = fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(m) = entry.metadata() else { continue };
        if m.is_symlink() {
            continue;
        }
        let path = entry.path();
        if m.is_dir() {
            files(&path, out, depth + 1)
        } else if m.is_file() && path.extension().is_some_and(|e| e == "jsonl") {
            // Windows directory enumeration can cache the length until the writer closes.
            // Get the current size from a shared handle so open sessions are visible.
            if let Ok(fresh) = File::open(&path).and_then(|f| f.metadata()) {
                out.push((path, fresh));
            }
        }
    }
}

#[derive(Default)]
struct Folder {
    approvals: desktop_waits::Approvals,
    items: HashMap<PathBuf, FileState>,
    retry: HashSet<PathBuf>,
    directories: HashMap<PathBuf, (Option<SystemTime>, SystemTime)>,
    watched: bool,
    scanned: Option<Instant>,
}

impl Folder {
    // ReadDirectoryChangesW can miss a create even while registered. Check
    // only the session root and the local dates surrounding midnight. A
    // changed directory is enumerated once, never recursively on this path.
    fn recent_files(&mut self, root: &Path, today: NaiveDate, paths: &mut HashSet<PathBuf>) {
        let mut previous = std::mem::take(&mut self.directories);
        let mut dirs = vec![root.to_owned()];
        for date in [today.pred_opt(), Some(today), today.succ_opt()]
            .into_iter()
            .flatten()
        {
            let mut dir = root.to_owned();
            let valid = ["%Y", "%m", "%d"].iter().all(|part| {
                dir.push(date.format(part).to_string());
                fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && !m.is_symlink())
            });
            if valid {
                dirs.push(dir);
            }
        }
        for dir in dirs {
            let Ok(meta) = fs::symlink_metadata(&dir) else {
                continue;
            };
            if !meta.is_dir() || meta.is_symlink() {
                continue;
            }
            let stamp = meta.modified().ok().map(|m| (meta.created().ok(), m));
            if stamp.is_none() || previous.remove(&dir) != stamp {
                let Ok(entries) = fs::read_dir(&dir) else {
                    continue;
                };
                let mut success = true;
                for entry in entries {
                    let Ok(entry) = entry else {
                        success = false;
                        continue;
                    };
                    let path = entry.path();
                    if path.extension().is_some_and(|s| s == "jsonl") {
                        paths.insert(path);
                    }
                }
                if !success {
                    continue;
                }
            }
            if let Some(stamp) = stamp {
                self.directories.insert(dir, stamp);
            }
        }
    }

    fn inspect(
        &mut self,
        file: PathBuf,
        meta: fs::Metadata,
        home: &str,
        since: i64,
        history: bool,
        out: &mut Vec<Value>,
    ) -> io::Result<()> {
        let size = meta.len();
        let stamp = meta.modified().ok();
        let creation = meta.created().ok();
        let old = self.items.entry(file.clone()).or_default();
        if old.modified == stamp && old.created == creation && old.len == size {
            return Ok(());
        }
        if old.created != creation || size <= old.len {
            *old = FileState::default()
        }
        let mut input = File::open(&file)?;
        let pos = old.offset;
        if old.context.is_none() {
            let mut ctx = Context::default();
            let from = pos.saturating_sub(128 * 1024);
            // The 3 MiB history budget and the 128 KiB context window can
            // independently cut through the first JSON row. Recover identity
            // only; delivery below must still start at the saved offset.
            let header = |input: &mut File, ctx: &mut Context| {
                each_line(input, 0, size.min(MAX_LINE_BYTES), &mut false, false, |e| {
                    if e["type"] == "session_meta" {
                        ctx.parse(e, home);
                    }
                    ctx.thread.is_empty()
                })
            };
            if from > 0 {
                ctx.partial = true;
                header(&mut input, &mut ctx)?;
            }
            if pos > 0 {
                each_line(&mut input, from, pos, &mut false, false, |e| {
                    ctx.parse(e, home);
                    true
                })?;
                if from == 0 && ctx.thread.is_empty() {
                    header(&mut input, &mut ctx)?;
                }
            }
            old.context = Some(Box::new(ctx));
        }
        let ctx = old.context.as_mut().unwrap();
        old.offset = each_line(
            &mut input,
            pos,
            size,
            &mut old.oversize,
            !self.approvals.is_empty(),
            |e| {
                desktop_waits::session_events(e, ctx, home, &self.approvals, since, out);
                if let Some(mut event) = ctx.parse(e, home) {
                    let duration = e["payload"]["duration_ms"].as_i64().filter(|ms| *ms > 0);
                    let root = &e["payload"]["root_turn_id"];
                    let time = event["time"].as_i64().unwrap_or(0);
                    if time >= since {
                        // A fresh tool/token signal for a still-open, pre-launch
                        // turn can restore its clock. Historical rows alone cannot.
                        // Never replay its initial gesture or bill a synthetic start.
                        if event["status"] == "progress"
                            && ctx.recoverable
                            && (1..since).contains(&ctx.started)
                            && time - ctx.started <= TASK_IDLE_MS
                            && (e["type"] == "response_item"
                                || e["payload"]["info"]["total_token_usage"].is_object()
                                || e["payload"]["turn_token_usage"].is_object()
                                || e["payload"]["usage"].is_object())
                        {
                            event["resume"] = json!(true);
                        }
                        out.push(event)
                    } else if history
                        && event["status"] == "complete"
                        && (duration.is_some() || event["started"].as_i64().unwrap_or(0) > 0)
                        && (root.is_null() || root == &event["turn"])
                        && event["source"] == "主任务"
                    {
                        event["status"] = json!("history");
                        event["duration"] = json!(duration);
                        out.push(event)
                    }
                }
                true
            },
        )?;
        old.created = creation;
        old.modified = stamp;
        old.len = size;
        old.recent = Some(Instant::now());
        Ok(())
    }
}

pub struct Tailer {
    desktop: desktop_waits::Reader,
    approvals: HashMap<String, desktop_waits::Approvals>,
    folders: HashMap<PathBuf, Folder>,
    watcher: Option<RecommendedWatcher>,
    changes: mpsc::Receiver<PathBuf>,
    since: i64,
    next: Instant,
}
impl Tailer {
    pub fn new(since: i64) -> Self {
        let (tx, changes) = mpsc::sync_channel(1024);
        let watcher = notify::recommended_watcher(move |ev: notify::Result<notify::Event>| {
            if let Ok(event) = ev {
                for path in event.paths {
                    if path.extension().is_some_and(|s| s == "jsonl") {
                        let _ = tx.try_send(path);
                    }
                }
            }
        })
        .ok();
        Self {
            desktop: desktop_waits::Reader::new(since),
            approvals: HashMap::new(),
            folders: HashMap::new(),
            watcher,
            changes,
            since,
            next: Instant::now(),
        }
    }
    pub fn poll(&mut self, instances: &[Value], period: u64, resume: bool) -> Vec<Value> {
        let roots: HashMap<_, _> = instances
            .iter()
            .filter_map(|i| {
                Some((
                    Path::new(i["home"].as_str()?).join("sessions"),
                    i["id"].as_str()?,
                ))
            })
            .collect();
        self.folders.retain(|path, folder| {
            if roots.contains_key(path) {
                return true;
            }
            if let Some(w) = self.watcher.as_mut().filter(|_| folder.watched) {
                let _ = w.unwatch(path);
            }
            false
        });
        let changes: HashSet<_> = self.changes.try_iter().take(1024).collect();
        let recent = Instant::now() >= self.next;
        if recent {
            self.next = Instant::now() + Duration::from_secs(period.max(1))
        }
        // Read dispatches before the corresponding answers in the same poll.
        let mut out = if recent || resume {
            self.desktop.scan(instances, now())
        } else {
            vec![]
        };
        for wait in &out {
            desktop_waits::track(&mut self.approvals, wait);
        }
        for (root, id) in roots {
            let folder = self.folders.entry(root.clone()).or_default();
            folder.approvals = self.approvals.remove(id).unwrap_or_default();
            if !folder.watched && (recent || folder.scanned.is_none()) {
                folder.watched = self
                    .watcher
                    .as_mut()
                    .is_some_and(|w| w.watch(&root, RecursiveMode::Recursive).is_ok());
            }
            let initial = folder.scanned.is_none();
            if resume
                || folder.scanned.is_none_or(|t| {
                    t.elapsed() >= Duration::from_secs(if folder.watched { 60 } else { period })
                })
            {
                let mut all = vec![];
                files(&root, &mut all, 0);
                let seen: HashSet<_> = all.iter().map(|(p, _)| p).collect();
                folder.items.retain(|p, _| seen.contains(p));
                if initial {
                    all.sort_unstable_by_key(|(_, m)| std::cmp::Reverse(m.modified().ok()));
                }
                let mut budget = 60 * 1024 * 1024u64;
                let mut sampled = 0;
                for (i, (path, meta)) in all.into_iter().enumerate() {
                    let history = initial
                        && i < 160
                        && sampled < 20
                        && budget > 0
                        && main_session(&path, meta.len());
                    if history {
                        sampled += 1;
                    }
                    let len = meta.len();
                    let old = meta
                        .modified()
                        .ok()
                        .is_some_and(|t| DateTime::<Utc>::from(t).timestamp_millis() < self.since);
                    if initial && old {
                        let tail = if history {
                            len.min(3 * 1024 * 1024).min(budget)
                        } else {
                            0
                        };
                        budget -= tail;
                        folder.items.insert(
                            path.clone(),
                            FileState {
                                len: len - tail,
                                offset: len - tail,
                                created: meta.created().ok(),
                                modified: meta.modified().ok(),
                                ..Default::default()
                            },
                        );
                        if tail == 0 {
                            if i < 24 {
                                if let Some(item) = folder.items.get_mut(&path) {
                                    item.recent = Some(Instant::now());
                                }
                            }
                            continue;
                        }
                    }
                    if folder
                        .inspect(path.clone(), meta, id, self.since, history, &mut out)
                        .is_err()
                    {
                        folder.retry.insert(path);
                    }
                }
                folder.scanned = Some(Instant::now());
            }
            let mut paths: HashSet<_> = changes
                .iter()
                .filter(|p| p.starts_with(&root))
                .cloned()
                .collect();
            let retries = std::mem::take(&mut folder.retry);
            paths.extend(retries.iter().cloned());
            if recent {
                if !initial {
                    folder.recent_files(&root, Local::now().date_naive(), &mut paths);
                }
                for (path, fs) in &mut folder.items {
                    if fs
                        .recent
                        .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
                    {
                        paths.insert(path.clone());
                    } else {
                        fs.context = None;
                    }
                }
            }
            for path in paths {
                let result = fs::symlink_metadata(&path).and_then(|meta| {
                    if !meta.is_file() {
                        return Ok(());
                    }
                    let current = File::open(&path)?.metadata()?;
                    folder.inspect(path.clone(), current, id, self.since, false, &mut out)
                });
                if result.is_err() && !retries.contains(&path) {
                    folder.retry.insert(path);
                }
            }
        }
        desktop_waits::bind_waits(&mut out, instances);
        out.sort_by_key(|v| v["time"].as_i64());
        out
    }
}

struct Active {
    turn: String,
    started: i64,
    last: i64,
    coding: bool,
    checked: bool,
    prayer: bool,
    // A hidden or restored turn can have no pose but still needs its own
    // stable ordering key when several starts have the same timestamp.
    arrival: u64,
    pose_seq: u64,
}
#[derive(Default)]
pub struct Tasks {
    waits: desktop_waits::Pending,
    active: HashMap<(String, String), Active>,
    status: HashMap<String, (String, i64)>,
    history: HashMap<String, VecDeque<(i64, bool)>>,
    seen: HashSet<String>,
    order: VecDeque<String>,
    seq: u64,
    main: VecDeque<Value>,
    subs: VecDeque<Value>,
    available: i64,
    was_sub: bool,
}
impl Tasks {
    // Called on account reconfiguration. Keep deduplication keys so re-adding
    // a folder cannot replay already delivered notices or billing boundaries.
    pub fn retain_instances(&mut self, instances: &[Value]) {
        let known = |id: &str| instances.iter().any(|i| i["id"] == id);
        self.waits.retain_instances(instances);
        self.active.retain(|(id, _), _| known(id));
        self.status.retain(|id, _| known(id));
        self.history.retain(|id, _| known(id));
        self.main.retain(|n| known(text(&n["home"])));
        self.subs.retain(|n| known(text(&n["home"])));
    }

    fn first(&mut self, tag: String) -> bool {
        if !self.seen.insert(tag.clone()) {
            return false;
        }
        self.order.push_back(tag);
        if self.order.len() > 8192 {
            self.seen.remove(&self.order.pop_front().unwrap());
        }
        true
    }

    fn remember(&mut self, id: &str, duration: i64, coding: bool) {
        if !(1..86400000).contains(&duration) {
            return;
        }
        let past = self.history.entry(id.to_owned()).or_default();
        past.push_back((duration, coding));
        if past.len() > 256 {
            past.pop_front();
        }
    }
    pub fn update(
        &mut self,
        events: Vec<Value>,
        silent: bool,
        sub: bool,
    ) -> (Vec<Value>, Vec<Value>) {
        let (mut starts, mut ends) = (vec![], vec![]);
        // The monitor delivers a single outcome per turn, but billing must
        // still see a later terminal event even if a prior error was shown.
        let mut results = HashMap::<String, usize>::new();
        let mut terminals = HashMap::<String, usize>::new();
        for (index, row) in events.iter().enumerate() {
            let status = text(&row["status"]);
            if !matches!(status, "error" | "cancelled" | "complete")
                || !(row["source"] == "主任务" || row["source"] == "子代理" && status == "complete")
            {
                continue;
            }
            let key = turn_key(row);
            if row["source"] == "主任务"
                && row["terminal"] == true
                && (status == "complete" || !terminals.contains_key(&key))
            {
                terminals.insert(key.clone(), index);
            }
            let winner = results.entry(key).or_insert(index);
            let prior = &events[*winner];
            if status == "complete"
                && (prior["status"] == "error"
                    || (prior["status"] == "complete"
                        && !row["turnUsage"].is_null()
                        && prior["turnUsage"].is_null()))
            {
                *winner = index;
            }
        }
        for (index, row) in events.into_iter().enumerate() {
            let id = text(&row["home"]);
            let thread = text(&row["thread"]);
            let turn = text(&row["turn"]);
            let key = (id.to_owned(), thread.to_owned());
            let status = text(&row["status"]);
            let time = row["time"].as_i64().unwrap_or(0);
            let main = row["source"] == "主任务";
            if status == "history" {
                if !self.first(format!("history:{}", turn_key(&row))) {
                    continue;
                }
                self.remember(
                    id,
                    row["duration"]
                        .as_i64()
                        .unwrap_or_else(|| time - row["started"].as_i64().unwrap_or(time)),
                    row["coding"] == true,
                );
                continue;
            }
            let resume = status == "progress" && row["resume"] == true;
            if status == "progress" {
                if let Some(t) = self.active.get_mut(&key).filter(|t| t.turn == turn) {
                    t.coding |= row["coding"] == true;
                    t.last = t.last.max(time);
                    continue;
                }
                if !resume || self.active.contains_key(&key) {
                    continue;
                }
            }
            if status == "start" || resume {
                let started = if resume {
                    row["started"].as_i64().unwrap_or(0)
                } else {
                    time
                };
                let tag = turn_key(&row);
                if main
                    && !turn.is_empty()
                    && !self.seen.contains(&tag)
                    && self.first(format!("start:{tag}"))
                    && self
                        .active
                        .get(&key)
                        .is_none_or(|t| t.started <= started && t.turn != turn)
                {
                    self.seq += 1;
                    self.active.insert(
                        key,
                        Active {
                            turn: turn.to_owned(),
                            started,
                            last: time,
                            coding: resume && row["coding"] == true,
                            checked: resume,
                            prayer: false,
                            arrival: self.seq,
                            pose_seq: if resume || silent { 0 } else { self.seq },
                        },
                    );
                    self.status.remove(id);
                    if !resume {
                        starts.push(row);
                    }
                }
                continue;
            }
            let tag = turn_key(&row);
            if terminals.get(&tag) == Some(&index) && self.first(format!("end:{tag}")) {
                ends.push(row.clone());
            }
            if results.get(&tag) != Some(&index) || !self.first(tag.clone()) {
                continue;
            }
            if main {
                if self.active.get(&key).is_some_and(|t| t.turn == turn) {
                    let t = self.active.remove(&key).unwrap();
                    if status == "complete" {
                        self.remember(id, time - t.started, t.coding)
                    }
                }
                if self.status.get(id).is_none_or(|(_, last)| *last <= time) {
                    self.status.insert(id.to_owned(), (status.to_owned(), time));
                }
                if !silent {
                    let sound = match status {
                        "error" => Some("error"),
                        "complete" if row["muteCompletion"] == true => None,
                        _ => Some("complete"),
                    };
                    self.main.push_back(json!({"home":id,"turnKey":tag,
                        "event":sound,"dialogueKind":status,
                        "expression":match status{"complete"=>"happy","cancelled"=>"white-eyes",_=>"sad"},"turnUsage":row["turnUsage"]}));
                }
            } else if sub && !silent && status == "complete" {
                self.subs
                    .push_back(json!({"home":id,"event":"complete","text":"子代理完成"}))
            }
        }
        (starts, ends)
    }
    pub fn apply_relay(&mut self, update: &Value) {
        if let Some(notice) = self.main.iter_mut().find(|v| {
            v["dialogueKind"] == "complete"
                && v["home"] == update["home"]
                && v["turnKey"] == update["turnKey"]
        }) {
            notice["relay"] = update["relay"].clone();
        }
    }

    pub fn notice(&mut self, silent: bool, sub: bool) -> Option<Value> {
        if !sub || silent {
            self.subs.clear()
        }
        if silent {
            self.main.clear();
            return None;
        }
        let now = now();
        if self.available > now && (!self.was_sub || self.main.is_empty()) {
            return None;
        }
        self.was_sub = self.main.is_empty();
        let item = self.main.pop_front().or_else(|| self.subs.pop_front())?;
        if let Some(id) = item["waitId"].as_u64() {
            self.waits.mark_announced(id);
        }
        self.available = now + 1750;
        Some(item)
    }
    pub fn status(&self, id: &str, log: &Value) -> String {
        if self.active.keys().any(|(home, _)| home == id) {
            return "working".into();
        }
        if let Some((s, time)) = self.status.get(id).filter(|(_, t)| now() - t < 600000) {
            if *time >= log["lastAt"].as_i64().unwrap_or(0) || log["taskState"] == "working" {
                return s.clone();
            }
        }
        if now() - log["lastAt"].as_i64().unwrap_or(0) < 600000 {
            return log["taskState"].as_str().unwrap_or("unknown").to_owned();
        }
        "unknown".into()
    }
    pub fn tick(&mut self, silent: bool, selected: &str) -> bool {
        self.advance(now(), silent, selected, || rand::random::<f64>() < 0.25)
    }
    fn advance(
        &mut self,
        now: i64,
        silent: bool,
        selected: &str,
        mut win: impl FnMut() -> bool,
    ) -> bool {
        let old = self.active.len();
        self.active.retain(|_, t| now - t.last <= TASK_IDLE_MS);
        let current = self.current(selected).map(|t| t.arrival);
        for ((home, _), t) in &mut self.active {
            let visible = !silent && home == selected;
            if !visible {
                // The account still has an active clock, but switching to it
                // later must not replay a start gesture or an old prayer.
                t.pose_seq = 0;
                t.prayer = false;
            }
            if t.coding && !t.checked && now - t.started > 60_000 {
                t.checked = true;
                if visible && win() && current == Some(t.arrival) {
                    self.seq += 1;
                    t.pose_seq = self.seq;
                    t.prayer = true;
                }
            }
        }
        old > 0
    }
    fn current(&self, id: &str) -> Option<&Active> {
        self.active
            .iter()
            .filter(|((h, _), _)| h == id)
            .max_by_key(|(_, task)| (task.started, task.arrival))
            .map(|(_, task)| task)
    }
    pub fn runtime(&self, id: &str, tz: Tz, quiet: bool) -> Value {
        self.at(id, tz, quiet, now())
    }
    fn at(&self, id: &str, tz: Tz, quiet: bool, now: i64) -> Value {
        let Some(t) = self.current(id) else {
            return json!({"active":false,"poseSeq":0,"prayer":false,"taskTime":"","elapsed":null,"remaining":null});
        };
        let elapsed = (now - t.started).max(0);
        let past = self
            .history
            .get(id)
            .into_iter()
            .flatten()
            .filter(|(d, _)| *d > elapsed);
        let similar = past
            .clone()
            .filter(|(_, code)| *code == t.coding)
            .take(5)
            .count()
            == 5;
        let mut pool: Vec<_> = past
            .filter(|(_, code)| !similar || *code == t.coding)
            .map(|(d, _)| *d - elapsed)
            .collect();
        let n = pool.len();
        // Only the middle one or two survivors are needed for the median.
        let remaining = (n >= 3).then(|| {
            let (lower, mid, _) = pool.select_nth_unstable(n / 2);
            if n.is_multiple_of(2) {
                (*mid + *lower.iter().max().unwrap()) / 2
            } else {
                *mid
            }
        });
        let duration = |ms: i64| format!("{:02}:{:02}", ms / 60000, ms / 1000 % 60);
        let time = if let Some(left) = remaining {
            let left = ((left + 2500) / 5000 * 5000).max(5000);
            let end = DateTime::from_timestamp_millis(now + left)
                .unwrap_or_default()
                .with_timezone(&tz);
            format!(
                "已用 {} · 预计还需 {}\n约 {} 完成",
                duration(elapsed),
                duration(left),
                end.format("%H:%M")
            )
        } else {
            format!("已用 {} · 估算中", duration(elapsed))
        };
        json!({"active":true,"elapsed":elapsed,"remaining":remaining,"taskTime":time,"prayer":t.prayer&&!quiet,"poseSeq":t.pose_seq})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watcher_estimates_appended_turn_without_replaying_old_notices() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sessions");
        fs::create_dir_all(&root).unwrap();
        let mut file = File::create(root.join("synthetic.jsonl")).unwrap();
        let instances = [json!({"id":"demo","home":dir.path()})];
        let write = |file: &mut File, at: i64, kind: &str, p: Value| {
            writeln!(file,"{}",json!({"timestamp":DateTime::from_timestamp_millis(at).unwrap().to_rfc3339(),"type":kind,"payload":p})).unwrap();
            file.flush().unwrap();
        };
        let begin = now() - 200000;
        write(&mut file, begin, "session_meta", json!({"id":"test"}));
        for n in 1..=4 {
            write(
                &mut file,
                begin + n * 1000,
                "event_msg",
                json!({"type":"task_started","turn_id":format!("old-{n}")}),
            );
            write(
                &mut file,
                begin + n * 1000 + 500,
                "event_msg",
                json!({"type":"task_complete","turn_id":format!("old-{n}"),"duration_ms":10000*n}),
            );
        }
        let mut tailer = Tailer::new(now());
        let mut tasks = Tasks::default();
        let before = tailer.poll(&instances, 2, false);
        assert_eq!(before.len(), 4);
        tasks.update(before, false, false);
        assert!(tasks.notice(false, false).is_none());
        let start = now();
        write(
            &mut file,
            start,
            "event_msg",
            json!({"type":"task_started","turn_id":"live"}),
        );
        let mut read = || {
            for _ in 0..100 {
                let events = tailer.poll(&instances, 2, false);
                if !events.is_empty() {
                    return events;
                }
                std::thread::sleep(Duration::from_millis(35));
            }
            panic!("missed session append")
        };
        assert_eq!(tasks.update(read(), false, false).0.len(), 1);
        assert_eq!(
            tasks.at("demo", chrono_tz::UTC, false, start + 1000)["remaining"],
            24000
        );
        write(
            &mut file,
            start + 1000,
            "event_msg",
            json!({"type":"task_complete","turn_id":"live"}),
        );
        assert_eq!(tasks.update(read(), false, false).1.len(), 1);
        assert_eq!(tasks.notice(false, false).unwrap()["expression"], "happy");
        assert!(tailer.poll(&instances, 2, true).is_empty());
    }

    #[test]
    #[ignore = "reads only task metadata from recent local Codex logs"]
    fn current_history_provides_estimate_without_replaying_notices() {
        let home = std::env::var_os("CODEX_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
            .unwrap_or_else(|| {
                PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join(".codex")
            });
        let mut tailer = Tailer::new(now());
        let mut t = Tasks::default();
        let started = Instant::now();
        let rows = tailer.poll(&[json!({"id":"demo","home":home})], 2, false);
        let history = rows
            .into_iter()
            .filter(|r| r["status"] == "history")
            .collect();
        t.update(history, false, false);
        assert!(t.notice(false, false).is_none());
        let count = t.history.get("demo").map_or(0, VecDeque::len);
        t.update(vec![sample("start", 1000)], false, false);
        let result = t.at("demo", chrono_tz::UTC, false, 2000);
        println!(
            "Usable history samples: {count}. Elapsed: {} ms. Estimate available: {}",
            started.elapsed().as_millis(),
            result["remaining"].is_number()
        );
        assert!(count > 0);
    }

    fn sample(status: &str, time: i64) -> Value {
        json!({"home":"demo","thread":"x","turn":"t","time":time,"status":status,"source":"主任务","coding":true,"terminal":true})
    }

    #[test]
    fn ignores_copied_parent_interruption_but_accepts_genuine_side_chat_cancellation() {
        let created = now() / 1000;
        let stamp = DateTime::from_timestamp(created, 100_000_000)
            .unwrap()
            .to_rfc3339();
        let mut ctx = Context::default();
        ctx.parse(
            &json!({"type":"session_meta","timestamp":stamp,
            "payload":{"id":"side","forked_from_id":"parent","timestamp":stamp}}),
            "demo",
        );
        let interruption = |second| {
            json!({"type":"event_msg","timestamp":stamp,
            "payload":{"type":"turn_aborted","turn_id":"t","reason":"interrupted","started_at":second}})
        };
        assert!(ctx.parse(&interruption(created - 1), "demo").is_none());
        assert!(ctx.parse(&interruption(created), "demo").is_none());
        let mut own = interruption(created);
        own["payload"]["completed_at"] = json!(created);
        assert_eq!(ctx.parse(&own, "demo").unwrap()["status"], "cancelled");
        let later = ctx.parse(&interruption(created + 1), "demo").unwrap();
        assert_eq!(later["status"], "cancelled");
        assert_eq!(later["terminal"], true);
    }

    #[test]
    fn short_logs_are_found_after_silent_watcher_loss_even_across_midnight() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("sessions");
        fs::create_dir_all(&root).unwrap();
        let instances = [json!({"id":"demo","home":dir.path()})];
        let mut tailer = Tailer::new(now() - 1_000);
        // Simulate a working registration but suppress all notifications.
        tailer.watcher = None;
        assert!(tailer.poll(&instances, 2, false).is_empty());
        tailer.folders.get_mut(&root).unwrap().watched = true;
        tailer.next = Instant::now();
        assert!(tailer.poll(&instances, 2, false).is_empty());
        let scanned = tailer.folders[&root].scanned;
        let date = Local::now().date_naive();
        let mut paths = vec![root.clone()];
        for d in [date.pred_opt().unwrap(), date, date.succ_opt().unwrap()] {
            paths.push(root.join(d.format("%Y/%m/%d").to_string()));
        }
        for (i, path) in paths.iter().enumerate() {
            fs::create_dir_all(path).unwrap();
            let at = Utc::now().to_rfc3339();
            let meta = json!({"timestamp":at,"type":"session_meta","payload":{"id":format!("thread-{i}")}});
            let done = json!({"timestamp":at,"type":"event_msg","payload":{"type":"task_complete","turn_id":"t"}});
            fs::write(path.join("short.jsonl"), format!("{meta}\n{done}\n")).unwrap();
        }
        tailer.next = Instant::now();
        let events = tailer.poll(&instances, 2, false);
        assert_eq!(events.len(), paths.len());
        assert!(events.iter().all(|e| e["status"] == "complete"));
        assert_eq!(tailer.folders[&root].scanned, scanned);
        tailer.next = Instant::now();
        assert!(tailer.poll(&instances, 2, false).is_empty());
    }

    #[test]
    fn completion_supersedes_error_and_prefers_the_snapshot_in_one_batch() {
        for kind in ["error", "task_failed"] {
            let mut ctx = Context {
                thread: "x".to_owned(),
                ..Default::default()
            };
            let at = Utc::now().to_rfc3339();
            let mut events = vec![];
            for (event, p) in [
                ("event_msg", json!({"type":"task_started","turn_id":"t"})),
                ("event_msg", json!({"type":kind,"turn_id":"t"})),
                ("event_msg", json!({"type":"task_complete","turn_id":"t"})),
                (
                    "token_usage_record",
                    json!({"turn_id":"t","turn_token_usage":{"input_tokens":84,"output_tokens":16}}),
                ),
                ("event_msg", json!({"type":"task_complete","turn_id":"t"})),
            ] {
                let e = json!({"type":event,"timestamp":at,"payload":p});
                events.extend(ctx.parse(&e, "demo"));
            }
            let mut tasks = Tasks::default();
            let (starts, ends) = tasks.update(events, false, false);
            assert_eq!((starts.len(), ends.len()), (1, 1));
            assert_eq!(ends[0]["status"], "complete");
            assert_eq!(tasks.status("demo", &Value::Null), "complete");
            let notice = tasks.notice(false, false).unwrap();
            assert_eq!(notice["dialogueKind"], "complete");
            assert_eq!(
                notice["turnUsage"],
                json!({"input":84,"output":16,"cached":0})
            );
            assert_eq!(notice["turnKey"], turn_key(&ends[0]));
            assert!(tasks.main.is_empty());
        }
    }

    #[test]
    fn provisional_error_stops_timer_and_later_billing_does_not_replay() {
        let at = now();
        let mut error = sample("error", at);
        error["terminal"] = json!(false);
        let mut tasks = Tasks::default();
        let (_, ends) = tasks.update(
            vec![
                sample("start", at - 65_000),
                sample("progress", at - 1),
                error,
            ],
            false,
            false,
        );
        assert!(ends.is_empty());
        assert_eq!(tasks.notice(false, false).unwrap()["dialogueKind"], "error");
        assert_eq!(
            tasks.status("demo", &json!({"taskState":"working","lastAt":at})),
            "error"
        );
        assert_eq!(
            tasks.runtime("demo", chrono_tz::UTC, false)["active"],
            false
        );
        tasks.advance(at + 60_000, false, "demo", || {
            panic!("error should stop prayer")
        });
        let (starts, ends) = tasks.update(
            vec![sample("start", at - 65_000), sample("complete", at + 1)],
            false,
            false,
        );
        assert!(starts.is_empty());
        assert_eq!(ends.len(), 1);
        assert!(tasks.main.is_empty() && tasks.active.is_empty());
    }

    #[test]
    fn queued_notices_receive_only_their_own_cost_and_silent_events_stay_consumed() {
        let mut tasks = Tasks::default();
        let a = sample("complete", 20);
        let mut b = sample("complete", 21);
        b["thread"] = json!("b");
        let mut child = sample("complete", 22);
        child["thread"] = json!("c");
        child["source"] = json!("子代理");
        tasks.update(vec![child.clone(), a.clone(), b.clone()], false, true);
        let patch = json!({"home":"demo","turnKey":turn_key(&b),"relay":{"type":"sub2api"}});
        tasks.apply_relay(&patch);
        assert!(tasks.notice(false, true).unwrap()["relay"].is_null());
        tasks.available = 0;
        assert_eq!(tasks.notice(false, true).unwrap()["relay"], patch["relay"]);
        tasks.available = 0;
        assert_eq!(tasks.notice(false, true).unwrap()["text"], "子代理完成");
        let mut hidden = sample("complete", 23);
        hidden["turn"] = json!("silent");
        tasks.update(vec![hidden.clone()], true, true);
        tasks.update(vec![child, a, b, hidden], false, true);
        assert!(tasks.main.is_empty() && tasks.subs.is_empty());
    }

    #[test]
    fn prayer_is_monotonic_once_and_estimates_use_survivors() {
        let mut tasks = Tasks::default();
        for d in [100, 30000, 81000, 91000, 101000] {
            tasks.remember("demo", d, true)
        }
        tasks.update(
            vec![sample("start", 1000), sample("progress", 5010)],
            false,
            false,
        );
        let state = |t: &Tasks| t.at("demo", chrono_tz::UTC, false, 62000);
        assert_eq!(state(&tasks)["remaining"], 30000);
        assert_eq!(state(&tasks)["poseSeq"], 1);
        tasks.advance(62000, false, "demo", || true);
        let winner = state(&tasks);
        assert_eq!(winner["poseSeq"], 2);
        assert_eq!(winner["prayer"], true);
        tasks.update(vec![sample("start", 1000)], false, false);
        tasks.advance(63000, false, "demo", || panic!("draw repeated"));
        assert_eq!(state(&tasks), winner);
        let (_, ends) = tasks.update(
            vec![sample("complete", 67000), sample("complete", 67000)],
            false,
            false,
        );
        assert_eq!(ends.len(), 1);
        assert_eq!(state(&tasks)["active"], false);
        assert!(tasks.notice(false, false).is_some());
        assert!(tasks.main.is_empty());
    }
    #[test]
    fn current_follows_arrival_for_equal_timestamps_and_never_replays_a_hidden_prayer() {
        let mut tasks = Tasks::default();
        let other = |status: &str, time| {
            let mut row = sample(status, time);
            row["thread"] = json!("y");
            row["turn"] = json!("parallel");
            row
        };
        tasks.update(
            vec![
                sample("start", 1000),
                sample("progress", 2000),
                other("start", 1000),
            ],
            false,
            false,
        );
        assert_eq!(tasks.current("demo").unwrap().turn, "parallel");
        let mut draws = 0;
        tasks.advance(62_000, false, "demo", || {
            draws += 1;
            true
        });
        assert_eq!(draws, 1);
        assert_eq!(tasks.current("demo").unwrap().turn, "parallel");
        tasks.update(vec![other("complete", 63_000)], false, false);
        tasks.advance(64_000, false, "demo", || {
            panic!("the hidden draw has been consumed")
        });
        let state = tasks.at("demo", chrono_tz::UTC, false, 64_000);
        assert_eq!(state["poseSeq"], 1);
        assert_eq!(state["prayer"], false);
        assert_eq!(state["elapsed"], 63_000);
    }

    #[test]
    fn switching_accounts_and_leaving_quiet_mode_never_replays_poses() {
        let mut tasks = Tasks::default();
        tasks.update(
            vec![sample("start", 1_000), sample("progress", 2_000)],
            false,
            false,
        );
        tasks.advance(3_000, false, "other", || true);
        let first = tasks.at("demo", chrono_tz::UTC, false, 3_000);
        assert_eq!(first["active"], true);
        assert_eq!(first["poseSeq"], 0);
        tasks.advance(62_000, false, "other", || true);
        tasks.advance(63_000, false, "demo", || {
            panic!("hidden draw already consumed")
        });
        let returned = tasks.at("demo", chrono_tz::UTC, false, 63_000);
        assert_eq!(returned["elapsed"], 62_000);
        assert_eq!(returned["prayer"], false);
        assert_eq!(returned["poseSeq"], 0);

        let mut quiet = Tasks::default();
        quiet.update(
            vec![sample("start", 1_000), sample("progress", 2_000)],
            true,
            false,
        );
        quiet.advance(62_000, true, "demo", || true);
        quiet.advance(63_000, false, "demo", || {
            panic!("quiet draw already consumed")
        });
        assert_eq!(
            quiet.at("demo", chrono_tz::UTC, false, 63_000)["poseSeq"],
            0
        );
    }

    #[test]
    fn hidden_and_restored_tasks_keep_distinct_order_after_poses_are_cleared() {
        let mut tasks = Tasks::default();
        let recovered = |name: &str| {
            let mut row = sample("progress", 2_000);
            row["resume"] = json!(true);
            row["started"] = json!(1_000);
            row["thread"] = json!(name);
            row["turn"] = json!(name);
            row
        };
        tasks.update(vec![recovered("z"), recovered("a")], false, false);
        tasks.advance(3_000, false, "other", || true);
        assert_eq!(tasks.current("demo").unwrap().turn, "a");
        let mut fresh = sample("start", 1_000);
        fresh["thread"] = json!("fresh");
        tasks.update(vec![fresh], false, false);
        let mut progress = sample("progress", 4_000);
        progress["thread"] = json!("fresh");
        tasks.update(vec![progress], false, false);
        tasks.advance(5_000, false, "other", || true);
        tasks.advance(62_000, false, "demo", || true);
        assert_eq!(tasks.current("demo").unwrap().turn, "t");
        assert_eq!(
            tasks.at("demo", chrono_tz::UTC, false, 62_000)["prayer"],
            true
        );
        assert_eq!(tasks.active.values().filter(|t| t.prayer).count(), 1);
    }

    #[test]
    fn stale_start_and_end_cannot_displace_newer_task_state() {
        let at = now();
        let mut tasks = Tasks::default();
        let late = |status: &str| {
            let mut row = sample(status, at - 10_000);
            row["turn"] = json!("delayed");
            row
        };
        tasks.update(vec![sample("start", at - 1000)], false, false);
        tasks.update(vec![late("start")], false, false);
        assert_eq!(tasks.current("demo").unwrap().turn, "t");
        tasks.update(vec![sample("complete", at)], false, false);
        tasks.update(vec![late("error")], false, false);
        assert_eq!(tasks.status("demo", &Value::Null), "complete");
        assert_eq!(tasks.history["demo"].len(), 1);
    }

    #[test]
    fn restored_task_needs_live_evidence_and_never_replays_start_or_billing() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("resume.jsonl");
        let mut file = File::create(&path).unwrap();
        let since = 1_800_000_000_000;
        let entry = |ms, kind: &str, payload: Value| {
            let timestamp = DateTime::from_timestamp_millis(ms).unwrap().to_rfc3339();
            json!({"type":kind,"timestamp":timestamp,"payload":payload})
        };
        let start = entry(
            since - 90_000,
            "event_msg",
            json!({"type":"task_started","turn_id":"active"}),
        );
        let meta = entry(since - 100_000, "session_meta", json!({"id":"x"}));
        writeln!(file, "{meta}\n{start}").unwrap();
        let mut folder = Folder::default();
        let mut read = || {
            let mut rows = Vec::new();
            folder
                .inspect(
                    path.clone(),
                    fs::metadata(&path).unwrap(),
                    "demo",
                    since,
                    true,
                    &mut rows,
                )
                .unwrap();
            rows
        };
        let mut tasks = Tasks::default();
        assert!(read().is_empty());
        let write_code = |file: &mut File, at| {
            let code = entry(
                at,
                "response_item",
                json!({"type":"function_call","name":"apply_patch"}),
            );
            writeln!(file, "{code}").unwrap();
        };
        write_code(&mut file, since + 1000);
        let (starts, ends) = tasks.update(read(), false, false);
        assert!(starts.is_empty() && ends.is_empty());
        tasks.advance(since + 1500, false, "demo", || {
            panic!("restored task should not pray")
        });
        let restored = tasks.at("demo", chrono_tz::UTC, false, since + 2000);
        assert_eq!(restored["elapsed"], 92_000);
        assert_eq!(restored["poseSeq"], 0);
        assert_eq!(restored["prayer"], false);
        assert!(tasks.notice(false, false).is_none());
        let done = entry(
            since + 3000,
            "event_msg",
            json!({"type":"task_complete","turn_id":"active"}),
        );
        writeln!(file, "{done}").unwrap();
        write_code(&mut file, since + 4000);
        let (starts, ends) = tasks.update(read(), false, false);
        assert!(starts.is_empty());
        assert_eq!(ends.len(), 1);
        assert!(tasks.active.is_empty());
        assert_eq!(tasks.history["demo"][0], (93_000, true));
        assert_eq!(
            tasks.notice(false, false).unwrap()["dialogueKind"],
            "complete"
        );
        assert!(tasks.main.is_empty());
    }

    #[test]
    fn stale_closed_and_failed_turns_do_not_resume_from_late_tokens() {
        let dir = tempfile::tempdir().unwrap();
        let since = 1_800_000_000_000;
        let row = |at, payload: Value| {
            let timestamp = DateTime::from_timestamp_millis(at).unwrap().to_rfc3339();
            json!({"type":"event_msg","timestamp":timestamp,"payload":payload}).to_string()
        };
        for state in [
            "stale",
            "task_failed",
            "error",
            "turn_aborted",
            "task_complete",
        ] {
            let path = dir.path().join(format!("{state}.jsonl"));
            let mut lines = vec![json!({"type":"session_meta","payload":{"id":"x"}}).to_string()];
            let age = if state == "stale" {
                TASK_IDLE_MS + 1
            } else {
                120_000
            };
            lines.push(row(
                since - age,
                json!({"type":"task_started","turn_id":"t"}),
            ));
            if state != "stale" {
                lines.push(row(since - 1000, json!({"type":state,"turn_id":"t"})));
            }
            lines.push(row(
                since + 1,
                json!({"type":"token_count","info":{"total_token_usage":{"input_tokens":40}}}),
            ));
            fs::write(&path, lines.join("\n") + "\n").unwrap();
            let mut out = vec![];
            Folder::default()
                .inspect(
                    path.clone(),
                    fs::metadata(&path).unwrap(),
                    "demo",
                    since,
                    false,
                    &mut out,
                )
                .unwrap();
            let mut tasks = Tasks::default();
            tasks.update(out, false, false);
            assert!(tasks.active.is_empty() && tasks.main.is_empty(), "{state}");
        }
    }

    #[test]
    fn pruning_homes_preserves_other_tasks_and_consumed_notices() {
        let mut tasks = Tasks::default();
        let mut archived = sample("complete", 1234);
        archived["home"] = json!("removed");
        let mut child = archived.clone();
        child["thread"] = json!("child");
        child["source"] = json!("子代理");
        let mut running = archived.clone();
        running["thread"] = json!("running");
        running["status"] = json!("start");
        tasks.update(
            vec![
                archived.clone(),
                child.clone(),
                running,
                sample("start", 1500),
            ],
            false,
            true,
        );
        tasks.remember("removed", 15_000, true);
        tasks.retain_instances(&[json!({"id":"demo"})]);
        assert_eq!(tasks.active.len(), 1);
        assert!(tasks.current("demo").is_some());
        assert!(tasks.status.is_empty() && tasks.history.is_empty());
        tasks.update(vec![archived, child], false, true);
        assert!(tasks.notice(false, true).is_none());
    }

    #[test]
    fn partial_turn_records_do_not_mix_sources_or_overwrite_valid_usage() {
        let mut ctx = Context {
            partial: true,
            ..Default::default()
        };
        let event = |kind: &str, payload: Value| json!({"type":kind,"timestamp":"2026-01-01T00:00:00Z","ordinal":7,"payload":payload});
        ctx.parse(
            &event("session_meta", json!({"id":"","thread_id":"x"})),
            "demo",
        );
        ctx.parse(
            &event(
                "token_usage_record",
                json!({"thread_id":"other","turn_id":"bad","usage":{"input_tokens":500}}),
            ),
            "demo",
        );
        assert!(ctx.turn.is_empty());
        ctx.parse(&event("turn_context", json!({"turn_id":"t"})), "demo");
        for (response, input, cached) in [("7", 12, 3), ("7", 12, 3), ("7", 2, 3), ("", 30, 4)] {
            ctx.parse(
                &event(
                    "token_usage_record",
                    json!({"turn_id":"t","response_id":response,
                "usage":{"input_tokens":input,"cached_input_tokens":cached}}),
                ),
                "demo",
            );
        }
        let done = ctx
            .parse(&event("event_msg", json!({"type":"task_complete"})), "demo")
            .unwrap();
        assert_eq!(done["turnUsage"], json!({"input":42,"output":0,"cached":7}));
        assert!(Usage(MAX_SAFE_INTEGER, 1, 0)
            .diff(Usage::default())
            .is_none());
        assert!(Usage(i64::MAX, i64::MAX, 0)
            .diff(Usage::default())
            .is_none());
    }

    #[test]
    fn tail_cut_in_session_header_still_recovers_thread() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("old.jsonl");
        let mut file = File::create(&path).unwrap();
        let header =
            json!({"type":"session_meta","payload":{"id":"original","padding":"x".repeat(512)}});
        writeln!(file, "{header}").unwrap();
        let offset = 128 * 1024 + 32;
        let rest = offset - file.metadata().unwrap().len();
        writeln!(file, "{}", " ".repeat(rest as usize - 1)).unwrap();
        let old = file.metadata().unwrap();
        let mut folder = Folder::default();
        folder.items.insert(
            path.clone(),
            FileState {
                len: offset,
                offset,
                created: old.created().ok(),
                modified: old.modified().ok(),
                ..Default::default()
            },
        );
        let done = json!({"type":"event_msg","timestamp":"2026-01-01T00:00:00Z",
            "payload":{"type":"task_complete","turn_id":"t"}});
        writeln!(file, "{done}").unwrap();
        let mut rows = Vec::new();
        folder
            .inspect(
                path.clone(),
                file.metadata().unwrap(),
                "demo",
                0,
                false,
                &mut rows,
            )
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0]["thread"], "original");
    }

    #[test]
    fn startup_history_cut_inside_first_row_keeps_live_events_without_replay() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cut.jsonl");
        let mut file = File::create(&path).unwrap();
        let header =
            json!({"type":"session_meta","payload":{"id":"original","padding":"x".repeat(512)}});
        let row = |stamp: &str, turn: &str| {
            json!({
                "type":"event_msg","timestamp":stamp,
                "payload":{"type":"task_complete","turn_id":turn,"duration_ms":5000}
            })
        };
        writeln!(file, "{header}").unwrap();
        writeln!(file, "{}", row("2026-01-01T00:00:00Z", "old")).unwrap();
        let tail = 3 * 1024 * 1024_u64;
        let pad = tail + 32 - file.metadata().unwrap().len();
        writeln!(file, "{}", " ".repeat(pad as usize - 1)).unwrap();
        let old = file.metadata().unwrap();
        let offset = old.len() - tail;
        assert_eq!(offset, 32);
        let mut folder = Folder::default();
        folder.items.insert(
            path.clone(),
            FileState {
                len: offset,
                offset,
                created: old.created().ok(),
                modified: old.modified().ok(),
                ..Default::default()
            },
        );
        let since = stamp(&json!("2026-01-01T00:00:30Z")).unwrap();
        let mut inspect = |history| {
            let mut rows = Vec::new();
            folder
                .inspect(
                    path.clone(),
                    fs::metadata(&path).unwrap(),
                    "demo",
                    since,
                    history,
                    &mut rows,
                )
                .unwrap();
            rows
        };
        let history = inspect(true);
        assert_eq!(history.len(), 1);
        assert_eq!(history[0]["status"], "history");
        assert!(inspect(false).is_empty());
        writeln!(file, "{}", row("2026-01-01T00:01:00Z", "live")).unwrap();
        let live = inspect(false);
        assert_eq!(live.len(), 1);
        assert_eq!(live[0]["thread"], "original");
        assert_eq!(live[0]["turn"], "live");
        assert_eq!(live[0]["status"], "complete");
        assert!(inspect(false).is_empty());
    }

    #[test]
    fn estimate_uses_recent_surviving_samples_and_even_median() {
        let mut tasks = Tasks::default();
        tasks.update(
            vec![sample("start", 1000), sample("progress", 2000)],
            false,
            false,
        );
        for d in [54000, 35000, 29000, 74000, 25000, 52000] {
            tasks.remember("demo", d, true);
        }
        for _ in 0..20 {
            tasks.remember("demo", 200_000, false);
            tasks.remember("demo", 5000, true);
        }
        // 6 coding survivors at 10s. Median duration is (35s + 52s)/2.
        assert_eq!(
            tasks.at("demo", chrono_tz::UTC, false, 11_000)["remaining"],
            33_500
        );
        // Four coding survivors at 30s. Select all 24 surviving samples.
        assert_eq!(
            tasks.at("demo", chrono_tz::UTC, false, 31_000)["remaining"],
            170_000
        );
    }

    #[test]
    fn incremental_log_half_line_and_native_totals() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("task.jsonl");
        let mut f = File::create(&file).unwrap();
        let mut folder = Folder::default();
        let mut out = Vec::new();
        let event = |kind: &str, p: Value| json!({"type":kind,"timestamp":"2026-01-01T00:00:00Z","payload":p});
        writeln!(f, "{}", event("session_meta", json!({"id":"x"}))).unwrap();
        write!(
            f,
            "{}",
            event("event_msg", json!({"type":"task_started","turn_id":"t"}))
        )
        .unwrap();
        let inspect = |folder: &mut Folder, out: &mut Vec<Value>| {
            folder
                .inspect(
                    file.clone(),
                    fs::metadata(&file).unwrap(),
                    "demo",
                    0,
                    false,
                    out,
                )
                .unwrap()
        };
        inspect(&mut folder, &mut out);
        assert!(out.is_empty());
        writeln!(f).unwrap();
        writeln!(
            f,
            "{}",
            event(
                "response_item",
                json!({"type":"function_call","name":"apply_patch"})
            )
        )
        .unwrap();
        writeln!(f,"{}",event("token_usage_record",json!({"turn_id":"t","turn_token_usage":{"input_tokens":43,"cached_input_tokens":3,"output_tokens":20}}))).unwrap();
        writeln!(
            f,
            "{}",
            event("event_msg", json!({"type":"task_complete","turn_id":"t"}))
        )
        .unwrap();
        inspect(&mut folder, &mut out);
        inspect(&mut folder, &mut out);
        assert_eq!(out.len(), 4);
        assert_eq!(out[1]["coding"], true);
        assert_eq!(
            out[3]["turnUsage"],
            json!({"input":43,"cached":3,"output":20})
        );
    }
}
