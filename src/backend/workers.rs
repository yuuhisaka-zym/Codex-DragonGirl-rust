//! Long operations own their respective backend locks, never a global request
//! queue. Task ticks and Win32 notifications stay live during remote calls.
use super::*;
use chrono::{Datelike, Local, Timelike};
impl Service {
    pub(super) fn workers(self: &Arc<Self>, since: i64, rx: mpsc::Receiver<(String, Value)>) {
        let s = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(250));
            {
                let mut st = s.state();
                st.last_pet = Value::Null;
                st.last_menu = Value::Null;
            }
            s.publish();
            while !s.stopped() {
                let event = rx.recv_timeout(Duration::from_millis(500));
                if s.flush_pending() {
                    s.publish();
                }
                if let Ok((name, p)) = event {
                    if name != "flush-settings" {
                        let _ = s.call(&name, p);
                    }
                }
            }
        });
        if self.fixture {
            return;
        }
        // Only a companion launched by the host watcher follows the host's
        // lifetime. A manual open or tray dashboard keeps it running.
        if self.startup.managed() {
            let s = self.clone();
            thread::spawn(move || {
                let mut lifetime = s.startup.tracker();
                while s.startup.managed() && !s.stopped() {
                    let follow = {
                        let state = s.state();
                        state.prefs.settings["mode"] == "follow"
                            && settings::startup_mode(&state.prefs.settings) == "codex"
                    };
                    if lifetime.should_exit(follow) && !s.stopped() {
                        let app = s.app.clone();
                        let _ = s.app.run_on_main_thread(move || {
                            let service = app.state::<Arc<Service>>();
                            if service.startup.managed()
                                && service.state().prefs.settings["mode"] == "follow"
                            {
                                app.exit(0);
                            }
                        });
                        break;
                    }
                    thread::sleep(Duration::from_secs(1));
                }
            });
        }
        let s = self.clone();
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(500));
            while !s.stopped() {
                if !s.paused.load(Ordering::Acquire) {
                    s.poll_accounts(false);
                }
                thread::sleep(Duration::from_secs(2));
            }
        });
        let s = self.clone();
        thread::spawn(move || {
            let mut next = Instant::now();
            while !s.stopped() {
                if !s.paused.load(Ordering::Acquire)
                    && (s.rescan.swap(false, Ordering::AcqRel) || Instant::now() >= next)
                {
                    let _ = s.scan(false);
                    let seconds = s.state().prefs.settings["scanSeconds"]
                        .as_f64()
                        .unwrap_or(15.);
                    next = Instant::now() + Duration::from_secs_f64(seconds);
                }
                thread::sleep(Duration::from_millis(500));
            }
        });
        let (tx, rx) = mpsc::channel();
        let s = self.clone();
        thread::spawn(move || s.tasks(since, tx));
        let s = self.clone();
        thread::spawn(move || {
            while !s.stopped() {
                if !s.paused.load(Ordering::Acquire) {
                    s.poll_api(false);
                }
                if let Ok((starts, ends)) = rx.recv_timeout(Duration::from_secs(2)) {
                    if s.stopped() {
                        break;
                    }
                    let mut api = s.api.lock().unwrap();
                    let updates = api.observe_tasks(&starts, &ends);
                    let changed = s.store_api(&api);
                    drop(api);
                    s.relay_updates(updates);
                    if changed {
                        s.publish()
                    }
                }
            }
        });
        let s = self.clone();
        thread::spawn(move || {
            let mut minute = -1;
            let mut next_meal = Instant::now();
            while !s.stopped() {
                if !s.paused.load(Ordering::Acquire) {
                    let time = now() / 60000;
                    if time != minute {
                        minute = time;
                        next_meal = Instant::now();
                        s.publish();
                    }
                    if Instant::now() >= next_meal {
                        s.meal();
                        next_meal = Instant::now() + Duration::from_secs(3);
                    }
                    if let Ok(mut r) = s.remote.try_lock() {
                        let automatic = s.state().prefs.settings["startupUpdateReminder"] == true;
                        r.tick(automatic);
                        s.drain_remote(&mut r)
                    }
                }
                thread::sleep(Duration::from_secs(1));
            }
        });
    }
    fn tasks(&self, since: i64, tx: mpsc::Sender<(Vec<Value>, Vec<Value>)>) {
        let mut watcher = Tailer::new(since);
        let mut next = Instant::now();
        while !self.stopped() {
            if !self.paused.load(Ordering::Acquire) {
                let (homes, every) = {
                    let s = self.state();
                    watcher.sync_approvals(&s.tasks);
                    (
                        s.homes.clone(),
                        s.prefs.settings["taskCheckSeconds"].as_f64().unwrap_or(2.) as u64,
                    )
                };
                let mut events =
                    watcher.poll(&homes, every, self.resume.swap(false, Ordering::AcqRel));
                let mut changed = events
                    .iter()
                    .any(|v| !matches!(text(&v["status"]), "progress" | "history"));
                let mut observations = None;
                let (runtime, notice) = {
                    let mut s = self.state();
                    let silent = s.quiet();
                    let sub = s.prefs.settings["subagentNotifications"] == true;
                    if !events.is_empty() && !Arc::ptr_eq(&homes, &s.homes) {
                        // A profile may have been removed while the watcher read its log.
                        events.retain(|row| s.homes.iter().any(|i| i["id"] == row["home"]));
                    }
                    let settings = &s.prefs.settings;
                    let audible = |event: &str| {
                        settings["soundEnabled"] == true
                            && settings["volume"].as_f64().unwrap_or(0.35) > 0.
                            && settings["eventVolumes"][event].as_f64().unwrap_or(1.) > 0.
                    };
                    let question = settings["questionSound"] == true && audible("question");
                    let approval = settings["approvalSound"] == true && audible("approval");
                    changed |= s
                        .tasks
                        .update_waits(&mut events, silent, question, approval);
                    if !events.is_empty() {
                        let pair = s.tasks.update(events, silent, sub);
                        if !pair.0.is_empty() || !pair.1.is_empty() {
                            observations = Some(pair);
                        }
                    }
                    let tick = changed || Instant::now() >= next;
                    if tick {
                        next = Instant::now() + Duration::from_secs(1)
                    }
                    let runtime = (tick && (s.tick_tasks(silent) || changed)).then(|| s.runtime());
                    let mut notice = s.tasks.notice(silent, sub);
                    if let Some(n) = notice.as_ref().filter(|n| !n["waitId"].is_null()) {
                        if silent
                            || !match text(&n["event"]) {
                                "question" => question,
                                "approval" => approval,
                                _ => false,
                            }
                        {
                            notice = None;
                        }
                    }
                    if let Some(n) = notice.as_mut().filter(|n| n["dialogueKind"] == "complete") {
                        let home = text(&n["home"]).to_owned();
                        n["focusOnClick"] = json!(
                            !home.is_empty()
                                && home == s.selected()
                                && s.prefs.settings["mode"] == "follow"
                        );
                        if n["relay"].is_null() {
                            if let Some(source) =
                                s.api.get(&home).filter(|v| v["relay"]["enabled"] == true)
                            {
                                let mut pending = source.clone();
                                pending["relay"]["last"] = json!({"status":"loading"});
                                n["relay"] = pending;
                            }
                        }
                    }
                    (runtime, notice)
                };
                if let Some(v) = runtime {
                    self.emit("task-runtime", &v)
                }
                if let Some(v) = notice {
                    if v["waitId"].is_null() {
                        self.emit("notice", &v)
                    } else {
                        self.emit("wait-sound", &v["event"])
                    }
                }
                // Publish the notice first so cached, synchronous fees cannot
                // arrive before the matching bubble exists.
                if let Some(pair) = observations {
                    let _ = tx.send(pair);
                }
                if changed {
                    self.publish()
                }
            }
            thread::sleep(Duration::from_millis(300));
        }
    }
    fn update_calendar(&self) {
        let system = settings::system_zone();
        let (changed, rescan) = self.state().sync_calendar(system, Utc::now());
        if rescan {
            self.rescan.store(true, Ordering::Release);
        }
        if changed {
            self.publish();
        }
    }

    fn update_instances(&self, items: &[Value], prefs: &Value) {
        let mut s = self.state();
        if !s.same_profiles(prefs) || s.instances == items {
            return;
        }
        if s.replace_instances(items.to_vec()) {
            self.rescan.store(true, Ordering::Release);
        }
        drop(s);
        self.publish();
    }

    fn poll_accounts(&self, force: bool) -> Value {
        self.update_calendar();
        let mut a = self.accounts.lock().unwrap();
        if force {
            a.invalidate_discovery();
        }
        let (prefs, host) = {
            let s = self.state();
            (s.prefs.settings.clone(), s.host.clone())
        };
        let items = a.discover(&prefs, &host);
        self.update_instances(&items, &prefs);
        let result = a.refresh_with_progress(&items, &host, force, |id, delta, counts| {
            let mut s = self.state();
            if let Some(row) = s.instances.iter_mut().find(|item| item["id"] == id) {
                if let (Some(row), Value::Object(data)) = (row.as_object_mut(), delta) {
                    row.extend(data);
                }
            }
            if force && s.refresh["running"] == true {
                for key in ["total", "success", "failed", "skipped"] {
                    s.refresh[key] = counts[key].clone();
                }
            }
            drop(s);
            self.publish();
        });
        let (prefs, host) = {
            let s = self.state();
            (s.prefs.settings.clone(), s.host.clone())
        };
        let items = a.discover(&prefs, &host);
        self.update_instances(&items, &prefs);
        // A slow CLI request can straddle midnight or a Windows time-zone change.
        self.update_calendar();
        let (silent, alerts) = {
            let s = self.state();
            (s.quiet(), s.budget_alerts(Utc::now()))
        };
        let mut notices = a.take_notices();
        for (key, msg) in alerts {
            if a.mark_alert(&key) {
                notices.push(json!({"event":"quota","text":msg}));
            }
        }
        drop(a);
        if !silent {
            for v in notices {
                self.emit("notice", &json!({"event":"quota","text":v["text"]}))
            }
        }
        result
    }
    pub(super) fn scan(&self, rebuild: bool) -> Reply {
        let mut db = self.ledger.lock().unwrap();
        let (instances, settings, zone) = {
            let s = self.state();
            (s.instances.clone(), s.prefs.settings.clone(), s.zone())
        };
        db.configure(&settings);
        let result = db.index_with_progress(&instances, zone.name(), rebuild, |progress| {
            let building = progress["building"] == true;
            {
                let mut s = self.state();
                s.log["progress"] = progress;
                if building {
                    s.index_error = Value::Null;
                }
            }
            if building && self.app.get_webview_window("dashboard").is_some() {
                let _gate = self.publish_gate.lock().unwrap();
                let snapshot = self.state().snapshot();
                self.emit("snapshot", &snapshot);
            }
        });
        let system = settings::system_zone();
        let reply = {
            let mut s = self.state();
            let at = Utc::now();
            s.sync_calendar(system, at);
            match result {
                Ok(log) if !s.summary_current(&log, at) => {
                    // Commits are valid. Only the presentation summary is stale.
                    self.rescan.store(true, Ordering::Release);
                    s.log["progress"] = log["progress"].clone();
                    Ok(json!(true))
                }
                Ok(log) => {
                    s.log = log;
                    s.index_error = Value::Null;
                    Ok(json!(true))
                }
                Err(e) => {
                    s.log["progress"]["complete"] = json!(true);
                    s.index_error = json!(e);
                    Err(e)
                }
            }
        };
        drop(db);
        self.publish();
        reply
    }
    pub(super) fn store_api(&self, api: &ApiUsage) -> bool {
        let mut s = self.state();
        let map = s
            .instances
            .iter()
            .filter_map(|i| {
                let id = i["id"].as_str()?;
                let v = api.snapshot(id);
                (!v.is_null()).then(|| (id.to_owned(), v))
            })
            .collect();
        if s.api == map {
            return false;
        }
        s.api = map;
        true
    }
    fn poll_api(&self, force: bool) {
        let mut api = self.api.lock().unwrap();
        if self.api_resume.swap(false, Ordering::AcqRel) {
            api.resume();
        }
        let (instances, zone) = {
            let s = self.state();
            (s.homes.clone(), s.zone())
        };
        api.refresh_with_progress(&instances, force, zone.name(), |id, view| {
            let mut s = self.state();
            if s.instances.iter().any(|item| item["id"] == id) {
                s.api.insert(id.to_owned(), view);
                drop(s);
                self.publish();
            }
        });
        let updates = api.refreshed_turns();
        let changed = self.store_api(&api);
        drop(api);
        self.relay_updates(updates);
        if changed {
            self.publish()
        }
    }

    pub(super) fn refresh(&self) -> Reply {
        {
            let mut s = self.state();
            if s.refresh["running"] == true {
                return Ok(s.refresh.clone());
            }
            s.refresh = json!({"running":true,"startedAt":now(),"accountsPending":true,"indexPending":true,"success":0,"failed":0,"total":s.instances.len()});
        }
        self.publish();
        let accounts = thread::scope(|scope| {
            let a = scope.spawn(|| self.poll_accounts(true));
            let api = scope.spawn(|| self.poll_api(true));
            scope.spawn(|| {
                let _ = self.scan(false);
                self.state().refresh["indexPending"] = json!(false);
                self.publish();
            });
            let counts = a.join().unwrap_or_default();
            let _ = api.join();
            {
                let mut s = self.state();
                for key in ["total", "success", "failed", "skipped"] {
                    s.refresh[key] = counts[key].clone();
                }
                s.refresh["accountsPending"] = json!(false);
            }
            self.publish();
            counts
        });
        let result = {
            let mut s = self.state();
            let issues = s
                .api
                .values()
                .filter(|v| !v["error"].is_null() || v["reading"]["partial"] == true)
                .count();
            s.refresh = json!({"running":false,"startedAt":s.refresh["startedAt"],"finishedAt":now(),"accountsPending":false,"indexPending":false,"indexError":s.index_error,
            "scanErrors":s.log["progress"]["errors"].as_array().map_or(0,Vec::len),"indexedAt":s.log["indexedAt"],"apiIssues":issues,
            "success":accounts["success"],"failed":accounts["failed"],"skipped":accounts["skipped"],"total":accounts["total"]});
            s.refresh.clone()
        };
        self.publish();
        Ok(result)
    }
    fn relay_updates(&self, updates: Vec<Value>) {
        for update in updates {
            self.state().tasks.apply_relay(&update);
            self.emit("notice-relay", &update);
        }
    }
    pub(super) fn drain_remote(&self, r: &mut Remote) {
        let reminders = r.reminders();
        let (mut changed, silent) = {
            let mut s = self.state();
            let changed = reminders != s.reminders;
            s.reminders = reminders;
            // Tibo reminders have a separate switch. A legacy OS-notification
            // preference must not silence in-app notices.
            (changed, s.quiet())
        };
        for (name, v) in r.events() {
            if name == "release-checked" {
                changed |= self
                    .state()
                    .release_checked(v["version"].as_str(), v["automatic"] == true);
            } else if name != "notice" || !silent {
                self.emit(name, &v)
            }
        }
        if changed {
            self.publish()
        }
    }
    fn meal(&self) {
        let Some(key) = meal_key(Local::now()) else {
            return;
        };
        {
            let s = self.state();
            if s.quiet()
                || (s.prefs.appearance["speechEnabled"] == false
                    && s.prefs.settings["expressionsEnabled"] == false)
            {
                return;
            }
        }
        if self.meals.lock().unwrap().contains(&key) {
            return;
        }
        // Don't mark this minute sent until the renderer accepts it. The native
        // menu/drag state and the JS prayer animation can each defer delivery.
        let _ = self.app.run_on_main_thread(move || {
            native::edit(|d| {
                if d.visible
                    && native::visible(d.pet)
                    && !d.controls.tracking
                    && d.press.is_none()
                    && meal_key(Local::now()).as_ref() == Some(&key)
                {
                    d.service.emit(
                        "meal",
                        &json!({"key":key,"text":"干饭时间到！","expression":"omurice"}),
                    );
                }
            })
        });
    }
    pub(super) fn meal_shown(&self, key: &Value) -> Reply {
        if meal_key(Local::now()).as_ref() != Some(key) {
            return Ok(json!(false));
        }
        let mut saved = self.meals.lock().unwrap();
        let mut next = saved.clone();
        if record_meal(&mut next, key) {
            storage::write(&self.directory.join("meal-reminders.json"), &json!(next))?;
            *saved = next;
        }
        Ok(json!(true))
    }
}
fn meal_key(local: chrono::DateTime<Local>) -> Option<Value> {
    let minute = local.hour() * 60 + local.minute();
    matches!(minute, 710 | 1110).then(|| {
        json!(format!(
            "{}-{}-{}-{minute}",
            local.year(),
            local.month(),
            local.day()
        ))
    })
}
fn record_meal(saved: &mut Vec<Value>, key: &Value) -> bool {
    if saved.contains(key) {
        return false;
    }
    saved.push(key.clone());
    saved.drain(..saved.len().saturating_sub(8));
    true
}
#[test]
fn meal_only_marks_an_accepted_delivery_during_the_same_minute() {
    use chrono::TimeZone;
    let slot = |h, m, sec| meal_key(Local.with_ymd_and_hms(2026, 12, 25, h, m, sec).unwrap());
    let mut saved = Vec::new();
    assert!(slot(11, 49, 59).is_none());
    assert_eq!(slot(11, 50, 0), slot(11, 50, 59));
    let lunch = slot(11, 50, 3).unwrap();
    assert!(record_meal(&mut saved, &lunch));
    assert!(!record_meal(&mut saved, &lunch));
    assert!(record_meal(&mut saved, &slot(18, 30, 0).unwrap()));
    assert!(slot(18, 31, 0).is_none());
}
