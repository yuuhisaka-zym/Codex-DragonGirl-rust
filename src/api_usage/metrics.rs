//! Normalize provider counters into the compact records expected by the dashboard.
use super::{config::numeric, text, ApiResult};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::BTreeMap, sync::LazyLock};

static UNIT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}\p{Sc}% ._-]{1,12}$").unwrap());
fn unit<'a>(raw: &'a Value, fallback: &'a str) -> &'a str {
    let value = text(raw).trim();
    if UNIT.is_match(value) {
        value
    } else {
        fallback
    }
}

fn path<'a>(mut source: &'a Value, name: &str) -> &'a Value {
    if name.is_empty() {
        return &Value::Null;
    }
    for part in name.split('.') {
        if let Some(items) = source.as_array() {
            let Some(item) = part.parse::<usize>().ok().and_then(|i| items.get(i)) else {
                return &Value::Null;
            };
            source = item;
        } else {
            source = &source[part];
        }
    }
    source
}

fn count(x: f64) -> bool {
    (0.0..=9007199254740991.).contains(&x) && x.fract() == 0.0
}

#[derive(Default)]
struct Metrics(Vec<Value>);

impl Metrics {
    fn add(&mut self, kind: &str, number: Option<f64>, unit: &str, scope: &str, window: &str) {
        let mut item = json!({"kind":kind});
        if kind != "unlimited" {
            let Some(n) = number.filter(|n| n.is_finite()) else {
                return;
            };
            if matches!(kind, "tokens" | "requests") && !count(n) {
                return;
            }
            item["value"] = json!(n);
            item["unit"] = json!(unit);
        }
        if !scope.is_empty() {
            item["scope"] = json!(scope);
        }
        if !window.is_empty() {
            item["window"] = json!(window);
        }
        self.0.push(item);
    }
}

pub(super) fn relay(config: &Value, data: &Value) -> ApiResult<Value> {
    if !(data.is_object() || data.is_array())
        || data["success"] == false
        || data["isValid"] == false
    {
        return Err("data");
    }
    let metrics = match text(&config["type"]) {
        "new-api" | "new-api-key" => new_api(config, data)?,
        "sub2api" => sub2api(data),
        "custom" => custom(config, data),
        _ => return Err("settings"),
    };
    if metrics.is_empty() {
        return Err("data");
    }
    Ok(json!({"metrics":metrics}))
}

fn custom(config: &Value, data: &Value) -> Vec<Value> {
    let mut out = Metrics::default();
    for name in ["balance", "used", "limit", "tokens", "requests"] {
        let (scope, unit) = if matches!(name, "tokens" | "requests") {
            ("", "")
        } else {
            (text(&config["scope"]), text(&config["unit"]))
        };
        let kind = if scope == "key" && name == "balance" {
            "remaining"
        } else {
            name
        };
        out.add(
            kind,
            numeric(path(data, text(&config[name]))),
            unit,
            scope,
            "",
        );
    }
    out.0
}

fn new_api(config: &Value, response: &Value) -> ApiResult<Vec<Value>> {
    let data = &response["data"];
    if !data.is_object() || response["code"] == false {
        return Err("data");
    }
    let unit = config["unit"].as_str().unwrap_or("points");
    let amount = |v: &Value| numeric(v).map(|n| n / config["divisor"].as_f64().unwrap_or(1.0));
    let mut out = Metrics::default();
    if config["type"] == "new-api" {
        if response["success"] != true {
            return Err("data");
        }
        out.add("balance", amount(&data["quota"]), unit, "account", "");
        out.add("used", amount(&data["used_quota"]), unit, "account", "");
        return Ok(out.0);
    }
    if response["code"] != true && response["success"] != true && data["object"] != "token_usage" {
        return Err("data");
    }
    if data["unlimited_quota"] == true {
        out.add("unlimited", None, "", "key", "");
    } else if data["unlimited_quota"] == false {
        out.add(
            "remaining",
            amount(&data["total_available"]),
            unit,
            "key",
            "",
        );
    }
    if data["object"] != "credit_summary" {
        out.add("used", amount(&data["total_used"]), unit, "key", "");
    }
    if data["unlimited_quota"] == false {
        out.add("limit", amount(&data["total_granted"]), unit, "key", "");
    }
    let wallet = &data["user_quota"];
    out.add(
        "balance",
        amount(&wallet["total_available"]),
        unit,
        "account",
        "",
    );
    out.add("used", amount(&wallet["total_used"]), unit, "account", "");
    Ok(out.0)
}

fn sub2api(data: &Value) -> Vec<Value> {
    let mut out = Metrics::default();
    let quota = &data["quota"];
    let sub = &data["subscription"];
    let subscribed = sub.is_object() || sub == true;
    let currency = unit(
        if quota["unit"].is_null() {
            &data["unit"]
        } else {
            &quota["unit"]
        },
        "USD",
    );
    let balance = numeric(&data["balance"]);
    let remaining = numeric(if data["remaining"].is_null() {
        &quota["remaining"]
    } else {
        &data["remaining"]
    });
    let wallet = balance.is_some() || data["mode"] == "balance";
    let cap = numeric(&quota["limit"]).filter(|v| *v >= 0.);
    let key = !wallet && !subscribed && cap.is_some_and(|v| v > 0.);
    let scope = if key { "key" } else { "" };
    let period = if !wallet && !key && (subscribed || data["mode"] == "unrestricted") {
        "subscription"
    } else {
        ""
    };
    if wallet {
        out.add("balance", balance.or(remaining), currency, "account", "");
    } else {
        out.add(
            "remaining",
            remaining.filter(|v| *v >= 0.),
            currency,
            scope,
            period,
        );
    }
    let used = numeric(&quota["used"]);
    out.add("used", used, currency, scope, period);
    out.add("limit", cap, currency, scope, period);

    let usage = &data["usage"];
    let today = &usage["today"];
    if currency.eq_ignore_ascii_case("USD") {
        for (source, kind, window) in [(&usage["total"], "used", ""), (today, "cost", "today")] {
            if kind == "used" && key && used.is_some_and(|x| x >= 0.) {
                continue;
            }
            if let Some(n) = numeric(&source["actual_cost"]).filter(|x| *x >= 0.) {
                let mut metric =
                    json!({"kind":kind,"value":n,"unit":"USD","scope":"key","basis":"actual-cost"});
                if !window.is_empty() {
                    metric["window"] = json!(window);
                }
                out.0.push(metric);
            }
        }
    }
    let mut has_limits = false;
    for (window, label) in [("1d", "daily"), ("7d", "weekly"), ("1m", "monthly")] {
        if let Some(limit) = numeric(&sub[format!("{label}_limit_usd")]).filter(|n| *n > 0.) {
            has_limits = true;
            out.add(
                "used",
                numeric(&sub[format!("{label}_usage_usd")]),
                "USD",
                "",
                window,
            );
            out.add("limit", Some(limit), "USD", "", window);
        }
    }
    if !wallet && remaining == Some(-1.0) && subscribed && !has_limits {
        out.add("unlimited", None, "", "", "subscription");
    }
    if let Some(rates) = data["rate_limits"].as_array() {
        for window in ["5h", "1d", "7d"] {
            if let Some(rate) = rates.iter().find(|r| r["window"] == window) {
                let u = unit(&rate["unit"], currency);
                out.add("remaining", numeric(&rate["remaining"]), u, "", window);
                out.add("limit", numeric(&rate["limit"]), u, "", window);
            }
        }
    }
    out.add(
        "tokens",
        numeric(if today["total_tokens"].is_null() {
            &today["totalTokens"]
        } else {
            &today["total_tokens"]
        }),
        "",
        "",
        "today",
    );
    out.add("requests", numeric(&today["requests"]), "", "", "today");
    out.0
}

pub(super) fn openai(
    period: &str,
    costs: ApiResult<Vec<Value>>,
    usage: ApiResult<Vec<Value>>,
) -> ApiResult<Value> {
    if let (Err(e), Err(_)) = (&costs, &usage) {
        return Err(*e);
    }
    let mut out = Metrics::default();
    let mut totals = BTreeMap::new();
    let mut has_costs = costs.is_ok();
    if let Ok(rows) = costs {
        if rows.is_empty() {
            totals.insert("USD".to_string(), 0.0);
        }
        for row in rows {
            let amount = &row["amount"];
            let u = unit(&amount["currency"], "").to_uppercase();
            let Some(value) = numeric(&amount["value"]).filter(|_| !u.is_empty()) else {
                has_costs = false;
                break;
            };
            let sum = totals.entry(u).or_insert(0.0);
            *sum += value;
            if !sum.is_finite() {
                has_costs = false;
                break;
            }
        }
    }
    if has_costs {
        for (u, n) in totals {
            out.add("cost", Some(n), &u, "", "");
        }
    }
    let mut partial = !has_costs || usage.is_err();
    if let Ok(rows) = usage {
        let mut tokens = Some(0.0);
        let mut requests = Some(0.0);
        for row in rows {
            for field in ["input_tokens", "output_tokens"] {
                tokens = tokens
                    .zip(numeric(&row[field]).filter(|v| count(*v)))
                    .map(|(a, b)| a + b)
                    .filter(|v| count(*v));
            }
            requests = requests
                .zip(numeric(&row["num_model_requests"]).filter(|v| count(*v)))
                .map(|(a, b)| a + b)
                .filter(|v| count(*v));
        }
        partial |= tokens.is_none() || requests.is_none();
        out.add("tokens", tokens, "", "", "");
        out.add("requests", requests, "", "", "");
    }
    if out.0.is_empty() {
        return Err("data");
    }
    Ok(json!({"metrics":out.0,"partial":partial,"period":period}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn separate_wallet_key_and_unknown_counters() {
        let key = json!({"type":"new-api-key"});
        let a=relay(&key,&json!({"code":true,"data":{"unlimited_quota":false,"total_used":"2500",
            "total_available":0,"total_granted":2500,"user_quota":{"total_available":-7,"total_used":10000}}})).unwrap();
        assert_eq!(a["metrics"].as_array().unwrap().len(), 5);
        assert_eq!(a["metrics"][0]["value"], 0.0);
        assert_eq!(a["metrics"][3]["scope"], "account");
        let b=relay(&key,&json!({"code":true,"data":{"object":"credit_summary","unlimited_quota":true,"total_used":0}})).unwrap();
        assert_eq!(b["metrics"], json!([{"scope":"key","kind":"unlimited"}]));
        assert_eq!(
            relay(
                &key,
                &json!({"code":true,"data":{"unlimited_quota":"false","total_available":0}})
            ),
            Err("data")
        );
        let custom = relay(
            &json!({"type":"custom","balance":"a.0.credit","tokens":"a.0.tokens","scope":"key"}),
            &json!({"a":[{"credit":"-2.5","tokens":2.4}]}),
        )
        .unwrap();
        assert_eq!(
            custom["metrics"],
            json!([{"kind":"remaining","scope":"key","value":-2.5,"unit":""}])
        );
    }

    #[test]
    fn provider_scopes_and_windowed_usage() {
        let sub=relay(&json!({"type":"sub2api"}), &json!({"remaining":5,"subscription":{
            "daily_limit_usd":10,"daily_usage_usd":5,"weekly_limit_usd":60,"weekly_usage_usd":9},
            "rate_limits":[{"window":"5h","remaining":4,"limit":10}],"usage":{"today":{"total_tokens":80,"requests":10}}})).unwrap();
        let items = sub["metrics"].as_array().unwrap();
        assert_eq!(items.len(), 9);
        assert_eq!(items[0]["window"], "subscription");
        assert_eq!(items[5]["window"], "5h");
        assert_eq!(items[8]["value"], 10.0);
        let used = relay(
            &json!({"type":"new-api","divisor":1000,"unit":"CNY"}),
            &json!({"success":true,"data":{"quota":1500,"used_quota":250}}),
        )
        .unwrap();
        assert_eq!(used["metrics"][0]["value"], 1.5);
    }

    #[test]
    fn partial_openai_reports_keep_only_valid_counters() {
        let data = openai("2026-12", Err("permissions"), Ok(vec![])).unwrap();
        assert_eq!(data["partial"], true);
        assert_eq!(data["metrics"][0]["value"], 0.0);
        let cost = json!({"amount":{"currency":"usd","value":"0.001"}});
        let invalid = json!({"input_tokens":-1,"output_tokens":10,"num_model_requests":2.5});
        let data = openai("2026-12", Ok(vec![cost]), Ok(vec![invalid])).unwrap();
        assert_eq!(data["metrics"].as_array().unwrap().len(), 1);
        assert_eq!(data["metrics"][0]["unit"], "USD");
        assert_eq!(data["metrics"][0]["value"], 0.001);
    }
}
