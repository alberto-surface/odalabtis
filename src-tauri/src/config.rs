use crate::error::{AppError, AppResult};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

pub const MIN_POLL_MINUTES: u32 = 1;
pub const MAX_POLL_MINUTES: u32 = 24 * 60;
pub const MAX_RETENTION_DAYS: u32 = 3650;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppSettings {
    pub poll_enabled: bool,
    pub poll_minutes: u32,
    /// Modalità prova: actions are planned and shown, never sent to Asana.
    pub dry_run: bool,
    /// Log lines and Attività events older than this are deleted.
    pub retention_days: u32,
    /// A desktop notification at the end of a run that found changes.
    pub notifications: bool,
}

pub fn read(conn: &Connection, key: &str) -> AppResult<Option<String>> {
    let v = conn
        .query_row("SELECT value FROM config WHERE key = ?1", [key], |r| {
            r.get::<_, String>(0)
        })
        .optional()?;
    Ok(v)
}

pub fn write(conn: &Connection, key: &str, value: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO config (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )?;
    Ok(())
}

pub fn delete(conn: &Connection, key: &str) -> AppResult<()> {
    conn.execute("DELETE FROM config WHERE key = ?1", [key])?;
    Ok(())
}

fn read_bool(conn: &Connection, key: &str, default: bool) -> bool {
    read(conn, key)
        .ok()
        .flatten()
        .map(|v| matches!(v.as_str(), "true" | "1"))
        .unwrap_or(default)
}

fn read_u32(conn: &Connection, key: &str, default: u32) -> u32 {
    read(conn, key)
        .ok()
        .flatten()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}

pub fn get_settings(conn: &Connection) -> AppResult<AppSettings> {
    Ok(AppSettings {
        poll_enabled: read_bool(conn, "poll_enabled", true),
        poll_minutes: read_u32(conn, "poll_minutes", 10)
            .clamp(MIN_POLL_MINUTES, MAX_POLL_MINUTES),
        dry_run: read_bool(conn, "dry_run", true),
        retention_days: read_u32(conn, "retention_days", 30).clamp(1, MAX_RETENTION_DAYS),
        notifications: read_bool(conn, "notifications", true),
    })
}

pub fn update_settings(conn: &Connection, s: &AppSettings) -> AppResult<()> {
    if !(MIN_POLL_MINUTES..=MAX_POLL_MINUTES).contains(&s.poll_minutes) {
        return Err(AppError::msg(format!(
            "la cadenza deve essere tra {MIN_POLL_MINUTES} e {MAX_POLL_MINUTES} minuti"
        )));
    }
    if !(1..=MAX_RETENTION_DAYS).contains(&s.retention_days) {
        return Err(AppError::msg(format!(
            "la conservazione deve essere tra 1 e {MAX_RETENTION_DAYS} giorni"
        )));
    }
    write(conn, "poll_enabled", &s.poll_enabled.to_string())?;
    write(conn, "retention_days", &s.retention_days.to_string())?;
    write(conn, "notifications", &s.notifications.to_string())?;
    write(conn, "poll_minutes", &s.poll_minutes.to_string())?;
    write(conn, "dry_run", &s.dry_run.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_come_from_the_migration() {
        let conn = crate::db::memory();
        let s = get_settings(&conn).unwrap();
        assert!(s.poll_enabled);
        assert_eq!(s.poll_minutes, 10);
        assert!(s.dry_run, "a new install starts in modalità prova");
        assert_eq!(s.retention_days, 30);
        assert!(s.notifications, "on by default");
    }

    #[test]
    fn rejects_out_of_range_interval() {
        let conn = crate::db::memory();
        let bad = AppSettings { poll_enabled: true, poll_minutes: 0, dry_run: true, retention_days: 30, notifications: true };
        assert!(update_settings(&conn, &bad).is_err());
        let ok = AppSettings { poll_enabled: false, poll_minutes: 5, dry_run: false, retention_days: 7, notifications: false };
        update_settings(&conn, &ok).unwrap();
        let s = get_settings(&conn).unwrap();
        assert!(!s.poll_enabled);
        assert_eq!(s.poll_minutes, 5);
        assert!(!s.dry_run);
        assert_eq!(s.retention_days, 7);
        assert!(!s.notifications);
    }
}
