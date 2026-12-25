//! Read-only, bounded HTTP transport. Never forward a URL, error body or credential to IPC.
use super::{metrics, text, ApiResult};
use chrono::{DateTime, Datelike, TimeZone, Utc};
use reqwest::{
    blocking::Client,
    header::{HeaderMap, HeaderName, HeaderValue, ACCEPT, AUTHORIZATION, CONTENT_TYPE},
    redirect::Policy,
    Url,
};
use serde_json::Value;
use std::{
    collections::HashSet,
    io::Read,
    time::{Duration, Instant},
};

const MAX_RESPONSE: u64 = 512 * 1024;
const TIMEOUT: Duration = Duration::from_secs(15);

struct Request {
    url: Url,
    headers: HeaderMap,
    body: Option<String>,
}

fn request(config: &Value, secret: &str) -> ApiResult<Request> {
    let mut url = Url::parse(text(&config["url"])).map_err(|_| "endpoint")?;
    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT, HeaderValue::from_static("application/json"));
    let mut body = None;
    let endpoint = match text(&config["type"]) {
        "sub2api" => "/v1/usage",
        "new-api-key" => "/api/usage/token/",
        "new-api" => {
            headers.insert(
                "new-api-user",
                HeaderValue::from_str(text(&config["userId"])).map_err(|_| "settings")?,
            );
            "/api/user/self"
        }
        _ => "",
    };
    if !endpoint.is_empty() {
        let root = url.path().trim_end_matches('/');
        url.set_path(&format!(
            "{}{endpoint}",
            root.strip_suffix("/v1").unwrap_or(root)
        ));
    }
    match text(&config["auth"]) {
        "none" => {}
        "query" => {
            url.query_pairs_mut()
                .append_pair(text(&config["authName"]), secret);
        }
        "header" => {
            let key = HeaderName::from_bytes(text(&config["authName"]).as_bytes())
                .map_err(|_| "settings")?;
            let mut value = HeaderValue::from_str(secret).map_err(|_| "credential")?;
            value.set_sensitive(true);
            headers.insert(key, value);
        }
        _ => {
            let mut bearer =
                HeaderValue::from_str(&format!("Bearer {secret}")).map_err(|_| "credential")?;
            bearer.set_sensitive(true);
            headers.insert(AUTHORIZATION, bearer);
        }
    }
    if config["method"] == "POST" {
        headers.insert(CONTENT_TYPE, HeaderValue::from_static("application/json"));
        body = Some(text(&config["body"]).to_owned());
    }
    Ok(Request { url, headers, body })
}

fn check_status(status: u16, missing: &'static str) -> ApiResult<()> {
    match status {
        200..=299 => Ok(()),
        401 | 403 => Err("permissions"),
        429 => Err("rate-limit"),
        404 | 405 => Err(missing),
        300..=399 => Err("connection"),
        _ => Err("server"),
    }
}

fn fetch(
    client: &Client,
    req: Request,
    deadline: Instant,
    missing: &'static str,
) -> ApiResult<Value> {
    let remaining = deadline
        .checked_duration_since(Instant::now())
        .ok_or("timeout")?;
    let builder = if let Some(body) = req.body {
        client.post(req.url).body(body)
    } else {
        client.get(req.url)
    };
    let response = builder
        .headers(req.headers)
        .timeout(remaining)
        .send()
        .map_err(|e| {
            if e.is_timeout() || Instant::now() >= deadline {
                "timeout"
            } else {
                "connection"
            }
        })?;
    check_status(response.status().as_u16(), missing)?;
    if response
        .content_length()
        .is_some_and(|len| len > MAX_RESPONSE)
    {
        return Err("data");
    }
    let mut bytes = Vec::new();
    response
        .take(MAX_RESPONSE + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::TimedOut || Instant::now() >= deadline {
                "timeout"
            } else {
                "connection"
            }
        })?;
    if bytes.len() as u64 > MAX_RESPONSE {
        return Err("data");
    }
    serde_json::from_slice(&bytes).map_err(|_| "data")
}

fn buckets(
    resource: &str,
    config: &Value,
    secret: &str,
    month: i64,
    mut send: impl FnMut(Request) -> ApiResult<Value>,
) -> ApiResult<Vec<Value>> {
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut next = None::<String>;
    loop {
        let mut req = request(
            &serde_json::json!({"url":format!("https://api.openai.com/v1/organization/{resource}")}),
            secret,
        )?;
        {
            let mut query = req.url.query_pairs_mut();
            query
                .append_pair("start_time", &month.to_string())
                .append_pair("bucket_width", "1d")
                .append_pair("limit", "31");
            let project = text(&config["projectId"]);
            if !project.is_empty() {
                query.append_pair("project_ids", project);
            }
            if let Some(page) = &next {
                query.append_pair("page", page);
            }
        }
        let mut response = send(req)?;
        for bucket in response
            .get_mut("data")
            .and_then(Value::as_array_mut)
            .ok_or("data")?
        {
            let values = bucket
                .get_mut("results")
                .and_then(Value::as_array_mut)
                .ok_or("data")?;
            rows.append(values);
        }
        if response["has_more"] != true {
            return Ok(rows);
        }
        let cursor = text(&response["next_page"]);
        if cursor.is_empty() || seen.len() >= 31 || !seen.insert(cursor.to_owned()) {
            return Err("data");
        }
        next = Some(cursor.to_owned());
    }
}

pub(super) fn report(config: &Value, secret: &str, now: DateTime<Utc>) -> ApiResult<Value> {
    let deadline = Instant::now() + TIMEOUT;
    let mut builder = Client::builder().redirect(Policy::none()).timeout(TIMEOUT);
    // Local gateways must stay local even if a system HTTP proxy is enabled.
    if Url::parse(text(&config["url"]))
        .ok()
        .is_some_and(|u| matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]")))
    {
        builder = builder.no_proxy();
    }
    let client = builder.build().map_err(|_| "connection")?;
    if config["type"] != "openai" {
        let missing = if config["type"] == "new-api-key" {
            "key-endpoint"
        } else {
            "server"
        };
        let payload = fetch(&client, request(config, secret)?, deadline, missing)?;
        return metrics::relay(config, &payload);
    }
    let month = Utc
        .with_ymd_and_hms(now.year(), now.month(), 1, 0, 0, 0)
        .single()
        .ok_or("data")?
        .timestamp();
    let load = |name: &str| {
        buckets(name, config, secret, month, |req| {
            fetch(&client, req, deadline, "server")
        })
    };
    std::thread::scope(|scope| {
        let costs = scope.spawn(|| load("costs"));
        let usage = load("usage/completions");
        metrics::openai(
            &now.format("%Y-%m").to_string(),
            costs.join().unwrap_or(Err("connection")),
            usage,
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::config::normalize;
    use super::*;
    use serde_json::json;

    #[test]
    fn status_errors_are_stable_and_endpoint_specific() {
        for (code, tag) in [
            (301, "connection"),
            (401, "permissions"),
            (403, "permissions"),
            (404, "key-endpoint"),
            (405, "key-endpoint"),
            (429, "rate-limit"),
            (500, "server"),
        ] {
            assert_eq!(check_status(code, "key-endpoint"), Err(tag));
        }
        assert_eq!(check_status(404, "server"), Err("server"));
    }

    #[test]
    fn final_route_and_auth_only_in_selected_channel() {
        let mut cfg = json!({"type":"new-api-key","url":"https://example.test/proxy/v1/"});
        let req = request(&normalize(&cfg).unwrap(), "k").unwrap();
        assert_eq!(
            req.url.as_str(),
            "https://example.test/proxy/api/usage/token/"
        );
        assert!(req.headers[AUTHORIZATION].is_sensitive());
        cfg = json!({"type":"custom","url":"https://example.test/report?x=a&key=private","auth":"query","authName":"key","used":"n"});
        let config = normalize(&cfg).unwrap();
        assert!(!config.to_string().contains("private"));
        let req = request(&config, "s&n").unwrap();
        assert_eq!(req.url.query(), Some("x=a&key=s%26n"));
        assert!(!req.headers.contains_key(AUTHORIZATION));
        let config=normalize(&json!({"type":"custom","url":"https://example.test/report","auth":"header","authName":"X-Key","used":"n","method":"POST"})).unwrap();
        let req = request(&config, "token").unwrap();
        assert_eq!(req.body.as_deref(), Some("{}"));
        assert!(req.headers["x-key"].is_sensitive());
        assert!(!req.headers.contains_key(AUTHORIZATION));
    }

    #[test]
    fn reports_keep_utc_start_and_detect_duplicate_cursor() {
        let cfg = json!({"projectId":"proj_team"});
        let mut i = 0;
        let rows = buckets("costs", &cfg, "abc", 100, |req| {
            assert_eq!(req.url.host_str(), Some("api.openai.com"));
            let query = req.url.query().unwrap();
            assert!(query.contains("start_time=100") && query.contains("project_ids=proj_team"));
            assert_eq!(query.contains("page=next"), i == 1);
            i += 1;
            Ok(json!({"data":[{"results":[i]}],"has_more":i==1,"next_page":"next"}))
        })
        .unwrap();
        assert_eq!(rows, vec![json!(1), json!(2)]);
        let result = buckets("costs", &cfg, "abc", 100, |_| {
            Ok(json!({"data":[],"has_more":true,"next_page":"again"}))
        });
        assert_eq!(result, Err("data"));
        assert_eq!(
            buckets("costs", &cfg, "abc", 100, |_| Ok(Value::Bool(true))),
            Err("data")
        );
    }
}
