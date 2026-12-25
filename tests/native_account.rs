//! Explicit opt-in smoke test. Use a temporary cache and display only counts.
//! Pass DRAGONGIRL_HOST_EXE to follow the same native CLI lookup as the UI.
use dragon_girl_rust::{accounts::Accounts, settings};
use serde_json::{json, Value};
use std::{env, fs, path::PathBuf};

#[test]
#[ignore = "queries the current local Codex account using its native CLI"]
fn current_codex_quota() {
    let dir = tempfile::tempdir().unwrap();
    let mut accounts = Accounts::new(dir.path(), false);
    // This probe runs without the desktop process tracker. Only query the CLI
    // home selected by the caller, never the first running or registered account.
    let home = env::var_os("CODEX_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                env::var_os("USERPROFILE")
                    .or_else(|| env::var_os("HOME"))
                    .expect("No user profile"),
            )
            .join(".codex")
        });
    assert!(home.is_absolute(), "Expected an absolute Codex home");
    let expected = fs::canonicalize(home).expect("Cannot locate the current CLI home");
    let host = json!({"appPath":env::var("DRAGONGIRL_HOST_EXE").ok()});
    let prefs = settings::normalize(&Value::Null);
    let items = accounts.discover(&prefs, &host);
    let selected = items
        .iter()
        .find(|i| {
            i["home"]
                .as_str()
                .and_then(|path| fs::canonicalize(path).ok())
                .is_some_and(|path| path == expected)
        })
        .expect("No current Codex home");
    let summary = accounts.refresh(std::slice::from_ref(selected), &host, true);
    let current = accounts.discover(&prefs, &host);
    let item = current.iter().find(|i| i["id"] == selected["id"]).unwrap();
    assert_eq!(summary["success"], 1, "{}", item["error"]);
    let count: usize = item["quota"]["buckets"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|b| b["windows"].as_array().map_or(0, Vec::len))
        .sum();
    println!(
        "Live native account query succeeded, quota windows: {count}, fresh: {}",
        item["stale"] == false
    );
    assert!(
        count > 0 || item["quotaUnavailable"] == true || !item["quota"]["gatewayUsage"].is_null()
    );
    assert!(item["quotaUnavailable"] == true || item["stale"] == false);
}
