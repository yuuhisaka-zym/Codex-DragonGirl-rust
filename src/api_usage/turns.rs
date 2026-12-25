//! Settle a turn only if its charge can be attributed to a single main task.
use super::{now, relay::Sample, text, ApiUsage, Entry, REFRESH};
use crate::tasks::turn_key as key;
use serde_json::{json, Value};
use std::{collections::HashMap, time::Duration};

const AFTER: i64 = 120_000;
const GAP: i64 = 1_000;

#[derive(Default)]
pub(super) struct Turn {
    pub home: String,
    thread: String,
    start: i64,
    end: Option<i64>,
    baseline: Option<Sample>,
    separated: Option<Sample>,
    complete: bool,
    ambiguous: bool,
    unkeyed: bool,
}

// The same turn may still be queued or its bubble may already be on screen.
// Retain only the latest settled ticket per source, and no raw thread ID.
pub(super) struct Recent {
    key: String,
    end: i64,
    baseline: Option<Sample>,
    view: Value,
}

fn update(home: &str, key: &str, view: &Value) -> Value {
    json!({"home": home, "turnKey": key, "relay": view})
}

fn shared(entries: &HashMap<String, Entry>, a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let origin = |id: &str| {
        let config = &entries.get(id)?.decoded.as_ref()?.config;
        reqwest::Url::parse(text(&config["url"]))
            .ok()
            .map(|u| u.origin())
    };
    origin(a).zip(origin(b)).is_none_or(|(one, two)| one == two)
}

impl ApiUsage {
    pub fn resume(&mut self) {
        self.observe_after = now();
        self.recent_turns.clear();
        for turn in self.turns.values_mut() {
            turn.ambiguous = true;
        }
    }

    fn begin_turn(&mut self, task: &Value, at: i64, k: String) -> bool {
        let home = text(&task["home"]);
        let thread = text(&task["thread"]);
        let entry = &self.entries[home];
        let baseline = entry
            .relay
            .as_ref()
            .and_then(|relay| {
                relay.samples.iter().rev().find(|s| {
                    s.counter.is_object()
                        && s.at <= at
                        && s.since >= self.observe_after
                        && at - s.at <= 2 * REFRESH
                        && s.at > entry.failed_at
                })
            })
            .cloned();
        let unkeyed = text(&task["turn"]).is_empty();
        let mut ambiguous = baseline.is_none() || unkeyed;
        self.turns.retain(|_, other| {
            if !shared(&self.entries, home, &other.home) {
                return true;
            }
            if other
                .end
                .zip(baseline.as_ref())
                .is_none_or(|(end, b)| end >= b.since)
            {
                ambiguous = true;
            }
            let between = other.end.and_then(|end| {
                self.entries
                    .get(&other.home)?
                    .relay
                    .as_ref()?
                    .samples
                    .iter()
                    .rev()
                    .find(|s| s.since > end && s.at < at)
            });
            if let Some(s) = between {
                if other.separated.as_ref().is_none_or(|old| s.at < old.at) {
                    other.separated = Some(s.clone());
                }
            } else {
                other.ambiguous = true;
            }
            !(other.home == home && other.thread == thread && other.end.is_none())
        });
        // Late starts can invalidate the last estimated reading, even across
        // different Codex instances sharing a wallet at the same origin.
        let mut changed = false;
        let same: Vec<_> = self
            .entries
            .keys()
            .filter(|id| shared(&self.entries, home, id))
            .cloned()
            .collect();
        for id in same {
            // A future sample may include the new task's costs. It cannot
            // be used to assign a previously unconfirmed amount any more.
            if let Some(last) = self.recent_turns.get_mut(&id) {
                last.baseline = None;
            }
            let Some(relay) = self.entries.get_mut(&id).and_then(|e| e.relay.as_mut()) else {
                continue;
            };
            if relay.read_at.is_some_and(|read| read >= at) && relay.last["status"] == "estimated" {
                relay.last["status"] = json!("unknown");
                relay.last["amount"] = Value::Null;
                changed = true;
            }
            let through = relay
                .unconfirmed
                .or_else(|| relay.last["endedAt"].as_i64())
                .unwrap_or(-1);
            if baseline.as_ref().is_some_and(|s| s.since <= through) {
                ambiguous = true;
            }
        }
        self.turns.insert(
            k,
            Turn {
                home: home.to_owned(),
                thread: thread.to_owned(),
                start: at,
                baseline,
                ambiguous,
                unkeyed,
                ..Default::default()
            },
        );
        changed
    }

    fn end_turn(&mut self, task: &Value, at: i64, k: &str) {
        let home = text(&task["home"]);
        if !self.turns.contains_key(k) {
            // A missed start still requires a new sample. It may include usage
            // that overlaps a different task on the same provider.
            self.turns.retain(|_, other| {
                if shared(&self.entries, home, &other.home)
                    && other.baseline.as_ref().is_none_or(|s| s.since <= at)
                {
                    other.ambiguous = true;
                }
                !(other.home == home
                    && other.thread == text(&task["thread"])
                    && other.unkeyed
                    && other.end.is_none())
            });
        }
        let turn = self.turns.entry(k.to_owned()).or_insert_with(|| Turn {
            home: home.to_owned(),
            ambiguous: true,
            ..Default::default()
        });
        turn.complete = task["status"] == "complete";
        turn.end = Some(at);
        turn.ambiguous |= at < self.observe_after || at < turn.start;
    }

    fn after(&mut self, home: &str, end: i64) -> Option<Sample> {
        let entry = self.entries.get_mut(home)?;
        if entry.error.is_none() {
            if let Some(s) = entry.relay.as_ref()?.sample().filter(|s| s.since > end) {
                return Some(s.clone());
            }
        } else if entry.cooling(now()) {
            return None;
        }
        if self.fixture {
            return None;
        }
        if let Some(elapsed) = entry
            .attempt
            .map(|t| now() - t)
            .filter(|t| (0..GAP).contains(t))
        {
            std::thread::sleep(Duration::from_millis((GAP - elapsed) as u64));
        }
        if !entry.refresh(&self.zone) {
            return None;
        }
        entry
            .relay
            .as_ref()?
            .sample()
            .filter(|s| s.since >= end)
            .cloned()
    }

    pub fn observe_tasks(&mut self, starts: &[Value], ends: &[Value]) -> Vec<Value> {
        if self.entries.is_empty() || (starts.is_empty() && ends.is_empty()) {
            return Vec::new();
        }
        let current = now();
        let mut ordered: Vec<_> = starts
            .iter()
            .map(|t| (false, t))
            .chain(ends.iter().map(|t| (true, t)))
            .filter_map(|(end, t)| {
                let at = t["time"].as_i64()?;
                (t["source"] == "主任务"
                    && (0..=current).contains(&at)
                    && self.entries.get(text(&t["home"]))?.relay.is_some())
                .then_some((at, end, t))
            })
            .collect();
        ordered.sort_by_key(|&(at, end, _)| (at, end));
        let mut dirty = false;
        let mut pending = Vec::new();
        let mut latest = HashMap::new();
        for (at, end, t) in ordered {
            let k = key(t);
            if self.ended.contains(&k) {
                continue;
            }
            if !end {
                if !self.turns.contains_key(&k) {
                    dirty |= self.begin_turn(t, at, k);
                }
            } else {
                self.ended.insert(k.clone());
                self.end_turn(t, at, &k);
                latest.insert(text(&t["home"]), at);
                pending.push(k);
            }
        }

        // Determine all overlaps before making any request. One successful
        // post-boundary read covers the batch but cannot split its charges.
        let mut readings = HashMap::new();
        let mut updates = Vec::new();
        for (id, at) in latest {
            readings.insert(id, self.after(id, at));
            dirty = true;
        }
        for k in pending {
            let Some(turn) = self.turns.remove(&k) else {
                continue;
            };
            let Some(end) = turn.end else { continue };
            let Some(entry) = self.entries.get_mut(&turn.home) else {
                continue;
            };
            let Some(relay) = entry.relay.as_mut() else {
                continue;
            };
            let sample = turn
                .separated
                .as_ref()
                .or_else(|| readings.get(turn.home.as_str())?.as_ref());
            let fresh = sample.filter(|s| s.at >= s.since && s.at - end <= AFTER);
            let reliable = fresh.filter(|_| turn.complete && !turn.ambiguous);
            let amount = reliable.and_then(|s| turn.baseline.as_ref()?.amount(s));
            let status = if amount.is_some() {
                "estimated"
            } else if fresh.is_some() {
                "unknown"
            } else {
                "unavailable"
            };
            let result = json!({"endedAt":end,"status":status,"amount":amount});
            let newest = relay.last["endedAt"].as_i64().is_none_or(|t| t <= end);
            if newest {
                relay.read_at = sample.map(|s| s.at);
                relay.unconfirmed = reliable.filter(|_| amount.is_none()).map(|s| s.at);
                relay.last = result.clone();
                self.recent_turns.remove(&turn.home);
            }
            if turn.complete {
                let mut view = entry.snapshot(now(), &self.zone);
                view["relay"]["last"] = result;
                updates.push(update(&turn.home, &k, &view));
                if newest {
                    let pending = amount.is_none() && !turn.ambiguous && turn.separated.is_none();
                    self.recent_turns.insert(
                        turn.home,
                        Recent {
                            key: k,
                            end,
                            baseline: turn.baseline.filter(|_| pending),
                            view,
                        },
                    );
                }
            }
        }
        if dirty {
            self.save_observations();
        }
        updates.extend(self.refreshed_turns());
        updates
    }

    // No extra polling. A later manual or periodic refresh may finally
    // contain the charge, or a late start may have invalidated an estimate.
    pub fn refreshed_turns(&mut self) -> Vec<Value> {
        let mut updates = Vec::new();
        let mut dirty = false;
        for (home, ticket) in &mut self.recent_turns {
            let Some(entry) = self.entries.get_mut(home) else {
                continue;
            };
            let Some(relay) = entry.relay.as_mut() else {
                continue;
            };
            if relay.last["endedAt"] != ticket.end {
                continue;
            }
            if let Some((baseline, sample)) =
                ticket
                    .baseline
                    .as_ref()
                    .zip(relay.sample())
                    .filter(|(_, s)| {
                        entry.error.is_none()
                            && s.since > ticket.end
                            && s.at >= s.since
                            && s.at - ticket.end <= AFTER
                            && relay.read_at.is_none_or(|read| read < s.at)
                    })
            {
                let at = sample.at;
                let amount = baseline.amount(sample);
                relay.read_at = Some(at);
                relay.unconfirmed = amount.is_none().then_some(at);
                if amount.is_some() {
                    ticket.baseline = None;
                }
                relay.last = json!({"endedAt":ticket.end, "amount":amount,
                    "status": if amount.is_some() {"estimated"} else {"unknown"}});
                dirty = true;
            }
            let view = entry.snapshot(now(), &self.zone);
            if view != ticket.view {
                ticket.view = view;
                updates.push(update(home, &ticket.key, &ticket.view));
            }
        }
        if dirty {
            self.save_observations();
        }
        updates
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;
    const HOME: &str = "0123456789abcdefabcd";
    fn task(at: i64, id: &str) -> Value {
        json!({"source":"主任务","time":at,"home":HOME,"turn":id,"thread":id,"status":"complete"})
    }
    fn sample(api: &mut ApiUsage, at: i64, used: i64) {
        let relay = api.entries.get_mut(HOME).unwrap().relay.as_mut().unwrap();
        let reading = json!({"capturedAt":at+1,"metrics":[{"kind":"used","unit":"USD","scope":"key","value":used}]});
        relay.observe(&json!({"type":"sub2api"}), &reading, at, "UTC");
    }
    fn create() -> ApiUsage {
        let mut api = ApiUsage::new(tempdir().unwrap().path(), true);
        api.entries
            .insert(HOME.to_owned(), Entry::new("sub2api", String::new(), None));
        sample(&mut api, 100, 50);
        api
    }

    #[test]
    fn estimates_only_completed_main_tasks_and_corrects_late_overlap() {
        let mut api = create();
        api.observe_tasks(&[task(150, "A")], &[]);
        sample(&mut api, 250, 54);
        let end = task(200, "A");
        let initial = api.observe_tasks(&[], std::slice::from_ref(&end));
        assert_eq!(initial.len(), 1);
        assert_eq!(initial[0]["relay"]["relay"]["last"]["amount"]["value"], 4.);
        assert_eq!(api.snapshot(HOME)["relay"]["last"]["amount"]["value"], 4.);
        let mut sub = task(175, "child");
        sub["source"] = json!("子代理");
        api.observe_tasks(&[sub], &[end]);
        assert_eq!(api.snapshot(HOME)["relay"]["last"]["status"], "estimated");
        let corrected = api.observe_tasks(&[task(175, "B")], &[]);
        assert_eq!(corrected[0]["turnKey"], initial[0]["turnKey"]);
        assert_eq!(corrected[0]["relay"]["relay"]["last"]["status"], "unknown");
        assert_eq!(api.snapshot(HOME)["relay"]["last"]["status"], "unknown");
    }
    #[test]
    fn delayed_settlement_updates_one_ticket_once_and_never_charges_a_later_turn() {
        for another_turn in [false, true] {
            let mut api = create();
            let original = task(200, "private-thread");
            let first = api.observe_tasks(
                &[task(150, "private-thread")],
                std::slice::from_ref(&original),
            );
            assert_eq!(first.len(), 1);
            assert!(!first[0].to_string().contains("private-thread"));
            assert_eq!(first[0]["turnKey"], key(&original));
            assert_eq!(first[0]["relay"]["relay"]["last"]["status"], "unavailable");
            if another_turn {
                api.observe_tasks(&[task(215, "next")], &[]);
            }
            sample(&mut api, 250, 56);
            let patch = api.refreshed_turns();
            if another_turn {
                assert!(api.snapshot(HOME)["relay"]["last"]["amount"].is_null());
            } else {
                assert_eq!(patch.len(), 1);
                assert_eq!(patch[0]["turnKey"], first[0]["turnKey"]);
                assert_eq!(patch[0]["relay"]["relay"]["last"]["amount"]["value"], 6.);
            }
            assert!(api.refreshed_turns().is_empty());
        }
    }

    #[test]
    fn separate_samples_required_between_consecutive_turns() {
        for separated in [true, false] {
            let mut api = create();
            if separated {
                sample(&mut api, 250, 51);
            }
            sample(&mut api, 500, 57);
            api.observe_tasks(
                &[task(150, "a"), task(300, "b")],
                &[task(400, "b"), task(200, "a")],
            );
            let last = &api.snapshot(HOME)["relay"]["last"];
            if separated {
                assert_eq!(last["amount"]["value"], 6.);
            } else {
                assert_eq!(last["status"], "unknown");
            }
        }
    }
    #[test]
    fn suspend_invalidates_active_turn() {
        let mut api = create();
        api.observe_tasks(&[task(150, "a")], &[]);
        api.resume();
        sample(&mut api, 250, 54);
        api.observe_tasks(&[], &[task(200, "a")]);
        assert_eq!(api.snapshot(HOME)["relay"]["last"]["status"], "unknown");
    }
}
