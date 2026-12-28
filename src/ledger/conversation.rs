//! A single, private, in-memory index. Shares the normal ledger's checkpoints,
//! inherited-history boundaries and deduplication, without a retention cutoff.
use super::{logs, report::QUERY, INIT};
use rusqlite::Connection;
use std::path::PathBuf;

#[derive(Debug, Clone, PartialEq)]
pub struct Usage {
    pub thread: String,
    pub total: i64,
    pub latest: Option<i64>,
    pub cache_hit: Option<f64>,
}

pub struct Conversation {
    path: PathBuf,
    db: Connection,
    cache: Option<(String, Usage)>,
}

impl Conversation {
    pub fn new(path: PathBuf) -> Option<Self> {
        let db = Connection::open_in_memory().ok()?;
        db.execute_batch(INIT).ok()?;
        Some(Self {
            path,
            db,
            cache: None,
        })
    }

    pub fn refresh(&mut self, thread: &str, active: impl FnMut() -> bool) -> Option<Usage> {
        let mut tx = self.db.transaction().ok()?;
        let observed = logs::scan_file_while(
            &mut tx,
            &self.path,
            "composer",
            i64::MIN,
            &mut logs::History::default(),
            active,
        )
        .ok()?;
        let (id, turn): (String, String) = tx.query_row(
            "SELECT json_extract(state, '$.thread'), json_extract(state, '$.latestTurn') FROM files",
            [], |r| Ok((r.get(0)?, r.get(1)?)),
        ).ok()?;
        if !id.eq_ignore_ascii_case(thread) {
            return None;
        }
        if let Some((previous, usage)) = &self.cache {
            if !observed.changed && previous == &turn {
                tx.commit().ok()?;
                return Some(usage.clone());
            }
        }
        let sql = format!(
            "SELECT coalesce(sum(total_tokens),0), coalesce(sum(input_tokens),0),
              coalesce(sum(cached_input_tokens),0),
              coalesce(sum(total_tokens) FILTER (WHERE turn=?1),0)
             FROM ({QUERY} AND e.thread=?2)"
        );
        let (total, input, cached, latest): (i64, i64, i64, i64) = tx
            .query_row(&sql, [&turn, &id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })
            .ok()?;
        if [total, input, cached, latest]
            .iter()
            .any(|x| !(0..=9_007_199_254_740_991).contains(x))
        {
            return None;
        }
        tx.commit().ok()?;
        let usage = Usage {
            thread: thread.to_owned(),
            total,
            latest: (!turn.is_empty()).then_some(latest),
            cache_hit: if input > 0 && cached <= input {
                Some(cached as f64 / input as f64)
            } else {
                None
            },
        };
        self.cache = Some((turn, usage.clone()));
        Some(usage)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::io::Write;

    fn event(kind: &str, payload: serde_json::Value, second: u8) -> String {
        let time = format!("2026-12-23T04:00:{second:02}Z");
        format!(
            "{}\n",
            json!({"timestamp":time, "type":kind, "payload":payload})
        )
    }

    fn begin(id: &str, second: u8) -> String {
        event(
            "event_msg",
            json!({"type":"task_started","turn_id":id}),
            second,
        )
    }

    fn snapshot(input: u32, output: u32, cached: u32, second: u8) -> String {
        event(
            "event_msg",
            json!({"type":"token_count","info":{"total_token_usage":{
                "input_tokens":input,"output_tokens":output,"cached_input_tokens":cached,
            }}}),
            second,
        )
    }

    #[test]
    fn counts_complete_lines_and_resets_latest_without_losing_history() {
        let mut log = tempfile::NamedTempFile::new().unwrap();
        let mut book = Conversation::new(log.path().to_owned()).unwrap();
        write!(log, "{}", event("session_meta", json!({"id":"chat"}), 0)).unwrap();
        assert!(book.refresh("other", || true).is_none());
        let initial = book.refresh("chat", || true).unwrap();
        assert_eq!(
            (initial.total, initial.latest, initial.cache_hit),
            (0, None, None)
        );
        let snapshot_a = snapshot(100, 20, 80, 2);
        write!(log, "{}{}", begin("old", 1), snapshot_a.trim_end()).unwrap();
        assert_eq!(book.refresh("chat", || true).unwrap().latest, Some(0));
        writeln!(log).unwrap();
        let a = book.refresh("chat", || true).unwrap();
        assert_eq!(
            (a.total, a.latest, a.cache_hit),
            (120, Some(120), Some(0.8))
        );
        write!(log, "{}{}", snapshot_a, begin("new", 3)).unwrap();
        let b = book.refresh("chat", || true).unwrap();
        assert_eq!((b.total, b.latest, b.cache_hit), (120, Some(0), Some(0.8)));

        // A late canonical record replaces the old delta but cannot change
        // the active turn, consume its new delta or count twice.
        let counts = json!({"input_tokens":100,"output_tokens":20,"cached_input_tokens":80});
        let late = event(
            "token_usage_record",
            json!({
                "thread_id":"chat","turn_id":"old","response_id":"late","usage":counts,
                "turn_token_usage":counts,"thread_token_usage":counts
            }),
            4,
        );
        write!(log, "{late}{}{late}", snapshot(150, 30, 90, 5)).unwrap();
        let mut calls = 0;
        assert!(book
            .refresh("chat", || {
                calls += 1;
                calls < 2
            })
            .is_none());
        let c = book.refresh("chat", || true).unwrap();
        assert_eq!((c.total, c.latest, c.cache_hit), (180, Some(60), Some(0.6)));
        assert_eq!(book.refresh("chat", || true), Some(c));
    }

    #[test]
    fn archived_rollout_uses_real_turns_and_never_reports_impossible_hit_rates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl.zst");
        let lines = event("session_meta", json!({"id":"chat"}), 0)
            + &event("turn_context", json!({"turn_id":"a"}), 1)
            + &snapshot(200, 10, 50, 2)
            + &begin("b", 3)
            + &snapshot(300, 30, 100, 4);
        std::fs::write(&path, zstd::encode_all(lines.as_bytes(), 1).unwrap()).unwrap();
        let mut book = Conversation::new(path.clone()).unwrap();
        let a = book.refresh("chat", || true).unwrap();
        assert_eq!(
            (a.total, a.latest, a.cache_hit),
            (330, Some(120), Some(1. / 3.))
        );
        let lines = lines + &snapshot(301, 40, 999, 5);
        std::fs::write(&path, zstd::encode_all(lines.as_bytes(), 1).unwrap()).unwrap();
        let value = book.refresh("chat", || true).unwrap();
        assert_eq!((value.total, value.cache_hit), (341, None));
    }
}
