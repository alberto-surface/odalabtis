//! Every SQL statement on links, PRs and events. `commands.rs` and
//! `poller.rs` only call into here; each function has a test on an
//! in-memory database.

use crate::asana::types::{AsanaRef, AsanaTask};
use crate::error::{AppError, AppResult};
use crate::projects;
use crate::refs::PrRef;
use crate::rules::Action;
use rusqlite::{params, Connection, ErrorCode, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Label {
    pub name: String,
    pub color: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct PrRow {
    pub id: i64,
    pub owner: String,
    pub repo: String,
    pub number: i64,
    pub title: Option<String>,
    pub html_url: Option<String>,
    pub state: Option<String>,
    pub author: Option<String>,
    /// None until the first successful fetch: no baseline to diff against.
    pub labels: Option<Vec<Label>>,
    #[serde(skip_serializing)]
    pub etag: Option<String>,
    pub checked_at: Option<String>,
    pub error: Option<String>,
}

impl PrRow {
    pub fn pr_ref(&self) -> PrRef {
        PrRef::new(&self.owner, &self.repo, self.number)
    }
}

/// What a fresh fetch writes back.
pub struct PrSnapshot {
    pub title: String,
    pub html_url: String,
    pub state: String,
    pub author: Option<String>,
    pub labels: Vec<Label>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TaskRef {
    pub gid: String,
    pub name: String,
    pub permalink_url: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectRef {
    pub id: i64,
    pub name: String,
    /// What the link's Asana project can be chosen from.
    pub asana_projects: Vec<AsanaRef>,
}

/// A related PR as the link card shows it.
#[derive(Debug, Clone, Serialize)]
pub struct RelatedPr {
    #[serde(flatten)]
    pub pr: PrRow,
    /// "body" (cited in the main PR's description) | "manual"
    pub source: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinkView {
    pub id: i64,
    pub active: bool,
    pub created_at: String,
    pub archived_at: Option<String>,
    pub task: TaskRef,
    /// When Asana confirmed the task no longer exists; None normally.
    pub task_missing_at: Option<String>,
    /// The Asana project the task is followed in, chosen by the user among
    /// the project's: where "Sposta in sezione" takes its section.
    pub asana_project: Option<AsanaRef>,
    /// Project of the main PR's repo: where the rules come from. None means
    /// changes are recorded but no action will ever be planned.
    pub project: Option<ProjectRef>,
    pub pr: PrRow,
    pub related: Vec<RelatedPr>,
    /// Cited in the description but removed by the user: not followed.
    pub excluded: Vec<PrRow>,
}

/// An active link following a PR, as the poller needs it.
#[derive(Debug, Clone, PartialEq)]
pub struct Follower {
    pub link_id: i64,
    pub role: String,
    pub task_gid: String,
    pub asana_project_gid: Option<String>,
    /// Asana confirmed the task is gone: plan nothing that would be sent.
    pub task_missing: bool,
}

#[derive(Debug, Clone)]
pub struct PendingAction {
    pub id: i64,
    pub task_gid: String,
    pub task_name: Option<String>,
    pub action: Action,
}

pub struct NewEvent<'a> {
    pub link_id: i64,
    pub pr_id: i64,
    pub role: &'a str,
    pub kind: &'a str,
    pub value: &'a str,
    pub previous: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EventView {
    pub id: i64,
    pub at: String,
    pub kind: String,
    pub value: String,
    pub previous: Option<String>,
    pub role: String,
    pub link_id: Option<i64>,
    pub task_name: Option<String>,
    pub task_url: Option<String>,
    pub pr_label: String,
    pub pr_title: Option<String>,
    pub pr_url: Option<String>,
    pub action_summary: Option<String>,
    pub action_status: Option<String>,
    pub action_error: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct RelatedChange {
    pub link_id: i64,
    pub link_active: bool,
    pub pr_id: i64,
    pub added: bool,
}

const PR_COLS: &str = "p.id, p.owner, p.repo, p.number, p.title, p.html_url, p.state, \
                       p.author, p.labels, p.etag, p.checked_at, p.error";

fn pr_from_row(r: &Row) -> rusqlite::Result<PrRow> {
    let labels: Option<String> = r.get(8)?;
    Ok(PrRow {
        id: r.get(0)?,
        owner: r.get(1)?,
        repo: r.get(2)?,
        number: r.get(3)?,
        title: r.get(4)?,
        html_url: r.get(5)?,
        state: r.get(6)?,
        author: r.get(7)?,
        labels: labels.and_then(|s| serde_json::from_str(&s).ok()),
        etag: r.get(9)?,
        checked_at: r.get(10)?,
        error: r.get(11)?,
    })
}

// -------------------------------------------------------------------- prs

/// Returns the id of the PR, creating an empty row (no baseline) if the
/// app has never seen it.
pub fn upsert_pr_ref(conn: &Connection, r: &PrRef) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO prs (owner, repo, number) VALUES (?1, ?2, ?3)
         ON CONFLICT(owner, repo, number) DO NOTHING",
        params![r.owner, r.repo, r.number],
    )?;
    Ok(conn.query_row(
        "SELECT id FROM prs WHERE owner = ?1 AND repo = ?2 AND number = ?3",
        params![r.owner, r.repo, r.number],
        |row| row.get(0),
    )?)
}

pub fn get_pr(conn: &Connection, id: i64) -> AppResult<PrRow> {
    Ok(conn.query_row(
        &format!("SELECT {PR_COLS} FROM prs p WHERE p.id = ?1"),
        [id],
        pr_from_row,
    )?)
}

pub fn apply_pr_fetch(
    conn: &Connection,
    id: i64,
    snap: &PrSnapshot,
    etag: Option<&str>,
    now: &str,
) -> AppResult<()> {
    conn.execute(
        "UPDATE prs SET title = ?2, html_url = ?3, state = ?4, author = ?5, labels = ?6,
                        etag = ?7, checked_at = ?8, error = NULL
         WHERE id = ?1",
        params![
            id,
            snap.title,
            snap.html_url,
            snap.state,
            snap.author,
            serde_json::to_string(&snap.labels)?,
            etag,
            now
        ],
    )?;
    Ok(())
}

pub fn mark_pr_checked(conn: &Connection, id: i64, now: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE prs SET checked_at = ?2, error = NULL WHERE id = ?1",
        params![id, now],
    )?;
    Ok(())
}

/// Keeps the last good snapshot: a failed fetch is not a change.
pub fn set_pr_error(conn: &Connection, id: i64, error: &str) -> AppResult<()> {
    conn.execute("UPDATE prs SET error = ?2 WHERE id = ?1", params![id, error])?;
    Ok(())
}

/// PRs the poller has to look at: main and related PRs of tracked links
/// (active and not archived).
pub fn prs_to_check(conn: &Connection) -> AppResult<Vec<PrRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PR_COLS} FROM prs p WHERE p.id IN (
             SELECT pr_id FROM links WHERE active = 1 AND archived_at IS NULL
             UNION
             SELECT lr.pr_id FROM link_related lr JOIN links l ON l.id = lr.link_id
             WHERE l.active = 1 AND l.archived_at IS NULL)
         ORDER BY p.id"
    ))?;
    let rows = stmt.query_map([], pr_from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Is this PR the main PR of at least one link? Only then its description
/// is read for related PRs.
pub fn is_main_pr(conn: &Connection, pr_id: i64) -> AppResult<bool> {
    Ok(conn
        .query_row("SELECT 1 FROM links WHERE pr_id = ?1 LIMIT 1", [pr_id], |_| Ok(()))
        .optional()?
        .is_some())
}

/// Tracked links that care about this PR, and in which role.
pub fn links_for_pr(conn: &Connection, pr_id: i64) -> AppResult<Vec<Follower>> {
    let mut stmt = conn.prepare(
        "SELECT id, 'main', asana_task_gid, asana_project_gid, task_missing_at IS NOT NULL FROM links
         WHERE pr_id = ?1 AND active = 1 AND archived_at IS NULL
         UNION ALL
         SELECT l.id, 'related', l.asana_task_gid, l.asana_project_gid, l.task_missing_at IS NOT NULL
         FROM link_related lr JOIN links l ON l.id = lr.link_id
         WHERE lr.pr_id = ?1 AND l.active = 1 AND l.archived_at IS NULL
         ORDER BY 1",
    )?;
    let rows = stmt
        .query_map([pr_id], |r| {
            Ok(Follower {
                link_id: r.get(0)?,
                role: r.get(1)?,
                task_gid: r.get(2)?,
                asana_project_gid: r.get(3)?,
                task_missing: r.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

// ------------------------------------------------------------------ links

pub fn create_link(conn: &Connection, pr_id: i64, task: &AsanaTask, now: &str) -> AppResult<i64> {
    let res = conn.execute(
        "INSERT INTO links (pr_id, asana_task_gid, asana_task_name, asana_permalink, active, created_at)
         VALUES (?1, ?2, ?3, ?4, 1, ?5)",
        params![pr_id, task.gid, task.name, task.permalink_url, now],
    );
    match res {
        Ok(_) => Ok(conn.last_insert_rowid()),
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            Err(AppError::msg("questo task è già collegato a questa PR"))
        }
        Err(e) => Err(e.into()),
    }
}

/// Aligns the description-derived related PRs of every link whose main PR
/// is `main_pr_id` with `wanted`. Manual rows are left alone.
pub fn sync_related(
    conn: &Connection,
    main_pr_id: i64,
    wanted: &[i64],
    now: &str,
) -> AppResult<Vec<RelatedChange>> {
    let links: Vec<(i64, bool)> = {
        let mut stmt = conn.prepare(
            "SELECT id, active = 1 AND archived_at IS NULL FROM links WHERE pr_id = ?1",
        )?;
        let rows = stmt
            .query_map([main_pr_id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };
    let wanted: HashSet<i64> = wanted.iter().copied().filter(|id| *id != main_pr_id).collect();

    let mut changes = Vec::new();
    for (link_id, active) in links {
        let excluded: HashSet<i64> = {
            let mut stmt = conn.prepare("SELECT pr_id FROM link_related_excluded WHERE link_id = ?1")?;
            let rows = stmt.query_map([link_id], |r| r.get(0))?.collect::<Result<HashSet<_>, _>>()?;
            rows
        };
        let wanted: HashSet<i64> = wanted.difference(&excluded).copied().collect();
        let current: HashSet<i64> = {
            let mut stmt = conn
                .prepare("SELECT pr_id FROM link_related WHERE link_id = ?1 AND source = 'body'")?;
            let rows = stmt
                .query_map([link_id], |r| r.get(0))?
                .collect::<Result<HashSet<_>, _>>()?;
            rows
        };
        let mut added: Vec<&i64> = wanted.difference(&current).collect();
        added.sort();
        for pr_id in added {
            // OR IGNORE: a manual row for the same PR already covers it.
            let n = conn.execute(
                "INSERT OR IGNORE INTO link_related (link_id, pr_id, source, created_at)
                 VALUES (?1, ?2, 'body', ?3)",
                params![link_id, pr_id, now],
            )?;
            if n > 0 {
                changes.push(RelatedChange { link_id, link_active: active, pr_id: *pr_id, added: true });
            }
        }
        let mut removed: Vec<&i64> = current.difference(&wanted).collect();
        removed.sort();
        for pr_id in removed {
            conn.execute(
                "DELETE FROM link_related WHERE link_id = ?1 AND pr_id = ?2 AND source = 'body'",
                params![link_id, pr_id],
            )?;
            changes.push(RelatedChange { link_id, link_active: active, pr_id: *pr_id, added: false });
        }
    }
    Ok(changes)
}

fn related_of(conn: &Connection, link_id: i64) -> AppResult<Vec<PrRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PR_COLS} FROM prs p JOIN link_related lr ON lr.pr_id = p.id
         WHERE lr.link_id = ?1 ORDER BY p.owner, p.repo, p.number"
    ))?;
    let rows = stmt.query_map([link_id], pr_from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn related_with_source(conn: &Connection, link_id: i64) -> AppResult<Vec<RelatedPr>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PR_COLS}, lr.source FROM prs p JOIN link_related lr ON lr.pr_id = p.id
         WHERE lr.link_id = ?1 ORDER BY p.owner, p.repo, p.number"
    ))?;
    let rows = stmt
        .query_map([link_id], |r| Ok(RelatedPr { pr: pr_from_row(r)?, source: r.get(12)? }))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn excluded_of(conn: &Connection, link_id: i64) -> AppResult<Vec<PrRow>> {
    let mut stmt = conn.prepare(&format!(
        "SELECT {PR_COLS} FROM prs p JOIN link_related_excluded x ON x.pr_id = p.id
         WHERE x.link_id = ?1 ORDER BY p.owner, p.repo, p.number"
    ))?;
    let rows = stmt.query_map([link_id], pr_from_row)?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

/// Related PRs of a link that have never been fetched.
pub fn unfetched_related(conn: &Connection, link_id: i64) -> AppResult<Vec<PrRow>> {
    Ok(related_of(conn, link_id)?.into_iter().filter(|p| p.labels.is_none()).collect())
}

struct LinkRow {
    id: i64,
    active: bool,
    created_at: String,
    archived_at: Option<String>,
    task: TaskRef,
    pr_id: i64,
    asana_project: Option<AsanaRef>,
    task_missing_at: Option<String>,
}

const LINK_COLS: &str = "id, active, created_at, archived_at, \
                         asana_task_gid, asana_task_name, asana_permalink, pr_id, \
                         asana_project_gid, asana_project_name, task_missing_at";

fn link_row(r: &Row) -> rusqlite::Result<LinkRow> {
    Ok(LinkRow {
        id: r.get(0)?,
        active: r.get(1)?,
        created_at: r.get(2)?,
        archived_at: r.get(3)?,
        task: TaskRef { gid: r.get(4)?, name: r.get(5)?, permalink_url: r.get(6)? },
        pr_id: r.get(7)?,
        asana_project: match (r.get::<_, Option<String>>(8)?, r.get::<_, Option<String>>(9)?) {
            (Some(gid), name) => Some(AsanaRef { gid, name: name.unwrap_or_default() }),
            _ => None,
        },
        task_missing_at: r.get(10)?,
    })
}

fn link_view(conn: &Connection, r: LinkRow) -> AppResult<LinkView> {
    let pr = get_pr(conn, r.pr_id)?;
    let project = match projects::project_for_repo(conn, &pr.owner, &pr.repo)? {
        Some((id, name)) => Some(ProjectRef { id, name, asana_projects: projects::asana_projects_of(conn, id)? }),
        None => None,
    };
    Ok(LinkView {
        id: r.id,
        active: r.active,
        created_at: r.created_at,
        archived_at: r.archived_at,
        task: r.task,
        task_missing_at: r.task_missing_at,
        asana_project: r.asana_project,
        project,
        pr,
        related: related_with_source(conn, r.id)?,
        excluded: excluded_of(conn, r.id)?,
    })
}

pub fn get_link(conn: &Connection, id: i64) -> AppResult<LinkView> {
    let r = conn.query_row(&format!("SELECT {LINK_COLS} FROM links WHERE id = ?1"), [id], link_row)?;
    link_view(conn, r)
}

/// The working list (`archived` false) or the archive, most recent first.
pub fn list_links(conn: &Connection, archived: bool) -> AppResult<Vec<LinkView>> {
    let rows = {
        let sql = if archived {
            format!("SELECT {LINK_COLS} FROM links WHERE archived_at IS NOT NULL ORDER BY archived_at DESC, id DESC")
        } else {
            format!(
                "SELECT {LINK_COLS} FROM links WHERE archived_at IS NULL
                 ORDER BY active DESC, created_at DESC, id DESC"
            )
        };
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], link_row)?.collect::<Result<Vec<_>, _>>()?;
        rows
    };
    rows.into_iter().map(|r| link_view(conn, r)).collect()
}

// ------------------------------------------------------------ link edits

pub fn set_link_asana_project(conn: &Connection, link_id: i64, project: Option<&AsanaRef>) -> AppResult<()> {
    let n = conn.execute(
        "UPDATE links SET asana_project_gid = ?2, asana_project_name = ?3 WHERE id = ?1",
        params![link_id, project.map(|p| &p.gid), project.map(|p| &p.name)],
    )?;
    if n == 0 {
        return Err(AppError::msg("collegamento non trovato"));
    }
    Ok(())
}

/// Points the link at another Asana task. Actions still waiting to be sent
/// follow it; those already executed or shown in modalità prova stay with
/// the task they were for. Returns how many pending actions moved.
pub fn change_link_task(conn: &Connection, link_id: i64, task: &AsanaTask) -> AppResult<usize> {
    let tx = conn.unchecked_transaction()?;
    // A new task is a fresh start: whatever was missing was the old one.
    let res = tx.execute(
        "UPDATE links SET asana_task_gid = ?2, asana_task_name = ?3, asana_permalink = ?4,
                          task_missing_at = NULL
         WHERE id = ?1",
        params![link_id, task.gid, task.name, task.permalink_url],
    );
    match res {
        Ok(0) => return Err(AppError::msg("collegamento non trovato")),
        Ok(_) => {}
        Err(rusqlite::Error::SqliteFailure(e, _)) if e.code == ErrorCode::ConstraintViolation => {
            return Err(AppError::msg("questo task è già collegato a questa PR"));
        }
        Err(e) => return Err(e.into()),
    }
    let moved = tx.execute(
        "UPDATE actions SET task_gid = ?2
         WHERE status = 'pending' AND event_id IN (SELECT id FROM events WHERE link_id = ?1)",
        params![link_id, task.gid],
    )?;
    tx.commit()?;
    Ok(moved)
}

fn main_pr_of(conn: &Connection, link_id: i64) -> AppResult<i64> {
    conn.query_row("SELECT pr_id FROM links WHERE id = ?1", [link_id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| AppError::msg("collegamento non trovato"))
}

/// Adds a related PR by hand. It stays until removed by hand, whatever
/// the description says. Lifts a previous exclusion of the same PR.
pub fn add_manual_related(conn: &Connection, link_id: i64, pr_id: i64, now: &str) -> AppResult<()> {
    if main_pr_of(conn, link_id)? == pr_id {
        return Err(AppError::msg("è già la PR principale del collegamento"));
    }
    let exists = conn
        .query_row(
            "SELECT 1 FROM link_related WHERE link_id = ?1 AND pr_id = ?2",
            params![link_id, pr_id],
            |_| Ok(()),
        )
        .optional()?
        .is_some();
    if exists {
        return Err(AppError::msg("questa PR è già tra le collegate"));
    }
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM link_related_excluded WHERE link_id = ?1 AND pr_id = ?2",
        params![link_id, pr_id],
    )?;
    tx.execute(
        "INSERT INTO link_related (link_id, pr_id, source, created_at) VALUES (?1, ?2, 'manual', ?3)",
        params![link_id, pr_id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// Stops following a related PR. One that came from the description is
/// remembered as excluded, so the next sync doesn't add it back.
pub fn remove_related(conn: &Connection, link_id: i64, pr_id: i64, now: &str) -> AppResult<()> {
    let source: Option<String> = conn
        .query_row(
            "SELECT source FROM link_related WHERE link_id = ?1 AND pr_id = ?2",
            params![link_id, pr_id],
            |r| r.get(0),
        )
        .optional()?;
    let Some(source) = source else {
        return Err(AppError::msg("questa PR non è tra le collegate"));
    };
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM link_related WHERE link_id = ?1 AND pr_id = ?2",
        params![link_id, pr_id],
    )?;
    if source == "body" {
        tx.execute(
            "INSERT OR IGNORE INTO link_related_excluded (link_id, pr_id, created_at) VALUES (?1, ?2, ?3)",
            params![link_id, pr_id, now],
        )?;
    }
    tx.commit()?;
    Ok(())
}

/// Undoes an exclusion: the PR is followed again as cited in the
/// description, and the next sync removes it if the description no longer
/// cites it.
pub fn restore_excluded(conn: &Connection, link_id: i64, pr_id: i64, now: &str) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    let n = tx.execute(
        "DELETE FROM link_related_excluded WHERE link_id = ?1 AND pr_id = ?2",
        params![link_id, pr_id],
    )?;
    if n == 0 {
        return Err(AppError::msg("questa PR non è tra le escluse"));
    }
    tx.execute(
        "INSERT OR IGNORE INTO link_related (link_id, pr_id, source, created_at) VALUES (?1, ?2, 'body', ?3)",
        params![link_id, pr_id, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// Archived links that have this PR, as main or related.
pub fn archived_links_with_pr(conn: &Connection, pr_id: i64) -> AppResult<Vec<i64>> {
    let mut stmt = conn.prepare(
        "SELECT id FROM links WHERE archived_at IS NOT NULL AND (pr_id = ?1
             OR id IN (SELECT link_id FROM link_related WHERE pr_id = ?1))
         ORDER BY id",
    )?;
    let rows = stmt.query_map([pr_id], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn count_archived(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT COUNT(*) FROM links WHERE archived_at IS NOT NULL", [], |r| r.get(0))?)
}

pub fn archive_link(conn: &Connection, id: i64, now: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE links SET archived_at = ?2, archive_hold = 0 WHERE id = ?1",
        params![id, now],
    )?;
    Ok(())
}

/// Back to the working list, held there even if all its PRs are done.
pub fn restore_link(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute(
        "UPDATE links SET archived_at = NULL, archive_hold = 1 WHERE id = ?1",
        [id],
    )?;
    Ok(())
}

/// Moves to the archive every tracked link whose PRs are all in a "done"
/// state. What counts as done is chosen per project (`state_rules.archive`,
/// by default merged and closed); a PR never fetched is never done.
/// Returns the archived ids. Paused links are left alone: their PRs aren't
/// polled, so their states may be stale.
pub fn archive_finished_links(conn: &Connection, now: &str) -> AppResult<Vec<i64>> {
    let tx = conn.unchecked_transaction()?;
    let candidates: Vec<(i64, i64, bool)> = {
        let mut stmt = tx.prepare(
            "SELECT id, pr_id, archive_hold FROM links
             WHERE archived_at IS NULL AND active = 1 ORDER BY id",
        )?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        rows
    };

    let mut done_cache: HashMap<String, Vec<String>> = HashMap::new();
    let mut is_done = |pr: &PrRow| -> AppResult<bool> {
        let Some(state) = &pr.state else { return Ok(false) };
        let key = format!("{}/{}", pr.owner, pr.repo).to_lowercase();
        if !done_cache.contains_key(&key) {
            done_cache.insert(key.clone(), projects::done_states(&tx, &pr.owner, &pr.repo)?);
        }
        Ok(done_cache[&key].iter().any(|s| s == state))
    };

    let mut ids = Vec::new();
    for (link_id, main_pr, hold) in candidates {
        let mut prs = vec![get_pr(&tx, main_pr)?];
        prs.extend(related_of(&tx, link_id)?);
        let mut all_done = true;
        for pr in &prs {
            if !is_done(pr)? {
                all_done = false;
                break;
            }
        }
        match (all_done, hold) {
            // A restored link stops being held once something is open again.
            (false, true) => {
                tx.execute("UPDATE links SET archive_hold = 0 WHERE id = ?1", [link_id])?;
            }
            (true, false) => {
                tx.execute("UPDATE links SET archived_at = ?2 WHERE id = ?1", params![link_id, now])?;
                ids.push(link_id);
            }
            _ => {}
        }
    }
    tx.commit()?;
    Ok(ids)
}

pub fn set_link_active(conn: &Connection, id: i64, active: bool) -> AppResult<()> {
    conn.execute("UPDATE links SET active = ?2 WHERE id = ?1", params![id, active])?;
    Ok(())
}

pub fn delete_link(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM links WHERE id = ?1", [id])?;
    Ok(())
}

// ----------------------------------------------------------------- events

pub fn insert_event(conn: &Connection, e: &NewEvent, now: &str) -> AppResult<i64> {
    conn.execute(
        "INSERT INTO events (at, link_id, pr_id, role, kind, value, previous)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        params![now, e.link_id, e.pr_id, e.role, e.kind, e.value, e.previous],
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn max_event_id(conn: &Connection) -> AppResult<i64> {
    Ok(conn.query_row("SELECT COALESCE(MAX(id), 0) FROM events", [], |r| r.get(0))?)
}

/// Events written after `id`, oldest first: what one run found.
pub fn events_after(conn: &Connection, id: i64) -> AppResult<Vec<EventView>> {
    let mut all = list_events(conn, 1000)?;
    all.retain(|e| e.id > id);
    all.reverse();
    Ok(all)
}

pub fn list_events(conn: &Connection, limit: u32) -> AppResult<Vec<EventView>> {
    let mut stmt = conn.prepare(
        "SELECT e.id, e.at, e.kind, e.value, e.previous, e.role, e.link_id,
                l.asana_task_name, l.asana_permalink,
                p.owner, p.repo, p.number, p.title, p.html_url,
                a.summary, a.status, a.error
         FROM events e
         JOIN prs p ON p.id = e.pr_id
         LEFT JOIN links l ON l.id = e.link_id
         LEFT JOIN actions a ON a.event_id = e.id
         ORDER BY e.id DESC
         LIMIT ?1",
    )?;
    let rows = stmt
        .query_map([limit], |r| {
            let owner: String = r.get(9)?;
            let repo: String = r.get(10)?;
            let number: i64 = r.get(11)?;
            Ok(EventView {
                id: r.get(0)?,
                at: r.get(1)?,
                kind: r.get(2)?,
                value: r.get(3)?,
                previous: r.get(4)?,
                role: r.get(5)?,
                link_id: r.get(6)?,
                task_name: r.get(7)?,
                task_url: r.get(8)?,
                pr_label: format!("{owner}/{repo}#{number}"),
                pr_title: r.get(12)?,
                pr_url: r.get(13)?,
                action_summary: r.get(14)?,
                action_status: r.get(15)?,
                action_error: r.get(16)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

// ---------------------------------------------------------------- actions

/// After this many failed attempts an action is marked failed and left
/// alone: by then the cause is not a hiccup.
pub const MAX_ATTEMPTS: i64 = 5;

/// Records the action an event produced. `dry_run` rows are shown and
/// never executed. A second action for the same event is ignored.
pub fn insert_action(
    conn: &Connection,
    event_id: i64,
    task_gid: &str,
    action: &Action,
    dry_run: bool,
    now: &str,
) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO actions (event_id, task_gid, action, summary, status, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            event_id,
            task_gid,
            serde_json::to_string(action)?,
            action.summary(),
            if dry_run { "dry_run" } else { "pending" },
            now
        ],
    )?;
    Ok(())
}

// ---------------------------------------------------------- missing tasks

/// Asana confirmed `task_gid` is gone: flags every link on it (a task can
/// be linked to several PRs) and fails at once its actions still waiting,
/// since retrying can't bring it back. Returns (links flagged, actions
/// failed).
pub fn mark_task_missing(conn: &Connection, task_gid: &str, now: &str) -> AppResult<(usize, usize)> {
    let tx = conn.unchecked_transaction()?;
    let links = tx.execute(
        "UPDATE links SET task_missing_at = ?2 WHERE asana_task_gid = ?1 AND task_missing_at IS NULL",
        params![task_gid, now],
    )?;
    let actions = tx.execute(
        "UPDATE actions SET status = 'failed', attempts = attempts + 1, error = ?2
         WHERE task_gid = ?1 AND status = 'pending'",
        params![task_gid, TASK_MISSING],
    )?;
    tx.commit()?;
    Ok((links, actions))
}

pub const TASK_MISSING: &str =
    "il task non esiste più su Asana: scegline un altro da «Modifica» o elimina il collegamento";

/// The task turned out to exist after all (restored from Asana's trash).
pub fn clear_task_missing(conn: &Connection, link_id: i64) -> AppResult<()> {
    conn.execute("UPDATE links SET task_missing_at = NULL WHERE id = ?1", [link_id])?;
    Ok(())
}

/// Records an action that a rule asked for but that can't run (the reason
/// is in `error`): shown in Attività as failed, never retried.
pub fn insert_failed_action(
    conn: &Connection,
    event_id: i64,
    task_gid: &str,
    action: &Action,
    error: &str,
    now: &str,
) -> AppResult<()> {
    conn.execute(
        "INSERT OR IGNORE INTO actions (event_id, task_gid, action, summary, status, error, created_at)
         VALUES (?1, ?2, ?3, ?4, 'failed', ?5, ?6)",
        params![event_id, task_gid, serde_json::to_string(action)?, action.summary(), error, now],
    )?;
    Ok(())
}

/// Oldest first, so that comments land on the task in the order the
/// changes happened.
pub fn pending_actions(conn: &Connection) -> AppResult<Vec<PendingAction>> {
    let mut stmt = conn.prepare(
        "SELECT a.id, a.task_gid, a.action, l.asana_task_name FROM actions a
         JOIN events e ON e.id = a.event_id
         LEFT JOIN links l ON l.id = e.link_id
         WHERE a.status = 'pending' ORDER BY a.id",
    )?;
    let rows = stmt
        .query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, Option<String>>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(id, task_gid, action, task_name)| {
            Ok(PendingAction { id, task_gid, task_name, action: serde_json::from_str(&action)? })
        })
        .collect()
}

pub fn mark_action_done(conn: &Connection, id: i64, now: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE actions SET status = 'done', attempts = attempts + 1, error = NULL, done_at = ?2
         WHERE id = ?1",
        params![id, now],
    )?;
    Ok(())
}

/// Counts the attempt; past MAX_ATTEMPTS the action stops being retried.
pub fn mark_action_error(conn: &Connection, id: i64, error: &str) -> AppResult<()> {
    conn.execute(
        "UPDATE actions SET attempts = attempts + 1, error = ?2,
                status = CASE WHEN attempts + 1 >= ?3 THEN 'failed' ELSE 'pending' END
         WHERE id = ?1",
        params![id, error, MAX_ATTEMPTS],
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const NOW: &str = "2026-12-02T10:00:00Z";

    fn task(gid: &str) -> AsanaTask {
        AsanaTask {
            gid: gid.into(),
            name: format!("Task {gid}"),
            permalink_url: Some(format!("https://app.asana.com/0/0/{gid}")),
            completed: false,
        }
    }

    fn snap(labels: &[&str]) -> PrSnapshot {
        PrSnapshot {
            title: "Fix".into(),
            html_url: "https://github.com/acme/api/pull/1".into(),
            state: "open".into(),
            author: Some("al".into()),
            labels: labels.iter().map(|l| Label { name: l.to_string(), color: None }).collect(),
        }
    }

    #[test]
    fn upsert_is_idempotent_and_case_insensitive() {
        let conn = db::memory();
        let a = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let b = upsert_pr_ref(&conn, &PrRef::new("ACME", "Api", 1)).unwrap();
        let c = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 2)).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(get_pr(&conn, a).unwrap().labels.is_none());
    }

    #[test]
    fn fetch_error_and_check_roundtrip() {
        let conn = db::memory();
        let id = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        apply_pr_fetch(&conn, id, &snap(&["wip"]), Some("\"e1\""), NOW).unwrap();
        set_pr_error(&conn, id, "boom").unwrap();
        let pr = get_pr(&conn, id).unwrap();
        assert_eq!(pr.labels.unwrap()[0].name, "wip");
        assert_eq!(pr.etag.as_deref(), Some("\"e1\""));
        assert_eq!(pr.error.as_deref(), Some("boom"));
        mark_pr_checked(&conn, id, NOW).unwrap();
        assert!(get_pr(&conn, id).unwrap().error.is_none());
    }

    #[test]
    fn links_related_and_polling_set() {
        let conn = db::memory();
        let main = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let rel1 = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 2)).unwrap();
        let rel2 = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 3)).unwrap();

        assert!(!is_main_pr(&conn, main).unwrap());
        let link = create_link(&conn, main, &task("10"), NOW).unwrap();
        assert!(is_main_pr(&conn, main).unwrap());
        assert!(create_link(&conn, main, &task("10"), NOW).is_err(), "duplicate");

        let ch = sync_related(&conn, main, &[rel1, rel2, main], NOW).unwrap();
        assert_eq!(ch.len(), 2, "self-reference ignored");
        assert!(ch.iter().all(|c| c.added && c.link_active));

        let ch = sync_related(&conn, main, &[rel2], NOW).unwrap();
        assert_eq!(ch, vec![RelatedChange { link_id: link, link_active: true, pr_id: rel1, added: false }]);
        assert!(sync_related(&conn, main, &[rel2], NOW).unwrap().is_empty());

        let ids: Vec<i64> = prs_to_check(&conn).unwrap().iter().map(|p| p.id).collect();
        assert_eq!(ids, vec![main, rel2]);
        assert_eq!(
            links_for_pr(&conn, rel2).unwrap(),
            vec![Follower {
                link_id: link,
                role: "related".into(),
                task_gid: "10".into(),
                asana_project_gid: None,
                task_missing: false,
            }]
        );
        assert_eq!(unfetched_related(&conn, link).unwrap().len(), 1);

        let view = get_link(&conn, link).unwrap();
        assert_eq!(view.task.gid, "10");
        assert_eq!(view.related.len(), 1);

        set_link_active(&conn, link, false).unwrap();
        assert!(prs_to_check(&conn).unwrap().is_empty());
        assert!(links_for_pr(&conn, main).unwrap().is_empty());

        delete_link(&conn, link).unwrap();
        assert!(list_links(&conn, false).unwrap().is_empty());
    }

    #[test]
    fn events_survive_link_deletion() {
        let conn = db::memory();
        let pr = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let link = create_link(&conn, pr, &task("10"), NOW).unwrap();
        insert_event(
            &conn,
            &NewEvent { link_id: link, pr_id: pr, role: "main", kind: "label_added", value: "qa", previous: None },
            NOW,
        )
        .unwrap();
        let ev = list_events(&conn, 10).unwrap();
        assert_eq!(ev[0].pr_label, "acme/api#1");
        assert_eq!(ev[0].task_name.as_deref(), Some("Task 10"));

        delete_link(&conn, link).unwrap();
        let ev = list_events(&conn, 10).unwrap();
        assert_eq!(ev.len(), 1);
        assert!(ev[0].link_id.is_none());
    }

    #[test]
    fn actions_lifecycle() {
        let conn = db::memory();
        let pr = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let link = create_link(&conn, pr, &task("10"), NOW).unwrap();
        let ev = |v: &str| {
            insert_event(
                &conn,
                &NewEvent { link_id: link, pr_id: pr, role: "main", kind: "label_added", value: v, previous: None },
                NOW,
            )
            .unwrap()
        };
        let (e1, e2) = (ev("a"), ev("b"));

        insert_action(&conn, e1, "10", &Action::Complete, true, NOW).unwrap();
        insert_action(&conn, e2, "10", &Action::Comment { text: "hi".into() }, false, NOW).unwrap();
        insert_action(&conn, e2, "10", &Action::Reopen, false, NOW).unwrap(); // ignored

        let pending = pending_actions(&conn).unwrap();
        assert_eq!(pending.len(), 1, "dry_run never pending");
        assert_eq!(pending[0].action, Action::Comment { text: "hi".into() });

        for _ in 0..MAX_ATTEMPTS - 1 {
            mark_action_error(&conn, pending[0].id, "503").unwrap();
        }
        assert_eq!(pending_actions(&conn).unwrap().len(), 1, "still retried");
        mark_action_error(&conn, pending[0].id, "503").unwrap();
        assert!(pending_actions(&conn).unwrap().is_empty(), "gave up");

        let events = list_events(&conn, 10).unwrap();
        assert_eq!(events[0].action_status.as_deref(), Some("failed"));
        assert_eq!(events[0].action_error.as_deref(), Some("503"));
        assert_eq!(events[1].action_status.as_deref(), Some("dry_run"));
        assert_eq!(events[1].action_summary.as_deref(), Some("completa il task"));
    }

    fn set_state(conn: &Connection, pr_id: i64, state: &str) {
        let mut s = snap(&[]);
        s.state = state.into();
        apply_pr_fetch(conn, pr_id, &s, None, NOW).unwrap();
    }

    #[test]
    fn links_are_archived_when_every_pr_is_done() {
        let conn = db::memory();
        let main = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let rel = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 2)).unwrap();
        let link = create_link(&conn, main, &task("10"), NOW).unwrap();
        sync_related(&conn, main, &[rel], NOW).unwrap();

        set_state(&conn, main, "merged");
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty(), "related never fetched");
        set_state(&conn, rel, "open");
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty(), "related still open");

        set_state(&conn, rel, "closed");
        assert_eq!(archive_finished_links(&conn, NOW).unwrap(), vec![link]);
        assert!(list_links(&conn, false).unwrap().is_empty());
        assert_eq!(list_links(&conn, true).unwrap()[0].archived_at.as_deref(), Some(NOW));
        assert_eq!(count_archived(&conn).unwrap(), 1);
        assert!(prs_to_check(&conn).unwrap().is_empty(), "archived links are not polled");
        assert!(links_for_pr(&conn, main).unwrap().is_empty());

        // Restored by hand: stays out of the archive while nothing changes...
        restore_link(&conn, link).unwrap();
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty());
        assert_eq!(prs_to_check(&conn).unwrap().len(), 2);
        // ...until a PR reopens and then everything is done again.
        set_state(&conn, rel, "open");
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty());
        set_state(&conn, rel, "merged");
        assert_eq!(archive_finished_links(&conn, NOW).unwrap(), vec![link]);
    }

    #[test]
    fn paused_links_are_not_archived() {
        let conn = db::memory();
        let main = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let link = create_link(&conn, main, &task("10"), NOW).unwrap();
        set_state(&conn, main, "merged");
        set_link_active(&conn, link, false).unwrap();
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty());
        archive_link(&conn, link, NOW).unwrap();
        assert_eq!(count_archived(&conn).unwrap(), 1, "manual archive always works");
    }

    #[test]
    fn archive_follows_the_project_done_states() {
        use crate::projects::{save_project, save_state_rules, ProjectData, StateRule};
        use crate::refs::RepoRef;

        let conn = db::memory();
        let repo = RepoRef::new("acme", "api");
        let pid = save_project(
            &conn,
            None,
            &ProjectData { name: "App", main: &repo, subs: &[], asana_projects: &[] },
            NOW,
        )
        .unwrap();
        // Only merged is done: a closed PR keeps the link in progress.
        save_state_rules(
            &conn,
            pid,
            &[StateRule { state: "merged".into(), action: Action::Noop, archive: true }],
            NOW,
        )
        .unwrap();

        let main = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let link = create_link(&conn, main, &task("10"), NOW).unwrap();
        set_state(&conn, main, "closed");
        assert!(archive_finished_links(&conn, NOW).unwrap().is_empty());
        set_state(&conn, main, "merged");
        assert_eq!(archive_finished_links(&conn, NOW).unwrap(), vec![link]);
    }

    #[test]
    fn archived_links_with_a_pr() {
        let conn = db::memory();
        let a = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let b = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 2)).unwrap();
        let l1 = create_link(&conn, a, &task("10"), NOW).unwrap();
        let l2 = create_link(&conn, b, &task("11"), NOW).unwrap();
        sync_related(&conn, a, &[b], NOW).unwrap();
        assert!(archived_links_with_pr(&conn, b).unwrap().is_empty());
        archive_link(&conn, l1, NOW).unwrap();
        archive_link(&conn, l2, NOW).unwrap();
        assert_eq!(archived_links_with_pr(&conn, b).unwrap(), vec![l1, l2]);
        assert_eq!(archived_links_with_pr(&conn, a).unwrap(), vec![l1]);
    }

    #[test]
    fn edit_task_and_related() {
        let conn = db::memory();
        let main = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let body = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 2)).unwrap();
        let hand = upsert_pr_ref(&conn, &PrRef::new("acme", "lib", 3)).unwrap();
        let link = create_link(&conn, main, &task("10"), NOW).unwrap();
        sync_related(&conn, main, &[body], NOW).unwrap();

        // 1. task: pending actions follow, done ones stay.
        let ev = |v: &str| {
            insert_event(
                &conn,
                &NewEvent { link_id: link, pr_id: main, role: "main", kind: "label_added", value: v, previous: None },
                NOW,
            )
            .unwrap()
        };
        let (e1, e2) = (ev("a"), ev("b"));
        insert_action(&conn, e1, "10", &Action::Complete, false, NOW).unwrap();
        mark_action_done(&conn, 1, NOW).unwrap();
        insert_action(&conn, e2, "10", &Action::Reopen, false, NOW).unwrap();
        assert_eq!(change_link_task(&conn, link, &task("20")).unwrap(), 1);
        assert_eq!(get_link(&conn, link).unwrap().task.name, "Task 20");
        assert_eq!(pending_actions(&conn).unwrap()[0].task_gid, "20");
        let other = create_link(&conn, body, &task("30"), NOW).unwrap();
        assert!(change_link_task(&conn, other, &task("30")).is_ok(), "same task is fine");
        let dup = create_link(&conn, main, &task("40"), NOW).unwrap();
        assert!(change_link_task(&conn, dup, &task("20")).is_err(), "task already on this PR");
        delete_link(&conn, dup).unwrap();

        // 2. manual related: survives syncs.
        assert!(add_manual_related(&conn, link, main, NOW).is_err(), "main PR");
        assert!(add_manual_related(&conn, link, body, NOW).is_err(), "already there");
        add_manual_related(&conn, link, hand, NOW).unwrap();
        sync_related(&conn, main, &[body], NOW).unwrap();
        let sources: Vec<(i64, String)> =
            get_link(&conn, link).unwrap().related.into_iter().map(|r| (r.pr.id, r.source)).collect();
        assert_eq!(sources, vec![(hand, "manual".into()), (body, "body".into())]);

        // 3. removing a description PR excludes it; syncs don't bring it back.
        remove_related(&conn, link, body, NOW).unwrap();
        assert!(sync_related(&conn, main, &[body], NOW).unwrap().is_empty());
        let view = get_link(&conn, link).unwrap();
        assert_eq!(view.related.len(), 1);
        assert_eq!(view.excluded[0].id, body);

        // Restored: followed again, as a description PR.
        restore_excluded(&conn, link, body, NOW).unwrap();
        let view = get_link(&conn, link).unwrap();
        assert_eq!(view.related.len(), 2);
        assert!(view.excluded.is_empty());
        assert!(restore_excluded(&conn, link, body, NOW).is_err());

        // A manual one just goes, no exclusion.
        remove_related(&conn, link, hand, NOW).unwrap();
        assert!(get_link(&conn, link).unwrap().excluded.is_empty());
        assert!(remove_related(&conn, link, hand, NOW).is_err());
    }

    #[test]
    fn missing_task_flags_links_and_fails_its_pending_actions() {
        let conn = db::memory();
        let a = upsert_pr_ref(&conn, &PrRef::new("acme", "api", 1)).unwrap();
        let b = upsert_pr_ref(&conn, &PrRef::new("acme", "web", 2)).unwrap();
        // The same task on two PRs, another task elsewhere.
        let l1 = create_link(&conn, a, &task("10"), NOW).unwrap();
        let l2 = create_link(&conn, b, &task("10"), NOW).unwrap();
        let l3 = create_link(&conn, b, &task("11"), NOW).unwrap();
        let ev = |link: i64, pr: i64| {
            insert_event(
                &conn,
                &NewEvent { link_id: link, pr_id: pr, role: "main", kind: "label_added", value: "x", previous: None },
                NOW,
            )
            .unwrap()
        };
        insert_action(&conn, ev(l1, a), "10", &Action::Complete, false, NOW).unwrap();
        insert_action(&conn, ev(l2, b), "10", &Action::Reopen, false, NOW).unwrap();
        insert_action(&conn, ev(l3, b), "11", &Action::Complete, false, NOW).unwrap();

        assert_eq!(mark_task_missing(&conn, "10", NOW).unwrap(), (2, 2));
        assert_eq!(mark_task_missing(&conn, "10", NOW).unwrap(), (0, 0), "idempotent");
        let pending = pending_actions(&conn).unwrap();
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].task_gid, "11");
        assert!(get_link(&conn, l1).unwrap().task_missing_at.is_some());
        assert!(get_link(&conn, l3).unwrap().task_missing_at.is_none());
        assert!(links_for_pr(&conn, a).unwrap()[0].task_missing);

        clear_task_missing(&conn, l1).unwrap();
        assert!(get_link(&conn, l1).unwrap().task_missing_at.is_none());
        // Changing task clears the flag too.
        change_link_task(&conn, l2, &task("12")).unwrap();
        assert!(get_link(&conn, l2).unwrap().task_missing_at.is_none());
    }
}
