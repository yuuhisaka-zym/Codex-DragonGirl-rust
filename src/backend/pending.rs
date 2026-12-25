//! UI events only wake the worker. The desired mode and each profile's latest
//! offset remain available even when that wakeup cannot enter the bounded queue.
use super::*;
use std::collections::BTreeMap;

#[derive(Default)]
pub(super) struct PendingSettings(Mutex<Batch>);

#[derive(Default)]
struct Batch {
    mode: Option<&'static str>,
    offsets: BTreeMap<String, [f64; 2]>,
}

impl Batch {
    fn empty(&self) -> bool {
        self.mode.is_none() && self.offsets.is_empty()
    }

    fn apply(&self, mut settings: Value) -> Value {
        if let Some(mode) = self.mode {
            settings["mode"] = json!(mode);
        }
        for (home, [x, y]) in &self.offsets {
            settings["followOffsets"][home] = json!({"x":x,"y":y});
        }
        settings
    }
}

impl PendingSettings {
    fn queue(&self, method: &str, value: &Value, stopping: &AtomicBool) -> bool {
        let mut pending = self.0.lock().unwrap();
        // Check while holding the same lock as the final take on shutdown.
        if stopping.load(Ordering::Acquire) {
            return false;
        }
        let wake = pending.empty();
        match method {
            "mode" => match value["mode"].as_str() {
                Some("desktop") => pending.mode = Some("desktop"),
                Some("follow") => pending.mode = Some("follow"),
                _ => return false,
            },
            "follow-offset" => {
                let Some(home) = value["home"]
                    .as_str()
                    .filter(|h| Path::new(h).is_absolute())
                else {
                    return false;
                };
                let Ok(offset) = serde_json::from_value::<[f64; 2]>(value["offset"].clone()) else {
                    return false;
                };
                pending
                    .offsets
                    .insert(home.to_owned(), offset.map(|n| n.clamp(0., 1.)));
            }
            _ => return false,
        }
        wake
    }

    // The caller serializes disk writes. Release the mailbox mutex before any
    // I/O so a fresh drag can replace an offset even during a failed write.
    fn drain(&self, persist: impl FnOnce(&Batch) -> Result<(), String>) -> Result<bool, String> {
        let batch = std::mem::take(&mut *self.0.lock().unwrap());
        if batch.empty() {
            return Ok(false);
        }
        if let Err(error) = persist(&batch) {
            let mut newer = self.0.lock().unwrap();
            newer.mode = newer.mode.or(batch.mode);
            for (home, offset) in batch.offsets {
                newer.offsets.entry(home).or_insert(offset);
            }
            return Err(error);
        }
        Ok(true)
    }
}

impl Service {
    pub(super) fn queue_setting(&self, method: &str, params: Value) {
        if self.pending.queue(method, &params, &self.stopping) {
            let _ = self.events.try_send(("flush-settings".into(), Value::Null));
        }
    }

    pub(super) fn flush_pending(&self) -> bool {
        let _writer = self.settings_write.lock().unwrap();
        self.flush_pending_locked().unwrap_or(false)
    }

    // Called with settings_write held, including immediately before a normal
    // dashboard edit. Only local preferences are touched, never the app or UI.
    pub(super) fn flush_pending_locked(&self) -> Result<bool, String> {
        self.pending.drain(|batch| {
            let settings = batch.apply(self.state().prefs.settings.clone());
            storage::write(&self.directory.join("settings.json"), &settings)?;
            self.state().prefs.settings = settings;
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_wakeup_queue_and_immediate_exit_keep_latest_per_profile() {
        let pending = PendingSettings::default();
        let stopping = AtomicBool::new(false);
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().join("a");
        let other = dir.path().join("b");
        let (tx, _rx) = mpsc::sync_channel(1);
        tx.try_send(()).unwrap();
        assert!(pending.queue("mode", &json!({"mode":"desktop"}), &stopping));
        assert!(tx.try_send(()).is_err());
        for (path, x) in [(&home, 0.25), (&other, 0.5), (&home, 0.75)] {
            assert!(!pending.queue(
                "follow-offset",
                &json!({"home":path,"offset":[x,1.]}),
                &stopping
            ));
        }
        stopping.store(true, Ordering::Release);
        assert!(!pending.queue("mode", &json!({"mode":"follow"}), &stopping));
        let mut prefs = Preferences::load(dir.path()).unwrap();
        prefs.settings["volume"] = json!(0.7);
        assert!(pending
            .drain(|batch| {
                storage::write(
                    &dir.path().join("settings.json"),
                    &batch.apply(prefs.settings),
                )
            })
            .unwrap());
        let saved = Preferences::load(dir.path()).unwrap().settings;
        assert_eq!(saved["mode"], "desktop");
        assert_eq!(saved["volume"], 0.7);
        assert_eq!(saved["followOffsets"][home.to_str().unwrap()]["x"], 0.75);
        assert_eq!(saved["followOffsets"][other.to_str().unwrap()]["x"], 0.5);
        assert!(!pending.drain(|_| panic!("stale wakeup")).unwrap());
    }

    #[test]
    fn a_failed_save_cannot_override_a_newer_drag_or_toggle() {
        let pending = PendingSettings::default();
        let stopping = AtomicBool::new(false);
        let dir = tempfile::tempdir().unwrap();
        let home = dir.path().to_str().unwrap();
        let offset = |x: f64| json!({"home":home,"offset":[x,1.]});
        pending.queue("mode", &json!({"mode":"follow"}), &stopping);
        pending.queue("follow-offset", &offset(0.1), &stopping);
        let failure = pending.drain(|_| {
            pending.queue("mode", &json!({"mode":"desktop"}), &stopping);
            pending.queue("follow-offset", &offset(0.8), &stopping);
            Err("simulated failure".to_owned())
        });
        assert!(failure.is_err());
        assert!(pending
            .drain(|batch| {
                assert_eq!(batch.mode, Some("desktop"));
                assert_eq!(batch.offsets[home], [0.8, 1.]);
                Ok(())
            })
            .unwrap());
    }
}
