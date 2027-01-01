//! The only outbound requests here are read-only GETs to the fixed release
//! metadata and reset sources. Never follow redirects or use release assets.
pub(crate) mod releases;
mod resets;

pub(crate) use releases::{is_release_page, version as release_number};

use chrono::{DateTime, NaiveDateTime, Utc};
use reqwest::{header, redirect};
use serde_json::{json, Value};
use std::{
    io::Read,
    path::Path,
    sync::{Arc, Mutex, OnceLock},
    thread::{self, JoinHandle},
    time::Duration,
};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_BYTES: u64 = 4 * 1024 * 1024;

fn now() -> i64 {
    Utc::now().timestamp_millis()
}

fn timestamp(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s)
        .or_else(|_| DateTime::parse_from_rfc2822(s))
        .map(|d| d.timestamp_millis())
        .ok()
        .or_else(|| {
            NaiveDateTime::parse_from_str(s, "%Y-%m-%d %H:%M:%S UTC")
                .ok()
                .map(|d| d.and_utc().timestamp_millis())
        })
}

fn retry_after(status: u16, header: Option<&str>, stamp: i64) -> i64 {
    if status != 429 && !(matches!(status, 403 | 503) && header.is_some()) {
        return 0;
    }
    let when = header
        .and_then(|value| {
            if !value.is_empty() && value.bytes().all(|c| c.is_ascii_digit()) {
                value
                    .parse::<i64>()
                    .ok()
                    .map(|n| stamp.saturating_add(n.saturating_mul(1000)))
            } else {
                timestamp(value)
            }
        })
        .unwrap_or_default();
    (stamp + resets::INTERVAL).max(when)
}

#[derive(Default)]
struct Response {
    status: u16,
    body: String,
    retry: i64,
}

impl Response {
    #[cfg(test)]
    fn sample(data: &Value) -> Self {
        Self {
            status: 200,
            body: data.to_string(),
            retry: 0,
        }
    }

    fn json(&self) -> Value {
        if !(200..300).contains(&self.status) {
            return Value::Null;
        }
        serde_json::from_str(&self.body).unwrap_or_default()
    }
}

fn get(url: &str, accept: &str, seconds: u64) -> Response {
    let Ok(client) = crate::updater::http_client()
        .timeout(Duration::from_secs(seconds))
        .redirect(redirect::Policy::none())
        .user_agent(concat!("DragonGirl-Rust/", env!("CARGO_PKG_VERSION")))
        .build()
    else {
        return Response::default();
    };
    let Ok(reply) = client
        .get(url)
        .header(header::ACCEPT, accept)
        .header(header::CACHE_CONTROL, "no-store")
        .send()
    else {
        return Response::default();
    };
    let status = reply.status().as_u16();
    let retry = retry_after(
        status,
        reply
            .headers()
            .get(header::RETRY_AFTER)
            .and_then(|v| v.to_str().ok()),
        now(),
    );
    let mut body = String::new();
    if reply.status().is_success()
        && (reply.content_length().is_some_and(|n| n > MAX_BYTES)
            || reply.take(MAX_BYTES + 1).read_to_string(&mut body).is_err()
            || body.len() as u64 > MAX_BYTES)
    {
        return Response::default();
    }
    Response {
        status,
        body,
        retry,
    }
}

// These workers own no persistent state. Exiting the app only drops their
// handles. Results are applied on the backend thread while the service is live.
fn launch<T: Send + 'static>(
    name: &str,
    work: impl FnOnce() -> T + Send + 'static,
) -> Option<JoinHandle<T>> {
    thread::Builder::new().name(name.into()).spawn(work).ok()
}

// Only callers waiting for this particular HTTP response share a lock.
// The announcement feed, window events and the other release endpoint can
// still make progress while a manual check or history request is pending.
struct ReleaseJob {
    handle: Mutex<Option<JoinHandle<Response>>>,
    reply: OnceLock<Response>,
}

impl ReleaseJob {
    fn start(name: &str, work: impl FnOnce() -> Response + Send + 'static) -> Arc<Self> {
        Arc::new(Self {
            handle: Mutex::new(launch(name, work)),
            reply: OnceLock::new(),
        })
    }

    fn finished(&self) -> bool {
        self.reply.get().is_some()
            || self
                .handle
                .try_lock()
                .is_ok_and(|slot| slot.as_ref().is_none_or(JoinHandle::is_finished))
    }

    fn wait(&self) -> &Response {
        self.reply.get_or_init(|| {
            let mut slot = self.handle.lock().unwrap();
            let reply = slot
                .take()
                .and_then(|worker| worker.join().ok())
                .unwrap_or_default();
            drop(slot);
            reply
        })
    }
}

pub struct Remote {
    fixture: bool,
    releases: releases::Releases,
    resets: resets::Resets,
    update_task: Option<Arc<ReleaseJob>>,
    update_is_automatic: bool,
    history_task: Option<Arc<ReleaseJob>>,
    foreground_next: i64,
    reset_task: Option<JoinHandle<resets::Batch>>,
    pending: Vec<(&'static str, Value)>,
}

impl Remote {
    pub fn new(dir: &Path, fixture: bool) -> Self {
        Self {
            fixture,
            releases: releases::Releases::new(),
            resets: resets::Resets::new(dir),
            update_task: None,
            update_is_automatic: false,
            history_task: None,
            foreground_next: 0,
            reset_task: None,
            pending: vec![],
        }
    }

    pub fn reminders(&self) -> bool {
        self.resets.reminders()
    }

    // Start before the dashboard or the timer can request the same lookup.
    pub fn offers_version(&self, version: &str) -> bool {
        self.releases.state["release"]["version"].as_str() == Some(version)
    }

    pub fn check_on_startup(&mut self) {
        self.check(false, false);
    }

    pub fn events(&mut self) -> Vec<(&'static str, Value)> {
        std::mem::take(&mut self.pending)
    }

    fn publish_version(&mut self) {
        self.pending.push(("version", self.releases.state.clone()));
    }
    fn publish_reset(&mut self) {
        self.pending.push((
            "reset",
            self.resets.snapshot(self.reset_task.is_some(), now()),
        ));
    }

    fn complete_update(&mut self) {
        if let Some(job) = self.update_task.take() {
            self.apply_update(job.wait(), now());
        }
    }

    fn apply_update(&mut self, reply: &Response, stamp: i64) {
        self.releases.checked(reply, stamp);
        // A failed refresh retains cached notes. Neither announce them again
        // nor discard a valid reminder deferred during quiet hours.
        let automatic = std::mem::take(&mut self.update_is_automatic);
        if self.releases.state["error"] == "" {
            let version = &self.releases.state["release"]["version"];
            self.pending.push((
                "release-checked",
                json!({"version":version,"automatic":automatic}),
            ));
        }
        self.foreground_next = if self.releases.state["error"] == "" {
            stamp + 15 * 60_000
        } else {
            self.releases.next
        };
        self.publish_version();
    }

    pub fn dashboard_open(&mut self) {
        self.check(false, true);
    }

    fn check(&mut self, manual: bool, foreground: bool) {
        let stamp = now();
        let next = if foreground {
            self.foreground_next
        } else {
            self.releases.next
        };
        if stamp < self.releases.retry || (!manual && (self.fixture || stamp < next)) {
            return;
        }
        if self.update_task.is_none() {
            // Background retries and dashboard refreshes use the same path
            // as startup. Manual checks already present their result in the UI.
            self.update_is_automatic = !manual;
            self.releases.state["status"] = json!("checking");
            self.releases.state["error"] = json!("");
            self.publish_version();
            if self.fixture {
                self.apply_update(&Response::default(), stamp);
            } else {
                self.update_task = Some(ReleaseJob::start("rust-release-check", || {
                    get(&format!("{}/latest", releases::API), releases::MIME, 15)
                }));
            }
        }
    }

    // Called only from the isolated WebView test. No external fixture input.
    pub(crate) fn seed_update_fixture(&mut self) {
        if self.fixture {
            self.update_is_automatic = true;
            self.apply_update(&Response {
                status: 200,
                body: json!({"tag_name":"v9.8.7","body":"Offline update fixture","published_at":"2026-01-01T00:00:00Z"}).to_string(),
                retry: 0,
            }, now());
        }
    }

    fn begin_lookup(&mut self, cmd: &str) -> Option<Arc<ReleaseJob>> {
        match cmd {
            "update-check" => {
                self.check(true, false);
                self.update_task.clone()
            }
            "release-history" if !self.fixture && now() >= self.releases.history_next => {
                let job = self.history_task.get_or_insert_with(|| {
                    ReleaseJob::start("rust-release-history", || {
                        get(
                            &format!("{}?per_page=12", releases::API),
                            releases::MIME,
                            12,
                        )
                    })
                });
                Some(job.clone())
            }
            _ => None,
        }
    }

    pub fn execute(
        shared: &Mutex<Self>,
        cmd: &str,
        v: &Value,
        mut publish: impl FnMut(&mut Self),
    ) -> Result<Value, String> {
        let mut state = shared.lock().unwrap();
        if let Some(job) = state.begin_lookup(cmd) {
            publish(&mut state);
            drop(state);
            let reply = job.wait();
            state = shared.lock().unwrap();
            // The timer or another caller may already have applied this result.
            if state
                .update_task
                .as_ref()
                .is_some_and(|j| Arc::ptr_eq(j, &job))
            {
                state.complete_update();
            } else if state
                .history_task
                .as_ref()
                .is_some_and(|j| Arc::ptr_eq(j, &job))
            {
                state.history_task = None;
                state.releases.merge_history(reply, now());
            }
        }
        let result = state.command(cmd, v);
        publish(&mut state);
        result
    }

    fn refresh(&mut self, manual: bool) {
        let stamp = now();
        let display = self.resets.visible;
        if self.fixture
            || self.reset_task.is_some()
            || stamp < self.resets.retry
            || (!manual && (stamp < self.resets.next || (!display && !self.reminders())))
        {
            return;
        }
        self.reset_task = launch("reset-announcements", move || {
            let doc = if display {
                launch("reset-summary", || {
                    get(resets::DOCUMENT, "text/markdown", 15)
                })
            } else {
                None
            };
            let feed = get(resets::FEED, "application/json", 15);
            let document = display.then(|| doc.and_then(|t| t.join().ok()).unwrap_or_default());
            (feed, document)
        });
        if self.reset_task.is_none() {
            self.resets.apply(Default::default(), stamp);
        }
        self.publish_reset();
    }

    pub fn tick(&mut self, automatic_updates: bool) {
        if self.fixture {
            return;
        }
        if self.update_task.as_ref().is_some_and(|job| job.finished()) {
            self.complete_update();
        }
        if self
            .reset_task
            .as_ref()
            .is_some_and(JoinHandle::is_finished)
        {
            let batch = self
                .reset_task
                .take()
                .and_then(|t| t.join().ok())
                .unwrap_or_default();
            for notice in self.resets.apply(batch, now()) {
                self.pending.push(("notice", notice));
            }
            self.publish_reset();
        }
        if automatic_updates {
            self.check(false, false);
        }
        self.refresh(false);
    }

    fn command(&mut self, cmd: &str, v: &Value) -> Result<Value, String> {
        Ok(match cmd {
            "release-history" => self.releases.history.clone(),
            "open-release-history" => releases::url(v),
            "update-status" => {
                self.publish_version();
                self.releases.state.clone()
            }
            "update-check" => self.releases.state.clone(),
            "update-release" => self.releases.page(),
            "reset-view" => {
                self.resets.show(*v == true);
                self.publish_reset();
                Value::Null
            }
            "reset-refresh" => {
                self.refresh(true);
                Value::Null
            }
            "reset-reminders" => {
                self.resets.enable(*v == true, now())?;
                self.publish_reset();
                Value::Null
            }
            "reset-source" => json!(resets::SOURCE),
            "reset-post" => self.resets.post(v),
            _ => return Err("未知的版本或公告命令".into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "queries the public Rust release endpoints on GitHub"]
    fn live_rust_release_endpoints() {
        let mut releases = releases::Releases::new();
        let latest = get(&format!("{}/latest", releases::API), releases::MIME, 20);
        assert_eq!(latest.status, 200);
        releases.checked(&latest, now());
        let data = latest.json();
        let tag = data["tag_name"].as_str().unwrap();
        assert_eq!(data["html_url"], format!("{}/tag/{tag}", releases::PAGE));
        assert_eq!(releases.state["error"], "");
        assert_eq!(
            releases.state["status"],
            if release_number(tag) > release_number(VERSION) {
                "available"
            } else {
                "current"
            }
        );
        let history = get(
            &format!("{}?per_page=12", releases::API),
            releases::MIME,
            20,
        );
        assert_eq!(history.status, 200);
        releases.merge_history(&history, now());
        let items = releases.history.as_array().unwrap();
        assert!(items.iter().any(|item| item["tag"] == tag));
        println!(
            "Rust {VERSION}, GitHub {tag}, status {}, history {}",
            releases.state["status"],
            items.len()
        );
    }

    #[test]
    fn automatic_checks_report_only_new_stable_releases() {
        let dir = tempfile::tempdir().unwrap();
        let newer = || Response::sample(&json!({"tag_name":"v2.0.0"}));
        for (reply, expected) in [
            (newer(), 1),
            (Response::sample(&json!({"tag_name":VERSION})), 0),
            (Response::sample(&json!({"tag_name":"1.0.1"})), 0),
            (
                Response::sample(&json!({"tag_name":"v2.0.0","draft":true})),
                0,
            ),
            (
                Response::sample(&json!({"tag_name":"v2.0.0","prerelease":true})),
                0,
            ),
            (Response::sample(&json!({"tag_name":"v2.0.0-rc.1"})), 0),
            (Response::default(), 0),
        ] {
            let mut remote = Remote::new(dir.path(), false);
            // Supply the shared in-flight job without using the network.
            remote.update_task = Some(ReleaseJob::start("test-startup", move || reply));
            remote.update_is_automatic = true;
            remote.check_on_startup();
            remote.dashboard_open();
            remote.complete_update();
            let notices = remote
                .events()
                .into_iter()
                .filter(|(kind, v)| {
                    *kind == "release-checked" && v["automatic"] == true && v["version"] == "2.0.0"
                })
                .count();
            assert_eq!(notices, expected);
        }
    }

    #[test]
    fn disabled_automatic_check_does_not_notify_on_manual_lookup() {
        let dir = tempfile::tempdir().unwrap();
        let mut remote = Remote::new(dir.path(), false);
        remote.tick(false);
        assert!(remote.update_task.is_none());
        remote.apply_update(&Response::sample(&json!({"tag_name":"v2.0.0"})), now());
        assert_eq!(remote.releases.state["status"], "available");
        assert!(remote
            .events()
            .iter()
            .any(|(kind, v)| *kind == "release-checked" && v["automatic"] == false));
    }

    #[test]
    fn retry_and_later_polls_recover_without_announcing_stale_cache() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Remote::new(dir.path(), false);
        for (reply, expected) in [
            (Response::default(), None),
            (
                Response::sample(&json!({"tag_name":"v2.0.0"})),
                Some(json!("2.0.0")),
            ),
            (Response::default(), None),
            (
                Response::sample(&json!({"tag_name":"v2.0.1"})),
                Some(json!("2.0.1")),
            ),
            (
                Response::sample(&json!({"tag_name":VERSION})),
                Some(Value::Null),
            ),
        ] {
            r.update_is_automatic = true;
            r.apply_update(&reply, now());
            let event = r
                .events()
                .into_iter()
                .find(|(name, _)| *name == "release-checked");
            assert_eq!(
                event.map(|(_, v)| v),
                expected.map(|v| json!({"automatic":true,"version":v}))
            );
        }
    }

    #[test]
    fn fixture_never_starts_a_network_worker() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Remote::new(dir.path(), true);
        r.check_on_startup();
        assert!(!r.update_is_automatic);
        r.dashboard_open();
        assert!(r.update_task.is_none());
        let empty = Value::Null;
        assert_eq!(r.command("release-history", &empty).unwrap(), json!([]));
        assert_eq!(
            r.command("open-release-history", &json!("v1.0.3")).unwrap(),
            format!("{}/tag/v1.0.3", releases::PAGE)
        );
        assert_eq!(
            r.command("update-release", &empty).unwrap(),
            format!("{}/latest", releases::PAGE)
        );
        assert_eq!(
            {
                r.begin_lookup("update-check");
                r.command("update-check", &empty).unwrap()["status"].clone()
            },
            "error"
        );
        assert!(r.command("update-install", &empty).is_err());
        r.command("reset-view", &json!(true)).unwrap();
        r.command("reset-reminders", &json!(true)).unwrap();
        r.command("reset-refresh", &empty).unwrap();
        r.tick(true);
        assert!(r.reminders());
        assert!(r.reset_task.is_none());
        assert!(r.update_task.is_none());
        assert!(r
            .events()
            .iter()
            .any(|(kind, v)| *kind == "reset" && v["reminders"] == true));
        assert!(r.events().is_empty());
        assert_eq!(
            r.command("reset-source", &empty).unwrap(),
            "https://codex-resets.com/zh-CN"
        );
        assert!(r.command("reset-post", &json!("123")).unwrap().is_null());
    }

    #[test]
    fn slow_release_lookup_does_not_block_announcements_or_duplicate_checks() {
        use std::sync::mpsc;
        let dir = tempfile::tempdir().unwrap();
        let (send, recv) = mpsc::channel();
        let (started, ready) = mpsc::channel();
        let job = ReleaseJob::start("test-release", move || {
            recv.recv_timeout(Duration::from_secs(4)).unwrap();
            Response::sample(&json!({"tag_name":"v2.0.0"}))
        });
        let mut r = Remote::new(dir.path(), false);
        r.update_task = Some(job.clone());
        let remote = Mutex::new(r);
        thread::scope(|scope| {
            let pending = scope.spawn(|| {
                Remote::execute(&remote, "update-check", &Value::Null, |_| {
                    let _ = started.send(());
                })
            });
            ready.recv_timeout(Duration::from_secs(2)).unwrap();
            {
                let mut guard = remote.lock().unwrap();
                assert!(!job.finished());
                assert!(Arc::ptr_eq(
                    &guard.begin_lookup("update-check").unwrap(),
                    &job
                ));
                guard.command("reset-view", &json!(true)).unwrap();
                assert!(guard.resets.visible);
            }
            send.send(()).unwrap();
            assert_eq!(
                pending.join().unwrap().unwrap()["release"]["version"],
                "2.0.0"
            );
        });
        assert!(remote.lock().unwrap().update_task.is_none());
    }

    #[test]
    fn retry_after_supports_delay_or_http_date() {
        let stamp = timestamp("2026-12-02T00:00:00Z").unwrap();
        assert_eq!(retry_after(429, Some("180"), stamp), stamp + 180_000);
        assert_eq!(retry_after(403, Some("7200"), stamp), stamp + 7_200_000);
        assert_eq!(
            retry_after(503, Some("Wed, 02 Dec 2026 00:04:00 GMT"), stamp),
            stamp + 240_000
        );
        assert_eq!(retry_after(429, None, stamp), stamp + 120_000);
        assert_eq!(retry_after(503, None, stamp), 0);
    }
    #[test]
    fn foreground_rechecks_after_quarter_hour_and_obeys_backoff() {
        let dir = tempfile::tempdir().unwrap();
        let mut remote = Remote::new(dir.path(), true);
        let stamp = 1_800_000_000_000;
        remote.apply_update(&Response::sample(&json!({"tag_name":"v2.0.0"})), stamp);
        assert_eq!(remote.foreground_next, stamp + 900_000);
        assert_eq!(remote.releases.next, stamp + 21_600_000);
        remote.apply_update(&Response::default(), stamp);
        assert_eq!(remote.foreground_next, stamp + 300_000);
        remote.apply_update(
            &Response {
                status: 429,
                retry: stamp + 7_200_000,
                ..Default::default()
            },
            stamp,
        );
        assert_eq!(remote.foreground_next, stamp + 7_200_000);
    }
}
