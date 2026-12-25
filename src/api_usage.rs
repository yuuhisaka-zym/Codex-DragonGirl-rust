//! API credentials stay in the native worker. Only encrypted records are
//! persisted, and the UI receives sanitized readings.
mod config;
mod metrics;
mod query;
mod relay;
mod turns;

use crate::{storage, vault};
use chrono::Utc;
use relay::Relay;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    fmt::Write,
    path::{Path, PathBuf},
};
use turns::Turn;

const REFRESH: i64 = 180_000;
const BACKOFF: i64 = 300_000;
type ApiResult<T> = Result<T, &'static str>;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}
fn now() -> i64 {
    Utc::now().timestamp_millis()
}
fn month(at: i64) -> String {
    chrono::DateTime::from_timestamp_millis(at)
        .map(|date| date.format("%Y-%m").to_string())
        .unwrap_or_default()
}
fn id_valid(id: &str) -> bool {
    id.len() == 20
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn message(tag: &str) -> String {
    match tag {
        "endpoint" => "请输入有效的 HTTPS 查询地址",
        "credential" => "请填写当前来源的查询凭据",
        "storage" => "无法使用系统密钥库，请检查其权限后重试",
        "store-file" => "无法读取或保存本地 API 用量配置",
        "conversion" => "请同时填写正数换算比例和单位，或都留空以显示点数。",
        "instance" => "找不到这条 Codex 实例",
        _ => "请检查用量查询的配置和字段",
    }
    .to_string()
}

struct Credentials {
    config: Value,
    secret: String,
}

struct Entry {
    kind: String,
    sealed: String,
    stamp: String,
    decoded: Option<Credentials>,
    relay: Option<Relay>,
    attempt: Option<i64>,
    failed_at: i64,
    reading: Value,
    error: Option<&'static str>,
}

impl Entry {
    fn new(kind: &str, sealed: String, decoded: Option<Credentials>) -> Self {
        let mut stamp = String::with_capacity(64);
        for byte in Sha256::digest(sealed.as_bytes()) {
            let _ = write!(stamp, "{byte:02x}");
        }
        Self {
            kind: kind.to_owned(),
            sealed,
            stamp,
            decoded,
            relay: (kind != "openai").then(Relay::default),
            attempt: None,
            failed_at: -1,
            reading: Value::Null,
            error: None,
        }
    }
    fn unlock(&mut self) -> ApiResult<&Credentials> {
        if self.decoded.is_none() {
            let clear = vault::transform("unseal", &self.sealed).ok_or("storage")?;
            let raw: Value = serde_json::from_str(&clear).map_err(|_| "storage")?;
            let config = config::normalize(&raw["config"]).map_err(|_| "storage")?;
            if text(&config["type"]) != self.kind {
                return Err("storage");
            }
            let secret = config::secret(&config, &raw["secret"]).map_err(|_| "storage")?;
            self.decoded = Some(Credentials { config, secret });
        }
        self.decoded.as_ref().ok_or("storage")
    }
    fn editor(&mut self) -> Value {
        match self.unlock() {
            Ok(c) => json!({"config":c.config,"hasCredential":!c.secret.is_empty()}),
            Err(_) => json!({"config":{"type":self.kind},"hasCredential":false,"locked":true}),
        }
    }
    fn snapshot(&self, at: i64, zone: &str) -> Value {
        let stale = self.reading["capturedAt"].as_i64().is_some_and(|t| {
            !(0..=2 * REFRESH).contains(&(at - t))
                || (self.kind == "openai" && self.reading["period"] != month(at))
        });
        let scoped = self
            .decoded
            .as_ref()
            .is_some_and(|c| !text(&c.config["projectId"]).is_empty());
        let mut view = json!({"type":self.kind,"scoped":scoped,"reading":self.reading,
            "stale":stale,"loading":false,"error":self.error});
        if let Some(relay) = &self.relay {
            let enabled = self.kind != "custom"
                || self
                    .decoded
                    .as_ref()
                    .is_some_and(|c| c.config["meter"].is_string());
            view["relay"] = relay.estimate(at, zone, enabled);
        }
        view
    }
    fn cooling(&self, at: i64) -> bool {
        let interval = if self.error.is_some() {
            BACKOFF
        } else {
            REFRESH
        };
        self.attempt.is_some_and(|last| {
            (0..interval).contains(&(at - last))
                && (self.kind != "openai" || month(at) == month(last))
        })
    }
    fn refresh(&mut self, zone: &str) -> bool {
        self.attempt = Some(now());
        let result = self.unlock().and_then(|c| {
            let since = Utc::now();
            query::report(&c.config, &c.secret, since)
                .map(|reading| (since.timestamp_millis(), reading))
        });
        match result {
            Ok((since, mut reading)) => {
                self.error = None;
                reading["capturedAt"] = json!(if self.relay.is_some() { now() } else { since });
                if let (Some(relay), Some(c)) = (&mut self.relay, &self.decoded) {
                    relay.observe(&c.config, &reading, since, zone);
                }
                self.reading = reading;
                self.relay.is_some()
            }
            Err(tag) => {
                self.failed_at = now();
                self.error = Some(tag);
                false
            }
        }
    }
}

fn load_sources(path: &Path) -> ApiResult<Value> {
    if matches!(path.try_exists(), Ok(false)) {
        return Ok(json!({}));
    }
    let mut data = storage::read(path);
    if data["version"] != 1 || !data["sources"].is_object() {
        return Err("store-file");
    }
    Ok(data["sources"].take())
}

pub struct ApiUsage {
    file: PathBuf,
    observations: PathBuf,
    fixture: bool,
    load_failure: bool,
    observations_failed: bool,
    entries: HashMap<String, Entry>,
    zone: String,
    turns: HashMap<String, Turn>,
    recent_turns: HashMap<String, turns::Recent>,
    ended: HashSet<String>,
    observe_after: i64,
}

impl ApiUsage {
    pub fn new(dir: &Path, fixture: bool) -> Self {
        let mut api = Self {
            file: dir.join("api-usage-sources.json"),
            observations: dir.join("api-usage-observations.json"),
            fixture,
            load_failure: false,
            observations_failed: false,
            entries: HashMap::new(),
            zone: String::new(),
            turns: HashMap::new(),
            recent_turns: HashMap::new(),
            ended: HashSet::new(),
            observe_after: 0,
        };
        // An offline demonstration is hermetic, including when pointed at a nonempty directory.
        if !fixture && api.load().is_err() {
            api.entries.clear();
            api.load_failure = true;
        }
        api
    }

    fn load(&mut self) -> ApiResult<()> {
        let sources = load_sources(&self.file)?;
        for (id, record) in sources.as_object().ok_or("store-file")? {
            let sealed = text(&record["sealed"]);
            let kind = text(&record["type"]);
            if !id_valid(id) || !config::is_type(kind) || sealed.is_empty() {
                return Err("store-file");
            }
            self.entries
                .insert(id.clone(), Entry::new(kind, sealed.to_owned(), None));
        }
        if let Ok(saved) = load_sources(&self.observations) {
            for (id, entry) in &mut self.entries {
                let record = &saved[id];
                if record["stamp"] == entry.stamp {
                    if let Some(relay) = &mut entry.relay {
                        relay.restore(record);
                    }
                }
            }
        } else {
            self.observations_failed = true;
        }
        Ok(())
    }

    fn save_observations(&self) {
        if self.observations_failed || self.fixture {
            return;
        }
        let sources: serde_json::Map<_, _> = self
            .entries
            .iter()
            .filter_map(|(id, entry)| {
                Some((id.clone(), entry.relay.as_ref()?.record(&entry.stamp)?))
            })
            .collect();
        // A cache write failure must not invalidate an otherwise successful API response.
        let _ = storage::write(&self.observations, &json!({"version":1,"sources":sources}));
    }

    fn commit(&mut self, id: &str, next: Option<Entry>) -> ApiResult<()> {
        if !self.fixture {
            let mut sources = json!({});
            for (key, entry) in self.entries.iter().filter(|(key, _)| *key != id) {
                sources[key] = json!({"type":entry.kind,"sealed":entry.sealed});
            }
            if let Some(entry) = &next {
                sources[id] = json!({"type":entry.kind,"sealed":entry.sealed});
            }
            storage::write(&self.file, &json!({"version":1,"sources":sources}))
                .map_err(|_| "store-file")?;
        }
        let previous = self.entries.remove(id);
        if let Some(entry) = next {
            self.entries.insert(id.to_owned(), entry);
        }
        if previous.is_some_and(|entry| entry.relay.is_some()) {
            self.turns.retain(|_, turn| turn.home != id);
            self.recent_turns.remove(id);
            self.save_observations();
        }
        Ok(())
    }

    fn save(&mut self, id: &str, input: &Value) -> ApiResult<()> {
        let config = config::normalize(input)?;
        let kind = text(&config["type"]).to_owned();
        let reuse = text(&input["secret"]).trim().is_empty() && config["auth"] != "none";
        let old = match self
            .entries
            .get_mut(id)
            .filter(|e| e.kind == kind)
            .map(Entry::unlock)
        {
            Some(Ok(c)) => Some(c),
            Some(Err(_)) if reuse => return Err("storage"),
            _ => None,
        };
        let secret =
            if let Some(c) = old.filter(|c| reuse && config::same_scope(&c.config, &config)) {
                c.secret.clone()
            } else {
                config::secret(&config, &input["secret"])?
            };
        if old.is_some_and(|c| c.config == config && c.secret == secret) {
            return Ok(());
        }
        let sealed = if self.fixture {
            String::new()
        } else {
            vault::transform(
                "seal",
                &json!({"config":config,"secret":secret}).to_string(),
            )
            .ok_or("storage")?
        };
        let entry = Entry::new(&kind, sealed, Some(Credentials { config, secret }));
        self.commit(id, Some(entry))
    }

    pub fn command(&mut self, cmd: &str, value: &Value) -> Result<Value, String> {
        let id = text(&value["id"]);
        if !id_valid(id) {
            return Err(message("instance"));
        }
        if self.load_failure {
            return Err(message("store-file"));
        }
        match cmd {
            "api-usage-editor" => Ok(self
                .entries
                .get_mut(id)
                .map(Entry::editor)
                .unwrap_or_else(|| json!({"config":null,"hasCredential":false}))),
            "api-usage-remove" => {
                self.commit(id, None).map_err(message)?;
                Ok(Value::Null)
            }
            "api-usage-save" => {
                self.save(id, &value["config"]).map_err(message)?;
                if !self.fixture
                    && self
                        .entries
                        .get_mut(id)
                        .is_some_and(|entry| entry.refresh(&self.zone))
                {
                    self.save_observations();
                }
                Ok(self.snapshot(id))
            }
            _ => Err(message("settings")),
        }
    }

    pub fn snapshot(&self, id: &str) -> Value {
        self.entries
            .get(id)
            .map(|e| e.snapshot(now(), &self.zone))
            .unwrap_or_default()
    }

    #[cfg(test)]
    fn refresh(&mut self, instances: &[Value], force: bool, timezone: &str) {
        self.refresh_with_progress(instances, force, timezone, |_, _| {});
    }

    pub fn refresh_with_progress(
        &mut self,
        instances: &[Value],
        force: bool,
        timezone: &str,
        mut progress: impl FnMut(&str, Value),
    ) {
        let mut dirty = false;
        if self.zone != timezone {
            if !self.zone.is_empty() {
                for relay in self.entries.values_mut().filter_map(|e| e.relay.as_mut()) {
                    dirty |= relay.sample().is_some();
                    relay.reset_day(now());
                }
            }
            self.zone = timezone.to_owned();
        }
        if self.fixture {
            return;
        }
        let at = now();
        let queue: Vec<_> = self
            .entries
            .iter_mut()
            .filter_map(|(id, entry)| {
                (instances.iter().any(|v| v["id"] == *id) && (force || !entry.cooling(at)))
                    .then_some((id.as_str(), entry))
            })
            .collect();
        // Never send credentials, transport data, or raw HTTP errors to the UI.
        crate::accounts::poll_two(
            queue,
            |(id, entry), send| {
                let mut loading = entry.snapshot(now(), timezone);
                loading["loading"] = json!(true);
                send((id, false, loading));
                let saved = entry.refresh(timezone);
                send((id, saved, entry.snapshot(now(), timezone)));
            },
            |(id, saved, view)| {
                dirty |= saved;
                progress(id, view);
            },
        );
        if dirty {
            self.save_observations();
        }
    }
}

#[cfg(test)]
mod tests;
