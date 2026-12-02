//! Sends planned actions to Asana. Runs at the end of every poll run, so a
//! failure is retried at the next one until MAX_ATTEMPTS.

use crate::applog;
use crate::asana::client as asana;
use crate::error::{AppError, AppResult};
use crate::rules::Action;
use crate::store;
use crate::Db;
use chrono::Utc;
use serde_json::json;
use std::collections::HashSet;

#[derive(Debug, Default)]
pub struct ExecReport {
    pub done: u32,
    pub failed: u32,
}

pub async fn execute_pending(http: &reqwest::Client, token: &str, db: &Db) -> AppResult<ExecReport> {
    let pending = store::pending_actions(&*db.conn()?)?;
    let mut report = ExecReport::default();
    // Tasks found deleted in this run: their remaining actions were failed
    // in bulk by mark_task_missing and must not be sent.
    let mut missing: HashSet<String> = HashSet::new();
    for a in pending {
        if missing.contains(&a.task_gid) {
            continue;
        }
        let res = execute(http, token, &a.task_gid, &a.action).await;
        let task = a.task_name.as_deref().unwrap_or(&a.task_gid).to_string();

        // A 404/400 may mean the task is gone, or something else is (the
        // section of "Sposta in sezione"), or come from a proxy. Only
        // Asana's own answer about the task settles it.
        if let Err(AppError::Asana { status: 400 | 404, .. }) = &res {
            if let Ok(false) = asana::task_exists(http, token, &a.task_gid).await {
                let conn = db.conn()?;
                let (links, failed) = store::mark_task_missing(&conn, &a.task_gid, &Utc::now().to_rfc3339())?;
                applog::error(
                    &conn,
                    "asana",
                    format!(
                        "«{task}» non esiste più su Asana: {links} collegamenti segnati, {failed} azioni in attesa annullate"
                    ),
                );
                missing.insert(a.task_gid.clone());
                report.failed += failed as u32;
                continue;
            }
        }

        let conn = db.conn()?;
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
