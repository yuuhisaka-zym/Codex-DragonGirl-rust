use super::*;
use chrono_tz::Tz;
use std::collections::HashMap;
impl Service {
    pub(crate) fn export_zone(&self) -> String {
        self.state().zone().name().to_owned()
    }
}
pub(super) struct State {
    pub prefs: Preferences,
    system: String,
    pub instances: Vec<Value>,
    // Quota and status change independently of the watch roots. Task ticks
    // share this small immutable list without cloning accounts every 300 ms.
    pub homes: Arc<[Value]>,
    pub log: Value,
    pub index_error: Value,
    pub tasks: Tasks,
    pub api: HashMap<String, Value>,
    pub host: Value,
    pub refresh: Value,
    pub reminders: bool,
    pub composer_status: Value,
    pending_update: Option<String>,
    last_update_shown: Option<[u32; 3]>,
    pub last_menu: Value,
    pub last_pet: Value,
    pub last_waits: Value,
    pub last_binding: Value,
    selected: String,
}
impl State {
    pub fn new(prefs: Preferences, instances: Vec<Value>, reminders: bool) -> Self {
        Self {
            prefs,
            system: settings::system_zone(),
            homes: Self::homes_for(&instances),
            instances,
            log: json!({"progress":{"total":0,"done":0},"projects":[],"dataRevision":0}),
            index_error: Value::Null,
            tasks: Tasks::default(),
            api: HashMap::new(),
            host: json!({}),
            refresh: Value::Null,
            reminders,
            composer_status: json!("disabled"),
            pending_update: None,
            last_update_shown: None,
            last_menu: Value::Null,
            last_pet: Value::Null,
            last_waits: json!([]),
            last_binding: Value::Null,
            selected: String::new(),
        }
    }
    fn homes_for(items: &[Value]) -> Arc<[Value]> {
        items
            .iter()
            .map(|item| json!({"id":item["id"],"home":item["home"]}))
            .collect()
    }

    pub(super) fn same_profiles(&self, prefs: &Value) -> bool {
        ["aliases", "manualHomes", "hiddenHomes"]
            .iter()
            .all(|key| self.prefs.settings[*key] == prefs[*key])
    }

    // Apply a configuration edit immediately. Keep current readings and
    // progress even when the CLI is still refreshing in another thread.
    pub(super) fn apply_profiles(&mut self, mut items: Vec<Value>) {
        for item in &mut items {
            if let Some(old) = self.instances.iter().find(|i| i["id"] == item["id"]) {
                let mut merged = old.clone();
                for field in ["name", "origin", "pids", "running", "frontmost"] {
                    merged[field] = item[field].clone();
                }
                *item = merged;
            }
        }
        self.replace_instances(items);
        self.select();
    }

    pub fn replace_instances(&mut self, items: Vec<Value>) -> bool {
        let changed = self
            .homes
            .iter()
            .map(|i| (&i["id"], &i["home"]))
            .ne(items.iter().map(|i| (&i["id"], &i["home"])));
        if changed {
            self.homes = Self::homes_for(&items);
            self.tasks.retain_instances(&items);
            self.api
                .retain(|id, _| items.iter().any(|i| i["id"] == *id));
        }
        self.instances = items;
        changed
    }

    pub fn zone(&self) -> Tz {
        settings::zone(&self.prefs.settings, &self.system)
    }
    pub(super) fn selected(&self) -> &str {
        &self.selected
    }
    pub(super) fn summary_current(&self, log: &Value, at: chrono::DateTime<Utc>) -> bool {
        let zone = self.zone();
        log["summaryZone"] == zone.name()
            && log["summaryDay"] == at.with_timezone(&zone).date_naive().to_string()
    }

    // Return whether the dashboard changed and whether to schedule a fresh scan.
    // A fixed reporting zone is independent of changes to the Windows time zone.
    pub(super) fn sync_calendar(
        &mut self,
        system: String,
        at: chrono::DateTime<Utc>,
    ) -> (bool, bool) {
        let old = self.zone();
        let changed = self.system != system;
        self.system = system;
        let stale = self.log["summaryDay"].is_string() && !self.summary_current(&self.log, at);
        if stale {
            for key in ["today", "todayCosts", "summaryDay", "summaryZone"] {
                self.log[key] = Value::Null;
            }
        }
        (changed || stale, old != self.zone() || stale)
    }

    pub(super) fn budget_alerts(&self, at: chrono::DateTime<Utc>) -> Vec<(String, &'static str)> {
        let mut alerts = vec![];
        if !self.summary_current(&self.log, at) {
            return alerts;
        }
        let date = text(&self.log["summaryDay"]);
        let prefs = &self.prefs.settings;
        for i in &self.instances {
            let id = text(&i["id"]);
            for (kind, budget, actual, msg) in [
                (
                    "token",
                    &prefs["tokenBudget"],
                    &self.log["today"]["homes"][id],
                    "今日 Token 预算已用完",
                ),
                (
                    "cost",
                    &prefs["costBudget"],
                    &self.log["todayCosts"][id],
                    "今日预估费用已达到预算",
                ),
            ] {
                let budget = budget.as_f64().unwrap_or(0.);
                if budget > 0. && actual.as_f64().unwrap_or(0.) >= budget {
                    alerts.push((format!("budget:{kind}:{id}:{date}"), msg));
                }
            }
        }
        alerts
    }
    pub fn quiet(&self) -> bool {
        settings::quiet(&self.prefs.settings, self.zone())
    }
    fn update_reminders_enabled(&self) -> bool {
        self.prefs.settings["startupUpdateReminder"] == true
            && self.prefs.settings["updateNotifications"] == true
            && self.prefs.appearance["speechEnabled"] != false
    }
    pub fn apply_update_preferences(&mut self) {
        if !self.update_reminders_enabled() {
            self.pending_update = None;
        }
    }
    // Keep one pending version per process. A successful check reporting
    // no newer release cancels a stale notice, even while the pet is hidden.
    pub fn release_checked(&mut self, version: Option<&str>, automatic: bool) -> bool {
        let next = version.filter(|v| {
            (automatic || self.pending_update.as_deref() == Some(*v))
                && self.update_reminders_enabled()
                && remote::release_number(v)
                    > self
                        .last_update_shown
                        .max(remote::release_number(remote::VERSION))
        });
        if next == self.pending_update.as_deref() {
            return false;
        }
        self.pending_update = next.map(str::to_owned);
        true
    }
    pub fn update_shown(&mut self, version: &str) -> bool {
        // A late acknowledgement for an old bubble must not consume a newer one.
        if self.pending_update.as_deref() != Some(version) {
            return false;
        }
        self.last_update_shown = remote::release_number(version);
        self.pending_update = None;
        true
    }
    pub fn select(&mut self) {
        let i = self
            .instances
            .iter()
            .find(|i| i["home"] == self.prefs.settings["selectedHome"])
            .or_else(|| {
                if self.prefs.settings["mode"] != "follow" {
                    return None;
                }
                let pid = self.host["pid"].as_u64().filter(|p| *p != 0)?;
                self.instances.iter().find(|i| {
                    i["pids"]
                        .as_array()
                        .is_some_and(|ids| ids.iter().any(|p| p.as_u64() == Some(pid)))
                })
            })
            .or_else(|| self.instances.iter().find(|i| i["frontmost"] == true))
            .or_else(|| self.instances.iter().find(|i| i["id"] == self.selected))
            .or_else(|| self.instances.first());
        self.selected = i.map_or("", |v| text(&v["id"])).to_owned();
    }
    fn enrich(&self, i: &Value) -> Value {
        let mut item = i.clone();
        let id = text(&i["id"]);
        let log = &self.log["byHome"][id];
        accounts::apply_log(&mut item, &log["quota"], &log["account"]);
        item["taskState"] = json!(self.tasks.status(id, log));
        item["apiUsage"] = self.api.get(id).cloned().unwrap_or_default();
        item
    }
    pub fn snapshot(&self) -> Value {
        let items: Vec<_> = self.instances.iter().map(|i| self.enrich(i)).collect();
        json!({"settings":self.prefs.settings,"systemZone":self.system,"nativeDesktop":true,"startupSupported":true,
        "instances":items,"progress":self.log["progress"],"indexedAt":self.log["indexedAt"],"dataRevision":self.log["dataRevision"],
        "refreshState":self.refresh,"indexError":self.index_error,"nativeError":null,"screenPermission":null,
        "projects":self.log["projects"],"summary":self.log["summary"],"today":self.log["today"],
        "appearance":self.prefs.appearance,"appVersion":remote::VERSION,"shellVersion":remote::VERSION,
        "dashboardVisible":true,"resetReminders":self.reminders,"composerStatus":self.composer_status})
    }
    pub(super) fn tick_tasks(&mut self, silent: bool) -> bool {
        self.tasks.tick(silent, &self.selected)
    }
    pub fn runtime(&self) -> Value {
        let mut out = self
            .tasks
            .runtime(&self.selected, self.zone(), self.quiet());
        // Instance IDs in this application are truncated SHA-256 digests.
        if self.selected.len() == 20 && self.selected.bytes().all(|b| b.is_ascii_hexdigit()) {
            out["accountKey"] = json!(self.selected);
        }
        out
    }
    pub fn menu(&self) -> Value {
        let title = self
            .instances
            .iter()
            .find(|i| i["id"] == self.selected)
            .and_then(|i| i["name"].as_str())
            .unwrap_or("龙娘");
        json!({"title":title,"scale":self.prefs.appearance["scale"],"expressions":self.prefs.settings["expressionsEnabled"]})
    }
    // A binding stays on the native side. WebView never receives the profile
    // directory, PID list, profile settings or credentials.
    pub fn binding(&self) -> Value {
        let item = self.instances.iter().find(|i| i["id"] == self.selected);
        let home = item.and_then(|i| i["home"].as_str()).unwrap_or("");
        let settings = &self.prefs.settings;
        let position = &settings["followOffsets"][home];
        let pinned = item
            .filter(|_| !home.is_empty() && settings["selectedHome"] == home)
            .map(|i| json!({"pids":i["pids"]}));
        json!({"home":home,"offset":position,"pinned":pinned,"showComposerUsage":settings["showComposerUsage"]==true})
    }
    pub fn pet(&self) -> Value {
        let s = &self.prefs.settings;
        let a = &self.prefs.appearance;
        let mut prefs = json!({});
        for key in [
            "mode",
            "characterId",
            "dragonCosId",
            "dragonDoulongUnlocked",
            "dragonHornsVisible",
            "dragonHairstyleId",
            "dragonOutfitId",
            "dragonEyeId",
            "dragonEyeColor",
            "motion",
            "flip",
            "autoFlip",
            "eyeTracking",
            "blinkEnabled",
            "expressionsEnabled",
            "dragonFrameRate",
            "bubbleSeconds",
            "bubbleScale",
            "questionSound",
            "approvalSound",
            "startupUpdateReminder",
            "updateNotifications",
            "updateSound",
            "pinnedBubble",
            "soundEnabled",
            "volume",
            "eventVolumes",
            "eventSounds",
            "lowQuota",
            "showProFiveHourQuota",
            "bubbleTemplate",
        ] {
            prefs[key] = s[key].clone();
        }
        prefs["speechEnabled"] = a["speechEnabled"].clone();
        prefs["blink"] = s["blinkEnabled"].clone();
        prefs["followEyes"] = s["eyeTracking"].clone();
        let quiet = self.quiet();
        prefs["soundEnabled"] = json!(s["soundEnabled"] == true && !quiet);
        let mut out = self.runtime();
        out["settings"] = prefs;
        out["appearance"] = json!({"scale":a["scale"],"snapEnabled":a["snapEnabled"],"speechEnabled":a["speechEnabled"]});
        out["todayTokens"] = self.log["today"]["homes"][&self.selected].clone();
        out["timezone"] = json!(self.zone().name());
        out["quiet"] = json!(quiet);
        // The minute tick and saved settings both republish this snapshot.
        // Do not consume a deferred reminder until the pet actually shows it.
        if !quiet && self.update_reminders_enabled() {
            out["updateVersion"] = json!(self.pending_update);
        }
        out["instance"]=self.instances.iter().find(|i|i["id"]==self.selected).map(|raw|{
            let i=self.enrich(raw);
            // tapExpression prioritizes the Codex week. Do not expose arbitrary bucket IDs.
            let buckets: Vec<_> = i["quota"]["buckets"].as_array().into_iter().flatten().map(|b| {
                let mut bucket = json!({"windows":b["windows"],"plan":b["plan"],"name":b["name"]});
                if b["id"] == "codex" {
                    bucket["id"] = json!("codex");
                }
                bucket
            }).collect();
            let quota=if i["quota"].is_object(){json!({"buckets":buckets,"gatewayUsage":i["quota"]["gatewayUsage"]})}else{Value::Null};
            let account=if i["account"].is_object(){json!({"type":i["account"]["type"],"planType":i["account"]["planType"]})}else{Value::Null};
            json!({"account":account,"taskState":i["taskState"],"stale":i["stale"],"quotaUnavailable":i["quotaUnavailable"],"error":i["error"],"quota":quota,"apiUsage":i["apiUsage"]})
        }).unwrap_or_default();
        out
    }
    pub fn diagnostics(&self) -> Value {
        let items: Vec<_> = self
            .instances
            .iter()
            .enumerate()
            .map(|(n, raw)| {
                let i = self.enrich(raw);
                json!({"instance":n+1,"running":i["running"],"source":i["origin"],
                "plan":i["account"]["planType"],"quotaSource":i["quota"]["source"],
                "capturedAt":i["quota"]["capturedAt"],"hasError":!i["error"].is_null(),
                "error":accounts::diagnostic_error(&i["error"]),"apiError":i["apiUsage"]["error"]})
            })
            .collect();
        let p = &self.log["progress"];
        let errors: Vec<_> = p["errors"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|e| {
                let instance = self
                    .instances
                    .iter()
                    .position(|i| i["id"] == e["home"])
                    .map(|n| n + 1);
                let file = Path::new(text(&e["file"]))
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or_default();
                json!({"instance":instance,"file":file,"message":e["message"]})
            })
            .collect();
        let index_error = match self.index_error.as_str() {
            Some(message) if message.contains(['/', '\\', '@']) => {
                json!("账本文件读写失败，请检查文件权限或可用空间")
            }
            _ => self.index_error.clone(),
        };
        json!({"version":remote::VERSION,"shellVersion":remote::VERSION,
            "platform":"win32","arch":"x64","backend":"rust",
            "indexError":index_error,"screenPermission":null,"nativeError":null,
            "progress":{"done":p["done"],"total":p["total"],"building":p["building"],
                "complete":p["complete"],"errorCount":errors.len(),"errors":errors},"instances":items})
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rust_version_is_the_only_update_baseline() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(Preferences::load(dir.path()).unwrap(), vec![], false);
        assert_eq!(s.snapshot()["appVersion"], env!("CARGO_PKG_VERSION"));
        for tag in [remote::VERSION, "0.0.1", "v99.0.0-beta.1"] {
            assert!(!s.release_checked(Some(tag), true));
            assert!(s.pet()["updateVersion"].is_null());
        }
    }

    #[test]
    fn quiet_hours_defer_only_the_latest_update_and_acknowledge_by_version() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(Preferences::load(dir.path()).unwrap(), vec![], false);
        s.prefs.settings["quietStart"] = json!("00:00");
        s.prefs.settings["quietEnd"] = json!("00:00");
        assert!(s.release_checked(Some("2.0.8"), true));
        assert!(s.release_checked(Some("2.0.9"), true));
        assert!(s.pet()["updateVersion"].is_null());
        assert_eq!(s.pet()["settings"]["soundEnabled"], false);
        s.prefs.settings["quietEnd"] = json!("");
        assert_eq!(s.pet()["updateVersion"], "2.0.9");
        assert!(!s.update_shown("2.0.8"));
        assert_eq!(s.pet()["updateVersion"], "2.0.9");
        assert!(s.update_shown("2.0.9"));
        assert!(!s.release_checked(Some("2.0.9"), true));
        assert!(!s.release_checked(Some("2.0.8"), true));
        assert!(s.pet()["updateVersion"].is_null());
        assert!(s.release_checked(Some("2.0.10"), true));
        assert_eq!(s.pet()["updateVersion"], "2.0.10");
        assert!(s.release_checked(None, true));
        assert!(s.pet()["updateVersion"].is_null());
        let mut restart = State::new(Preferences::load(dir.path()).unwrap(), vec![], false);
        assert!(restart.release_checked(Some("2.0.9"), true));
    }

    #[test]
    fn update_preferences_separate_check_notification_and_audio() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(Preferences::load(dir.path()).unwrap(), vec![], false);
        let release = Some("2.0.8");
        assert!(!s.release_checked(release, false));
        for key in ["startupUpdateReminder", "updateNotifications"] {
            assert!(s.release_checked(release, true));
            s.prefs.settings[key] = json!(false);
            s.apply_update_preferences();
            assert!(!s.release_checked(release, true));
            s.prefs.settings[key] = json!(true);
            assert!(s.pet()["updateVersion"].is_null());
        }
        s.prefs.settings["updateSound"] = json!(false);
        assert!(s.release_checked(release, true));
        assert_eq!(s.pet()["settings"]["updateSound"], false);
        assert_eq!(s.pet()["updateVersion"], "2.0.8");
        s.prefs.appearance["speechEnabled"] = json!(false);
        s.apply_update_preferences();
        assert!(s.pet()["updateVersion"].is_null());
    }

    #[test]
    fn midnight_cannot_spend_the_new_budget_alert_before_reindexing() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![json!({"id":"A"})],
            false,
        );
        s.system = "Asia/Shanghai".into();
        s.prefs.settings["tokenBudget"] = json!(100);
        s.prefs.settings["costBudget"] = json!(2);
        s.log = json!({"summaryDay":"2026-04-01","summaryZone":"Asia/Shanghai",
            "today":{"homes":{"A":130}},"todayCosts":{"A":2}});
        let before = "2026-04-01T15:59:59Z"
            .parse::<chrono::DateTime<Utc>>()
            .unwrap();
        let midnight = before + chrono::Duration::seconds(1);
        assert_eq!(s.budget_alerts(before).len(), 2);
        assert!(s.budget_alerts(midnight).is_empty());
        assert_eq!(
            s.sync_calendar("Asia/Shanghai".into(), midnight),
            (true, true)
        );
        assert!(s.log["today"].is_null());
        assert_eq!(
            s.sync_calendar("Asia/Shanghai".into(), midnight),
            (false, false)
        );
        s.log = json!({"summaryDay":"2026-04-02","summaryZone":"Asia/Shanghai","today":{"homes":{"A":0}}});
        assert!(s.budget_alerts(midnight).is_empty());
        s.log["today"]["homes"]["A"] = json!(100);
        let alerts = s.budget_alerts(midnight);
        assert_eq!(alerts[0].0, "budget:token:A:2026-04-02");
        let mut accounts = Accounts::new(dir.path(), true);
        assert!(accounts.mark_alert(&alerts[0].0));
        assert!(!accounts.mark_alert(&alerts[0].0));
        assert_eq!(s.sync_calendar("Asia/Tokyo".into(), midnight), (true, true));
        assert!(s.budget_alerts(midnight).is_empty());
        s.prefs.settings["timezone"] = json!("UTC");
        assert_eq!(
            s.sync_calendar("Europe/Paris".into(), midnight),
            (true, false)
        );
        assert_eq!(s.zone(), chrono_tz::UTC);
    }

    #[test]
    fn diagnostics_distinguish_query_and_index_failures_without_account_paths() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![json!({"id":"private","home":"private-home","error":"查询被限流，稍后自动重试"})],
            false,
        );
        s.api.insert(
            "private".into(),
            json!({"error":"rate-limit","secret":"private-key"}),
        );
        s.log["progress"] = json!({"building":true,"done":2,"total":2,"complete":true,
            "errors":[{"home":"private","file":"private/example.jsonl","message":"无法读取或解析日志"}]});
        s.index_error = json!("重建已回滚");
        let result = s.diagnostics();
        assert_eq!(result["shellVersion"], env!("CARGO_PKG_VERSION"));
        assert_eq!(result["version"], remote::VERSION);
        assert_eq!(result["instances"][0]["error"], "查询被限流，稍后自动重试");
        assert_eq!(result["instances"][0]["apiError"], "rate-limit");
        assert_eq!(result["progress"]["errors"][0]["file"], "example.jsonl");
        assert_eq!(
            result["progress"]["errors"][0]["message"],
            "无法读取或解析日志"
        );
        assert_eq!(result["indexError"], "重建已回滚");
        assert!(!result.to_string().contains("private"));
        s.instances[0]["error"] = json!("legacy cached error - Bearer private");
        s.index_error = json!("cannot open C:/private/usage.sqlite");
        assert!(!s.diagnostics().to_string().contains("private"));
    }
    #[test]
    fn explicit_selection_then_current_window_then_foreground() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![
                json!({"id":"A","home":"one","frontmost":true,"pids":[11]}),
                json!({"id":"B","home":"two","pids":[21,22]}),
            ],
            false,
        );
        s.host = json!({"pid":22});
        s.select();
        assert_eq!(s.selected, "B");
        s.prefs.settings["selectedHome"] = json!("one");
        s.select();
        assert_eq!(s.selected, "A");
        s.prefs.settings["selectedHome"] = json!("");
        s.host = json!({});
        s.select();
        assert_eq!(s.selected, "A");
    }

    #[test]
    fn changing_profiles_preserves_readings_and_selects_the_new_home_immediately() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![json!({"id":"a","home":"one","name":"A","identity":"current","loading":true})],
            false,
        );
        let old = state.prefs.settings.clone();
        state.prefs.settings["selectedHome"] = json!("two");
        state.prefs.settings["manualHomes"] = json!(["two"]);
        state.apply_profiles(vec![
            json!({"id":"a","home":"one","name":"renamed"}),
            json!({"id":"b","home":"two"}),
        ]);
        assert_eq!(state.selected(), "b");
        assert_eq!(state.instances[0]["name"], "renamed");
        assert_eq!(state.instances[0]["identity"], "current");
        assert_eq!(state.instances[0]["loading"], true);
        assert!(!state.same_profiles(&old));
    }

    #[test]
    fn watch_roots_only_change_on_profile_changes() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![json!({"id":"a","home":"one","quota":{"private":true}})],
            false,
        );
        let before = state.homes.clone();
        state.api.insert("a".into(), json!({"reading":1}));
        assert!(!state.replace_instances(vec![json!({"id":"a","home":"one","name":"renamed"})]));
        assert!(Arc::ptr_eq(&before, &state.homes));
        assert_eq!(before[0], json!({"id":"a","home":"one"}));
        assert!(state.replace_instances(vec![json!({"id":"b","home":"two"})]));
        assert!(state.api.is_empty());
        assert_eq!(state.homes[0]["id"], "b");
        assert!(!Arc::ptr_eq(&before, &state.homes));
    }

    #[test]
    fn wardrobe_changes_reach_both_dashboard_and_pet() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(Preferences::load(dir.path()).unwrap(), vec![], false);
        for item in [
            json!({"slotId":"cos","itemId":"gemini"}),
            json!({"slotId":"horns","itemId":"hide"}),
        ] {
            s.prefs
                .change(dir.path(), "dragon-equipment", &item, true)
                .unwrap();
        }
        for view in [s.snapshot(), s.pet()] {
            assert_eq!(view["settings"]["dragonCosId"], "gemini");
            assert_eq!(view["settings"]["dragonDoulongUnlocked"], false);
            assert_eq!(view["settings"]["dragonHornsVisible"], false);
        }
        for item in [
            json!({"slotId":"cos","itemId":"minimax","unlockDoulong":true}),
            json!({"slotId":"cos","itemId":"doulong"}),
        ] {
            s.prefs
                .change(dir.path(), "dragon-equipment", &item, true)
                .unwrap();
            for view in [s.snapshot(), s.pet()] {
                assert_eq!(view["settings"]["dragonCosId"], item["itemId"]);
                assert_eq!(view["settings"]["dragonDoulongUnlocked"], true);
                assert_eq!(view["settings"]["dragonHornsVisible"], false);
            }
        }
    }

    #[test]
    fn pet_excludes_profile_and_readings() {
        let dir = tempfile::tempdir().unwrap();
        let mut s = State::new(
            Preferences::load(dir.path()).unwrap(),
            vec![
                json!({"id":"private","home":"private-home","identity":"private-account","account":{"planType":"plus","email":"private"},"quota":{"accountId":"private","buckets":[{"id":"private-bucket"},{"id":"codex"}]}}),
            ],
            false,
        );
        s.select();
        let pet = s.pet();
        assert_eq!(pet["instance"]["account"]["planType"], "plus");
        let buckets = &pet["instance"]["quota"]["buckets"];
        assert!(buckets[0].get("id").is_none());
        assert_eq!(buckets[1]["id"], "codex");
        assert!(!s.pet().to_string().contains("private"));
        assert!(!s.diagnostics().to_string().contains("private"));
    }
}
