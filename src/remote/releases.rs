//! Only Rust release metadata and published text cross into the WebView.
//! Release links are built from the pinned repository and validated tags.
use super::{timestamp, Response, VERSION};
use serde_json::{json, Value};

pub(crate) const API: &str =
    "https://api.github.com/repos/yuuhisaka-zym/Codex-DragonGirl-rust/releases";
pub(crate) const PAGE: &str = "https://github.com/yuuhisaka-zym/Codex-DragonGirl-rust/releases";
pub(super) const MIME: &str = "application/vnd.github+json";
const HOUR: i64 = 3_600_000;
const PERIOD: i64 = 6 * HOUR;

pub(crate) fn version(tag: &str) -> Option<[u32; 3]> {
    let mut parts = tag.strip_prefix('v').unwrap_or(tag).split('.');
    let mut result = [0; 3];
    for component in &mut result {
        let part = parts.next()?;
        if part.len() > 9
            || part.len() > 1 && part.starts_with('0')
            || !part.bytes().all(|c| c.is_ascii_digit())
        {
            return None;
        }
        *component = part.parse().ok()?;
    }
    parts.next().is_none().then_some(result)
}

pub(super) fn url(tag: &Value) -> Value {
    match tag.as_str().filter(|s| version(s).is_some()) {
        Some(s) => json!(format!("{PAGE}/tag/{s}")),
        None => json!(PAGE),
    }
}

pub(crate) fn is_release_page(url: &str) -> bool {
    match url.strip_prefix(PAGE) {
        Some("" | "/latest") => true,
        Some(path) => path.strip_prefix("/tag/").and_then(version).is_some(),
        None => false,
    }
}

fn tag(release: &Value) -> Option<&str> {
    if release["draft"] == true || release["prerelease"] == true {
        return None;
    }
    // GitHub identifies each release by its API URL. Reject mismatched
    // repository metadata, and always construct browser links locally.
    if let Some(url) = release.get("url") {
        let id = url.as_str()?.strip_prefix(API)?.strip_prefix('/')?;
        if id.is_empty() || !id.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
    }
    release["tag_name"]
        .as_str()
        .filter(|s| version(s).is_some())
}

fn excerpt(v: &Value, limit: usize) -> String {
    v.as_str()
        .unwrap_or_default()
        .trim()
        .chars()
        .take(limit)
        .collect()
}

fn entry(r: &Value) -> Option<Value> {
    let tag = tag(r)?;
    let published = &r["published_at"];
    timestamp(published.as_str()?)?;
    Some(
        json!({"tag":tag,"version":tag.trim_start_matches('v'),"published":published,
        "title":excerpt(&r["name"],160),"notes":excerpt(&r["body"],24000)}),
    )
}

pub(super) struct Releases {
    pub(super) state: Value,
    pub(super) next: i64,
    pub(super) retry: i64,
    pub(super) history: Value,
    pub(super) history_next: i64,
}

impl Releases {
    pub(super) fn new() -> Self {
        Self {
            state: json!({"status":"idle","current":VERSION,"release":null,"error":""}),
            next: 0,
            retry: 0,
            history: json!([]),
            history_next: 0,
        }
    }

    pub(super) fn page(&self) -> Value {
        self.state["release"]
            .get("page")
            .cloned()
            .unwrap_or_else(|| json!(format!("{PAGE}/latest")))
    }

    pub(super) fn merge_history(&mut self, reply: &Response, now: i64) {
        self.history_next = now + 15 * 60_000;
        if matches!(reply.status, 403 | 429) {
            self.history_next = (now + HOUR).max(reply.retry);
        }
        self.history_next = self.history_next.max(reply.retry);
        if let Some(data) = reply.json().as_array() {
            self.history = Value::Array(data.iter().filter_map(entry).collect());
            self.history_next = now + PERIOD;
        }
    }

    pub(super) fn checked(&mut self, reply: &Response, now: i64) {
        self.next = now + 5 * 60_000;
        self.state["status"] = if self.state["release"].is_object() {
            json!("available")
        } else {
            json!("error")
        };
        self.state["error"] = match reply.status {
            403 | 429 => {
                self.retry = (now + HOUR).max(reply.retry);
                self.next = self.retry;
                json!("GitHub 暂时限制了检查频率，请稍后重试。")
            }
            503 if reply.retry > now => {
                self.retry = reply.retry;
                self.next = self.next.max(self.retry);
                json!("GitHub 暂时不可用，请稍后重试。")
            }
            0 => json!("连接 GitHub 失败，请检查网络后重试。"),
            200..=299 => {
                let data = reply.json();
                if let Some(name) = tag(&data) {
                    let newer = version(name) > version(VERSION);
                    self.state["release"] = if newer {
                        json!({"version":name.trim_start_matches('v'),"page":url(&data["tag_name"]),
                            "notes":excerpt(&data["body"],24000),"published":data["published_at"].as_str().unwrap_or_default()})
                    } else {
                        Value::Null
                    };
                    self.state["status"] = json!(if newer { "available" } else { "current" });
                    self.next = now + PERIOD;
                    json!("")
                } else {
                    json!("最新正式版的发布信息不完整，请稍后重试。")
                }
            }
            status => json!(format!("获取版本失败（HTTP {status}），请稍后重试。")),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_release_checks_compare_against_the_installed_build() {
        let repo = "yuuhisaka-zym/Codex-DragonGirl-rust";
        assert_eq!(API, format!("https://api.github.com/repos/{repo}/releases"));
        assert_eq!(PAGE, format!("https://github.com/{repo}/releases"));
        let mut releases = Releases::new();
        let current = env!("CARGO_PKG_VERSION");
        assert_eq!(releases.state["current"], current);
        let [major, minor, patch] = version(current).unwrap();
        let next = format!("v{major}.{minor}.{}", patch + 1);
        let release = |tag: &str| {
            Response::sample(&json!({
                "tag_name":tag,"url":format!("{API}/1234"),
                "draft":false,"prerelease":false,"published_at":"2026-12-28T16:02:27Z"
            }))
        };
        releases.checked(&release(&next), 10);
        assert_eq!(releases.state["status"], "available");
        assert_eq!(releases.page(), format!("{PAGE}/tag/{next}"));
        releases.checked(&release(&format!("v{current}")), 20);
        assert_eq!(releases.state["status"], "current");
        assert!(releases.state["release"].is_null());
        assert_eq!(releases.page(), format!("{PAGE}/latest"));
    }

    #[test]
    fn both_endpoints_drop_unpublished_or_unrelated_releases() {
        let mut releases = Releases::new();
        for flags in [
            json!({"draft":true}),
            json!({"prerelease":true}),
            json!({"url":"https://api.github.com/repos/InhamiRei/Codex-DragonGirl/releases/1234"}),
            json!({"url":format!("{API}/123/extra")}),
            json!({"tag_name":"v9.9.9-rc.1"}),
        ] {
            let mut item = json!({"tag_name":"v9.9.9","published_at":"2026-12-28T16:02:27Z"});
            item.as_object_mut()
                .unwrap()
                .extend(flags.as_object().unwrap().clone());
            releases.checked(&Response::sample(&item), 10);
            assert!(releases.state["release"].is_null());
            releases.merge_history(&Response::sample(&json!([item])), 20);
            assert_eq!(releases.history, json!([]));
        }
    }

    #[test]
    fn reads_only_stable_tags_and_discards_assets_and_supplied_urls() {
        for bad in [
            "v01.2.3",
            "1.1",
            "v0.1.2-beta",
            "0.1.2.3",
            "1.1.1234567890",
            "1.2.3/../evil",
            "https://bad.invalid",
        ] {
            assert_eq!(url(&json!(bad)), PAGE);
        }
        assert!(version("v1.10.0") > version("1.9.9"));
        let mut releases = Releases::new();
        let good = json!({"tag_name":"v2.0.0","body":" test ","published_at":"2026-01-02T00:00:00Z",
            "html_url":"https://bad.invalid","assets":[{"url":"https://bad.invalid"}]});
        releases.checked(&Response::sample(&good), 10);
        assert_eq!(releases.state["status"], "available");
        assert_eq!(releases.page(), format!("{PAGE}/tag/v2.0.0"));
        assert!(!releases.state.to_string().contains("bad.invalid"));
        releases.checked(&Response::default(), 20);
        assert_eq!(releases.state["status"], "available");
        assert!(!releases.state["error"].as_str().unwrap().is_empty());
        let mut draft = good.clone();
        draft["draft"] = json!(true);
        releases.merge_history(
            &Response::sample(&json!([good,draft,{"tag_name":"v1.4.0"}])),
            100,
        );
        assert_eq!(releases.history.as_array().unwrap().len(), 1);
        assert_eq!(releases.history[0]["notes"], "test");
        assert!(!releases.history.to_string().contains("bad.invalid"));
        releases.merge_history(
            &Response {
                status: 429,
                ..Default::default()
            },
            200,
        );
        assert_eq!(releases.history_next, 200 + HOUR);
        assert_eq!(releases.history[0]["tag"], "v2.0.0");
        releases.checked(&Response::sample(&json!({"tag_name":"1.0.0"})), 30);
        assert_eq!(releases.state["status"], "current");
        assert_eq!(releases.page(), format!("{PAGE}/latest"));
    }
}
