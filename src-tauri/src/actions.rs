//! Sends planned actions to Asana. Runs at the end of every poll run, so a
//! failure is retried at the next one until MAX_ATTEMPTS.

use crate::applog;
use crate::asana::client as asana;
use crate::error::AppResult;
use crate::rules::Action;
use crate::store;
use crate::Db;
use chrono::Utc;
use serde_json::json;

#[derive(Debug, Default)]
pub struct ExecReport {
    pub done: u32,
    pub failed: u32,
}

pub async fn execute_pending(http: &reqwest::Client, token: &str, db: &Db) -> AppResult<ExecReport> {
    let pending = store::pending_actions(&*db.conn()?)?;
    let mut report = ExecReport::default();
    for a in pending {
        let res = execute(http, token, &a.task_gid, &a.action).await;
        let conn = db.conn()?;
        let task = a.task_name.as_deref().unwrap_or(&a.task_gid);
        match res {
            Ok(()) => {
                store::mark_action_done(&conn, a.id, &Utc::now().to_rfc3339())?;
                applog::info(&conn, "asana", format!("«{task}»: {}", a.action.summary()));
                report.done += 1;
            }
            Err(e) => {
                store::mark_action_error(&conn, a.id, &e.to_string())?;
                applog::error(&conn, "asana", format!("«{task}»: {} non riuscita: {e}", a.action.summary()));
                report.failed += 1;
                if e.is_fatal_for_run() {
                    break;
                }
            }
        }
    }
    Ok(report)
}

async fn execute(http: &reqwest::Client, token: &str, task: &str, action: &Action) -> AppResult<()> {
    match action {
        Action::Noop => Ok(()),
        Action::Comment { text } => {
            asana::post(http, token, &format!("/tasks/{task}/stories"), json!({ "text": text })).await
        }
        Action::SetField { field_gid, option_gid, .. } => {
            asana::put(
                http,
                token,
                &format!("/tasks/{task}"),
                json!({ "custom_fields": { field_gid.as_str(): option_gid } }),
            )
            .await
        }
        // Resolved at planning time to the one section of the link's project.
        Action::MoveSection { sections } => {
            let Some(target) = sections.first() else {
                return Err(crate::error::AppError::msg("nessuna sezione di destinazione"));
            };
            asana::post(
                http,
                token,
                &format!("/sections/{}/addTask", target.section_gid),
                json!({ "task": task }),
            )
            .await
        }
        Action::Complete => {
            asana::put(http, token, &format!("/tasks/{task}"), json!({ "completed": true })).await
        }
        Action::Reopen => {
            asana::put(http, token, &format!("/tasks/{task}"), json!({ "completed": false })).await
        }
    }
}
