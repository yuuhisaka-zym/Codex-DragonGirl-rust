//! Cursor-based aggregation. A dashboard snapshot keeps only the compact
//! overview; detailed per-thread and account maps are built for reports.
use super::parser::{Row, Tokens};
use super::Ledger;
use chrono::{DateTime, FixedOffset, Local, NaiveDate, Utc};
use chrono_tz::Tz;
use rusqlite::{params_from_iter, types::Value as Sql};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

// Generated from the upstream BUILTIN_PRICES table. Built-in prices,
// including expired and promotional tiers, use the timestamp of each event.
static BUILTIN: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("prices.json")).expect("invalid bundled pricing data")
});

fn effective(v: &Value) -> Option<i64> {
    let s = v.as_str()?;
    DateTime::parse_from_rfc3339(s)
        .ok()
        .map(|d| d.timestamp_millis())
        .or_else(|| {
            NaiveDate::parse_from_str(s, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|d| d.and_utc().timestamp_millis())
        })
}

fn price(row: &Row, prices: &Value) -> Result<f64, &'static str> {
    let history = BUILTIN[&row.model].as_array();
    let config = prices.get(&row.model).filter(|v| v.is_object());
    if history.is_none() && config.is_none() {
        return Err(match row.model.as_str() {
            "codex-auto-review" => "auto-review",
            "" | "未知模型" => "missing-model",
            _ => "missing-price",
        });
    }
    let builtin = history.and_then(|items| {
        items.iter().find(|v| {
            effective(&v["effective"]).is_some_and(|t| t <= row.time)
                && effective(&v["until"]).is_none_or(|t| row.time < t)
        })
    });
    let custom = config.filter(|v| effective(&v["effective"]).is_none_or(|t| row.time >= t));
    if custom.is_none() && builtin.is_none() {
        return Err("price-period");
    }
    let base = builtin.or_else(|| history.and_then(|h| h.last()));
    let get = |k: &str| {
        custom
            .and_then(|v| v.get(k))
            .or_else(|| base.and_then(|v| v.get(k)))
    };
    let rate = |k: &str| get(k).and_then(Value::as_f64);
    let count = |k: &str| get(k).and_then(Value::as_i64);
    let tok = &row.tokens;
    let long = count("longThreshold").is_some_and(|n| n > 0 && tok.input_tokens > n);
    let factor = match row.tier.as_str() {
        "fast" | "priority" => {
            let from = if long {
                count("fastLongFrom").or_else(|| count("fastFrom"))
            } else {
                count("fastFrom")
            };
            if custom.and_then(|v| v.get("fast")).is_none() && from.is_some_and(|t| row.time < t) {
                return Err("tier-price");
            }
            rate("fast")
        }
        "ultrafast" => {
            if count("ultrafastFrom").is_some_and(|t| row.time < t) {
                return Err("tier-price");
            }
            get("ultrafastPromotion")
                .filter(|v| v["endsAt"].as_i64().is_some_and(|t| row.time < t))
                .and_then(|v| v["multiplier"].as_f64())
                .or_else(|| rate("ultrafast"))
        }
        "flex" | "batch" => rate(&row.tier),
        "" | "unknown" | "auto" | "default" | "standard" => Some(1.),
        _ => None,
    }
    .ok_or("tier-price")?;
    let input = rate("input").ok_or("missing-price")?;
    let cached = rate("cached").ok_or("missing-price")?;
    let output = rate("output").ok_or("missing-price")?;
    let write = rate("cacheWrite").unwrap_or(input);
    let uncached =
        (tok.input_tokens - tok.cached_input_tokens - tok.cache_write_input_tokens).max(0);
    let amount = (uncached as f64 * input
        + tok.cached_input_tokens as f64 * cached
        + tok.cache_write_input_tokens as f64 * write)
        * if long { 2. } else { 1. }
        + tok.output_tokens as f64 * output * if long { 1.5 } else { 1. };
    Ok(amount / 1e6 * factor)
}

pub(super) enum Zone {
    Named(Tz),
    Fixed(FixedOffset),
    System,
}

impl Zone {
    pub fn new(tz: &str) -> Self {
        if let Ok(name) = tz.parse() {
            return Self::Named(name);
        }
        if let Ok(offset) = tz.parse() {
            return Self::Fixed(offset);
        }
        Self::System
    }

    pub fn day(&self, stamp: i64) -> NaiveDate {
        let utc = DateTime::<Utc>::from_timestamp_millis(stamp).unwrap_or(DateTime::UNIX_EPOCH);
        match self {
            Self::Named(z) => utc.with_timezone(z).date_naive(),
            Self::Fixed(z) => utc.with_timezone(z).date_naive(),
            Self::System => utc.with_timezone(&Local).date_naive(),
        }
    }
}

type Group = BTreeMap<String, i64>;
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Activity {
    accounts: BTreeMap<String, Group>,
    unassigned: BTreeMap<String, Group>,
}
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Thread {
    home: String,
    thread: String,
    parent: String,
    project: String,
    source: String,
    models: Vec<String>,
    tokens: i64,
    cost: f64,
    priced_tokens: i64,
    last_at: i64,
}
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Missing {
    model: String,
    reason: &'static str,
    tokens: i64,
    first_day: String,
    last_day: String,
}

#[derive(Default)]
struct Summary {
    total: i64,
    input: i64,
    cached: i64,
    cache_write: i64,
    output: i64,
    reasoning: i64,
    cost: f64,
    priced: i64,
    requests: u64,
    daily: Group,
    models: Group,
    homes: Group,
    by_home_cost: BTreeMap<String, f64>,
    missing: BTreeMap<(&'static str, String), Missing>,
    threads: BTreeMap<(String, String), Thread>,
    projects: Vec<String>,
    known: BTreeSet<String>,
    activity: Activity,
}

impl Summary {
    fn add(&mut self, row: &Row, day: &str, price: Result<f64, &'static str>, detailed: bool) {
        let tok = &row.tokens;
        let tokens = tok.total_tokens;
        self.requests += 1;
        self.total += tokens;
        self.input += tok.input_tokens;
        self.cached += tok.cached_input_tokens;
        self.cache_write += tok.cache_write_input_tokens;
        self.output += tok.output_tokens;
        self.reasoning += tok.reasoning_output_tokens;
        match price {
            Ok(v) => {
                self.priced += tokens;
                self.cost += v;
                *self.by_home_cost.entry(row.home.clone()).or_default() += v;
            }
            Err(reason) => {
                let missing = self
                    .missing
                    .entry((reason, row.model.clone()))
                    .or_insert_with(|| Missing {
                        reason,
                        model: row.model.clone(),
                        tokens: 0,
                        first_day: day.into(),
                        last_day: day.into(),
                    });
                missing.tokens += tokens;
                day.clone_into(&mut missing.last_day);
            }
        }
        *self.daily.entry(day.into()).or_default() += tokens;
        *self.models.entry(row.model.clone()).or_default() += tokens;
        *self.homes.entry(row.home.clone()).or_default() += tokens;
        if self.known.insert(row.project.clone()) {
            self.projects.push(row.project.clone())
        }
        if detailed {
            let days = if row.account.is_empty() {
                self.activity
                    .unassigned
                    .entry(row.home.clone())
                    .or_default()
            } else {
                self.activity
                    .accounts
                    .entry(row.account.clone())
                    .or_default()
            };
            *days.entry(day.into()).or_default() += tokens;
            let t = self
                .threads
                .entry((row.home.clone(), row.thread.clone()))
                .or_insert_with(|| Thread {
                    home: row.home.clone(),
                    thread: row.thread.clone(),
                    project: row.project.clone(),
                    parent: row.parent.clone(),
                    source: row.source.clone(),
                    ..Thread::default()
                });
            t.tokens += tokens;
            t.last_at = t.last_at.max(row.time);
            if let Ok(v) = price {
                t.cost += v;
                t.priced_tokens += tokens;
            }
            if !t.models.contains(&row.model) {
                t.models.push(row.model.clone());
            }
        }
    }

    fn finish(self, detailed: bool) -> Value {
        let mut unpriced: Vec<_> = self.missing.into_values().collect();
        unpriced.sort_by_key(|m| std::cmp::Reverse(m.tokens));
        let mut result = json!({
            "total":self.total, "input":self.input, "cached":self.cached, "cacheWrite":self.cache_write,
            "output":self.output, "reasoning":self.reasoning, "cost":(self.priced>0).then_some(self.cost),
            "pricedTokens":self.priced, "coverage":if self.total>0{self.priced as f64/self.total as f64}else{0.},
            "unpriced":unpriced, "requests":self.requests, "daily":self.daily, "models":self.models, "homes":self.homes
        });
        if detailed {
            let mut threads: Vec<_> = self.threads.into_values().collect();
            threads.sort_by_key(|t| std::cmp::Reverse(t.last_at));
            result["threads"] = json!(threads);
            result["projects"] = json!(self.projects);
            result["activity"] = json!(self.activity);
        }
        result
    }
}

// Use global matching, even for filtered exports. A canonical row or matching
// request supersedes its cumulative delta at the source before filter grouping.
pub(super) const QUERY: &str = r#"
SELECT e.key,e.home,e.account,e.thread,e.parent,e.turn,e.time,e.model,e.tier,e.project,e.source,e.kind,
 e.input_tokens,e.cached_input_tokens,e.cache_write_input_tokens,e.output_tokens,e.reasoning_output_tokens,e.total_tokens
 FROM events e WHERE NOT (e.kind='delta' AND (
          EXISTS(SELECT 1 FROM events r WHERE r.thread=e.thread AND r.account=e.account
            AND (e.account<>'' OR r.home=e.home) AND r.kind='canonical' AND r.turn=e.turn
            AND (e.turn<>'' OR e.time>=(
              SELECT MIN(c.time)-1000 FROM events c WHERE c.thread=e.thread AND c.account=e.account
              AND (e.account<>'' OR c.home=e.home) AND c.kind='canonical'
            )))
          OR EXISTS(SELECT 1 FROM events r WHERE r.thread=e.thread AND r.account=e.account
            AND (e.account<>'' OR r.home=e.home) AND r.kind='request'
            AND r.time>e.time-1000 AND r.time<e.time+1000 AND r.total_tokens=e.total_tokens
            AND r.input_tokens=e.input_tokens AND r.output_tokens=e.output_tokens)
        ))"#;

fn decode(r: &rusqlite::Row<'_>) -> rusqlite::Result<Row> {
    Ok(Row {
        key: r.get(0)?,
        home: r.get(1)?,
        account: r.get(2)?,
        thread: r.get(3)?,
        parent: r.get(4)?,
        turn: r.get(5)?,
        time: r.get(6)?,
        model: r.get(7)?,
        tier: r.get(8)?,
        project: r.get(9)?,
        source: r.get(10)?,
        kind: r.get(11)?,
        tokens: Tokens {
            input_tokens: r.get(12)?,
            cached_input_tokens: r.get(13)?,
            cache_write_input_tokens: r.get(14)?,
            output_tokens: r.get(15)?,
            reasoning_output_tokens: r.get(16)?,
            total_tokens: r.get(17)?,
        },
    })
}

impl Ledger {
    fn query(&self, filter: &Value, mut visit: impl FnMut(Row)) -> Result<(), String> {
        let mut sql = QUERY.to_owned();
        let mut args: Vec<Sql> = Vec::new();
        for key in ["home", "account", "model", "project", "thread", "source"] {
            if let Some(s) = filter[key].as_str().filter(|s| !s.is_empty()) {
                sql.push_str(&format!(" AND e.{key}=?"));
                args.push(Sql::Text(s.into()));
            }
        }
        match filter["tier"].as_str().unwrap_or_default() {
            "" => {}
            "fast" | "priority" => sql.push_str(" AND e.tier IN ('priority','fast')"),
            "standard" | "auto" | "default" => {
                sql.push_str(" AND e.tier IN ('default','auto','standard')")
            }
            tier => {
                sql.push_str(" AND e.tier=?");
                args.push(Sql::Text(tier.into()));
            }
        }
        for (key, op) in [("from", ">="), ("to", "<")] {
            if let Some(t) = filter[key].as_i64() {
                sql.push_str(&format!(" AND e.time{op}?"));
                args.push(Sql::Integer(t));
            }
        }
        sql.push_str(" ORDER BY e.time");
        let mut stmt = self.db.prepare_cached(&sql).map_err(|e| e.to_string())?;
        let mut rows = stmt
            .query(params_from_iter(args))
            .map_err(|e| e.to_string())?;
        while let Some(raw) = rows.next().map_err(|e| e.to_string())? {
            visit(decode(raw).map_err(|e| e.to_string())?);
        }
        Ok(())
    }

    pub fn rows(&self, filter: &Value) -> Result<Value, String> {
        let mut rows = Vec::new();
        self.query(filter, |r| rows.push(json!(r)))?;
        Ok(Value::Array(rows))
    }

    pub fn report(&self, filter: &Value, timezone: &str) -> Result<Value, String> {
        let zone = Zone::new(timezone);
        let mut summary = Summary::default();
        self.query(filter, |row| {
            summary.add(
                &row,
                &zone.day(row.time).to_string(),
                price(&row, &self.prices),
                true,
            )
        })?;
        Ok(summary.finish(true))
    }

    pub(super) fn overview(&mut self, timezone: &str, now: i64) -> Result<Value, String> {
        let zone = Zone::new(timezone);
        let day = zone.day(now);
        if let Some((tz, cached_day, cached)) = &self.cache {
            if *cached_day == day && tz == timezone {
                return Ok(cached.clone());
            }
            if tz != timezone {
                self.revision += 1;
            }
        }
        let mut summary = Summary::default();
        let mut today = Summary::default();
        self.query(&Value::Null, |row| {
            let date = zone.day(row.time);
            let key = date.to_string();
            let p = price(&row, &self.prices);
            summary.add(&row, &key, p, false);
            if date == day {
                today.add(&row, &key, p, false)
            }
        })?;
        let mut out = json!({"projects":summary.projects,"todayCosts":today.by_home_cost,
            "summaryDay":day,"summaryZone":timezone});
        out["summary"] = summary.finish(false);
        out["today"] = today.finish(false);
        self.cache = Some((timezone.into(), day, out.clone()));
        Ok(out)
    }
}
