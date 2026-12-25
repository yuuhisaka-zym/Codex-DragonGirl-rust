use super::*;
use tempfile::tempdir;

fn sample(home: &Path) -> [Value; 1] {
    [json!({"id":"test","home":home})]
}

#[test]
fn building_and_rebuilding_report_every_eight_files_across_profiles() {
    let tmp = tempdir().unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let mut instances = Vec::new();
    for owner in ["one", "two"] {
        let home = tmp.path().join(owner);
        let folder = home.join("sessions");
        fs::create_dir_all(&folder).unwrap();
        for n in 0..9 {
            fs::write(folder.join(format!("{n}.jsonl")), HEADER).unwrap();
        }
        instances.push(json!({"id":owner, "home":home}));
    }
    for (rebuild, expected) in [
        (false, vec![0, 8, 16]),
        (false, vec![0]),
        (true, vec![0, 8, 16]),
    ] {
        let mut updates = vec![];
        let result = db
            .index_with_progress(&instances, "UTC", rebuild, |p| {
                assert_eq!(p["total"], 18);
                assert_eq!(p["complete"], false);
                updates.push(p["done"].as_u64().unwrap());
            })
            .unwrap();
        assert_eq!(updates, expected);
        assert_eq!(result["progress"]["done"], 18);
        assert_eq!(result["progress"]["complete"], true);
    }
}

#[test]
fn summary_cache_follows_local_day_and_timezone_even_without_new_events() {
    let tmp = tempdir().unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let start = chrono::DateTime::parse_from_rfc3339("2026-04-01T15:59:59Z")
        .unwrap()
        .timestamp_millis();
    let original = db.overview("Asia/Shanghai", start).unwrap();
    assert_eq!(original["summaryDay"], "2026-04-01");
    let next = db.overview("Asia/Shanghai", start + 1000).unwrap();
    assert_eq!(next["summaryDay"], "2026-04-02");
    let moved = db.overview("UTC", start + 1000).unwrap();
    assert_eq!(moved["summaryDay"], "2026-04-01");
    assert_eq!(moved["summaryZone"], "UTC");
}

const HEADER:&str=concat!(
    "{\"type\":\"session_meta\",\"timestamp\":\"2026-04-01T16:02:00Z\",\"payload\":{\"id\":\"t\",\"creator_account_id\":\"aaa\",\"cwd\":\"work\"}}\n",
    "{\"type\":\"turn_context\",\"timestamp\":\"2026-04-01T16:02:00Z\",\"payload\":{\"turn_id\":\"q\",\"service_tier\":\"priority\",\"model\":\"foo\"}}\n",
);
const DELTA:&str="{\"type\":\"event_msg\",\"timestamp\":\"2026-04-01T16:02:02Z\",\"payload\":{\"type\":\"token_count\",\"info\":{\"total_token_usage\":{\"input_tokens\":7,\"output_tokens\":3,\"total_tokens\":10}}}}\n";
const REQUEST:&str="{\"type\":\"token_usage_record\",\"timestamp\":\"2026-04-01T16:02:02Z\",\"payload\":{\"response_id\":\"abc\",\"thread_id\":\"t\",\"turn_id\":\"q\",\"usage\":{\"input_tokens\":7,\"output_tokens\":3,\"total_tokens\":10}}}\n";

#[test]
fn demo_does_not_touch_disk_database_and_caches_summary() {
    let tmp = tempdir().unwrap();
    let mut db = Ledger::open(tmp.path(), true).unwrap();
    let instances = sample(&tmp.path().join("profile/.codex"));
    let out = db.scan(&instances, "UTC").unwrap();
    assert_eq!(out["summary"]["total"], 150);
    assert_eq!(out["summary"]["cached"], 40);
    assert_eq!(out["summary"]["requests"], 1);
    assert_eq!(out["byHome"]["test"]["taskState"], "complete");
    assert_eq!(out["progress"]["errors"], json!([]));
    let again = db.scan(&instances, "UTC").unwrap();
    assert_eq!(out["dataRevision"], again["dataRevision"]);
    assert!(!tmp.path().join("usage.sqlite").exists());
}

#[test]
fn checkpoints_resume_on_complete_lines_and_backups_are_readable() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("sessions/2026/04/01");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join("a.jsonl");
    fs::write(
        &path,
        format!("{HEADER}{DELTA}{}", DELTA.replace("10", "15").trim_end()),
    )
    .unwrap();
    {
        let mut db = Ledger::open(tmp.path(), false).unwrap();
        assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    }
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let mut writer = fs::OpenOptions::new().append(true).open(path).unwrap();
    writer.write_all(b"\r\n").unwrap();
    drop(writer);
    let out = db.scan(&instances, "UTC").unwrap();
    assert_eq!(out["summary"]["total"], 15);
    let rows = db.rows(&Value::Null).unwrap();
    assert_eq!(rows[1]["total_tokens"], 5);
    assert_eq!(rows[0]["account"], parser::digest("aaa"));
    let file = tmp.path().join("backup.sqlite");
    assert!(db.backup(&tmp.path().join("usage.sqlite")).is_err());
    db.backup(&file).unwrap();
    let copy = Connection::open(file).unwrap();
    assert_eq!(
        copy.query_row("SELECT SUM(total_tokens) FROM events", [], |r| r
            .get::<_, i64>(0))
            .unwrap(),
        15
    );
}

#[test]
fn longer_in_place_rewrites_do_not_reuse_the_previous_session() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("sessions");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("turn.jsonl");
    let pad = format!(
        "{{\"type\":\"item\",\"payload\":{{\"text\":\"{}\"}}}}\n",
        "x".repeat(5000)
    );
    let old = format!("{HEADER}{pad}{DELTA}");
    fs::write(&path, &old).unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    drop(db);

    // Same suffix at the old boundary, but a different thread in the header.
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let new = old.replace("\"id\":\"t\"", "\"id\":\"u\"");
    fs::write(&path, format!("{new}\n")).unwrap();
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    assert_eq!(db.rows(&Value::Null).unwrap()[0]["thread"], "u");

    // Same prefix and thread, changed usage just before the previous offset.
    fs::write(
        &path,
        format!(
            "{}\n\n",
            new.replace("\"total_tokens\":10", "\"total_tokens\":16")
        ),
    )
    .unwrap();
    let result = db.scan(&instances, "UTC").unwrap();
    assert_eq!(result["summary"]["total"], 16);
    assert_eq!(result["summary"]["requests"], 1);
    assert_eq!(
        db.rebuild(&instances, "UTC").unwrap()["summary"],
        result["summary"]
    );
}

#[test]
fn revision_two_without_append_probe_upgrades_only_on_growth() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("sessions");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("turn.jsonl");
    fs::write(&path, format!("{HEADER}{DELTA}")).unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    db.scan(&instances, "UTC").unwrap();
    let checkpoint = |db: &Ledger| {
        let raw: String = db
            .db
            .query_row("SELECT state FROM files", [], |r| r.get(0))
            .unwrap();
        serde_json::from_str::<Value>(&raw).unwrap()
    };
    let mut legacy = checkpoint(&db);
    assert!(legacy
        .as_object_mut()
        .unwrap()
        .remove("appendProbe")
        .is_some());
    db.db
        .execute("UPDATE files SET state = ?", [legacy.to_string()])
        .unwrap();
    drop(db);
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    assert_eq!(checkpoint(&db), legacy);
    let mut writer = fs::OpenOptions::new().append(true).open(path).unwrap();
    writer
        .write_all(DELTA.replace("10", "15").as_bytes())
        .unwrap();
    drop(writer);
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 15);
    assert!(checkpoint(&db)["appendProbe"].is_string());
}

#[test]
fn rebuild_rolls_back_when_a_session_root_is_a_file() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("archived_sessions");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("turn.jsonl");
    fs::write(&path, format!("{HEADER}{DELTA}")).unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    fs::write(tmp.path().join("sessions"), b"invalid").unwrap();
    fs::write(path, "").unwrap();
    assert!(db.rebuild(&instances, "UTC").is_err());
    assert_eq!(db.report(&Value::Null, "UTC").unwrap()["total"], 10);
}

#[test]
fn requests_override_deltas_across_copies_and_filters() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let folder = tmp.path().join("sessions");
    fs::create_dir_all(&folder).unwrap();
    for i in 1..=2 {
        fs::write(
            folder.join(format!("{i}.jsonl")),
            format!("{HEADER}{DELTA}{REQUEST}"),
        )
        .unwrap();
    }
    let out = db.scan(&instances, "Asia/Shanghai").unwrap();
    assert_eq!(out["summary"]["daily"], json!({"2026-04-02":10}));
    assert_eq!(out["summary"]["unpriced"][0]["reason"], "missing-price");
    let filter = json!({"tier":"fast","home":"test","project":"work","model":"foo","thread":"t"});
    let rows = db.rows(&filter).unwrap();
    assert_eq!(rows[0]["kind"], "request");
    assert_eq!(
        rows[0]["key"],
        parser::digest(&format!("{}:response:abc", parser::digest("aaa")))
    );
    assert_eq!(db.rows(&json!({"to":rows[0]["time"]})).unwrap(), json!([]));
    assert_eq!(db.rows(&json!({"from":rows[0]["time"]})).unwrap(), rows);
    fs::write(folder.join("1.jsonl"), "").unwrap();
    db.scan(&instances, "UTC").unwrap();
    assert_eq!(db.rows(&filter).unwrap(), rows);
    db.configure(&json!({"prices":{"foo":{"input":1,"cached":0.1,"output":3,"fast":2}}}));
    let report = db.report(&filter, "UTC").unwrap();
    assert_eq!(report["threads"][0]["tokens"], 10);
    assert_eq!(
        report["activity"]["accounts"][parser::digest("aaa")]["2026-04-01"],
        10
    );
    assert_eq!(report["cost"], 0.000032);
    let out = db.scan(&instances, "UTC").unwrap();
    assert_eq!(out["summary"]["pricedTokens"], 10);
}

// Synthetic fixture only. Generation and teardown are outside the timed scans.
#[test]
#[ignore = "offline 1024-file ledger benchmark; run manually with --ignored --nocapture"]
fn benchmark_incremental_scan() {
    use std::time::Instant;
    const FILES: usize = 1024;
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let plain = tmp.path().join("sessions/2020/04/01");
    let archive = tmp.path().join("archived_sessions");
    fs::create_dir_all(&plain).unwrap();
    fs::create_dir_all(&archive).unwrap();
    for n in 0..FILES {
        let mut source = HEADER
            .replace("2026-04-01", "2020-04-01")
            .replace("\"id\":\"t\"", &format!("\"id\":\"thread-{n}\""));
        for seq in 1..=4 {
            source.push_str(
                &DELTA
                    .replace("2026-04-01", "2020-04-01")
                    .replace("16:02:02", &format!("16:02:0{seq}"))
                    .replace(
                        "\"input_tokens\":7",
                        &format!("\"input_tokens\":{}", 7 * seq),
                    )
                    .replace(
                        "\"output_tokens\":3",
                        &format!("\"output_tokens\":{}", 3 * seq),
                    )
                    .replace(
                        "\"total_tokens\":10",
                        &format!("\"total_tokens\":{}", 10 * seq),
                    ),
            );
        }
        if n % 8 == 0 {
            fs::write(
                archive.join(format!("{n}.jsonl.zst")),
                zstd::stream::encode_all(source.as_bytes(), 1).unwrap(),
            )
            .unwrap();
        } else {
            fs::write(plain.join(format!("{n}.jsonl")), source).unwrap();
        }
    }
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let mut revision = None;
    for (name, reset, expected) in [
        ("initial", false, 0),
        ("second", false, FILES),
        ("uncached-checkpoints", true, 0),
        ("cached-checkpoints", false, FILES),
    ] {
        if reset {
            db.history = logs::History::default();
        }
        let before = db.history.hits;
        let start = Instant::now();
        let result = db.scan(&instances, "UTC").unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let hits = db.history.hits - before;
        eprintln!("ledger {name}: {ms:.2} ms, {hits}/{FILES} metadata hits");
        assert_eq!(hits, expected);
        assert_eq!(result["progress"]["errors"], json!([]));
        assert_eq!(result["progress"]["done"], FILES);
        assert_eq!(result["summary"]["requests"], FILES * 4);
        assert_eq!(result["summary"]["total"], FILES * 40);
        let current = result["dataRevision"].as_u64().unwrap();
        assert_eq!(*revision.get_or_insert(current), current);
    }
}

#[test]
fn idle_scans_reuse_metadata_keep_latest_quota_and_recheck_appends() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("sessions");
    fs::create_dir(&folder).unwrap();
    let first = folder.join("a.jsonl");
    let second = folder.join("b.jsonl");
    let write = |path: &Path, date: &str, used: u8| {
        let header = HEADER.replace("2026-04-01", date);
        let delta = DELTA.replace("2026-04-01", date).replace(
            "\"info\":",
            &format!("\"rate_limits\":{{\"primary\":{{\"used_percent\":{used}}}}},\"info\":"),
        );
        fs::write(path, format!("{header}{delta}")).unwrap();
    };
    write(&first, "2020-04-02", 20);
    write(&second, "2020-04-01", 75);
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    let initial = db.scan(&instances, "UTC").unwrap();
    assert_eq!(initial["summary"]["total"], 20);
    assert_eq!(
        initial["byHome"]["test"]["quota"]["buckets"][0]["windows"][0]["remaining"],
        80.
    );
    let idle = db.scan(&instances, "UTC").unwrap();
    assert_eq!(db.history.hits, 2);
    assert_eq!(initial["byHome"], idle["byHome"]);
    assert_eq!(initial["dataRevision"], idle["dataRevision"]);
    let mut writer = fs::OpenOptions::new().append(true).open(&second).unwrap();
    writer
        .write_all(
            DELTA
                .replace("2026-04-01", "2020-04-03")
                .replace("10", "15")
                .as_bytes(),
        )
        .unwrap();
    drop(writer);
    let after = db.scan(&instances, "UTC").unwrap();
    assert_eq!(db.history.hits, 3);
    assert_eq!(after["summary"]["total"], 25);
    fs::remove_file(first).unwrap();
    let after_removal = db.scan(&instances, "UTC").unwrap();
    assert_eq!(
        after_removal["byHome"]["test"]["quota"]["buckets"][0]["windows"][0]["remaining"],
        25.
    );
    assert_eq!(
        db.rebuild(&instances, "UTC").unwrap()["summary"]["total"],
        15
    );
    assert_eq!(db.history.hits, 0);
}

#[test]
fn compressed_archive_corruption_keeps_old_rows_even_during_rebuild() {
    let tmp = tempdir().unwrap();
    let instances = sample(tmp.path());
    let folder = tmp.path().join("archived_sessions");
    fs::create_dir(&folder).unwrap();
    let path = folder.join("thread.jsonl.zst");
    let request = REQUEST.replace(
        "\"usage\":",
        "\"thread_token_usage\":{},\"turn_token_usage\":{},\"usage\":",
    );
    let data = format!("{HEADER}{}{request}", DELTA.replace("10", "17"));
    fs::write(&path, zstd::stream::encode_all(data.as_bytes(), 1).unwrap()).unwrap();
    let mut db = Ledger::open(tmp.path(), false).unwrap();
    assert_eq!(db.scan(&instances, "UTC").unwrap()["summary"]["total"], 10);
    assert_eq!(db.rows(&Value::Null).unwrap()[0]["kind"], "canonical");
    fs::write(&path, b"corrupt").unwrap();
    let err = db.scan(&instances, "UTC").unwrap();
    assert_eq!(err["progress"]["errors"].as_array().unwrap().len(), 1);
    assert!(db.rebuild(&instances, "UTC").is_err());
    assert_eq!(db.report(&Value::Null, "UTC").unwrap()["total"], 10);
    fs::write(
        &path,
        zstd::stream::encode_all(format!("{HEADER}{DELTA}").as_bytes(), 1).unwrap(),
    )
    .unwrap();
    assert_eq!(
        db.rebuild(&instances, "UTC").unwrap()["summary"]["total"],
        10
    );
    assert_eq!(db.rows(&Value::Null).unwrap()[0]["kind"], "delta");
}

#[test]
fn inherited_usage_seeds_cumulative_totals_without_double_counting() {
    let mut state = parser::State::default();
    let mut parse = |s: &str| state.parse(s.as_bytes(), "test");
    parse(
        r#"{"type":"session_meta","timestamp":"2026-04-01T16:02:00Z","payload":{"id":"t","parent_thread_id":"p","source":{},"subagent_history_start_ordinal":5}}"#,
    );
    assert!(parse(&DELTA.replace(
        "{\"type\":\"event_msg\"",
        "{\"ordinal\":4,\"type\":\"event_msg\""
    ))
    .is_none());
    let row = parse(&DELTA.replace("10", "15")).unwrap();
    assert_eq!(row.source, "子代理");
    assert_eq!(row.parent, "p");
    assert_eq!(row.tokens.total_tokens, 5);
}
