//! The periodic check. One background task wakes up every few seconds and
//! starts a run when `last_run + interval` is past, so a changed interval,
//! a manual run or a laptop coming back from suspend are all picked up
//! without special cases. Runs never overlap.

use crate::actions;
use crate::applog;
use crate::notify;
use crate::diff;
use crate::error::{AppError, AppResult};
use crate::github::client::{self as gh, Fetched};
use crate::github::types::GhPull;
use crate::projects;
use crate::refs::{self, MAX_RELATED};
use crate::rules::{self, Context};
use crate::secret::Service;
use crate::store::{self, Label, NewEvent, PrRow, PrSnapshot};
use crate::{config, Db, Http, Secrets};
use chrono::{DateTime, Duration, Utc};
use rusqlite::Connection;
use serde::Serialize;
use std::collections::HashSet;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::Notify;

/// How long after startup the first run happens: enough for the window to
/// settle, short enough that the list is fresh when the user looks at it.
const FIRST_RUN_DELAY_SECS: i64 = 10;
const TICK_SECS: u64 = 15;
/// Retention cleanup: at startup, then once a day.
const PURGE_EVERY_HOURS: i64 = 24;

#[derive(Debug, Clone, Default, Serialize)]
pub struct PollReport {
    /// PRs fetched with a 200.
    pub checked: u32,
    /// PRs answered 304: unchanged, no rate limit spent.
    pub not_modified: u32,
    pub failed: u32,
    pub events: u32,
    /// Actions planned in this run (in modalità prova: only recorded).
    pub actions_planned: u32,
    pub actions_done: u32,
    pub actions_failed: u32,
    /// Links moved to the archive because all their PRs are done.
    pub archived: u32,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct PollStatus {
    pub running: bool,
    pub last_run_at: Option<DateTime<Utc>>,
    pub next_run_at: Option<DateTime<Utc>>,
    pub last_report: Option<PollReport>,
    pub last_error: Option<String>,
}

#[derive(Default)]
pub struct Poller {
    /// Poked when settings change, so the next run time is recomputed now
    /// rather than at the next tick.
    pub wake: Notify,
    running: tokio::sync::Mutex<()>,
    status: std::sync::Mutex<PollStatus>,
}

impl Poller {
    pub fn snapshot(&self) -> PollStatus {
        self.status.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn update(&self, app: &AppHandle, f: impl FnOnce(&mut PollStatus)) {
        let snap = {
            let mut s = self.status.lock().unwrap_or_else(|e| e.into_inner());
            f(&mut s);
            s.clone()
        };
        let _ = app.emit("poll-status", snap);
    }
}

pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let started = Utc::now();
        let mut last_purge: Option<DateTime<Utc>> = None;
        loop {
            let poller = app.state::<Poller>();
            let settings = {
                let db = app.state::<Db>();
                let s = db.conn().and_then(|c| config::get_settings(&c));
                s.ok()
            };

            if last_purge.is_none_or(|t| Utc::now() - t > Duration::hours(PURGE_EVERY_HOURS)) {
                if let Some(s) = &settings {
                    if let Ok(conn) = app.state::<Db>().conn() {
                        let _ = applog::purge_older_than_days(&conn, s.retention_days);
                    }
                }
                last_purge = Some(Utc::now());
            }

            let next = settings.filter(|s| s.poll_enabled).map(|s| {
                match poller.snapshot().last_run_at {
                    Some(t) => t + Duration::minutes(s.poll_minutes as i64),
                    None => started + Duration::seconds(FIRST_RUN_DELAY_SECS),
                }
            });
            if poller.snapshot().next_run_at != next {
                poller.update(&app, |st| st.next_run_at = next);
            }

            if next.is_some_and(|n| Utc::now() >= n) {
                // Errors end up in the status. If a manual run is in
                // progress this returns at once and the sleep below keeps
                // the loop from spinning until it ends.
                let _ = run(&app).await;
            }

            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(TICK_SECS)) => {}
                _ = poller.wake.notified() => {}
            }
        }
    });
}

/// One full run. Called by the scheduler and by "Controlla ora".
pub async fn run(app: &AppHandle) -> AppResult<PollReport> {
    let poller = app.state::<Poller>();
    let Ok(_guard) = poller.running.try_lock() else {
        return Err(AppError::msg("controllo già in corso"));
    };

    poller.update(app, |s| s.running = true);
    let since = app.state::<Db>().conn().and_then(|c| store::max_event_id(&c)).unwrap_or(i64::MAX);
    let result = run_inner(app).await;
    let mut notification = None;
    if let Ok(conn) = app.state::<Db>().conn() {
        match &result {
            Ok(r) => {
                log_report(&conn, r);
                if config::get_settings(&conn).map(|s| s.notifications).unwrap_or(false) {
                    let events = store::events_after(&conn, since).unwrap_or_default();
                    notification = notify::summary(&events, r.archived);
                }
            }
            Err(e) => applog::error(&conn, "controllo", format!("Controllo interrotto: {e}")),
        }
    }
    if let Some((title, body)) = notification {
        if let Err(e) = notify::send(app, &title, &body) {
            if let Ok(conn) = app.state::<Db>().conn() {
                applog::warn(&conn, "notifiche", format!("Notifica non mostrata: {e}"));
            }
        }
    }
    let now = Utc::now();
    poller.update(app, |s| {
        s.running = false;
        s.last_run_at = Some(now);
        match &result {
            Ok(r) => {
                s.last_report = Some(r.clone());
                s.last_error = None;
            }
            Err(e) => s.last_error = Some(e.to_string()),
        }
    });
    result
}

async fn run_inner(app: &AppHandle) -> AppResult<PollReport> {
    let token = app.state::<Secrets>().token(Service::Github)?;
    let http = app.state::<Http>().0.clone();
    let db = app.state::<Db>();

    let mut report = PollReport::default();
    let mut done: HashSet<i64> = HashSet::new();

    // Two passes: the first may discover new related PRs in a main PR's
    // description, the second gives them their baseline in the same run.
    for _ in 0..2 {
        let pending: Vec<PrRow> = {
            let conn = db.conn()?;
            store::prs_to_check(&conn)?
        }
        .into_iter()
        .filter(|p| !done.contains(&p.id))
        .collect();
        if pending.is_empty() {
            break;
        }

        for pr in pending {
            done.insert(pr.id);
            let fetched = gh::get_pull(&http, &token, &pr.pr_ref(), pr.etag.as_deref()).await;
            let now = Utc::now().to_rfc3339();
            let conn = db.conn()?;
            match fetched {
                Ok(Fetched::NotModified) => {
                    store::mark_pr_checked(&conn, pr.id, &now)?;
                    report.not_modified += 1;
                }
                Ok(Fetched::Fresh { data, etag }) => {
                    let out = ingest(&conn, &pr, &data, etag.as_deref(), &now)?;
                    report.events += out.events;
                    report.actions_planned += out.actions;
                    report.checked += 1;
                }
                Err(e) => {
                    store::set_pr_error(&conn, pr.id, &e.to_string())?;
                    applog::warn(&conn, "github", format!("{}: {e}", pr.pr_ref()));
                    report.failed += 1;
                    if e.is_fatal_for_run() {
                        return Err(e);
                    }
                }
            }
        }
    }

    // After the actions planned from this run's changes, so the last label
    // change on a PR that just got merged is still acted upon.
    {
        let conn = db.conn()?;
        let archived = store::archive_finished_links(&conn, &Utc::now().to_rfc3339())?;
        for id in &archived {
            if let Ok(l) = store::get_link(&conn, *id) {
                applog::info(&conn, "archivio", format!("«{}» archiviato: tutte le PR sono concluse", l.task.name));
            }
        }
        report.archived = archived.len() as u32;
    }

    // Also picks up what failed in earlier runs. Without an Asana token
    // the actions simply wait.
    if let Ok(asana_token) = app.state::<Secrets>().token(Service::Asana) {
        let exec = actions::execute_pending(&http, &asana_token, &db).await?;
        report.actions_done = exec.done;
        report.actions_failed = exec.failed;
    }

    Ok(report)
}

/// One line per run, only when something happened: a run every minute
/// that finds nothing new is not worth 1440 lines a day.
fn log_report(conn: &Connection, r: &PollReport) {
    if r.events + r.actions_planned + r.actions_done + r.actions_failed + r.failed + r.archived == 0 {
        return;
    }
    let mut parts = vec![format!("{} PR lette ({} invariate)", r.checked + r.not_modified, r.not_modified)];
    if r.events > 0 {
        parts.push(format!("{} cambiamenti", r.events));
    }
    if r.actions_planned > 0 {
        parts.push(format!("{} azioni pianificate", r.actions_planned));
    }
    if r.actions_done > 0 {
        parts.push(format!("{} eseguite", r.actions_done));
    }
    if r.archived > 0 {
        parts.push(format!("{} archiviati", r.archived));
    }
    let problems = r.failed + r.actions_failed;
    if problems > 0 {
        parts.push(format!("{problems} errori"));
        applog::warn(conn, "controllo", parts.join(", "));
    } else {
        applog::info(conn, "controllo", parts.join(", "));
    }
}

#[derive(Debug, Default, PartialEq)]
pub struct IngestOutcome {
    pub events: u32,
    pub actions: u32,
}

pub fn snapshot(pull: &GhPull) -> PrSnapshot {
    PrSnapshot {
        title: pull.title.clone(),
        html_url: pull.html_url.clone(),
        state: diff::effective_state(&pull.state, pull.draft.unwrap_or(false), pull.is_merged())
            .to_string(),
        author: pull.user.as_ref().map(|u| u.login.clone()),
        labels: pull
            .labels
            .iter()
            .map(|l| Label { name: l.name.clone(), color: l.color.clone() })
            .collect(),
    }
}

/// Writes a fresh fetch of `pr`: records what changed since the stored
/// snapshot as events on every active link that follows the PR, replaces
/// the snapshot, and, if it is a main PR, realigns its related PRs with
/// the description. Returns the number of events written.
///
/// Label changes on a PR whose repo belongs to a project are matched
/// against that project's rules, and the resulting Asana action is
/// planned in the same transaction as the event: an event never exists
/// without the action it was supposed to produce.
pub fn ingest(
    conn: &Connection,
    pr: &PrRow,
    pull: &GhPull,
    etag: Option<&str>,
    now: &str,
) -> AppResult<IngestOutcome> {
    let tx = conn.unchecked_transaction()?;
    let snap = snapshot(pull);
    let mut out = IngestOutcome::default();

    if let Some(old) = &pr.labels {
        let old_names: Vec<String> = old.iter().map(|l| l.name.clone()).collect();
        let new_names: Vec<String> = snap.labels.iter().map(|l| l.name.clone()).collect();
        let changes = diff::diff(&old_names, &new_names, pr.state.as_deref(), &snap.state);
        if !changes.is_empty() {
            let project = projects::project_for_repo(&tx, &pr.owner, &pr.repo)?;
            let dry_run = config::get_settings(&tx)?.dry_run;
            let pr_label = pr.pr_ref().to_string();
            let repo_label = pr.pr_ref().repo_ref().to_string();

            for f in store::links_for_pr(&tx, pr.id)? {
                for c in &changes {
                    let event_id = store::insert_event(
                        &tx,
                        &NewEvent {
                            link_id: f.link_id,
                            pr_id: pr.id,
                            role: &f.role,
                            kind: c.kind(),
                            value: c.value(),
                            previous: c.previous(),
                        },
                        now,
                    )?;
                    out.events += 1;

                    let Some((project_id, _)) = &project else {
                        continue;
                    };
                    let rule = match c.label_on() {
                        Some(on) => projects::find_rule(&tx, *project_id, c.value(), on)?,
                        None => projects::find_state_rule(&tx, *project_id, c.value())?,
                    };
                    let Some(action) = rule else {
                        continue;
                    };
                    if action.is_noop() {
                        continue;
                    }
                    let ctx = Context {
                        label: if c.label_on().is_some() { c.value() } else { "" },
                        pr: pr_label.clone(),
                        pr_title: &snap.title,
                        pr_url: &snap.html_url,
                        repo: repo_label.clone(),
                        author: snap.author.as_deref().unwrap_or(""),
                        state: &snap.state,
                        previous_state: c.previous().unwrap_or(""),
                    };
                    let resolved = if f.task_missing {
                        Err(store::TASK_MISSING.to_string())
                    } else {
                        rules::resolve(&action, &ctx, f.asana_project_gid.as_deref())
                    };
                    match resolved {
                        Ok(Some(resolved)) => {
                            store::insert_action(&tx, event_id, &f.task_gid, &resolved, dry_run, now)?;
                            out.actions += 1;
                        }
                        // E.g. no section chosen for this link's project.
                        Ok(None) => {}
                        Err(reason) => {
                            store::insert_failed_action(&tx, event_id, &f.task_gid, &action, &reason, now)?;
                            out.actions += 1;
                        }
                    }
                }
            }
        }
    }

    store::apply_pr_fetch(&tx, pr.id, &snap, etag, now)?;

    if store::is_main_pr(&tx, pr.id)? {
        let ids = related_ids(&tx, pr, pull)?;
        for ch in store::sync_related(&tx, pr.id, &ids, now)? {
            if !ch.link_active {
                continue;
            }
            let label = store::get_pr(&tx, ch.pr_id)?.pr_ref().to_string();
            store::insert_event(
                &tx,
                &NewEvent {
                    link_id: ch.link_id,
                    pr_id: ch.pr_id,
                    role: "related",
                    kind: if ch.added { "related_added" } else { "related_removed" },
                    value: &label,
                    previous: None,
                },
                now,
            )?;
            out.events += 1;
        }
    }

    tx.commit()?;
    Ok(out)
}

/// Ids of the PRs mentioned in `pull`'s description, created as empty rows
/// when new.
pub fn related_ids(conn: &Connection, pr: &PrRow, pull: &GhPull) -> AppResult<Vec<i64>> {
    let me = pr.pr_ref();
    refs::find_pr_refs(pull.body.as_deref().unwrap_or(""))
        .into_iter()
        .filter(|r| !r.same_as(&me))
        .take(MAX_RELATED)
        .map(|r| store::upsert_pr_ref(conn, &r))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::asana::types::AsanaTask;
    use crate::db;
    use crate::github::types::GhLabel;
    use crate::refs::PrRef;

    fn pull(labels: &[&str], state: &str, body: &str) -> GhPull {
        GhPull {
            title: "Fix".into(),
            html_url: "https://github.com/acme/api/pull/1".into(),
            state: state.into(),
            draft: Some(false),
            merged: Some(false),
            merged_at: None,
            body: Some(body.into()),
            labels: labels.iter().map(|l| GhLabel { name: l.to_string(), color: None, description: None }).collect(),
            user: None,
        }
    }

    #[test]
    fn first_fetch_is_a_baseline_then_changes_become_events() {
        let conn = db::memory();
        let pr_id = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let task = AsanaTask { gid: "9".into(), name: "T".into(), permalink_url: None, completed: false };
        store::create_link(&conn, pr_id, &task, "t0").unwrap();

        let pr = store::get_pr(&conn, pr_id).unwrap();
        let n = ingest(&conn, &pr, &pull(&["wip"], "open", "needs acme/web#2"), None, "t1").unwrap();
        // No label events on the baseline; the related PR discovery is
        // still reported.
        assert_eq!(n, IngestOutcome { events: 1, actions: 0 });
        assert_eq!(store::list_events(&conn, 10).unwrap()[0].kind, "related_added");

        let pr = store::get_pr(&conn, pr_id).unwrap();
        let n = ingest(&conn, &pr, &pull(&["qa"], "open", "needs acme/web#2"), None, "t2").unwrap();
        assert_eq!(n, IngestOutcome { events: 2, actions: 0 }, "no project, no actions");
        let kinds: Vec<String> =
            store::list_events(&conn, 10).unwrap().into_iter().map(|e| e.kind).collect();
        assert_eq!(kinds, vec!["label_added", "label_removed", "related_added"]);
    }

    #[test]
    fn rules_of_the_repo_project_plan_actions() {
        use crate::projects::{save_project, save_rules, ProjectData, Rule};
        use crate::refs::RepoRef;
        use crate::rules::Action;

        let conn = db::memory();
        let app = RepoRef::new("acme", "api");
        let pid = save_project(
            &conn,
            None,
            &ProjectData { name: "App", main: &app, subs: &[], asana_projects: &[] },
            "t0",
        )
        .unwrap();
        save_rules(
            &conn,
            pid,
            &[
                Rule { label: "qa".into(), on: "added".into(), action: Action::Comment { text: "{label} su {pr}".into() } },
                Rule { label: "wip".into(), on: "removed".into(), action: Action::Complete },
            ],
            "t0",
        )
        .unwrap();

        let pr_id = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let task = AsanaTask { gid: "9".into(), name: "T".into(), permalink_url: None, completed: false };
        store::create_link(&conn, pr_id, &task, "t0").unwrap();

        let pr = store::get_pr(&conn, pr_id).unwrap();
        ingest(&conn, &pr, &pull(&["wip", "other"], "open", ""), None, "t1").unwrap();
        let pr = store::get_pr(&conn, pr_id).unwrap();
        // wip removed (rule), qa added (rule), other removed (no rule).
        let out = ingest(&conn, &pr, &pull(&["qa"], "open", ""), None, "t2").unwrap();
        assert_eq!(out, IngestOutcome { events: 3, actions: 2 });

        // Fresh install: modalità prova, nothing to execute.
        assert!(store::pending_actions(&conn).unwrap().is_empty());
        let events = store::list_events(&conn, 10).unwrap();
        let qa = events.iter().find(|e| e.value == "qa").unwrap();
        assert_eq!(qa.action_status.as_deref(), Some("dry_run"));
        assert_eq!(qa.action_summary.as_deref(), Some("commento: qa su acme/api#1"));

        // Out of modalità prova the next change is queued for Asana.
        config::write(&conn, "dry_run", "false").unwrap();
        let pr = store::get_pr(&conn, pr_id).unwrap();
        ingest(&conn, &pr, &pull(&[], "open", ""), None, "t3").unwrap();
        ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&["qa"], "open", ""), None, "t4").unwrap();
        let pending = store::pending_actions(&conn).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].task_gid, "9");
    }

    #[test]
    fn state_changes_plan_their_rule() {
        use crate::projects::{save_project, save_state_rules, ProjectData, StateRule};
        use crate::refs::RepoRef;
        use crate::rules::Action;

        let conn = db::memory();
        let repo = RepoRef::new("acme", "api");
        let pid = save_project(&conn, None, &ProjectData { name: "App", main: &repo, subs: &[], asana_projects: &[] }, "t0")
            .unwrap();
        save_state_rules(
            &conn,
            pid,
            &[StateRule {
                state: "merged".into(),
                action: Action::Comment { text: "{pr}: {stato_precedente} → {stato} {label}".into() },
                archive: true,
            }],
            "t0",
        )
        .unwrap();
        let pr_id = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let task = AsanaTask { gid: "9".into(), name: "T".into(), permalink_url: None, completed: false };
        store::create_link(&conn, pr_id, &task, "t0").unwrap();

        ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&[], "open", ""), None, "t1").unwrap();
        let mut merged = pull(&[], "closed", "");
        merged.merged = Some(true);
        let out = ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &merged, None, "t2").unwrap();
        assert_eq!(out, IngestOutcome { events: 1, actions: 1 });
        let ev = &store::list_events(&conn, 1).unwrap()[0];
        assert_eq!(ev.kind, "state_changed");
        assert_eq!(ev.action_summary.as_deref(), Some("commento: acme/api#1: aperta → mergiata"));

        assert_eq!(store::archive_finished_links(&conn, "t3").unwrap().len(), 1);
    }

    #[test]
    fn move_section_follows_the_link_asana_project() {
        use crate::asana::types::AsanaRef;
        use crate::projects::{save_project, save_rules, ProjectData, Rule};
        use crate::refs::RepoRef;
        use crate::rules::{Action, SectionTarget};

        let conn = db::memory();
        let repo = RepoRef::new("acme", "api");
        let asana = [AsanaRef { gid: "A".into(), name: "Backend".into() }, AsanaRef { gid: "B".into(), name: "Frontend".into() }];
        let pid = save_project(&conn, None, &ProjectData { name: "App", main: &repo, subs: &[], asana_projects: &asana }, "t0")
            .unwrap();
        let target = |p: &str, s: &str| SectionTarget {
            project_gid: p.into(),
            project_name: p.into(),
            section_gid: s.into(),
            section_name: format!("QA-{p}"),
        };
        save_rules(
            &conn,
            pid,
            &[Rule { label: "qa".into(), on: "added".into(), action: Action::MoveSection { sections: vec![target("A", "1")] } }],
            "t0",
        )
        .unwrap();

        // Three links on the same PR: in A, in B (no section chosen), none.
        let pr_id = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let mk = |gid: &str| AsanaTask { gid: gid.into(), name: gid.into(), permalink_url: None, completed: false };
        let in_a = store::create_link(&conn, pr_id, &mk("1"), "t0").unwrap();
        store::set_link_asana_project(&conn, in_a, Some(&asana[0])).unwrap();
        let in_b = store::create_link(&conn, pr_id, &mk("2"), "t0").unwrap();
        store::set_link_asana_project(&conn, in_b, Some(&asana[1])).unwrap();
        store::create_link(&conn, pr_id, &mk("3"), "t0").unwrap();

        ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&[], "open", ""), None, "t1").unwrap();
        let out = ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&["qa"], "open", ""), None, "t2").unwrap();
        assert_eq!(out, IngestOutcome { events: 3, actions: 2 }, "B: no section, nothing planned");

        let events = store::list_events(&conn, 10).unwrap();
        let by_task = |t: &str| events.iter().find(|e| e.task_name.as_deref() == Some(t)).unwrap();
        assert_eq!(by_task("1").action_summary.as_deref(), Some("sposta in «QA-A» (A)"));
        assert_eq!(by_task("1").action_status.as_deref(), Some("dry_run"));
        assert!(by_task("2").action_status.is_none());
        assert_eq!(by_task("3").action_status.as_deref(), Some("failed"));
        assert!(by_task("3").action_error.as_deref().unwrap().contains("progetto Asana"));
    }

    #[test]
    fn links_with_a_missing_task_record_but_do_not_send() {
        use crate::projects::{save_project, save_rules, ProjectData, Rule};
        use crate::refs::RepoRef;
        use crate::rules::Action;

        let conn = db::memory();
        let repo = RepoRef::new("acme", "api");
        let pid = save_project(&conn, None, &ProjectData { name: "App", main: &repo, subs: &[], asana_projects: &[] }, "t0")
            .unwrap();
        save_rules(&conn, pid, &[Rule { label: "qa".into(), on: "added".into(), action: Action::Complete }], "t0").unwrap();
        config::write(&conn, "dry_run", "false").unwrap();

        let pr_id = store::upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let task = AsanaTask { gid: "9".into(), name: "T".into(), permalink_url: None, completed: false };
        store::create_link(&conn, pr_id, &task, "t0").unwrap();
        store::mark_task_missing(&conn, "9", "t0").unwrap();

        ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&[], "open", ""), None, "t1").unwrap();
        let out = ingest(&conn, &store::get_pr(&conn, pr_id).unwrap(), &pull(&["qa"], "open", ""), None, "t2").unwrap();
        assert_eq!(out, IngestOutcome { events: 1, actions: 1 });
        assert!(store::pending_actions(&conn).unwrap().is_empty(), "nothing to send");
        let ev = &store::list_events(&conn, 1).unwrap()[0];
        assert_eq!(ev.action_status.as_deref(), Some("failed"));
        assert_eq!(ev.action_error.as_deref(), Some(store::TASK_MISSING));
    }
}
