//! Account discovery and polling are independent of ledger indexing. The
//! dashboard receives sanitized public observations, never CLI envelopes.
mod quota;
mod rpc;

use crate::storage;
use chrono::Utc;
pub use quota::{apply_log, normalize_quota};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

const DEMO_ID: &str = "synthetic-account";

#[derive(Default)]
struct AccountReply {
    account: Value,
    quota: Value,
    daily: Value,
    unavailable: bool,
    error: Option<&'static str>,
}

fn digest(s: &str) -> String {
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(s.as_bytes()) {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

pub fn home_id(home: &str) -> String {
    digest(home)[..20].to_owned()
}

// Match fs.realpath on Windows: the path itself is also the original JS cache key.
fn real_home(path: &Path) -> Option<String> {
    if !path.is_absolute() {
        return None;
    }
    let path = fs::canonicalize(path).ok()?;
    if !path.is_dir() {
        return None;
    }
    let raw = path.to_str()?;
    Some(if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{unc}")
    } else {
        raw.strip_prefix(r"\\?\").unwrap_or(raw).to_owned()
    })
}

fn host_path(host: &Value) -> Option<&Path> {
    let file = Path::new(host["appPath"].as_str()?);
    let name = file.file_name()?.to_str()?;
    (file.is_absolute()
        && (name.eq_ignore_ascii_case("codex.exe") || name.eq_ignore_ascii_case("chatgpt.exe")))
    .then_some(file)
}

fn profile_list(
    profile: &Path,
    configured: Option<&Path>,
    settings: &Value,
    fixture: bool,
    processes: &[(u32, String)],
) -> Vec<Value> {
    let mut candidates = vec![(profile.join(".codex"), "默认 Codex".to_string(), "默认目录")];
    if !fixture {
        if let Some(path) = configured {
            candidates.push((path.to_path_buf(), "当前 Codex".to_string(), "环境变量"));
        }
        let cockpit = profile.join(".cockpit_tools");
        let registry = storage::read(&cockpit.join("codex_instances.json"));
        for item in registry["instances"].as_array().into_iter().flatten() {
            if let Some(path) = item["userDataDir"]
                .as_str()
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
            {
                let name = item["name"]
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Codex 实例");
                candidates.push((path, name.chars().take(60).collect(), "Cockpit"));
            }
        }
        let mut folders: Vec<_> = fs::read_dir(cockpit.join("instances/codex"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|f| f.is_dir()))
            .collect();
        folders.sort_by_key(|e| e.file_name());
        for entry in folders {
            let name = entry
                .file_name()
                .to_string_lossy()
                .chars()
                .take(6)
                .collect::<String>();
            candidates.push((entry.path(), format!("Codex {name}"), "Cockpit"));
        }
        for path in settings["manualHomes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
        {
            let name = path
                .file_name()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_else(|| "Codex 实例".into());
            candidates.push((path, name, "手动添加"));
        }
        // Match real paths once per scan. A running app can be launched with
        // its own CODEX_HOME, including an alias of a registered directory.
        for (pid, home) in processes {
            candidates.push((PathBuf::from(home), format!("Codex · {pid}"), "运行实例"));
        }
    }
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (candidate, name, origin) in candidates {
        let Some(home) = real_home(&candidate) else {
            continue;
        };
        if settings["hiddenHomes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .any(|h| h.eq_ignore_ascii_case(&home))
            || !seen.insert(home.to_lowercase())
        {
            continue;
        }
        let alias = settings["aliases"][&home]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(&name);
        let pids: Vec<_> = processes
            .iter()
            .filter_map(|(pid, path)| path.eq_ignore_ascii_case(&home).then_some(*pid))
            .collect();
        out.push(
            json!({"home":home,"id":home_id(&home),"name":alias,"origin":origin,
            "pids":pids,"running":!pids.is_empty(),"frontmost":false}),
        );
    }
    out
}

/// Cached snapshots can predate the current CLI error mapping. Never include a
/// raw error body (proxy URLs, access tokens, etc.) in a diagnostic export.
pub fn diagnostic_error(error: &Value) -> Value {
    match error.as_str() {
        Some(
            rpc::LOGIN
            | rpc::LIMITED
            | rpc::GENERIC
            | rpc::UNAVAILABLE
            | "连接暂不可用，请检查该实例的代理或网络"
            | "当前 Codex 版本不支持这个查询"
            | "查询已取消"
            | "服务未返回有效额度",
        ) => error.clone(),
        _ if error.is_null() => Value::Null,
        _ => json!(rpc::GENERIC),
    }
}

fn restore(raw: &Value) -> Value {
    let mut row = json!({"loading":false});
    for k in [
        "quota",
        "quotaUnavailable",
        "identity",
        "attemptedAt",
        "failures",
        "retryMs",
    ] {
        if let Some(v) = raw.get(k) {
            row[k] = v.clone();
        }
    }
    // Older snapshots could include the entire proxy response as the error.
    row["error"] = diagnostic_error(&raw["error"]);
    if raw["account"].is_object() {
        row["account"] = json!({"type":raw["account"]["type"].as_str(),"planType":raw["account"]["planType"].as_str()});
    }
    if !row["quota"].is_null() && !row["quota"]["buckets"].is_array() {
        row["quota"] = Value::Null;
    }
    let recheck = row["error"] == rpc::LOGIN
        && (row["account"].is_null() || row["account"]["type"] == "apiKey");
    if row["error"] == rpc::LOGIN {
        row["identity"] = Value::Null;
        row["quota"] = Value::Null;
        if row.get("quotaUnavailable").is_none() && row["account"]["type"] == "apiKey" {
            row["error"] = Value::Null;
            row["quotaUnavailable"] = json!(true);
        }
    }
    if recheck
        || row["error"] == rpc::UNAVAILABLE
        || (row["error"] == rpc::GENERIC && row["quota"].is_null())
    {
        row["attemptedAt"] = json!(0);
        row["failures"] = json!(0);
    }
    row
}

fn demo_reading() -> AccountReply {
    let now = Utc::now().timestamp();
    AccountReply {
        account: json!({"type":"chatgpt","planType":"plus"}),
        quota: json!({"accountId":DEMO_ID, "rateLimits":{
            "primary":{"usedPercent":27,"windowDurationMins":300,"resetsAt":now+3600},
            "secondary":{"usedPercent":16,"windowDurationMins":10080,"resetsAt":now+86400}
        }}),
        daily: json!([{"startDate":Utc::now().date_naive().to_string(),"tokens":150}]),
        ..Default::default()
    }
}

fn due(row: &Value, now: i64, refresh_ms: u64, force: bool) -> bool {
    let attempted = row["attemptedAt"].as_i64().unwrap_or(0);
    // Successful snapshots are scheduled by the current preference. A stored
    // retry interval only applies to failures, including rate-limited reads.
    let wait = if row["error"].is_null() {
        refresh_ms
    } else {
        row["retryMs"]
            .as_u64()
            .filter(|n| *n > 0)
            .unwrap_or(refresh_ms)
    }
    .min(3_600_000);
    (force && row["error"] != rpc::LIMITED)
        || attempted > now.saturating_add(3_600_000)
        || now.saturating_sub(attempted) >= wait as i64
}

/// Both native account and API-source polls run on at most two workers.
/// Deliver observations on the caller's thread as they arrive. A slow
/// source cannot block the other worker from picking up another profile.
pub fn poll_two<T: Send, R: Send>(
    items: Vec<T>,
    run: impl Fn(T, &dyn Fn(R)) + Sync,
    mut receive: impl FnMut(R),
) {
    let workers = items.len().min(2);
    if workers == 0 {
        return;
    }
    let jobs = std::sync::Mutex::new(items.into_iter());
    thread::scope(|scope| {
        let (sender, replies) = std::sync::mpsc::sync_channel(workers);
        for _ in 0..workers {
            let sender = sender.clone();
            let jobs = &jobs;
            let run = &run;
            scope.spawn(move || loop {
                let next = jobs.lock().unwrap().next();
                let Some(job) = next else { break };
                run(job, &|value| {
                    let _ = sender.send(value);
                });
            });
        }
        drop(sender);
        for reply in replies {
            receive(reply);
        }
    });
}

#[derive(Clone)]
struct Discovery {
    checked: Instant,
    settings: Value,
    items: Vec<Value>,
    processes: Vec<(u32, String)>,
}

impl Discovery {
    fn reusable(&self, settings: &Value, processes: &[(u32, String)]) -> bool {
        self.checked.elapsed() < Duration::from_secs(5)
            && self.processes == processes
            && ["manualHomes", "hiddenHomes", "aliases"]
                .iter()
                .all(|key| self.settings[*key] == settings[*key])
    }
}

fn running_homes(host: &Value) -> Vec<(u32, String)> {
    let mut seen = HashSet::new();
    host["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let pid = u32::try_from(row["pid"].as_u64()?).ok()?;
            let home = row["home"].as_str()?;
            (pid != 0 && Path::new(home).is_absolute() && seen.insert(pid))
                .then(|| (pid, home.to_owned()))
        })
        .collect()
}

fn frontmost(item: &Value, host: &Value) -> bool {
    host["processes"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|row| {
            row["frontmost"] == true
                && item["pids"]
                    .as_array()
                    .is_some_and(|owners| owners.contains(&row["pid"]))
        })
}

#[derive(Clone)]
pub struct Accounts {
    dir: PathBuf,
    fixture: bool,
    readings: Map<String, Value>,
    alerts: Vec<String>,
    notices: Vec<Value>,
    discovery: Option<Discovery>,
    last_host: Option<PathBuf>,
    verified: Option<rpc::VerifiedCli>,
    stop: Arc<AtomicBool>,
    refresh_ms: u64,
    low: f64,
}

impl Accounts {
    pub fn new(dir: &Path, fixture: bool) -> Self {
        let saved = storage::read(&dir.join("snapshots.json"));
        let readings = saved["readings"]
            .as_object()
            .into_iter()
            .flatten()
            .filter(|(_, v)| v.is_object())
            .map(|(id, v)| (id.clone(), restore(v)))
            .collect();
        let alerts = saved["alerts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect();
        Self {
            dir: dir.to_path_buf(),
            fixture,
            readings,
            alerts,
            notices: vec![],
            discovery: None,
            last_host: None,
            verified: None,
            stop: Arc::new(AtomicBool::new(false)),
            refresh_ms: 45_000,
            low: 20.,
        }
    }

    // Stateless view for independent dashboard reads while the batch quota
    // worker owns the mutable account cache. Keep the CLI cancellation token.
    pub fn reader(&self) -> Self {
        Self {
            dir: self.dir.clone(),
            fixture: self.fixture,
            readings: Map::new(),
            alerts: vec![],
            notices: vec![],
            discovery: None,
            last_host: self.last_host.clone(),
            verified: self.verified.clone(),
            stop: self.stop.clone(),
            refresh_ms: self.refresh_ms,
            low: self.low,
        }
    }

    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Release)
    }

    pub fn invalidate_discovery(&mut self) {
        self.discovery = None;
    }

    fn note_host(&mut self, host: &Value) {
        if self.fixture {
            return;
        }
        if let Some(path) = host_path(host).filter(|p| self.last_host.as_deref() != Some(*p)) {
            self.last_host = Some(path.to_path_buf());
            self.verified = None;
            for reading in self.readings.values_mut() {
                if reading["error"] == rpc::UNAVAILABLE {
                    reading["attemptedAt"] = json!(0);
                }
            }
        }
    }

    fn scan_profiles(&self, settings: &Value, processes: Vec<(u32, String)>) -> Option<Discovery> {
        let (profile, configured) = if self.fixture {
            let p = self.dir.join("profile");
            let _ = fs::create_dir_all(p.join(".codex/sessions"));
            (p, None)
        } else {
            let p = env::var_os("USERPROFILE")
                .or_else(|| env::var_os("HOME"))
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())?;
            let custom = env::var_os("CODEX_HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute() && p.is_dir());
            (p, custom)
        };
        let canonical: Vec<_> = processes
            .iter()
            .filter_map(|(pid, home)| Some((*pid, real_home(Path::new(home))?)))
            .collect();
        let items = profile_list(
            &profile,
            configured.as_deref(),
            settings,
            self.fixture,
            &canonical,
        );
        Some(Discovery {
            items,
            processes,
            checked: Instant::now(),
            settings: json!({"manualHomes":settings["manualHomes"],"hiddenHomes":settings["hiddenHomes"],"aliases":settings["aliases"]}),
        })
    }

    pub fn discover(&mut self, settings: &Value, host: &Value) -> Vec<Value> {
        self.refresh_ms = (settings["refreshSeconds"]
            .as_f64()
            .unwrap_or(45.)
            .clamp(30., 3600.)
            * 1000.) as u64;
        self.low = settings["lowQuota"].as_f64().unwrap_or(20.).clamp(0., 100.);
        self.note_host(host);
        let processes = if self.fixture {
            vec![]
        } else {
            running_homes(host)
        };
        // Keep the original five-second directory scan cadence even when the
        // host focus or reading freshness changes several times per second.
        if !self
            .discovery
            .as_ref()
            .is_some_and(|d| d.reusable(settings, &processes))
        {
            self.discovery = self.scan_profiles(settings, processes);
        }
        let Some(discovery) = self.discovery.as_ref() else {
            return vec![];
        };
        let mut items = discovery.items.clone();
        let now = Utc::now().timestamp_millis();
        for item in &mut items {
            item["frontmost"] = json!(frontmost(item, host));
            let id = item["id"].as_str().unwrap();
            if let Some(obj) = self.readings.get(id).and_then(Value::as_object) {
                item.as_object_mut().unwrap().extend(obj.clone());
            }
            item["stale"] = json!(!quota::fresh(&item["quota"], now));
            item["loading"] = json!(false);
        }
        items
    }

    fn save(&self) {
        let value = json!({"readings":self.readings,"alerts":self.alerts});
        let _ = storage::write(&self.dir.join("snapshots.json"), &value);
    }

    pub fn take_notices(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.notices)
    }

    fn remember(&mut self, key: &str) -> bool {
        if self.alerts.iter().any(|s| s == key) {
            return false;
        }
        self.alerts.push(key.to_owned());
        if self.alerts.len() > 3000 {
            self.alerts.drain(..self.alerts.len() - 3000);
        }
        true
    }

    pub fn mark_alert(&mut self, key: &str) -> bool {
        if !self.remember(key) {
            return false;
        }
        self.save();
        true
    }

    fn check_quota(&mut self, id: &str, row: &Value, now: i64) {
        let quota = &row["quota"];
        if !quota::fresh(quota, now) || !row["error"].is_null() {
            return;
        }
        let scope = row["identity"].as_str().unwrap_or(id);
        for b in quota["buckets"].as_array().into_iter().flatten() {
            for w in b["windows"].as_array().into_iter().flatten() {
                let Some(remaining) = w["remaining"].as_f64() else {
                    continue;
                };
                let key = format!(
                    "{scope}:{}:{}:{}",
                    b["id"].as_str().unwrap_or("codex"),
                    w["id"].as_str().unwrap_or(""),
                    w["resetsAt"]
                );
                if remaining > self.low + 3. {
                    self.alerts.retain(|s| *s != key);
                } else if remaining <= self.low && self.remember(&key) {
                    let text = format!(
                        "{}剩余 {}%",
                        w["label"].as_str().unwrap_or("额度窗口"),
                        remaining.round()
                    );
                    self.notices
                        .push(json!({"event":"quota","text":text,"instanceId":id}));
                }
            }
        }
        for c in quota["resetCredits"]["details"]
            .as_array()
            .into_iter()
            .flatten()
        {
            if let Some(expiry) = c["expiresAt"]
                .as_i64()
                .filter(|v| *v > now && *v < now + 86400000)
            {
                if self.remember(&format!("credit:{scope}:{expiry}")) {
                    self.notices.push(json!({"event":"quota","text":"有重置卡将在 24 小时内到期","instanceId":id}));
                }
            }
        }
    }

    // Run on the account worker. Like the JS queue, at most two independent
    // profiles can query the CLI at once. Manual requests still obey 429 waits.
    pub fn refresh(&mut self, instances: &[Value], host: &Value, force: bool) -> Value {
        self.refresh_with_progress(instances, host, force, |_, _, _| {})
    }

    pub fn refresh_with_progress(
        &mut self,
        instances: &[Value],
        host: &Value,
        force: bool,
        mut progress: impl FnMut(&str, Value, Value),
    ) -> Value {
        self.note_host(host);
        let now = Utc::now().timestamp_millis();
        let targets: Vec<_> = instances
            .iter()
            .filter_map(|i| {
                let id = i["id"].as_str()?;
                let home = i["home"].as_str()?;
                if !Path::new(home).is_absolute() || id != home_id(home) {
                    return None;
                }
                due(
                    self.readings.get(id).unwrap_or(&Value::Null),
                    now,
                    self.refresh_ms,
                    force,
                )
                .then_some((id, home))
            })
            .collect();
        let mut success = 0;
        let mut failed = 0;
        let total = instances.len();
        let skipped = total - targets.len();
        let counts = |success: usize, failed: usize| json!({"total":total,"success":success,"failed":failed,"skipped":skipped});
        let fixture = self.fixture;
        let stop = self.stop.clone();
        let cli = if fixture || targets.is_empty() {
            Err(rpc::UNAVAILABLE)
        } else {
            rpc::locate(self.last_host.as_deref(), &mut self.verified, &stop)
        };
        let read = |home: &str| {
            if fixture {
                Ok(demo_reading())
            } else {
                cli.as_deref()
                    .map_err(|s| *s)
                    .and_then(|path| rpc::query(path, Path::new(home), false, &stop))
            }
        };
        if stop.load(Ordering::Acquire) {
            return counts(0, 0);
        }
        for &(id, _) in targets.iter().take(2) {
            progress(id, json!({"loading":true}), counts(0, 0));
        }
        poll_two(
            targets.into_iter().enumerate().collect(),
            |(index, (id, home)), send| {
                if !stop.load(Ordering::Acquire) {
                    if index >= 2 {
                        send((id, None));
                    }
                    send((id, Some(read(home))));
                }
            },
            |(id, result)| {
                if stop.load(Ordering::Acquire) {
                    return;
                }
                let Some(result) = result else {
                    progress(id, json!({"loading":true}), counts(success, failed));
                    return;
                };
                let now = Utc::now().timestamp_millis();
                let mut reading = quota::update(
                    self.readings.get(id).unwrap_or(&Value::Null),
                    result,
                    now,
                    self.refresh_ms,
                );
                if reading["error"].is_null() {
                    success += 1;
                } else {
                    failed += 1;
                }
                self.check_quota(id, &reading, now);
                self.readings.insert(id.to_string(), reading.clone());
                reading["stale"] = json!(!quota::fresh(&reading["quota"], now));
                progress(id, reading, counts(success, failed));
            },
        );
        if success + failed > 0 && !stop.load(Ordering::Acquire) {
            self.save();
        }
        counts(success, failed)
    }

    pub fn activity(
        &self,
        instances: &[Value],
        host: &Value,
        value: &Value,
    ) -> Result<Value, String> {
        let changed = json!({"error":"activity.changed"});
        let Some(identity) = value["identity"].as_str().filter(|s| !s.is_empty()) else {
            return Ok(changed);
        };
        let Some(i) = instances
            .iter()
            .find(|i| i["id"] == value["id"] && i["identity"] == identity)
        else {
            return Ok(changed);
        };
        let Some(id) = i["id"].as_str() else {
            return Ok(changed);
        };
        let Some(home) = i["home"].as_str() else {
            return Ok(changed);
        };
        // Instances come from the trusted State snapshot, never the request.
        // The RPC response is checked independently against the same identity.
        let row = i;
        if row["error"] == rpc::LOGIN {
            return Ok(changed);
        }
        if !Path::new(home).is_absolute() || home_id(home) != id {
            return Ok(changed);
        }
        if row["quotaUnavailable"] == true
            || row["account"]["type"] == "apiKey"
            || !row["quota"]["gatewayUsage"].is_null()
        {
            return Ok(json!({"error":"activity.unavailable"}));
        }
        let result = if self.fixture {
            Ok(demo_reading())
        } else {
            rpc::locate(
                host_path(host).or(self.last_host.as_deref()),
                &mut self.verified.clone(),
                &self.stop,
            )
            .and_then(|path| rpc::query(&path, Path::new(home), true, &self.stop))
        };
        let reply = match result {
            Ok(r) => r,
            Err(e) => return Ok(json!({"error":if e==rpc::LIMITED{"activity.rate-limit"}else{e}})),
        };
        if self.stop.load(Ordering::Acquire)
            || reply.quota["accountId"]
                .as_str()
                .filter(|s| !s.is_empty())
                .map(digest)
                .as_deref()
                != Some(identity)
        {
            return Ok(changed);
        }
        match quota::normalize_daily(&reply.daily) {
            Ok(days) => Ok(json!({"daily":days,"fetchedAt":Utc::now().timestamp_millis()})),
            Err(_) => Ok(json!({"error":rpc::GENERIC})),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cached_errors_are_classified_before_reaching_the_dashboard() {
        let row = restore(&json!({"error":"provider: private account and endpoint"}));
        assert_eq!(row["error"], rpc::GENERIC);
        assert_eq!(
            restore(&json!({"error":rpc::LIMITED}))["error"],
            rpc::LIMITED
        );
    }

    #[test]
    fn refresh_reports_live_results_and_respects_limited_accounts() {
        let tmp = tempfile::tempdir().unwrap();
        let mut a = Accounts::new(tmp.path(), true);
        let items: Vec<_> = ["first", "second", "third"]
            .iter()
            .map(|name| {
                let path = tmp.path().join(name);
                json!({"id":home_id(path.to_str().unwrap()),"home":path})
            })
            .collect();
        a.readings.insert(
            items[2]["id"].as_str().unwrap().to_owned(),
            json!({"error":rpc::LIMITED,"attemptedAt":Utc::now().timestamp_millis()}),
        );
        let mut updates = Vec::new();
        let result = a.refresh_with_progress(&items, &Value::Null, true, |id, row, counts| {
            updates.push((
                id.to_owned(),
                row["loading"].clone(),
                counts["success"].clone(),
            ));
        });
        assert_eq!(
            result,
            json!({"total":3,"success":2,"failed":0,"skipped":1})
        );
        assert_eq!(updates.len(), 4);
        assert_eq!(updates[0].1, true);
        assert_eq!(updates[1].1, true);
        assert_eq!(updates[2].1, false);
        assert_eq!(updates[2].2, 1);
        assert_eq!(updates[3].2, 2);
        assert_ne!(updates[2].0, updates[3].0);
    }

    #[test]
    fn discovery_keeps_original_hash_alias_and_visible_unique_homes() {
        assert_eq!(home_id("abc"), "ba7816bf8f01cfea4141");
        let tmp = tempfile::tempdir().unwrap();
        let profile = tmp.path();
        let first = profile.join(".codex");
        let second = profile.join(".cockpit_tools/instances/codex/sandbox");
        for p in [&first, &second] {
            fs::create_dir_all(p).unwrap();
        }
        storage::write(
            &profile.join(".cockpit_tools/codex_instances.json"),
            &json!({
              "instances":[{"name":"sandbox","userDataDir":second}]
            }),
        )
        .unwrap();
        let alias = real_home(&second).unwrap();
        let mut settings =
            json!({"manualHomes":[first,second,"relative"],"hiddenHomes":[real_home(&first)]});
        settings["aliases"][&alias] = json!("工作");
        let result = profile_list(profile, Some(&first), &settings, false, &[]);
        assert_eq!(result.len(), 1);
        assert_eq!(result[0]["home"], alias);
        assert_eq!(result[0]["name"], "工作");
        assert_eq!(result[0]["origin"], "Cockpit");
    }

    #[test]
    fn minimized_owners_stay_bound_and_foreground_switches_between_homes() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join(".codex");
        let b = tmp.path().join("自定义账号");
        for dir in [&a, &b] {
            fs::create_dir_all(dir).unwrap();
        }
        let a = real_home(&a).unwrap();
        let b = real_home(&b).unwrap();
        let mut host = json!({"pid":22,"processes":[
            {"pid":11,"home":a,"frontmost":false},
            {"pid":22,"home":b,"frontmost":true},
            {"pid":33,"home":b},
            {"pid":33,"home":b},
            {"pid":44,"home":"relative"},
            {"pid":0,"home":a},
            {"pid":55}
        ]});
        let rows = running_homes(&host);
        assert_eq!(rows.len(), 3);
        let items = profile_list(tmp.path(), None, &json!({}), false, &rows);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0]["pids"], json!([11]));
        assert_eq!(items[0]["running"], true);
        assert_eq!(items[1]["pids"], json!([22, 33]));
        assert_eq!(items[1]["origin"], "运行实例");
        assert!(!frontmost(&items[0], &host));
        assert!(frontmost(&items[1], &host));
        host["processes"][0]["frontmost"] = json!(true);
        host["processes"][1]["frontmost"] = json!(false);
        assert!(frontmost(&items[0], &host));
        assert!(!frontmost(&items[1], &host));
        assert_eq!(rows, running_homes(&host));
        let hidden = profile_list(tmp.path(), None, &json!({"hiddenHomes":[b]}), false, &rows);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0]["home"], a);
        // A lone host.pid is not evidence that the default profile owns it.
        assert!(running_homes(&json!({"pid":77,"frontmost":true})).is_empty());
        let mut demo = Accounts::new(tmp.path(), true);
        let fixture = demo.discover(&json!({}), &host);
        assert_eq!(fixture.len(), 1);
        assert_eq!(fixture[0]["running"], false);
    }

    #[test]
    fn fixture_roundtrip_never_uses_cli_and_persists_only_public_data() {
        let tmp = tempfile::tempdir().unwrap();
        let host = Value::Null;
        let settings = json!({"lowQuota":75});
        let mut accounts = Accounts::new(tmp.path(), true);
        let items = accounts.discover(&settings, &host);
        assert_eq!(items.len(), 1);
        assert!(tmp.path().join("profile/.codex/sessions").is_dir());
        assert_eq!(accounts.refresh(&items, &host, false)["success"], 1);
        assert_eq!(accounts.take_notices().len(), 1);
        assert!(accounts.mark_alert("budget:today"));
        let data = storage::read(&tmp.path().join("snapshots.json"));
        assert!(!data.to_string().contains(DEMO_ID));
        let mut accounts = Accounts::new(tmp.path(), true);
        assert!(!accounts.mark_alert("budget:today"));
        let items = accounts.discover(&settings, &host);
        assert_eq!(
            items[0]["quota"]["buckets"][0]["windows"][0]["remaining"],
            73.
        );
        assert_eq!(items[0]["identity"], digest(DEMO_ID));
        assert_eq!(items[0]["stale"], false);
        assert_eq!(accounts.refresh(&items, &host, false)["skipped"], 1);
        let hidden = json!({"hiddenHomes":[items[0]["home"]]});
        assert!(accounts.discover(&hidden, &host).is_empty());
        assert_eq!(accounts.discover(&settings, &host).len(), 1);
        let reader = accounts.reader();
        assert!(reader.readings.is_empty());
        let daily = reader.activity(&items, &host, &items[0]).unwrap();
        assert_eq!(
            daily["daily"].as_object().unwrap().values().next().unwrap(),
            150
        );
        let bad = json!({"id":items[0]["id"],"identity":"wrong"});
        assert_eq!(
            accounts.activity(&items, &host, &bad).unwrap()["error"],
            "activity.changed"
        );
        accounts.clone().cancel();
        assert_eq!(accounts.refresh(&items, &host, true)["success"], 0);
    }

    #[test]
    fn a_slow_profile_does_not_hold_up_the_next_one() {
        let (release, blocked) = std::sync::mpsc::channel();
        let blocked = std::sync::Mutex::new(blocked);
        let mut results = Vec::new();
        poll_two(
            vec![1, 2, 3],
            |id, send| {
                if id == 1 {
                    // The third job must be able to finish while 1 is waiting.
                    blocked
                        .lock()
                        .unwrap()
                        .recv_timeout(Duration::from_secs(3))
                        .unwrap();
                }
                send(id);
            },
            |id| {
                results.push(id);
                if id == 3 {
                    release.send(()).unwrap();
                }
            },
        );
        assert_eq!(results, [2, 3, 1]);
    }

    #[test]
    fn new_refresh_interval_takes_effect_without_overriding_error_backoff() {
        let now = 1_800_000_000_000i64;
        let old = json!({"attemptedAt":now,"retryMs":3_600_000,"error":null});
        assert!(due(&old, now + 30_000, 30_000, false));
        let short = json!({"attemptedAt":now,"retryMs":30_000,"error":null});
        assert!(!due(&short, now + 60_000, 3_600_000, false));
        let limited = json!({"attemptedAt":now,"retryMs":240_000,"error":rpc::LIMITED});
        assert!(!due(&limited, now + 60_000, 30_000, true));
        assert!(due(&old, now - 86_400_000, 30_000, false));
    }

    #[test]
    fn forced_refresh_still_obeys_rate_limits() {
        let now = Utc::now().timestamp_millis();
        let prior = Value::Null;
        let limited = quota::update(&prior, Err(rpc::LIMITED), now, 45000);
        assert!(!due(&limited, now + 1000, 45000, true));
        assert!(due(&limited, now + 30000, 45000, false));
        let missing = quota::update(&prior, Err(rpc::UNAVAILABLE), now, 45000);
        assert!(due(&missing, now + 5000, 45000, false));
        assert!(due(&missing, now + 1000, 45000, true));
        let old =
            restore(&json!({"account":{"email":"not-public","type":"apiKey"},"error":rpc::LOGIN}));
        assert!(old["account"].get("email").is_none());
        assert_eq!(old["quotaUnavailable"], true);
        assert!(old["error"].is_null());
    }
}
