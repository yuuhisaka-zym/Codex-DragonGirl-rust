//! Configuration shared by encrypted records and the dashboard.
use super::{text, ApiResult};
use reqwest::Url;
use serde_json::{json, Value};

pub(super) fn is_type(kind: &str) -> bool {
    matches!(
        kind,
        "openai" | "new-api" | "new-api-key" | "sub2api" | "custom"
    )
}

fn field(value: &Value, limit: usize) -> ApiResult<&str> {
    let s = text(value).trim();
    if s.encode_utf16().count() > limit || s.chars().any(|c| c.is_ascii_control()) {
        return Err("settings");
    }
    Ok(s)
}

fn endpoint(value: &Value, custom: bool) -> ApiResult<Url> {
    let raw = field(value, 4096).map_err(|_| "endpoint")?;
    let url = Url::parse(raw).map_err(|_| "endpoint")?;
    let local = matches!(url.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(url.scheme() == "https" || (local && url.scheme() == "http"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
        || (!custom && url.query().is_some())
    {
        return Err("endpoint");
    }
    Ok(url)
}

fn api_identifier(s: &str) -> bool {
    !s.is_empty()
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

fn header_allowed(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    api_identifier(name)
        && !matches!(
            lower.as_str(),
            "host"
                | "cookie"
                | "content-length"
                | "content-type"
                | "connection"
                | "transfer-encoding"
                | "origin"
                | "referer"
                | "forwarded"
        )
        && !["proxy-", "sec-", "x-forwarded-"]
            .iter()
            .any(|p| lower.starts_with(p))
}

pub(super) fn normalize(input: &Value) -> ApiResult<Value> {
    let kind = text(&input["type"]);
    if !is_type(kind) {
        return Err("settings");
    }
    if kind == "openai" {
        let project = field(&input["projectId"], 240)?;
        if !project.is_empty() && !project.strip_prefix("proj_").is_some_and(api_identifier) {
            return Err("settings");
        }
        // No alternate bill endpoint may receive an OpenAI admin key.
        return Ok(json!({"type":kind, "projectId":project}));
    }

    let mut address = endpoint(&input["url"], kind == "custom")?;
    let mut config = json!({"type":kind, "url":address.as_str()});
    if kind == "sub2api" {
        return Ok(config);
    }
    let unit = field(&input["unit"], 12)?;
    if matches!(kind, "new-api" | "new-api-key") {
        if kind == "new-api" {
            let user = field(&input["userId"], 240)?;
            if user.is_empty() || !user.bytes().all(|b| b.is_ascii_digit()) {
                return Err("settings");
            }
            config["userId"] = json!(user);
        }
        let raw = &input["divisor"];
        if !raw.is_number() && field(raw, 240)?.is_empty() && unit.is_empty() {
            return Ok(config);
        }
        let divisor = numeric(raw)
            .filter(|&d| d > 0.0 && !unit.is_empty())
            .ok_or("conversion")?;
        config["divisor"] = json!(divisor);
        config["unit"] = json!(unit);
        return Ok(config);
    }

    let auth = match text(&input["auth"]) {
        "" => "bearer",
        a => a,
    };
    let auth_name = match auth {
        "query" | "header" => field(&input["authName"], 240)?,
        "bearer" | "none" => "",
        _ => return Err("settings"),
    };
    if auth == "header" && !header_allowed(auth_name) {
        return Err("settings");
    }
    if auth == "query" {
        if auth_name.is_empty()
            || !auth_name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"_.-".contains(&c))
        {
            return Err("settings");
        }
        // Strip any pasted authentication parameter before returning editor fields.
        let params: Vec<_> = address
            .query_pairs()
            .into_owned()
            .filter(|(k, _)| k != auth_name)
            .collect();
        address.set_query(None);
        if !params.is_empty() {
            address.query_pairs_mut().extend_pairs(params);
        }
    }

    let method = match text(&input["method"]) {
        "" | "GET" => "GET",
        "POST" => "POST",
        _ => return Err("settings"),
    };
    let body = if method == "POST" {
        let raw = text(&input["body"]).trim();
        if raw.encode_utf16().count() > 16_384 {
            return Err("settings");
        }
        serde_json::from_str::<Value>(if raw.is_empty() { "{}" } else { raw })
            .map_err(|_| "settings")?
            .to_string()
    } else {
        String::new()
    };
    let mut result = json!({
        "type":kind,"url":address.as_str(),"auth":auth,"authName":auth_name,
        "method":method,"body":body,"unit":unit
    });
    let mut any = false;
    for kind in ["balance", "used", "limit", "requests", "tokens"] {
        let path = field(&input[kind], 240)?;
        if !path.is_empty() {
            if path.split('.').any(|part| {
                part.is_empty()
                    || !part
                        .chars()
                        .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
            }) {
                return Err("settings");
            }
            any = true;
        }
        result[kind] = json!(path);
    }
    let meter = text(&input["meter"]);
    let scope = text(&input["scope"]);
    if !any
        || !matches!(meter, "" | "used" | "balance" | "used-balance")
        || !matches!(scope, "" | "key" | "account")
    {
        return Err("settings");
    }
    for kind in ["used", "balance"] {
        if meter.contains(kind)
            && (result[kind] == ""
                || result[kind] == result["requests"]
                || result[kind] == result["tokens"])
        {
            return Err("settings");
        }
    }
    if !meter.is_empty() {
        result["meter"] = json!(meter);
    }
    if !scope.is_empty() {
        result["scope"] = json!(scope);
    }
    Ok(result)
}

pub(super) fn same_scope(a: &Value, b: &Value) -> bool {
    ["type", "url", "method", "auth", "authName", "userId"]
        .iter()
        .all(|&k| a[k] == b[k])
}

pub(super) fn secret(config: &Value, value: &Value) -> ApiResult<String> {
    if config["auth"] == "none" {
        return Ok(String::new());
    }
    let candidate = field(value, 8192)?;
    let min = if config["auth"] == "header" { 32 } else { 33 };
    if candidate.is_empty() || !candidate.bytes().all(|b| (min..=126).contains(&b)) {
        return Err("credential");
    }
    Ok(candidate.to_owned())
}

pub(super) fn numeric(v: &Value) -> Option<f64> {
    v.as_f64()
        .or_else(|| text(v).trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn validation_rejects_unsafe_endpoints_and_headers() {
        for url in [
            "http://remote.test",
            "file:///local",
            "https://key@site.test",
            "https://site.test?key=x",
            "https://site.test/#fragment",
        ] {
            assert_eq!(
                normalize(&json!({"type":"sub2api","url":url})),
                Err("endpoint")
            );
        }
        for name in [
            "Host",
            "proxy-authorization",
            "Cookie",
            "Origin",
            "Foo\r\nX",
        ] {
            assert_eq!(
                normalize(
                    &json!({"type":"custom","url":"https://site.test/","auth":"header","authName":name,"used":"a.b"})
                ),
                Err("settings")
            );
        }
        assert!(normalize(
            &json!({"type":"custom","url":"http://[::1]/usage","auth":"none","used":"data.0.used"})
        )
        .is_ok());
        assert!(normalize(
            &json!({"type":"new-api-key","url":"https://x.test","divisor":"0x20","unit":"USD"})
        )
        .is_err());
        assert!(normalize(&json!({"type":"custom","url":"https://site.test","balance":"tokens","tokens":"tokens","meter":"balance"})).is_err());
        let config =
            normalize(&json!({"type":"openai","projectId":"proj_team","url":"https://never.test"}))
                .unwrap();
        assert!(config.get("url").is_none());
        assert!(secret(&config, &json!("a\r\nb")).is_err());
    }
}
