//! The dashboard can request the same daily series during multiple renders.
//! Share only in-flight work, never cached data from a previous login.
use super::*;
use std::{collections::HashMap, sync::OnceLock};

type Key = (String, String);

#[derive(Default)]
pub(super) struct ActivityRequests(Mutex<HashMap<Key, Arc<OnceLock<Reply>>>>);

impl ActivityRequests {
    fn lookup(&self, key: Key, fetch: impl FnOnce() -> Reply) -> Reply {
        let job = self
            .0
            .lock()
            .unwrap()
            .entry(key.clone())
            .or_default()
            .clone();
        let result = job.get_or_init(fetch).clone();
        let mut active = self.0.lock().unwrap();
        if active.get(&key).is_some_and(|next| Arc::ptr_eq(next, &job)) {
            active.remove(&key);
        }
        result
    }
}

impl Service {
    pub(super) fn activity(&self, value: &Value) -> Reply {
        let (id, identity) = (text(&value["id"]), text(&value["identity"]));
        let matches = |row: &Value| row["id"] == id && row["identity"] == identity;
        let changed = || Ok(json!({"error":"activity.changed"}));
        if id.is_empty() || identity.is_empty() || !self.state().instances.iter().any(matches) {
            return changed();
        }
        let result = self
            .activity_requests
            .lookup((id.into(), identity.into()), || {
                // Never wait for the batch worker. Reuse its verified CLI when
                // available, otherwise locate and verify an independent reader.
                let reader = self
                    .accounts
                    .try_lock()
                    .map_or_else(|_| self.standby.reader(), |a| a.reader());
                let (instance, host) = {
                    let state = self.state();
                    let Some(item) = state.instances.iter().find(|row| matches(row)) else {
                        return changed();
                    };
                    (item.clone(), state.host.clone())
                };
                reader.activity(&[instance], &host, value)
            });
        if self.stopped() || !self.state().instances.iter().any(matches) {
            return changed();
        }
        result
    }
}

#[test]
fn shared_requests_are_released_after_the_response_and_keyed_by_identity() {
    let requests = ActivityRequests::default();
    let first = ("profile".into(), "one".into());
    let second = ("profile".into(), "two".into());
    let (started, wait) = mpsc::channel();
    let (done, receive) = mpsc::channel();
    thread::scope(|scope| {
        let key = first.clone();
        let shared = &requests;
        let worker = scope.spawn(move || {
            shared.lookup(key, || {
                started.send(()).unwrap();
                receive.recv_timeout(Duration::from_secs(4)).unwrap();
                Ok(json!(7))
            })
        });
        wait.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(requests.lookup(second, || Ok(json!(8))).unwrap(), 8);
        let sibling =
            scope.spawn(|| requests.lookup(first.clone(), || panic!("duplicate activity request")));
        let start = Instant::now();
        while Arc::strong_count(&requests.0.lock().unwrap()[&first]) < 3 {
            assert!(start.elapsed() < Duration::from_secs(2));
            thread::yield_now();
        }
        done.send(()).unwrap();
        assert_eq!(worker.join().unwrap().unwrap(), 7);
        assert_eq!(sibling.join().unwrap().unwrap(), 7);
    });
    assert!(requests.0.lock().unwrap().is_empty());
    assert_eq!(requests.lookup(first, || Ok(json!(9))).unwrap(), 9);
}
