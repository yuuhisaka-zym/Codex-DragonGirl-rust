//! Checkpoints and request keys match the upstream parser revision 2.
//! Typed envelopes let serde skip dialogue text and tool outputs entirely.
use crate::accounts::normalize_quota;
use chrono::DateTime;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

pub(super) fn digest(text: &str) -> String {
    digest_bytes(text.as_bytes())
}

pub(super) fn digest_bytes(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut result = String::with_capacity(64);
    for byte in Sha256::digest(bytes) {
        let _ = write!(result, "{byte:02x}");
    }
    result
}

fn stamp(value: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|d| d.timestamp_millis())
}

fn number(v: &Value) -> i64 {
    v.as_i64()
        .filter(|x| (0..=9_007_199_254_740_991).contains(x))
        .unwrap_or(0)
}

fn string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
#[serde(default)]
pub(super) struct Tokens {
    pub input_tokens: i64,
    pub cached_input_tokens: i64,
    pub cache_write_input_tokens: i64,
    pub output_tokens: i64,
    pub reasoning_output_tokens: i64,
    pub total_tokens: i64,
}

impl Tokens {
    fn read(v: &Value) -> Self {
        let input = number(&v["input_tokens"]);
        let output = number(&v["output_tokens"]);
        Self {
            input_tokens: input,
            cached_input_tokens: number(&v["cached_input_tokens"]),
            cache_write_input_tokens: number(&v["cache_write_input_tokens"]),
            output_tokens: output,
            reasoning_output_tokens: number(&v["reasoning_output_tokens"]),
            total_tokens: v.get("total_tokens").map_or(input + output, number),
        }
    }

    fn diff(&self, previous: &Self) -> Self {
        let delta = |n: i64, old: i64| (n - old).max(0);
        Self {
            input_tokens: delta(self.input_tokens, previous.input_tokens),
            cached_input_tokens: delta(self.cached_input_tokens, previous.cached_input_tokens),
            cache_write_input_tokens: delta(
                self.cache_write_input_tokens,
                previous.cache_write_input_tokens,
            ),
            output_tokens: delta(self.output_tokens, previous.output_tokens),
            reasoning_output_tokens: delta(
                self.reasoning_output_tokens,
                previous.reasoning_output_tokens,
            ),
            total_tokens: delta(self.total_tokens, previous.total_tokens),
        }
    }
}

#[derive(Serialize)]
pub(super) struct Row {
    pub key: String,
    pub home: String,
    pub account: String,
    pub thread: String,
    pub parent: String,
    pub turn: String,
    pub time: i64,
    pub model: String,
    pub tier: String,
    pub project: String,
    pub source: String,
    pub kind: String,
    #[serde(flatten)]
    pub tokens: Tokens,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Envelope {
    #[serde(rename = "type")]
    kind: String,
    timestamp: String,
    ordinal: Value,
    payload: Payload,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Payload {
    #[serde(rename = "type")]
    kind: Value,
    id: Value,
    thread_id: Value,
    parent_thread_id: Value,
    forked_from_id: Value,
    session_id: Value,
    creator_account_id: Value,
    cwd: Value,
    timestamp: Value,
    subagent_history_start_ordinal: Value,
    source: Value,
    turn_id: Value,
    model: Value,
    service_tier: Value,
    thread_settings: Value,
    reason: Value,
    completed_at: Value,
    started_at: Value,
    duration_ms: Value,
    error: Value,
    usage: Value,
    turn_token_usage: Value,
    thread_token_usage: Value,
    response_id: Value,
    rate_limits: Value,
    info: Value,
}

impl Payload {
    fn interruption(&self) -> bool {
        self.kind == "turn_aborted"
            && self.reason == "interrupted"
            && self.completed_at.is_null()
            && self.duration_ms.is_null()
            && self.error.is_null()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct State {
    pub thread: String,
    session: String,
    parent: String,
    pub account: String,
    model: String,
    tier: String,
    project: String,
    source: String,
    started: i64,
    boundary: Option<i64>,
    total: Option<Tokens>,
    turn: String,
    latest_turn: String,
    latest_turn_at: i64,
    latest_turn_boundary: bool,
    pub status: String,
    pub last_at: i64,
    pub quota: Value,
    // Optional extension to revision 2. No raw log content is persisted.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub append_probe: String,
    issues: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            thread: String::new(),
            session: String::new(),
            parent: String::new(),
            account: String::new(),
            model: "未知模型".into(),
            tier: "unknown".into(),
            project: String::new(),
            source: "主任务".into(),
            started: 0,
            boundary: None,
            total: None,
            turn: String::new(),
            latest_turn: String::new(),
            latest_turn_at: 0,
            latest_turn_boundary: false,
            status: "unknown".into(),
            last_at: 0,
            quota: Value::Null,
            append_probe: String::new(),
            issues: 0,
        }
    }
}

impl State {
    fn inherited(&self, e: &Envelope, ts: Option<i64>) -> bool {
        if matches!((self.boundary, e.ordinal.as_i64()),(Some(b), Some(n)) if n < b) {
            return true;
        }
        if self.parent.is_empty() {
            return false;
        }
        if ts.is_some_and(|t| t < self.started) {
            return true;
        }
        let p = &e.payload;
        if self.source != "主任务"
            || e.kind != "event_msg"
            || !matches!(
                p.kind.as_str(),
                Some("task_started" | "task_complete" | "turn_aborted")
            )
        {
            return false;
        }
        let when = number(if p.completed_at.is_null() {
            &p.started_at
        } else {
            &p.completed_at
        });
        let created = self.started.div_euclid(1000);
        when > 0 && (when < created || (when == created && p.interruption()))
    }

    fn observe(&mut self, turn: &str, ts: Option<i64>, boundary: bool) {
        let Some(ts) = ts else { return };
        if turn.is_empty() || (self.latest_turn_boundary && !boundary) {
            return;
        }
        if (boundary && !self.latest_turn_boundary) || ts >= self.latest_turn_at {
            self.latest_turn = turn.into();
            self.latest_turn_at = ts;
            self.latest_turn_boundary = boundary;
        }
    }

    fn apply_settings(&mut self, model: &Value, tier: &Value) {
        if let Some(v) = model.as_str().filter(|s| !s.is_empty()) {
            self.model = v.into()
        }
        if let Some(v) = tier.as_str().filter(|s| !s.is_empty()) {
            self.tier = v.into()
        }
    }

    pub fn parse(&mut self, line: &[u8], home: &str) -> Option<Row> {
        let e: Envelope = match serde_json::from_slice(line) {
            Ok(e) => e,
            Err(_) => {
                self.issues += 1;
                return None;
            }
        };
        let ts = stamp(&e.timestamp);
        let p = &e.payload;
        if e.kind == "session_meta" {
            let thread = [&p.id, &p.thread_id, &p.session_id]
                .into_iter()
                .map(string)
                .find(|s| !s.is_empty())
                .unwrap_or_default();
            if !self.thread.is_empty() && !self.parent.is_empty() && self.thread != thread {
                return None;
            }
            self.thread = thread;
            self.session = string(&p.session_id);
            if self.session.is_empty() {
                self.session.clone_from(&self.thread)
            }
            self.parent = string(&p.parent_thread_id);
            if self.parent.is_empty() {
                self.parent = string(&p.forked_from_id)
            }
            let account = string(&p.creator_account_id);
            self.account = if account.is_empty() {
                String::new()
            } else {
                digest(&account)
            };
            self.project = p.cwd.as_str().unwrap_or_default().into();
            self.started = p.timestamp.as_str().and_then(stamp).or(ts).unwrap_or(0);
            self.boundary = p.subagent_history_start_ordinal.as_i64();
            self.source = if p.source.is_object() || p.source.is_array() {
                "子代理"
            } else {
                "主任务"
            }
            .into();
            return None;
        }
        let inherited = self.inherited(&e, ts);
        let turn = string(&p.turn_id);
        if e.kind == "turn_context" {
            self.apply_settings(&p.model, &p.service_tier);
            if !turn.is_empty() {
                self.turn.clone_from(&turn)
            }
            if !inherited {
                self.observe(&turn, ts, true)
            }
            return None;
        }
        let kind = p.kind.as_str().unwrap_or_default();
        if kind == "thread_settings_applied" {
            self.apply_settings(
                &p.thread_settings["model"],
                &p.thread_settings["service_tier"],
            );
            return None;
        }
        if !inherited {
            self.last_at = self.last_at.max(ts.unwrap_or_default())
        }
        if kind == "task_started" {
            if !inherited {
                self.observe(&turn, ts, true);
                self.turn = turn;
                self.status = "working".into();
            }
            return None;
        }
        if matches!(
            kind,
            "task_complete" | "turn_aborted" | "error" | "task_failed"
        ) {
            if !inherited {
                self.status = match kind {
                    "task_complete" => "complete",
                    "turn_aborted" => "cancelled",
                    _ => "error",
                }
                .into();
                let t = if turn.is_empty() {
                    self.turn.clone()
                } else {
                    turn
                };
                self.observe(&t, ts, false);
            } else if !self.parent.is_empty()
                && self.source == "主任务"
                && self.status == "working"
                && !turn.is_empty()
                && turn == self.turn
                && p.interruption()
            {
                self.status = "unknown".into();
            }
            return None;
        }
        let (tokens, kind, id, turn) = if e.kind == "token_usage_record" && p.usage.is_object() {
            if !self.thread.is_empty()
                && !p.thread_id.is_null()
                && p.thread_id != ""
                && p.thread_id != self.thread
            {
                return None;
            }
            let record = if !p.turn_token_usage.is_null() && !p.thread_token_usage.is_null() {
                "canonical"
            } else {
                "request"
            };
            let id = if !p.response_id.is_null() && p.response_id != "" {
                format!("response:{}", string(&p.response_id))
            } else {
                let ordinal = if e.ordinal.is_null() {
                    ts?.to_string()
                } else {
                    string(&e.ordinal)
                };
                format!("record:{}:{}", self.thread, ordinal)
            };
            if !inherited {
                self.observe(&turn, ts, false);
                if !self.latest_turn_boundary && !self.latest_turn.is_empty() {
                    self.turn.clone_from(&self.latest_turn)
                }
            }
            (
                Tokens::read(&p.usage),
                record,
                id,
                if turn.is_empty() {
                    self.turn.clone()
                } else {
                    turn
                },
            )
        } else if kind == "token_count" {
            if let Some(t) = ts.filter(|t| {
                p.rate_limits.is_object() && *t > self.quota["capturedAt"].as_i64().unwrap_or(0)
            }) {
                let quota = normalize_quota(&json!({"rateLimits":p.rate_limits}), "会话快照", t);
                if !quota.is_null() {
                    self.quota = quota;
                }
            }
            let total = &p.info["total_token_usage"];
            if !total.is_object() {
                return None;
            }
            let next = Tokens::read(total);
            let mut delta = next.clone();
            if let Some(prior) = self.total.replace(next.clone()) {
                match next.total_tokens.cmp(&prior.total_tokens) {
                    std::cmp::Ordering::Less => self.issues += 1,
                    std::cmp::Ordering::Equal => return None,
                    std::cmp::Ordering::Greater => delta = next.diff(&prior),
                }
            }
            let id = format!(
                "delta:{}:{}:{}:{}",
                self.thread, self.turn, ts?, next.total_tokens
            );
            (delta, "delta", id, self.turn.clone())
        } else {
            return None;
        };
        if inherited || tokens.total_tokens == 0 {
            return None;
        }
        let scope = if self.account.is_empty() {
            home
        } else {
            &self.account
        };
        Some(Row {
            key: digest(&format!("{scope}:{id}")),
            home: home.into(),
            account: self.account.clone(),
            thread: self.thread.clone(),
            parent: self.parent.clone(),
            turn,
            time: ts?,
            model: self.model.clone(),
            tier: self.tier.clone(),
            project: self.project.clone(),
            source: if self.model == "codex-auto-review" {
                "自动审核".into()
            } else {
                self.source.clone()
            },
            kind: kind.into(),
            tokens,
        })
    }
}
