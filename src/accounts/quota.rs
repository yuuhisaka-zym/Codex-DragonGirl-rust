//! Convert the two supported app-server schemas and JSONL observations into
//! the same window data consumed by the manager and the pet.
use super::{digest, rpc, AccountReply};
use chrono::{NaiveDate, Utc};
use serde_json::{json, Value};

const FRESH_MS: i64 = 120_000;
const MAX_SAFE_INTEGER: u64 = 9_007_199_254_740_991;

fn field<'a>(v: &'a Value, a: &str, b: &str) -> &'a Value {
    if v[a].is_null() {
        &v[b]
    } else {
        &v[a]
    }
}

fn millis(v: &Value) -> Value {
    v.as_f64()
        .map_or(Value::Null, |s| json!((s * 1000.0) as i64))
}

fn window_label(minutes: f64) -> String {
    if minutes == 10080. {
        "周额度".into()
    } else if minutes <= 0. {
        "额度窗口".into()
    } else if minutes % 1440. == 0. {
        format!("{} 天", minutes / 1440.)
    } else if minutes % 60. == 0. {
        format!("{} 小时", minutes / 60.)
    } else {
        format!("{minutes} 分钟")
    }
}

fn window(b: &Value, key: &str) -> Option<Value> {
    let w = &b[key];
    let used = field(w, "usedPercent", "used_percent");
    let remaining = (100. - used.as_f64()?).clamp(0., 100.);
    let minutes = field(w, "windowDurationMins", "window_minutes");
    let m = minutes.as_f64().unwrap_or(0.);
    let minutes = (m > 0.).then_some(minutes);
    Some(json!({
        "id":key, "usedPercent":used, "remaining":remaining, "minutes":minutes,
        "label":window_label(m), "resetsAt": millis(field(w,"resetsAt","resets_at"))
    }))
}

fn decimal(v: &Value) -> Option<f64> {
    let raw = v.as_str()?;
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
    let valid = raw
        .split_once('.')
        .map_or_else(|| digits(raw), |(a, b)| digits(a) && digits(b));
    if !valid {
        return None;
    }
    raw.parse::<f64>().ok().filter(|f| f.is_finite())
}

fn gateway(b: &Value, stamp: i64) -> Option<Value> {
    let limit = &b["individualLimit"];
    let unit = limit["unit"].as_str()?;
    if unit.len() != 3 || !unit.bytes().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    let unit = unit.to_ascii_uppercase();
    let used = decimal(&limit["used"])?;
    let max = if limit["limit"] == "unlimited" {
        json!({"kind":"unlimited"})
    } else {
        let cap = decimal(&limit["limit"])?;
        json!({"kind":"limit","value":cap,"unit":unit})
    };
    Some(
        json!({"capturedAt":stamp,"reached":b["spendControlReached"]==true,
        "resetsAt":millis(&limit["resetsAt"]),
        "metrics":[{"kind":"used","value":used,"unit":unit},max]}),
    )
}

pub fn normalize_quota(result: &Value, source: &str, captured_at: i64) -> Value {
    let entries: Vec<(&str, &Value)> =
        if let Some(buckets) = result["rateLimitsByLimitId"].as_object() {
            buckets.iter().map(|(k, v)| (k.as_str(), v)).collect()
        } else if result["rateLimits"].is_object() {
            let b = &result["rateLimits"];
            vec![(
                b["limitId"]
                    .as_str()
                    .filter(|v| !v.is_empty())
                    .unwrap_or("codex"),
                b,
            )]
        } else {
            return Value::Null;
        };
    let mut buckets = vec![];
    let mut gateway_usage = None;
    for (id, b) in entries {
        if !b.is_object() {
            continue;
        }
        gateway_usage = gateway_usage.or_else(|| gateway(b, captured_at));
        let windows: Vec<_> = ["primary", "secondary"]
            .iter()
            .filter_map(|key| window(b, key))
            .collect();
        let name = field(b, "limitName", "limit_name")
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(id);
        let credits = b["credits"].as_object().map(|credit| {
            let mut object = json!({});
            for k in ["hasCredits", "has_credits", "unlimited", "balance"] {
                if let Some(v) = credit.get(k).filter(|v| !v.is_array() && !v.is_object()) {
                    object[k] = v.clone();
                }
            }
            object
        });
        buckets.push(json!({
            "id":id, "name":name, "windows":windows, "credits":credits,
            "plan":field(b,"planType","plan_type").as_str(),
            "reached":field(b,"rateLimitReachedType","rate_limit_reached_type").as_str()
        }));
    }
    let cards = &result["rateLimitResetCredits"];
    let reset_credits=cards["availableCount"].as_u64().map(|count|{
        let details=cards["credits"].as_array().map(|all| all.iter().filter(|c|c["status"]=="available").map(|card|{
            let expires=card.get("expiresAt");
            json!({"expiresAt":millis(&card["expiresAt"]),"expiryKnown":expires.is_some_and(|v|v.is_null()||v.is_number())})
        }).collect::<Vec<_>>());
        json!({"count":count,"details":details})
    });
    // Raw account IDs must never reach the cache, the ledger or the UI.
    let mut data = json!({"capturedAt":captured_at, "source":source,
        "accountId":result["accountId"].as_str().filter(|s|!s.is_empty()).map(digest),
        "allowed":result["ordinaryUsageAllowed"].as_bool(),
        "buckets":buckets,"resetCredits":reset_credits});
    if let Some(g) = gateway_usage {
        data["gatewayUsage"] = g;
    }
    data
}

pub(super) fn fresh(quota: &Value, now: i64) -> bool {
    quota["capturedAt"]
        .as_i64()
        .is_some_and(|t| t <= now + FRESH_MS && t >= now - FRESH_MS)
}

// A log can temporarily cover a stale reading, but never revive an expired
// session, another account's subscription or a self-managed provider.
pub fn apply_log(instance: &mut Value, quota: &Value, account: &Value) {
    let now = Utc::now().timestamp_millis();
    if instance["quotaUnavailable"] == true
        || instance["account"]["type"] == "apiKey"
        || !instance["quota"]["gatewayUsage"].is_null()
        || instance["error"] == rpc::LOGIN
        || fresh(&instance["quota"], now)
        || !fresh(quota, now)
        || (!instance["identity"].is_null() && instance["identity"] != *account)
    {
        return;
    }
    instance["quota"] = quota.clone();
    if instance["identity"].is_null() {
        instance["quota"]["source"] = json!("会话快照（账户待核实）");
    }
    instance["stale"] = json!(false);
}

fn backoff(failures: u64) -> u64 {
    30_000 << failures.min(3)
}

pub(super) fn update(
    prior: &Value,
    result: Result<AccountReply, &'static str>,
    now: i64,
    refresh_ms: u64,
) -> Value {
    let failures = prior["failures"].as_u64().unwrap_or(0);
    let response = match result {
        Ok(v) => v,
        Err(error) => {
            let mut row = if prior.is_object() {
                prior.clone()
            } else {
                json!({})
            };
            if error == rpc::LOGIN {
                row["quota"] = Value::Null;
                row["identity"] = Value::Null;
                row["quotaUnavailable"] = json!(false);
            }
            row["loading"] = json!(false);
            row["attemptedAt"] = json!(now);
            row["error"] = json!(error);
            row["failures"] = json!(if error == rpc::UNAVAILABLE {
                0
            } else {
                failures.saturating_add(1)
            });
            row["retryMs"] = json!(if error == rpc::UNAVAILABLE {
                5000
            } else {
                backoff(failures)
            });
            return row;
        }
    };
    let mut quota = normalize_quota(&response.quota, "实时账户", now);
    let account = response
        .account
        .as_object()
        .map(|a| {
            json!({
                "type":a.get("type").and_then(Value::as_str),
                "planType":a.get("planType").and_then(Value::as_str)
            })
        })
        .unwrap_or(Value::Null);
    let changed_provider = (!quota["gatewayUsage"].is_null() || account["type"] == "apiKey")
        && prior["quota"]["gatewayUsage"].is_null();
    let discard = response.unavailable
        || prior["account"]["type"] != account["type"]
        || changed_provider
        || response.error == Some(rpc::LOGIN);
    let identity = if quota["accountId"].is_null() && !discard {
        &prior["identity"]
    } else {
        &quota["accountId"]
    }
    .clone();
    let switched = discard || (!prior["identity"].is_null() && identity != prior["identity"]);
    let error = response
        .error
        .or_else(|| (quota.is_null() && !response.unavailable).then_some("服务未返回有效额度"));
    if !switched && quota.is_null() {
        quota = prior["quota"].clone()
    }
    json!({
        "quota":quota,"quotaUnavailable":response.unavailable,"identity":identity,"account":account,
        "error":error,"loading":false,"attemptedAt":now,
        "failures":if error.is_some(){failures.saturating_add(1)}else{0},
        "retryMs":if error.is_some(){backoff(failures)}else{refresh_ms}
    })
}

pub(super) fn normalize_daily(buckets: &Value) -> Result<Value, &'static str> {
    const INVALID: &str = "无效的每日用量";
    if buckets.is_null() {
        return Ok(json!({}));
    }
    let mut total = 0u64;
    let mut days = json!({});
    for row in buckets.as_array().ok_or(INVALID)? {
        let day = row["startDate"].as_str().ok_or(INVALID)?;
        if day.len() != 10
            || !day.is_ascii()
            || NaiveDate::parse_from_str(day, "%Y-%m-%d").map_or(true, |d| d.to_string() != day)
        {
            return Err(INVALID);
        }
        let count = row["tokens"]
            .as_u64()
            .filter(|n| *n <= MAX_SAFE_INTEGER)
            .ok_or(INVALID)?;
        if let Some(prev) = days.get(day) {
            if *prev != count {
                return Err(INVALID);
            }
            continue;
        }
        total += count;
        if total > MAX_SAFE_INTEGER {
            return Err("每日用量超出范围");
        }
        days[day] = json!(count);
    }
    Ok(days)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_real_windows_credit_expiry_and_gateway_spending() {
        let data = normalize_quota(
            &json!({"accountId":"private-id","ordinaryUsageAllowed":true,
          "rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":3.5,"windowDurationMins":300},
            "secondary":{"used_percent":110,"window_minutes":10080,"resets_at":100}},
            "gateway":{"individualLimit":{"unit":"usd","limit":"unlimited","used":"3.75"}}},
          "rateLimitResetCredits":{"availableCount":2,"credits":[{"status":"available","expiresAt":60},
            {"status":"used"},{"status":"available"}]}}),
            "实时账户",
            12,
        );
        assert!(!data.to_string().contains("private-id"));
        assert_eq!(data["accountId"], digest("private-id"));
        let windows = &data["buckets"][0]["windows"];
        assert_eq!(windows[0]["remaining"], 96.5);
        assert_eq!(windows[1]["remaining"], 0.);
        assert_eq!(windows[1]["resetsAt"], 100000);
        assert_eq!(windows[1]["label"], "周额度");
        assert_eq!(data["gatewayUsage"]["metrics"][1]["kind"], "unlimited");
        assert_eq!(data["resetCredits"]["details"][0]["expiresAt"], 60000);
        assert_eq!(data["resetCredits"]["details"][1]["expiryKnown"], false);
    }

    #[test]
    fn daily_data_uses_server_calendar_and_rejects_conflicts() {
        let a = json!({"startDate":"2024-02-29","tokens":1});
        assert_eq!(
            normalize_daily(&json!([a, a])).unwrap(),
            json!({"2024-02-29":1})
        );
        assert!(normalize_daily(&json!([a,{"startDate":"2024-02-29","tokens":3}])).is_err());
        assert!(normalize_daily(&json!([{"startDate":"2025-02-29","tokens":1}])).is_err());
        assert!(normalize_daily(&json!([{"startDate":"2025-02-28","tokens":-1}])).is_err());
    }

    #[test]
    fn provider_switch_and_login_errors_clear_cached_identity() {
        let now = Utc::now().timestamp_millis();
        let old =
            json!({"account":{"type":"chatgpt"},"identity":"i","quota":{"capturedAt":now-200000}});
        let recent = json!({"capturedAt":now,"buckets":[]});
        let mut error = update(&old, Err(rpc::LOGIN), now, 45000);
        let mut key = update(
            &old,
            Ok(AccountReply {
                account: json!({"type":"apiKey"}),
                unavailable: true,
                ..Default::default()
            }),
            now,
            45000,
        );
        for row in [&mut error, &mut key] {
            apply_log(row, &recent, &json!("i"));
            assert!(row["quota"].is_null());
            assert!(row["identity"].is_null());
        }
        assert!(key["error"].is_null());
        let mut matching = old.clone();
        apply_log(&mut matching, &recent, &json!("other"));
        assert_eq!(matching, old);
        apply_log(&mut matching, &recent, &json!("i"));
        assert_eq!(matching["quota"], recent);
    }
}
