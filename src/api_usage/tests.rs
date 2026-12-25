use super::*;
use tempfile::tempdir;
const ID: &str = "0123456789abcdefabcd";
const TOKEN: &str = "TEST-only-synthetic";

#[test]
fn loopback_gateway_refreshes_preserves_last_valid_reading_and_backs_off() {
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        time::Duration,
    };
    // Only 127.0.0.1, synthetic credentials, a temporary config and a local
    // response. The provider error body must never cross the public boundary.
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let url = format!("http://{}/gateway/v1", listener.local_addr().unwrap());
    let worker = std::thread::spawn(move || {
        for (status, body) in [
            (
                "200 OK",
                r#"{"code":true,"data":{"object":"token_usage","total_used":123}}"#,
            ),
            ("429 Too Many Requests", "sensitive-error-body"),
        ] {
            let (mut stream, _) = listener.accept().unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut reader = BufReader::new(&stream);
            let mut line = String::new();
            reader.read_line(&mut line).unwrap();
            assert!(line.starts_with("GET /gateway/api/usage/token/ "));
            let mut authorized = false;
            loop {
                line.clear();
                if reader.read_line(&mut line).unwrap() == 0 || line == "\r\n" {
                    break;
                }
                authorized |= line
                    .trim()
                    .eq_ignore_ascii_case(&format!("Authorization: Bearer {TOKEN}"));
            }
            assert!(authorized);
            write!(
                stream,
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .unwrap();
        }
    });
    let dir = tempdir().unwrap();
    let mut api = ApiUsage::new(dir.path(), false);
    let instances = [json!({"id":ID})];
    api.refresh(&instances, false, "UTC");
    let request = json!({"id":ID,"config":{"type":"new-api-key","url":url,"secret":TOKEN}});
    let first = api.command("api-usage-save", &request).unwrap();
    assert_eq!(first["reading"]["metrics"][0]["value"], 123.);
    let mut updates = Vec::new();
    api.refresh_with_progress(&instances, true, "UTC", |id, value| {
        assert_eq!(id, ID);
        assert!(!value.to_string().contains(TOKEN));
        updates.push(value);
    });
    assert_eq!(updates.len(), 2);
    assert_eq!(updates[0]["loading"], true);
    assert_eq!(updates[1]["loading"], false);
    assert_eq!(updates[1]["error"], "rate-limit");
    worker.join().unwrap();
    api.refresh(&instances, false, "UTC");
    let last = api.snapshot(ID);
    assert_eq!(last["reading"], first["reading"]);
    assert_eq!(last["error"], "rate-limit");
    assert!(!last.to_string().contains("sensitive-error-body"));
    assert!(!last.to_string().contains(TOKEN));
}

#[test]
fn fixture_never_reads_credentials_or_attempts_network() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("api-usage-sources.json");
    std::fs::write(&file, b"unreadable").unwrap();
    let mut api = ApiUsage::new(dir.path(), true);
    let request = json!({"id":ID,"config":{"type":"openai","projectId":"proj_x","secret":TOKEN}});
    let saved = api.command("api-usage-save", &request).unwrap();
    assert_eq!(saved["scoped"], true);
    assert!(saved["reading"].is_null() && saved["error"].is_null());
    let editor = api.command("api-usage-editor", &request).unwrap();
    assert_eq!(
        editor,
        json!({"config":{"type":"openai","projectId":"proj_x"},"hasCredential":true})
    );
    assert!(!json!([saved, editor, api.snapshot(ID)])
        .to_string()
        .contains(TOKEN));
    api.command("api-usage-remove", &request).unwrap();
    assert!(api.snapshot(ID).is_null());
    assert_eq!(std::fs::read(&file).unwrap(), b"unreadable");
}

#[test]
fn broken_source_file_blocks_edits_but_locked_entries_can_be_removed() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("api-usage-sources.json");
    let value = json!({"id":ID});
    for invalid in [
        json!(null),
        json!({"version":2,"sources":{}}),
        json!({"version":1,"sources":{"abc":{}}}),
    ] {
        storage::write(&path, &invalid).unwrap();
        let mut api = ApiUsage::new(dir.path(), false);
        assert!(api.command("api-usage-editor", &value).is_err());
        assert!(api.command("api-usage-remove", &value).is_err());
        assert_eq!(storage::read(&path), invalid);
    }
    let sources = json!({"version":1,"sources":{(ID):{"type":"custom","sealed":"old-format"}}});
    storage::write(&path, &sources).unwrap();
    let mut api = ApiUsage::new(dir.path(), false);
    let locked = api.command("api-usage-editor", &value).unwrap();
    assert_eq!(
        locked,
        json!({"config":{"type":"custom"},"hasCredential":false,"locked":true})
    );
    api.command("api-usage-remove", &value).unwrap();
    assert_eq!(storage::read(&path), json!({"version":1,"sources":{}}));
}

#[test]
fn vault_records_roundtrip_and_reuse_requires_same_identity() {
    let dir = tempdir().unwrap();
    let mut api = ApiUsage::new(dir.path(), false);
    let mut cfg =
        json!({"type":"new-api","url":"https://example.test","userId":"1","secret":TOKEN});
    // Exercise the storage layer directly to avoid any live provider access.
    api.save(ID, &cfg).unwrap();
    let encrypted = storage::read(&api.file);
    assert!(text(&encrypted["sources"][ID]["sealed"]).starts_with("dpapi1:"));
    assert!(!encrypted.to_string().contains(TOKEN));
    assert!(!encrypted.to_string().contains("example.test"));
    let mut reload = ApiUsage::new(dir.path(), false);
    cfg["secret"] = Value::Null;
    reload.save(ID, &cfg).unwrap();
    assert_eq!(storage::read(&api.file), encrypted);
    cfg["userId"] = json!("2");
    assert_eq!(reload.save(ID, &cfg), Err("credential"));
    cfg["userId"] = json!("1");
    cfg["url"] = json!("https://other.test");
    assert_eq!(reload.save(ID, &cfg), Err("credential"));
    assert_eq!(storage::read(&api.file), encrypted);
}

#[test]
fn restored_observation_is_bound_to_its_encrypted_source() {
    let dir = tempdir().unwrap();
    let mut api = ApiUsage::new(dir.path(), false);
    let cfg = json!({"type":"sub2api","url":"https://example.test","secret":TOKEN});
    api.save(ID, &cfg).unwrap();
    let sample = json!({"capturedAt":51,"metrics":[{"kind":"balance","value":27,"unit":"USD","scope":"account"}]});
    api.entries
        .get_mut(ID)
        .unwrap()
        .relay
        .as_mut()
        .unwrap()
        .observe(&cfg, &sample, 50, "UTC");
    api.save_observations();
    let mut saved = storage::read(&api.observations);
    assert!(!saved.to_string().contains("example.test"));
    assert!(!saved.to_string().contains(TOKEN));
    let restored = ApiUsage::new(dir.path(), false);
    assert_eq!(restored.snapshot(ID)["relay"]["balance"]["value"], 27.);
    saved["sources"][ID]["stamp"] = json!("old-stamp");
    storage::write(&api.observations, &saved).unwrap();
    let changed = ApiUsage::new(dir.path(), false);
    assert!(changed.snapshot(ID)["relay"]["balance"].is_null());
    std::fs::write(&api.observations, "damaged").unwrap();
    let failed = ApiUsage::new(dir.path(), false);
    failed.save_observations();
    assert_eq!(std::fs::read(&api.observations).unwrap(), b"damaged");
}

#[test]
fn backoff_and_staleness_follow_utc_month() {
    let mut entry = Entry::new("openai", String::new(), None);
    let jan = 1_798_761_600_000i64; // 2027-01-01 UTC
    entry.reading = json!({"capturedAt":jan-1,"period":month(jan-1)});
    entry.attempt = Some(jan - 1);
    assert!(!entry.cooling(jan));
    assert_eq!(entry.snapshot(jan, "UTC")["stale"], true);
    entry.attempt = Some(jan);
    assert!(entry.cooling(jan + REFRESH - 1));
    assert!(!entry.cooling(jan + REFRESH));
    entry.error = Some("rate-limit");
    assert!(entry.cooling(jan + BACKOFF - 1));
    assert!(!entry.cooling(jan + BACKOFF));
}
