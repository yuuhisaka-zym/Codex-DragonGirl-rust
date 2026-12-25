//! Observed spend is calculated only across compatible counters with an intact timeline.
use super::text;
use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
use chrono_tz::Tz;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{collections::VecDeque, sync::LazyLock};

static NON_SPEND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)%|percent|tokens?|tkns?|requests?|令牌|トークン|토큰").unwrap()
});

fn valid_zone(zone: &str) -> bool {
    zone.len() <= 80 && (zone.parse::<Tz>().is_ok() || zone.parse::<FixedOffset>().is_ok())
}
fn day(at: i64, zone: &str) -> String {
    let Some(utc) = DateTime::<Utc>::from_timestamp_millis(at) else {
        return String::new();
    };
    if let Ok(tz) = zone.parse::<Tz>() {
        utc.with_timezone(&tz).date_naive().to_string()
    } else if let Ok(offset) = zone.parse::<FixedOffset>() {
        utc.with_timezone(&offset).date_naive().to_string()
    } else {
        utc.date_naive().to_string()
    }
}

fn saved_metric(raw: &Value) -> Value {
    let Some(n) = raw["value"].as_f64() else {
        return Value::Null;
    };
    let Some(unit) = raw["unit"].as_str() else {
        return Value::Null;
    };
    if !matches!(text(&raw["kind"]), "balance" | "used" | "remaining")
        || NON_SPEND.is_match(unit)
        || unit.encode_utf16().count() > 12
        || unit.chars().any(char::is_control)
        || raw
            .get("scope")
            .is_some_and(|s| s != "account" && s != "key")
    {
        return Value::Null;
    }
    let mut result = json!({"kind":raw["kind"],"unit":unit,"value":n});
    if raw["scope"].is_string() {
        result["scope"] = raw["scope"].clone();
    }
    if raw["basis"] == "actual-cost" {
        result["basis"] = raw["basis"].clone();
    }
    if raw["limit"].is_number() {
        result["limit"] = raw["limit"].clone();
    }
    result
}

fn counters(config: &Value, items: &[Value]) -> (Value, Value) {
    let mut wallet = None;
    let mut remaining = None;
    let mut used = None;
    for item in items {
        let kind = text(&item["kind"]);
        if !matches!(kind, "balance" | "used" | "remaining")
            || item["window"].is_string()
            || NON_SPEND.is_match(text(&item["unit"]))
            || (kind != "balance" && item["value"].as_f64().is_none_or(|n| n < 0.))
        {
            continue;
        }
        if config["type"] == "custom" {
            let meter = if kind == "remaining" { "balance" } else { kind };
            if !text(&config["meter"]).contains(meter) {
                continue;
            }
        } else if !item["scope"].is_string() {
            continue;
        }
        match kind {
            "balance" if wallet.is_none() => wallet = Some(item),
            "remaining" if remaining.is_none() && item["scope"] == "key" => remaining = Some(item),
            "used" if used.is_none() || item["scope"] == "key" => used = Some(item),
            _ => {}
        }
    }
    let mut counter = used.or(remaining).or(wallet).cloned().unwrap_or_default();
    if counter["kind"] == "remaining" {
        if let Some(limit) = items.iter().find(|m| {
            m["kind"] == "limit"
                && !m["window"].is_string()
                && m["scope"] == counter["scope"]
                && m["unit"] == counter["unit"]
        }) {
            counter["limit"] = limit["value"].clone();
        }
    }
    (counter, wallet.or(remaining).cloned().unwrap_or_default())
}

fn same_meter(a: &Value, b: &Value) -> bool {
    a.is_object()
        && b.is_object()
        && ["kind", "unit", "scope", "basis"]
            .iter()
            .all(|&k| a[k] == b[k])
}

fn difference(before: &Value, after: &Value) -> Option<Value> {
    if !same_meter(before, after) || before["limit"] != after["limit"] {
        return None;
    }
    let mut n = after["value"].as_f64()? - before["value"].as_f64()?;
    if after["kind"] != "used" {
        n = -n;
    }
    if !n.is_finite() || n < 0.0 {
        return None;
    }
    let mut delta = after.clone();
    delta["value"] = json!(n.max(0.));
    Some(delta)
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Sample {
    pub since: i64,
    pub at: i64,
    series: u64,
    zone: String,
    pub counter: Value,
}

impl Sample {
    pub fn amount(&self, after: &Sample) -> Option<Value> {
        if self.series != after.series {
            return None;
        }
        difference(&self.counter, &after.counter)
            .filter(|delta| delta["value"].as_f64().is_some_and(|n| n > 0.))
    }
}

#[derive(Default)]
pub(super) struct Relay {
    pub samples: VecDeque<Sample>,
    pub last: Value,
    pub read_at: Option<i64>,
    pub unconfirmed: Option<i64>,
    balance: Value,
    today: Value,
    daily_after: i64,
}

impl Relay {
    pub fn sample(&self) -> Option<&Sample> {
        self.samples.back()
    }

    pub fn restore(&mut self, saved: &Value) {
        if let Ok(mut sample) = serde_json::from_value::<Sample>(saved["sample"].clone()) {
            if sample.since > 0
                && sample.at >= sample.since
                && sample.at <= 8_640_000_000_000_000
                && sample.series <= 9_007_199_254_740_991
                && valid_zone(&sample.zone)
            {
                sample.counter = saved_metric(&sample.counter);
                self.samples.push_back(sample);
            }
        }
        let d = &saved["today"];
        let daily = saved_metric(&d["amount"]);
        if daily["value"].as_f64().is_some_and(|v| v >= 0.)
            && valid_zone(text(&d["zone"]))
            && text(&d["day"]).parse::<NaiveDate>().is_ok()
        {
            self.today = json!({"day":d["day"],"zone":d["zone"],"amount":daily});
        }
        let last = &saved["last"];
        if last["endedAt"]
            .as_i64()
            .is_some_and(|t| (1..=8_640_000_000_000_000).contains(&t))
            && matches!(
                text(&last["status"]),
                "estimated" | "unknown" | "unavailable"
            )
        {
            let amount = saved_metric(&last["amount"]);
            let amount = Some(amount).filter(|a| a["value"].as_f64().is_some_and(|v| v > 0.));
            let status = if amount.is_some() {
                "estimated"
            } else if last["status"] == "unavailable" {
                "unavailable"
            } else {
                "unknown"
            };
            self.last = json!({"endedAt":last["endedAt"],"status":status,"amount":amount});
        }
        if matches!(text(&saved["balance"]["kind"]), "balance" | "remaining") {
            self.balance = saved_metric(&saved["balance"]);
        }
    }

    pub fn record(&self, stamp: &str) -> Option<Value> {
        if self.samples.is_empty() && self.last.is_null() {
            return None;
        }
        Some(
            json!({"stamp":stamp,"sample":self.sample(),"today":self.today,"last":self.last,"balance":self.balance}),
        )
    }

    pub fn estimate(&self, now: i64, zone: &str, enabled: bool) -> Value {
        let today = if self.today["zone"] == zone && self.today["day"] == day(now, zone) {
            &self.today["amount"]
        } else {
            &Value::Null
        };
        json!({"last":self.last,"balance":self.balance,"today":today,
            "enabled":enabled||self.sample().is_some_and(|s|s.counter.is_object())})
    }

    pub fn reset_day(&mut self, now: i64) {
        self.today = Value::Null;
        self.daily_after = now;
    }

    pub fn observe(&mut self, config: &Value, reading: &Value, since: i64, zone: &str) {
        let at = reading["capturedAt"].as_i64().unwrap_or_default();
        let (counter, balance) = counters(
            config,
            reading["metrics"]
                .as_array()
                .map(Vec::as_slice)
                .unwrap_or_default(),
        );
        let previous = self.samples.back();
        let delta = previous
            .filter(|s| s.at <= since && since <= at)
            .and_then(|s| difference(&s.counter, &counter));
        let series = previous.map_or(0, |s| s.series) + u64::from(delta.is_none());
        let date = day(at, zone);
        if self.today["zone"] != zone
            || self.today["day"] != date
            || (!counter.is_null() && !same_meter(&self.today["amount"], &counter))
        {
            self.today = Value::Null;
        }
        // A request spanning local midnight cannot assign the delta to either date.
        if let (Some(mut delta), Some(prev)) = (delta, previous) {
            if prev.zone == zone
                && prev.since >= self.daily_after
                && day(prev.since, zone) == date
                && day(since, zone) == date
            {
                let amount = self.today["amount"]["value"].as_f64().unwrap_or_default()
                    + delta["value"].as_f64().unwrap_or_default();
                if amount.is_finite() {
                    delta["value"] = json!(amount);
                    self.today = json!({"amount":delta,"zone":zone,"day":date});
                }
            }
        }
        self.balance = balance;
        self.samples.push_back(Sample {
            at,
            since,
            zone: zone.to_owned(),
            counter,
            series,
        });
        if self.samples.len() > 16 {
            self.samples.pop_front();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cannot_charge_refills_cross_day_or_changed_meters() {
        let mut state = Relay::default();
        let config = json!({"type":"custom","meter":"balance"});
        let sample = |state: &mut Relay, t, n| {
            let reading =
                json!({"capturedAt":t+1,"metrics":[{"kind":"balance","unit":"USD","value":n}]});
            state.observe(&config, &reading, t, "UTC");
        };
        sample(&mut state, 10, 20);
        sample(&mut state, 20, 17);
        let initial = state.sample().unwrap().clone();
        assert_eq!(state.estimate(30, "UTC", true)["today"]["value"], 3.);
        sample(&mut state, 30, 25);
        sample(&mut state, 40, 10);
        assert!(initial.amount(state.sample().unwrap()).is_none());
        assert_eq!(state.estimate(50, "UTC", true)["today"]["value"], 18.);
        sample(&mut state, 86_400_001, 9);
        assert!(state.estimate(86_400_002, "UTC", true)["today"].is_null());
        sample(&mut state, 86_400_010, 8);
        assert_eq!(
            state.estimate(86_400_012, "UTC", true)["today"]["value"],
            1.
        );
        let mut saved = state.record("stamp").unwrap();
        saved["sample"]["counter"]["extra"] = json!("not-public");
        saved["last"] = json!({"endedAt":50,"status":"estimated","amount":{"kind":"used","value":15,"unit":"tokens"}});
        let mut restored = Relay::default();
        restored.restore(&saved);
        assert_eq!(restored.last["status"], "unknown");
        assert!(!restored
            .record("stamp")
            .unwrap()
            .to_string()
            .contains("not-public"));
        assert_eq!(
            restored.estimate(86_400_012, "UTC", true)["today"]["value"],
            1.
        );
        assert!(restored.estimate(86_400_012, "Asia/Shanghai", true)["today"].is_null());
    }

    #[test]
    fn rejects_windowed_quota_changed_key_limits_and_uncertain_scope() {
        let metrics = json!([{"kind":"remaining","scope":"key","unit":"USD","value":10},
            {"kind":"limit","scope":"key","unit":"USD","value":11},{"kind":"balance","value":25,"scope":"account","unit":"USD"},
            {"kind":"used","value":50,"scope":"key","unit":"USD","window":"1d"}]);
        let items = metrics.as_array().unwrap();
        let (counter, wallet) = counters(&json!({"type":"new-api-key"}), items);
        assert_eq!(counter["limit"], 11);
        assert_eq!(wallet["value"], 25);
        let mut next = counter.clone();
        next["value"] = json!(8);
        assert_eq!(difference(&counter, &next).unwrap()["value"], 2.);
        next["limit"] = json!(20);
        assert!(difference(&counter, &next).is_none());
        assert_eq!(
            counters(&json!({"type":"custom"}), items),
            (Value::Null, Value::Null)
        );
    }
}
