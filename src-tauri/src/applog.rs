//! The technical log: what the app did and what went wrong, beside the
//! Attività list of PR changes. Writing never fails the caller: a log line
//! that can't be stored is not worth breaking a poll run for.
//!
//! Also home of the retention cleanup, which trims both the log and the
//! Attività history.

use crate::error::AppResult;
use chrono::{Duration, Utc};
use rusqlite::{params, Connection};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct LogEntry {
    pub id: i64,
    pub at: String,
    pub level: String,
    pub source: String,
    pub message: String,
}

fn write(conn: &Connection, level: &str, source: &str, message: &str) {
    let _ = conn.execute(
        "INSERT INTO logs (at, level, source, message) VALUES (?1, ?2, ?3, ?4)",
        params![Utc::now().to_rfc3339(), level, source, message],
    );
}

pub fn info(conn: &Connection, source: &str, message: impl AsRef<str>) {
    write(conn, "info", source, message.as_ref());
}

pub fn warn(conn: &Connection, source: &str, message: impl AsRef<str>) {
    write(conn, "warn", source, message.as_ref());
}

pub fn error(conn: &Connection, source: &str, message: impl AsRef<str>) {
    write(conn, "error", source, message.as_ref());
}

/// Newest first. `problems_only` keeps warnings and errors.
pub fn list(conn: &Connection, limit: u32, problems_only: bool) -> AppResult<Vec<LogEntry>> {
    let mut stmt = conn.prepare(
        "SELECT id, at, level, source, message FROM logs
         WHERE ?2 = 0 OR level IN ('warn', 'error')
         ORDER BY id DESC LIMIT ?1",
    )?;
    let rows = stmt
        .query_map(params![limit, problems_only], |r| {
            Ok(LogEntry {
                id: r.get(0)?,
                at: r.get(1)?,
                level: r.get(2)?,
                source: r.get(3)?,
                message: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn clear(conn: &Connection) -> AppResult<()> {
    conn.execute("DELETE FROM logs", [])?;
    Ok(())
}

#[derive(Debug, Default, PartialEq)]
pub struct Purged {
    pub logs: usize,
    pub events: usize,
}

/// Deletes log lines and Attività events older than `cutoff` (RFC 3339).
/// An event whose action is still waiting for Asana is kept: deleting it
/// would silently drop the action. Actions go with their event (cascade).
pub fn purge_before(conn: &Connection, cutoff: &str) -> AppResult<Purged> {
    let logs = conn.execute("DELETE FROM logs WHERE at < ?1", [cutoff])?;
    let events = conn.execute(
        "DELETE FROM events WHERE at < ?1
           AND id NOT IN (SELECT event_id FROM actions WHERE status = 'pending')",
        [cutoff],
    )?;
    Ok(Purged { logs, events })
}

pub fn purge_older_than_days(conn: &Connection, days: u32) -> AppResult<Purged> {
    let cutoff = (Utc::now() - Duration::days(days as i64)).to_rfc3339();
    let purged = purge_before(conn, &cutoff)?;
    if purged.logs + purged.events > 0 {
        info(
            conn,
            "pulizia",
            format!(
                "Rimossi {} righe di log e {} eventi di Attività più vecchi di {days} giorni",
                purged.logs, purged.events
            ),
        );
    }
    Ok(purged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asana::types::AsanaTask;
    use crate::db;
    use crate::refs::PrRef;
    use crate::rules::Action;
    use crate::store::{self, NewEvent};

    #[test]
    fn write_list_and_filter() {
        let conn = db::memory();
        info(&conn, "poll", "ok");
        warn(&conn, "github", "lento");
        error(&conn, "asana", "401");
        let all = list(&conn, 10, false).unwrap();
        assert_eq!(all.len(), 3);
        assert_eq!(all[0].message, "401", "newest first");
        assert_eq!(list(&conn, 10, true).unwrap().len(), 2);
        clear(&conn).unwrap();
        assert!(list(&conn, 10, false).unwrap().is_empty());
    }

    #[test]
    fn purge_keeps_recent_rows_and_pending_actions() {
        let conn = db::memory();
        let pr = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let task = AsanaTask { gid: "9".into(), name: "T".into(), permalink_url: None, completed: false };
        let link = store::create_link(&conn, pr, &task, "2026-01-01T00:00:00+00:00").unwrap();
        let ev = |at: &str| {
            store::insert_event(
                &conn,
                &NewEvent { link_id: link, pr_id: pr, role: "main", kind: "label_added", value: "x", previous: None },
                at,
            )
            .unwrap()
        };
        let old_done = ev("2026-01-01T00:00:00+00:00");
        let old_pending = ev("2026-01-02T00:00:00+00:00");
        ev("2026-06-01T00:00:00+00:00");
        store::insert_action(&conn, old_done, "9", &Action::Complete, false, "t").unwrap();
        store::mark_action_done(&conn, 1, "t").unwrap();
        store::insert_action(&conn, old_pending, "9", &Action::Reopen, false, "t").unwrap();
        conn.execute(
            "INSERT INTO logs (at, level, source, message) VALUES
             ('2026-01-01T00:00:00+00:00', 'info', 'x', 'old'),
             ('2026-06-01T00:00:00+00:00', 'info', 'x', 'new')",
            [],
        )
        .unwrap();

        let purged = purge_before(&conn, "2026-03-01T00:00:00+00:00").unwrap();
        assert_eq!(purged, Purged { logs: 1, events: 1 });
        assert_eq!(store::list_events(&conn, 10).unwrap().len(), 2);
        assert_eq!(store::pending_actions(&conn).unwrap().len(), 1, "pending action survives");
        let actions: i64 = conn.query_row("SELECT COUNT(*) FROM actions", [], |r| r.get(0)).unwrap();
        assert_eq!(actions, 1, "the done action went with its event");
    }
}
