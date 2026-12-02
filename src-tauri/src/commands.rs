use crate::applog::{self, LogEntry};
use crate::asana::client as asana;
use crate::asana::types::{
    AsanaCustomFieldSetting, AsanaRef, AsanaTask, AsanaUser, AsanaWorkspace, TASK_FIELDS,
};
use crate::config::{self, AppSettings};
use crate::error::{AppError, AppResult};
use crate::github::client as gh;
use crate::poller::{self, PollReport, PollStatus, Poller};
use crate::projects::{self, ProjectData, ProjectLabel, ProjectRow, RemoteLabel, Rule, StateRule};
use crate::refs::{self, RepoRef};
use crate::secret::{self, Backend, Service};
use crate::store::{self, EventView, LinkView};
use crate::{Db, DbPath, Http, Secrets};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

// ----------------------------------------------------------------- status

/// Logging from a command: a busy or poisoned lock just skips the line.
fn log(db: &Db, level: &str, source: &str, message: impl AsRef<str>) {
    if let Ok(conn) = db.conn() {
        match level {
            "error" => applog::error(&conn, source, message),
            "warn" => applog::warn(&conn, source, message),
            _ => applog::info(&conn, source, message),
        }
    }
}

fn link_name(db: &Db, id: i64) -> String {
    db.conn()
        .ok()
        .and_then(|c| store::get_link(&c, id).ok())
        .map(|l| l.task.name)
        .unwrap_or_else(|| format!("#{id}"))
}

#[derive(Serialize)]
pub struct ServiceStatus {
    pub connected: bool,
    pub backend: Backend,
    /// GitHub login or Asana user name, as resolved when the token was saved.
    pub identity: Option<String>,
}

#[derive(Serialize)]
pub struct NamedRef {
    pub gid: String,
    pub name: String,
}

#[derive(Serialize)]
pub struct AppStatus {
    pub github: ServiceStatus,
    pub asana: ServiceStatus,
    pub asana_workspace: Option<NamedRef>,
    pub settings: AppSettings,
    pub poll: PollStatus,
    pub db_path: String,
    pub version: String,
}

#[tauri::command]
pub fn get_status(
    db: State<'_, Db>,
    secrets: State<'_, Secrets>,
    poller: State<'_, Poller>,
    path: State<'_, DbPath>,
) -> AppResult<AppStatus> {
    let conn = db.conn()?;
    let vault = secrets.lock()?;
    let workspace = match config::read(&conn, "asana_workspace_gid")? {
        Some(gid) => Some(NamedRef {
            gid,
            name: config::read(&conn, "asana_workspace_name")?.unwrap_or_default(),
        }),
        None => None,
    };
    Ok(AppStatus {
        github: ServiceStatus {
            connected: vault.github.token.is_some(),
            backend: vault.github.backend,
            identity: config::read(&conn, "github_login")?,
        },
        asana: ServiceStatus {
            connected: vault.asana.token.is_some(),
            backend: vault.asana.backend,
            identity: config::read(&conn, "asana_user_name")?,
        },
        asana_workspace: workspace,
        settings: config::get_settings(&conn)?,
        poll: poller.snapshot(),
        db_path: path.0.clone(),
        version: env!("CARGO_PKG_VERSION").to_string(),
    })
}

fn remember_token(
    db: &State<'_, Db>,
    secrets: &State<'_, Secrets>,
    service: Service,
    token: String,
) -> AppResult<()> {
    let conn = db.conn()?;
    let backend = secret::store(&conn, service, &token)?;
    let mut vault = secrets.lock()?;
    let slot = vault.get_mut(service);
    slot.token = Some(token);
    slot.backend = backend;
    Ok(())
}

fn forget_token(db: &State<'_, Db>, secrets: &State<'_, Secrets>, service: Service) -> AppResult<()> {
    let conn = db.conn()?;
    secret::clear(&conn, service)?;
    *secrets.lock()?.get_mut(service) = Default::default();
    Ok(())
}

// ----------------------------------------------------------------- github

#[tauri::command]
pub async fn set_github_token(
    token: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(AppError::msg("token vuoto"));
    }
    // Verify before storing: the login it resolves to is how the user
    // knows they pasted the right one.
    let user = gh::get_user(&http.0, &token).await?;
    remember_token(&db, &secrets, Service::Github, token)?;
    config::write(&*db.conn()?, "github_login", &user.login)?;
    log(&db, "info", "impostazioni", format!("GitHub collegato come {}", user.login));
    Ok(user.login)
}

/// Reuses the token of an already logged-in GitHub CLI (`gh auth token`):
/// on a developer machine that is usually there, with the right scopes.
#[tauri::command]
pub async fn import_github_token_from_gh(
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<String> {
    let out = std::process::Command::new("gh")
        .args(["auth", "token"])
        .output()
        .map_err(|e| AppError::msg(format!("GitHub CLI (gh) non trovata: {e}")))?;
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        return Err(AppError::msg(format!("gh auth token: {}", err.trim())));
    }
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    set_github_token(token, db, http, secrets).await
}

#[tauri::command]
pub fn clear_github_token(db: State<'_, Db>, secrets: State<'_, Secrets>) -> AppResult<()> {
    forget_token(&db, &secrets, Service::Github)?;
    config::delete(&*db.conn()?, "github_login")?;
    log(&db, "info", "impostazioni", "GitHub scollegato");
    Ok(())
}

// ------------------------------------------------------------------ asana

#[tauri::command]
pub async fn set_asana_token(
    token: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<String> {
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err(AppError::msg("token vuoto"));
    }
    let user: AsanaUser = asana::get(
        &http.0,
        &token,
        "/users/me",
        &[("opt_fields", "gid,name,email".into())],
    )
    .await?;
    remember_token(&db, &secrets, Service::Asana, token)?;
    let conn = db.conn()?;
    config::write(&conn, "asana_user_gid", &user.gid)?;
    config::write(&conn, "asana_user_name", &user.name)?;
    applog::info(&conn, "impostazioni", format!("Asana collegato come {}", user.name));
    Ok(user.name)
}

#[tauri::command]
pub fn clear_asana_token(db: State<'_, Db>, secrets: State<'_, Secrets>) -> AppResult<()> {
    forget_token(&db, &secrets, Service::Asana)?;
    let conn = db.conn()?;
    for k in ["asana_user_gid", "asana_user_name", "asana_workspace_gid", "asana_workspace_name"] {
        config::delete(&conn, k)?;
    }
    applog::info(&conn, "impostazioni", "Asana scollegato");
    Ok(())
}

#[tauri::command]
pub async fn list_asana_workspaces(
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<Vec<AsanaWorkspace>> {
    let token = secrets.token(Service::Asana)?;
    asana::get_all(&http.0, &token, "/workspaces", &[("opt_fields", "gid,name".into())]).await
}

#[tauri::command]
pub fn set_asana_workspace(gid: String, name: String, db: State<'_, Db>) -> AppResult<()> {
    let conn = db.conn()?;
    config::write(&conn, "asana_workspace_gid", &gid)?;
    config::write(&conn, "asana_workspace_name", &name)?;
    applog::info(&conn, "impostazioni", format!("Workspace Asana: {name}"));
    Ok(())
}

async fn fetch_asana_task(http: &reqwest::Client, token: &str, gid: &str) -> AppResult<AsanaTask> {
    asana::get(http, token, &format!("/tasks/{gid}"), &[("opt_fields", TASK_FIELDS.into())]).await
}

/// A pasted task URL or gid resolves to that task; anything else is a
/// typeahead search in the selected workspace.
#[tauri::command]
pub async fn search_asana_tasks(
    query: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<Vec<AsanaTask>> {
    let token = secrets.token(Service::Asana)?;
    if let Some(gid) = refs::parse_asana_task(&query) {
        return Ok(vec![fetch_asana_task(&http.0, &token, &gid).await?]);
    }
    let ws = config::read(&*db.conn()?, "asana_workspace_gid")?
        .ok_or_else(|| AppError::msg("nessun workspace Asana selezionato"))?;
    asana::get(
        &http.0,
        &token,
        &format!("/workspaces/{ws}/typeahead"),
        &[
            ("resource_type", "task".into()),
            ("query", query.trim().to_string()),
            ("count", "20".into()),
            ("opt_fields", TASK_FIELDS.into()),
        ],
    )
    .await
}

// ------------------------------------------------------------------ links

#[tauri::command]
pub async fn create_link(
    pr: String,
    task_gid: String,
    asana_project_gid: Option<String>,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<LinkView> {
    let pr_ref = refs::parse_pr_input(&pr).ok_or_else(|| {
        AppError::msg("PR non riconosciuta: incolla l'URL della PR o scrivi owner/repo#numero")
    })?;
    let gid = refs::parse_asana_task(&task_gid)
        .ok_or_else(|| AppError::msg("task Asana non riconosciuto"))?;
    let gh_token = secrets.token(Service::Github)?;
    let asana_token = secrets.token(Service::Asana)?;
    // Checked before any network call: a missing choice is the user's to fix.
    let asana_project = link_asana_project(&*db.conn()?, &pr_ref, asana_project_gid.as_deref())?;

    let (pull, etag) = gh::get_pull_fresh(&http.0, &gh_token, &pr_ref).await?;
    let task = fetch_asana_task(&http.0, &asana_token, &gid).await?;

    let link_id = {
        let conn = db.conn()?;
        let now = Utc::now().to_rfc3339();
        let pr_id = store::upsert_pr_ref(&conn, &pr_ref)?;
        // The PR may already be followed by other links: ingest records
        // whatever changed for them before this fetch becomes the baseline.
        let row = store::get_pr(&conn, pr_id)?;
        poller::ingest(&conn, &row, &pull, etag.as_deref(), &now)?;
        let link_id = store::create_link(&conn, pr_id, &task, &now)?;
        store::set_link_asana_project(&conn, link_id, asana_project.as_ref())?;
        let row = store::get_pr(&conn, pr_id)?;
        let ids = poller::related_ids(&conn, &row, &pull)?;
        // The new link's starting set, not a change: no events.
        store::sync_related(&conn, pr_id, &ids, &now)?;
        link_id
    };

    // Related PRs get their baseline now rather than at the next run, so
    // a label added in the next few minutes is already a change.
    let pending = store::unfetched_related(&*db.conn()?, link_id)?;
    for rel in pending {
        match gh::get_pull_fresh(&http.0, &gh_token, &rel.pr_ref()).await {
            Ok((p, e)) => {
                let conn = db.conn()?;
                poller::ingest(&conn, &rel, &p, e.as_deref(), &Utc::now().to_rfc3339())?;
            }
            Err(e) => {
                log(&db, "warn", "github", format!("{}: {e}", rel.pr_ref()));
                store::set_pr_error(&*db.conn()?, rel.id, &e.to_string())?
            }
        }
    }

    let link = store::get_link(&*db.conn()?, link_id)?;
    log(
        &db,
        "info",
        "collegamenti",
        format!(
            "«{}» collegato a {}{}",
            link.task.name,
            link.pr.pr_ref(),
            if link.related.is_empty() { String::new() } else { format!(" (+{} PR collegate)", link.related.len()) }
        ),
    );
    Ok(link)
}

/// Reopens a closed PR on GitHub, brings back from the archive the links
/// that contain it, then reads it again at once so the closed → open
/// change is recorded (and its rule planned) like any other.
#[tauri::command]
pub async fn reopen_pr(
    pr_id: i64,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<u32> {
    let token = secrets.token(Service::Github)?;
    let pr = store::get_pr(&*db.conn()?, pr_id)?;
    if pr.state.as_deref() != Some("closed") {
        return Err(AppError::msg("si possono riaprire solo le PR chiuse senza merge"));
    }
    if let Err(e) = gh::reopen_pull(&http.0, &token, &pr.pr_ref()).await {
        log(&db, "error", "github", format!("Riapertura di {} non riuscita: {e}", pr.pr_ref()));
        return Err(e);
    }
    log(&db, "info", "github", format!("{} riaperta", pr.pr_ref()));

    let restored = {
        let conn = db.conn()?;
        let ids = store::archived_links_with_pr(&conn, pr_id)?;
        for id in &ids {
            store::restore_link(&conn, *id)?;
        }
        ids.len() as u32
    };

    let (pull, etag) = gh::get_pull_fresh(&http.0, &token, &pr.pr_ref()).await?;
    let conn = db.conn()?;
    let row = store::get_pr(&conn, pr_id)?;
    poller::ingest(&conn, &row, &pull, etag.as_deref(), &Utc::now().to_rfc3339())?;
    Ok(restored)
}

/// The Asana project a link on `pr` is followed in: one of its project's,
/// required when the project has any. Without a project (or one without
/// Asana projects) there's nothing to choose.
fn link_asana_project(conn: &rusqlite::Connection, pr: &refs::PrRef, gid: Option<&str>) -> AppResult<Option<AsanaRef>> {
    let Some((project_id, project_name)) = projects::project_for_repo(conn, &pr.owner, &pr.repo)? else {
        return Ok(None);
    };
    let options = projects::asana_projects_of(conn, project_id)?;
    if options.is_empty() {
        return Ok(None);
    }
    let Some(gid) = gid.filter(|g| !g.is_empty()) else {
        return Err(AppError::msg(format!(
            "scegli in quale progetto Asana di «{project_name}» sta il task"
        )));
    };
    options
        .into_iter()
        .find(|a| a.gid == gid)
        .map(Some)
        .ok_or_else(|| AppError::msg(format!("il progetto Asana scelto non è tra quelli di «{project_name}»")))
}

/// The app project a PR would fall in, from its repo: lets the new-link
/// form offer the right Asana projects before anything is created.
#[tauri::command]
pub fn project_for_pr(pr: String, db: State<'_, Db>) -> AppResult<Option<ProjectRow>> {
    let Some(pr_ref) = refs::parse_pr_input(&pr) else {
        return Ok(None);
    };
    let conn = db.conn()?;
    match projects::project_for_repo(&conn, &pr_ref.owner, &pr_ref.repo)? {
        Some((id, _)) => Ok(Some(projects::get_project(&conn, id)?)),
        None => Ok(None),
    }
}

#[tauri::command]
pub fn set_link_asana_project(id: i64, asana_project_gid: String, db: State<'_, Db>) -> AppResult<LinkView> {
    let conn = db.conn()?;
    let link = store::get_link(&conn, id)?;
    let chosen = link_asana_project(&conn, &link.pr.pr_ref(), Some(&asana_project_gid))?;
    store::set_link_asana_project(&conn, id, chosen.as_ref())?;
    applog::info(
        &conn,
        "collegamenti",
        format!(
            "«{}»: progetto Asana {}",
            link.task.name,
            chosen.as_ref().map(|a| format!("«{}»", a.name)).unwrap_or_else(|| "nessuno".into())
        ),
    );
    store::get_link(&conn, id)
}

/// For a link flagged "task eliminato": asks Asana again. If the task is
/// back (restored from the trash) the flag goes and its name and link are
/// refreshed; if Asana still says it doesn't exist, the flag stays.
#[tauri::command]
pub async fn recheck_link_task(
    id: i64,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<LinkView> {
    let token = secrets.token(Service::Asana)?;
    let gid = store::get_link(&*db.conn()?, id)?.task.gid;
    if !asana::task_exists(&http.0, &token, &gid).await? {
        return Err(AppError::msg("Asana conferma che il task non esiste più"));
    }
    let task = fetch_asana_task(&http.0, &token, &gid).await?;
    let conn = db.conn()?;
    store::clear_task_missing(&conn, id)?;
    store::change_link_task(&conn, id, &task)?;
    applog::info(&conn, "collegamenti", format!("«{}» di nuovo disponibile su Asana", task.name));
    store::get_link(&conn, id)
}

/// 1. Points the link at another Asana task (searched or pasted).
#[tauri::command]
pub async fn change_link_task(
    id: i64,
    task_gid: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<LinkView> {
    let gid = refs::parse_asana_task(&task_gid)
        .ok_or_else(|| AppError::msg("task Asana non riconosciuto"))?;
    let token = secrets.token(Service::Asana)?;
    let task = fetch_asana_task(&http.0, &token, &gid).await?;
    let old = link_name(&db, id);
    let conn = db.conn()?;
    let moved = store::change_link_task(&conn, id, &task)?;
    applog::info(
        &conn,
        "collegamenti",
        format!(
            "Task cambiato: «{old}» → «{}»{}",
            task.name,
            if moved > 0 { format!(" ({moved} azioni in attesa spostate)") } else { String::new() }
        ),
    );
    store::get_link(&conn, id)
}

/// 2. Adds a related PR by hand. Read at once if the app has never seen
/// it, so it has a starting point (and a wrong reference fails here).
#[tauri::command]
pub async fn add_related_pr(
    id: i64,
    pr: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<LinkView> {
    let pr_ref = refs::parse_pr_input(&pr).ok_or_else(|| {
        AppError::msg("PR non riconosciuta: incolla l'URL della PR o scrivi owner/repo#numero")
    })?;
    let token = secrets.token(Service::Github)?;
    let row = {
        let conn = db.conn()?;
        let pr_id = store::upsert_pr_ref(&conn, &pr_ref)?;
        store::get_pr(&conn, pr_id)?
    };
    if row.labels.is_none() {
        let (pull, etag) = gh::get_pull_fresh(&http.0, &token, &pr_ref).await?;
        poller::ingest(&*db.conn()?, &row, &pull, etag.as_deref(), &Utc::now().to_rfc3339())?;
    }
    let conn = db.conn()?;
    store::add_manual_related(&conn, id, row.id, &Utc::now().to_rfc3339())?;
    let link = store::get_link(&conn, id)?;
    applog::info(&conn, "collegamenti", format!("«{}»: aggiunta a mano {pr_ref}", link.task.name));
    Ok(link)
}

/// 3. Stops following a related PR (excluded if the description cites it).
#[tauri::command]
pub fn remove_related_pr(id: i64, pr_id: i64, db: State<'_, Db>) -> AppResult<LinkView> {
    let conn = db.conn()?;
    store::remove_related(&conn, id, pr_id, &Utc::now().to_rfc3339())?;
    let link = store::get_link(&conn, id)?;
    let pr = store::get_pr(&conn, pr_id)?.pr_ref();
    applog::info(&conn, "collegamenti", format!("«{}»: tolta {pr}", link.task.name));
    Ok(link)
}

#[tauri::command]
pub fn restore_related_pr(id: i64, pr_id: i64, db: State<'_, Db>) -> AppResult<LinkView> {
    let conn = db.conn()?;
    store::restore_excluded(&conn, id, pr_id, &Utc::now().to_rfc3339())?;
    let link = store::get_link(&conn, id)?;
    let pr = store::get_pr(&conn, pr_id)?.pr_ref();
    applog::info(&conn, "collegamenti", format!("«{}»: rimessa {pr}", link.task.name));
    Ok(link)
}

#[tauri::command]
pub fn list_links(archived: Option<bool>, db: State<'_, Db>) -> AppResult<Vec<LinkView>> {
    store::list_links(&*db.conn()?, archived.unwrap_or(false))
}

#[tauri::command]
pub fn count_archived_links(db: State<'_, Db>) -> AppResult<i64> {
    store::count_archived(&*db.conn()?)
}

#[tauri::command]
pub fn archive_link(id: i64, db: State<'_, Db>) -> AppResult<()> {
    store::archive_link(&*db.conn()?, id, &Utc::now().to_rfc3339())?;
    log(&db, "info", "archivio", format!("«{}» archiviato a mano", link_name(&db, id)));
    Ok(())
}

#[tauri::command]
pub fn restore_link(id: i64, db: State<'_, Db>) -> AppResult<()> {
    store::restore_link(&*db.conn()?, id)?;
    log(&db, "info", "archivio", format!("«{}» ripristinato", link_name(&db, id)));
    Ok(())
}

#[tauri::command]
pub fn set_link_active(id: i64, active: bool, db: State<'_, Db>) -> AppResult<()> {
    store::set_link_active(&*db.conn()?, id, active)?;
    let what = if active { "riattivato" } else { "messo in pausa" };
    log(&db, "info", "collegamenti", format!("«{}» {what}", link_name(&db, id)));
    Ok(())
}

#[tauri::command]
pub fn delete_link(id: i64, db: State<'_, Db>) -> AppResult<()> {
    let name = link_name(&db, id);
    store::delete_link(&*db.conn()?, id)?;
    log(&db, "info", "collegamenti", format!("«{name}» eliminato"));
    Ok(())
}

#[tauri::command]
pub fn list_logs(limit: Option<u32>, problems_only: bool, db: State<'_, Db>) -> AppResult<Vec<LogEntry>> {
    applog::list(&*db.conn()?, limit.unwrap_or(500).min(5000), problems_only)
}

#[tauri::command]
pub fn clear_logs(db: State<'_, Db>) -> AppResult<()> {
    applog::clear(&*db.conn()?)
}

#[tauri::command]
pub fn list_events(limit: Option<u32>, db: State<'_, Db>) -> AppResult<Vec<EventView>> {
    store::list_events(&*db.conn()?, limit.unwrap_or(200).min(2000))
}

// ---------------------------------------------------------------- polling

#[tauri::command]
pub fn update_settings(
    settings: AppSettings,
    db: State<'_, Db>,
    poller: State<'_, Poller>,
) -> AppResult<AppSettings> {
    let conn = db.conn()?;
    let before = config::get_settings(&conn)?;
    config::update_settings(&conn, &settings)?;
    poller.wake.notify_one();
    let after = config::get_settings(&conn)?;
    applog::info(
        &conn,
        "impostazioni",
        format!(
            "Controllo {} ogni {} min, modalità prova {}, conservazione {} giorni, notifiche {}",
            if after.poll_enabled { "attivo" } else { "spento" },
            after.poll_minutes,
            if after.dry_run { "attiva" } else { "spenta" },
            after.retention_days,
            if after.notifications { "attive" } else { "spente" }
        ),
    );
    // A shorter retention takes effect now, not at tomorrow's cleanup.
    if after.retention_days < before.retention_days {
        applog::purge_older_than_days(&conn, after.retention_days)?;
    }
    Ok(after)
}

#[tauri::command]
pub fn test_notification(app: AppHandle) -> AppResult<()> {
    crate::notify::send(
        &app,
        "Odalabtis: notifica di prova",
        "Le notifiche funzionano: qui compariranno i cambiamenti trovati dai controlli.",
    )
    .map_err(AppError::msg)
}

#[tauri::command]
pub async fn run_poll_now(app: AppHandle) -> AppResult<PollReport> {
    poller::run(&app).await
}

// --------------------------------------------------------------- projects

#[derive(Deserialize)]
pub struct ProjectInput {
    pub id: Option<i64>,
    pub name: String,
    pub main_repo: String,
    pub sub_repos: Vec<String>,
    pub asana_projects: Vec<AsanaRef>,
}

fn parse_repo(s: &str) -> AppResult<RepoRef> {
    refs::parse_repo_input(s)
        .ok_or_else(|| AppError::msg(format!("repo non riconosciuto: «{}» (usa owner/repo o il link GitHub)", s.trim())))
}

#[tauri::command]
pub fn list_projects(db: State<'_, Db>) -> AppResult<Vec<ProjectRow>> {
    projects::list_projects(&*db.conn()?)
}

/// Downloads the labels of every repo of the project. A repo that fails
/// keeps its previous labels and shows the error.
async fn sync_labels(db: &Db, http: &reqwest::Client, token: &str, project_id: i64) -> AppResult<ProjectRow> {
    let repos = projects::get_project(&*db.conn()?, project_id)?.repo_refs();
    for repo in repos {
        match gh::list_labels(http, token, &repo).await {
            Ok(labels) => {
                let labels: Vec<RemoteLabel> = labels
                    .into_iter()
                    .map(|l| RemoteLabel { name: l.name, color: l.color, description: l.description })
                    .collect();
                projects::replace_repo_labels(&*db.conn()?, &repo, &labels, &Utc::now().to_rfc3339())?;
            }
            Err(e) => {
                let fatal = e.is_fatal_for_run();
                log(db, "warn", "github", format!("Label di {repo}: {e}"));
                projects::set_repo_labels_error(&*db.conn()?, &repo, &e.to_string())?;
                if fatal {
                    return Err(e);
                }
            }
        }
    }
    projects::get_project(&*db.conn()?, project_id)
}

/// Saves the project, then downloads the labels of its repos.
#[tauri::command]
pub async fn save_project(
    input: ProjectInput,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<ProjectRow> {
    let main = parse_repo(&input.main_repo)?;
    let subs = input
        .sub_repos
        .iter()
        .filter(|s| !s.trim().is_empty())
        .map(|s| parse_repo(s))
        .collect::<AppResult<Vec<_>>>()?;
    let id = projects::save_project(
        &*db.conn()?,
        input.id,
        &ProjectData { name: &input.name, main: &main, subs: &subs, asana_projects: &input.asana_projects },
        &Utc::now().to_rfc3339(),
    )?;
    log(
        &db,
        "info",
        "progetti",
        format!("Progetto «{}» salvato ({} repo)", input.name.trim(), 1 + subs.len()),
    );
    match secrets.token(Service::Github) {
        Ok(token) => sync_labels(&db, &http.0, &token, id).await,
        Err(_) => projects::get_project(&*db.conn()?, id),
    }
}

#[tauri::command]
pub async fn sync_project_labels(
    id: i64,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<ProjectRow> {
    let token = secrets.token(Service::Github)?;
    sync_labels(&db, &http.0, &token, id).await
}

#[tauri::command]
pub fn delete_project(id: i64, db: State<'_, Db>) -> AppResult<()> {
    let conn = db.conn()?;
    let name = projects::get_project(&conn, id).map(|p| p.name).unwrap_or_default();
    projects::delete_project(&conn, id)?;
    applog::info(&conn, "progetti", format!("Progetto «{name}» eliminato"));
    Ok(())
}

/// Sub repos declared in the main repo's `.gitmodules`, as `owner/repo`.
#[tauri::command]
pub async fn detect_submodules(
    main_repo: String,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<Vec<String>> {
    let main = parse_repo(&main_repo)?;
    let token = secrets.token(Service::Github)?;
    let Some(text) = gh::get_gitmodules(&http.0, &token, &main).await? else {
        return Ok(Vec::new());
    };
    Ok(refs::parse_gitmodules(&text, &main).iter().map(|r| r.to_string()).collect())
}

#[tauri::command]
pub fn project_labels(id: i64, db: State<'_, Db>) -> AppResult<Vec<ProjectLabel>> {
    projects::project_labels(&*db.conn()?, id)
}

#[tauri::command]
pub fn list_rules(project_id: i64, db: State<'_, Db>) -> AppResult<Vec<Rule>> {
    projects::list_rules(&*db.conn()?, project_id)
}

#[tauri::command]
pub fn save_rules(project_id: i64, rules: Vec<Rule>, db: State<'_, Db>) -> AppResult<Vec<Rule>> {
    let conn = db.conn()?;
    projects::save_rules(&conn, project_id, &rules, &Utc::now().to_rfc3339())?;
    applog::info(
        &conn,
        "progetti",
        format!(
            "Regole sulle label salvate per «{}» ({} attive)",
            projects::get_project(&conn, project_id).map(|p| p.name).unwrap_or_default(),
            rules.iter().filter(|r| !r.action.is_noop()).count()
        ),
    );
    projects::list_rules(&conn, project_id)
}

#[tauri::command]
pub fn list_state_rules(project_id: i64, db: State<'_, Db>) -> AppResult<Vec<StateRule>> {
    projects::list_state_rules(&*db.conn()?, project_id)
}

#[tauri::command]
pub fn save_state_rules(
    project_id: i64,
    rules: Vec<StateRule>,
    db: State<'_, Db>,
) -> AppResult<Vec<StateRule>> {
    let conn = db.conn()?;
    projects::save_state_rules(&conn, project_id, &rules, &Utc::now().to_rfc3339())?;
    applog::info(
        &conn,
        "progetti",
        format!(
            "Regole sugli stati salvate per «{}»",
            projects::get_project(&conn, project_id).map(|p| p.name).unwrap_or_default()
        ),
    );
    projects::list_state_rules(&conn, project_id)
}

// ------------------------------------------------------- asana projects

#[tauri::command]
pub async fn search_asana_projects(
    query: String,
    db: State<'_, Db>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<Vec<AsanaRef>> {
    let token = secrets.token(Service::Asana)?;
    let ws = config::read(&*db.conn()?, "asana_workspace_gid")?
        .ok_or_else(|| AppError::msg("nessun workspace Asana selezionato"))?;
    asana::get(
        &http.0,
        &token,
        &format!("/workspaces/{ws}/typeahead"),
        &[
            ("resource_type", "project".into()),
            ("query", query.trim().to_string()),
            ("count", "20".into()),
            ("opt_fields", "name".into()),
        ],
    )
    .await
}

#[derive(Serialize)]
pub struct EnumField {
    pub gid: String,
    pub name: String,
    pub options: Vec<AsanaRef>,
}

#[derive(Serialize)]
pub struct AsanaProjectSections {
    pub gid: String,
    pub sections: Vec<AsanaRef>,
}

#[derive(Serialize)]
pub struct AsanaProjectsDetails {
    /// Sections per Asana project, in the order asked.
    pub projects: Vec<AsanaProjectSections>,
    /// Enum custom fields of all of them. A field belongs to the workspace,
    /// so the same field shared by several projects appears once.
    pub enum_fields: Vec<EnumField>,
}

/// What the action editor can offer for a project spanning several Asana
/// projects. Fetched live: only needed while editing rules.
#[tauri::command]
pub async fn asana_projects_details(
    gids: Vec<String>,
    http: State<'_, Http>,
    secrets: State<'_, Secrets>,
) -> AppResult<AsanaProjectsDetails> {
    let token = secrets.token(Service::Asana)?;
    let mut projects = Vec::new();
    let mut enum_fields: Vec<EnumField> = Vec::new();
    for gid in gids {
        let sections: Vec<AsanaRef> = asana::get_all(
            &http.0,
            &token,
            &format!("/projects/{gid}/sections"),
            &[("opt_fields", "name".into())],
        )
        .await?;
        projects.push(AsanaProjectSections { gid: gid.clone(), sections });

        let settings: Vec<AsanaCustomFieldSetting> = asana::get_all(
            &http.0,
            &token,
            &format!("/projects/{gid}/custom_field_settings"),
            &[(
                "opt_fields",
                "custom_field.name,custom_field.type,custom_field.resource_subtype,\
                 custom_field.enum_options.name,custom_field.enum_options.enabled"
                    .into(),
            )],
        )
        .await?;
        for f in settings.into_iter().map(|s| s.custom_field).filter(|f| f.is_enum()) {
            if enum_fields.iter().any(|e| e.gid == f.gid) {
                continue;
            }
            enum_fields.push(EnumField {
                gid: f.gid,
                name: f.name,
                options: f
                    .enum_options
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|o| o.enabled)
                    .map(|o| AsanaRef { gid: o.gid, name: o.name })
                    .collect(),
            });
        }
    }
    Ok(AsanaProjectsDetails { projects, enum_fields })
}
