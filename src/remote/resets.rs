//! Reset posts and formatted summaries are a matched pair. Only the reminder
//! preference and previously announced IDs are persisted.
use super::{timestamp, Response};
use crate::storage;
use regex::Regex;
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    sync::LazyLock,
};
use url::Url;

pub(super) const SOURCE: &str = "https://codex-resets.com/zh-CN";
pub(super) const FEED: &str = "https://codex-resets.com/api/resets?locale=zh-CN";
pub(super) const DOCUMENT: &str = "https://codex-resets.com/zh-CN.md";
pub(super) const INTERVAL: i64 = 120_000;
pub(super) type Batch = (Response, Option<Response>);

fn valid_id(id: &str) -> bool {
    (1..=64).contains(&id.len())
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
}

fn post_url(raw: &Value) -> Option<String> {
    static POST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^/(?:[a-zA-Z0-9_]{1,15}|i/web)/status/[0-9]{1,22}/?$").unwrap()
    });
    let url = Url::parse(raw.as_str()?).ok()?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || !matches!(
            url.host_str()?,
            "x.com" | "www.x.com" | "twitter.com" | "www.twitter.com"
        )
        || !POST.is_match(url.path())
    {
        return None;
    }
    Some(format!("https://x.com{}", url.path().trim_end_matches('/')))
}

fn record(raw: &Value, scheduled: bool) -> Option<Value> {
    let id = raw["tweet_id"].as_str().filter(|s| valid_id(s))?;
    let kind = raw["reset_type"]
        .as_str()
        .filter(|s| matches!(*s, "regular" | "banked"))?;
    let at = timestamp(raw["announced_at"].as_str()?)?;
    let text = raw["text"].as_str().unwrap_or_default().trim();
    let mut translation = raw["display_text"].as_str().unwrap_or_default().trim();
    if text == translation {
        translation = ""
    }
    let mut item = json!({"id":id,"at":at,"kind":kind,"text":text,"translation":translation,
        "observed":raw["source"]=="observed","url":post_url(&raw["tweet_url"])});
    if scheduled {
        item["plannedAt"] = json!(raw["scheduled_for"].as_str().and_then(timestamp));
    }
    Some(item)
}

fn summary(text: &str, count: usize, at: i64) -> Option<Value> {
    let source = text.replace("\r\n", "\n");
    let status = source
        .split("\n## ")
        .find(|s| s.starts_with("当前状态\n"))?;
    let field = |label: &str| {
        let prefix = format!("- **{label}:** ");
        status
            .lines()
            .find_map(|s| s.strip_prefix(&prefix))
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let total = field("重置次数")?;
    let parsed = total
        .chars()
        .filter(|c| *c != ',' && !c.is_whitespace())
        .collect::<String>();
    if parsed.parse::<usize>().ok() != Some(count) {
        return None;
    }
    let (relative, when) = source.lines().find_map(|line| {
        let (relative, details) = line.strip_prefix("**")?.split_once("** · \x60")?;
        let (when, _) = details.split_once("\x60 · ")?;
        Some((relative, when))
    })?;
    if timestamp(when) != Some(at) {
        return None;
    }
    Some(
        json!({"at":at,"relative":relative,"count":total,"average":field("平均重置间隔"),"longest":field("最长等待")}),
    )
}

pub(super) struct Resets {
    file: PathBuf,
    since: Option<i64>,
    seen: Vec<String>,
    pub(super) visible: bool,
    pub(super) next: i64,
    pub(super) retry: i64,
    records: Vec<Value>,
    revision: u64,
    latest: Value,
    scheduled: Value,
    summary: Value,
    synced: Option<i64>,
    error: Option<&'static str>,
}

impl Resets {
    pub(super) fn new(dir: &Path) -> Self {
        let file = dir.join("reset-tracker.json");
        let saved = storage::read(&file);
        let since = saved["remindersSince"].as_i64();
        let seen = saved["seen"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .filter(|id| valid_id(id))
            .map(str::to_owned)
            .collect();
        Self {
            file,
            since,
            seen,
            visible: false,
            next: 0,
            retry: 0,
            records: vec![],
            revision: 0,
            latest: Value::Null,
            scheduled: Value::Null,
            summary: Value::Null,
            synced: None,
            error: None,
        }
    }
    pub(super) fn reminders(&self) -> bool {
        self.since.is_some()
    }

    fn save(&self, since: Option<i64>) -> Result<(), String> {
        storage::write(
            &self.file,
            &json!({"remindersSince":since,"seen":self.seen}),
        )
    }

    pub(super) fn enable(&mut self, enabled: bool, now: i64) -> Result<(), String> {
        if enabled != self.reminders() {
            let since = enabled.then_some(now);
            self.save(since)?;
            self.since = since;
        }
        Ok(())
    }

    pub(super) fn show(&mut self, visible: bool) {
        if visible && !self.visible && (self.summary.is_null() || self.error.is_some()) {
            self.next = 0
        }
        self.visible = visible;
    }

    pub(super) fn post(&self, id: &Value) -> Value {
        if !id.as_str().is_some_and(valid_id) {
            return Value::Null;
        }
        std::iter::once(&self.scheduled)
            .chain(&self.records)
            .find(|r| r["id"] == *id && r["url"].is_string())
            .map(|r| r["url"].clone())
            .unwrap_or_default()
    }

    pub(super) fn snapshot(&self, loading: bool, now: i64) -> Value {
        json!({"records":self.records,"recordsRevision":self.revision,"latest":self.latest,
            "scheduled":self.scheduled,"summary":self.summary,"syncedAt":self.synced,
            "reminders":self.reminders(),"error":self.error,"loading":loading,
            "retryAt":(self.retry>now).then_some(self.retry)})
    }

    fn replace(&mut self, records: Vec<Value>) {
        if self.records != records {
            self.revision += 1;
            self.records = records;
        }
    }

    pub(super) fn apply(&mut self, (feed, document): Batch, now: i64) -> Vec<Value> {
        self.retry = feed.retry.max(document.as_ref().map_or(0, |r| r.retry));
        self.next = if self.visible && document.is_none() {
            0
        } else {
            now + INTERVAL + rand::random_range(0..10_000)
        };
        self.latest = Value::Null;
        self.scheduled = Value::Null;
        self.summary = Value::Null;
        self.synced = None;
        self.error = Some("feed");
        let data = feed.json();
        let entries = data["events"]
            .as_array()
            .filter(|items| data["stats"]["total"].as_u64() == Some(items.len() as u64));
        let Some(records) = entries.and_then(|items| {
            items
                .iter()
                .map(|e| record(e, false))
                .collect::<Option<Vec<_>>>()
        }) else {
            self.replace(vec![]);
            return vec![];
        };
        self.replace(records);
        let latest = data["stats"]["last_reset_at"].as_str().and_then(timestamp);
        self.latest = self
            .records
            .iter()
            .find(|item| item["at"].as_i64() == latest)
            .cloned()
            .unwrap_or_default();
        self.scheduled = record(&data["scheduled"], true).unwrap_or_default();
        self.error = None;
        if let Some(doc) = document.filter(|_| !self.records.is_empty()) {
            self.summary = self.latest["at"]
                .as_i64()
                .and_then(|at| summary(&doc.body, self.records.len(), at))
                .unwrap_or_default();
            if ["relative", "average", "longest"]
                .iter()
                .any(|k| self.summary[*k].as_str().is_none_or(str::is_empty))
            {
                self.error = Some("summary");
            }
        }
        if self.error.is_none() {
            self.synced = Some(now);
        }
        self.notify_new()
    }

    fn notify_new(&mut self) -> Vec<Value> {
        let Some(since) = self.since else {
            return vec![];
        };
        let before = self.seen.len();
        let mut notices = vec![];
        for item in std::iter::once(&self.scheduled).chain(&self.records) {
            let Some(id) = item["id"].as_str() else {
                continue;
            };
            if item["observed"] == true
                || !item["url"]
                    .as_str()
                    .is_some_and(|s| s.starts_with("https://x.com/thsottiaux/status/"))
                || item["at"].as_i64().is_none_or(|at| at <= since)
                || self.seen.iter().any(|s| s == id)
            {
                continue;
            }
            self.seen.push(id.to_owned());
            let title = if item.get("plannedAt").is_some() {
                "Tibo 重置预告"
            } else if item["kind"] == "banked" {
                "备用重置"
            } else {
                "Tibo 确认重置"
            };
            let text = format!("{title} · 来自 Codex Resets，点击查看 Tibo 原帖。");
            notices.push(json!({"event":"reset","text":text,"postId":id,"system":true}));
        }
        if !notices.is_empty() && self.save(self.since).is_err() {
            self.seen.truncate(before);
            return vec![];
        }
        notices.reverse();
        notices
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const AT: &str = "2026-12-03T07:47:17.000Z";
    fn event() -> Value {
        json!({"tweet_id":"100","announced_at":AT,"reset_type":"regular",
        "text":"Reset","display_text":"重置","tweet_url":"https://twitter.com/thsottiaux/status/100?other=1"})
    }
    fn sample() -> Response {
        Response::sample(&json!({"events":[event()],"stats":{"last_reset_at":AT,"total":1}}))
    }
    fn document(total: usize) -> Response {
        Response{status:200,body:format!("# Codex Resets\n\n**6天前** · \x60{AT}\x60 · 常规重置\n\n## 当前状态\n\n- **重置次数:** {total}\n- **平均重置间隔:** 5.9天\n- **最长等待:** 67.7天\n"),..Default::default()}
    }

    #[test]
    fn matched_feed_and_summary_and_validated_post_links() {
        let dir = tempfile::tempdir().unwrap();
        let mut resets = Resets::new(dir.path());
        resets.show(true);
        resets.apply((sample(), Some(document(1))), 100);
        assert_eq!(resets.summary["average"], "5.9天");
        assert_eq!(resets.records[0]["translation"], "重置");
        assert_eq!(
            resets.post(&json!("100")),
            "https://x.com/thsottiaux/status/100"
        );
        assert!(resets.post(&json!("101")).is_null());
        assert!(post_url(&json!("https://x.com.invalid/thsottiaux/status/100")).is_none());
        assert!(post_url(&json!("https://name:pass@x.com/thsottiaux/status/100")).is_none());
        let revision = resets.revision;
        let next = resets.next;
        resets.show(false);
        resets.show(true);
        assert_eq!(resets.next, next);
        resets.apply((sample(), Some(document(3))), 101);
        assert!(resets.summary.is_null());
        assert_eq!(resets.error, Some("summary"));
        assert_eq!(resets.revision, revision);
        resets.apply((Response::default(), None), 102);
        assert!(resets.records.is_empty());
        assert!(resets.latest.is_null());
        assert_eq!(resets.error, Some("feed"));
    }

    #[test]
    fn deduplicates_across_restarts_and_skips_observations_and_old_posts() {
        let dir = tempfile::tempdir().unwrap();
        let mut resets = Resets::new(dir.path());
        let now = timestamp(AT).unwrap();
        resets.enable(true, now - 10).unwrap();
        let mut old = event();
        old["tweet_id"] = json!("old");
        old["announced_at"] = json!("2026-12-02T00:00:00Z");
        let mut observed = event();
        observed["tweet_id"] = json!("observed-1");
        observed["source"] = json!("observed");
        let feed = Response::sample(
            &json!({"events":[old,observed],"stats":{"total":2},"scheduled":event()}),
        );
        let notices = resets.apply((feed, None), now);
        assert_eq!(notices.len(), 1);
        assert_eq!(notices[0]["postId"], "100");
        assert!(notices[0]["text"]
            .as_str()
            .unwrap()
            .starts_with("Tibo 重置预告"));
        let mut reopened = Resets::new(dir.path());
        assert!(reopened.reminders());
        assert!(reopened.apply((sample(), None), now + 1000).is_empty());
        assert_eq!(reopened.seen, ["100"]);
        reopened.enable(false, now + 2000).unwrap();
        assert!(!Resets::new(dir.path()).reminders());
    }
}
