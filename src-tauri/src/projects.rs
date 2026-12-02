//! SQL for projects (main repo + sub repos + Asana projects), the cached
//! GitHub labels of their repos, and the per-label rules.

use crate::asana::types::AsanaRef;
use crate::error::{AppError, AppResult};
use crate::refs::RepoRef;
use crate::rules::Action;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize)]
pub struct RepoRow {
    pub owner: String,
    pub repo: String,
    pub is_main: bool,
    pub labels_synced_at: Option<String>,
    pub labels_error: Option<String>,
    pub label_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ProjectRow {
    pub id: i64,
    pub name: String,
    /// The Asana projects the project's tasks live in. A link picks one.
    pub asana_projects: Vec<AsanaRef>,
    pub repos: Vec<RepoRow>,
}

impl ProjectRow {
    pub fn repo_refs(&self) -> Vec<RepoRef> {
        self.repos.iter().map(|r| RepoRef::new(&r.owner, &r.repo)).collect()
    }
}

pub struct ProjectData<'a> {
    pub name: &'a str,
    pub main: &'a RepoRef,
    pub subs: &'a [RepoRef],
    pub asana_projects: &'a [AsanaRef],
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ProjectLabel {
    pub name: String,
    pub color: Option<String>,
    pub description: Option<String>,
    /// `owner/repo` of every project repo that has it.
    pub repos: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Rule {
    pub label: String,
    /// "added" | "removed"
    pub on: String,
    pub action: Action,
}

pub const STATES: [&str; 4] = ["draft", "open", "closed", "merged"];

/// States that count as done when a PR's repo is in no project: the rule
/// the archive had before it was configurable.
pub const DEFAULT_DONE_STATES: [&str; 2] = ["merged", "closed"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StateRule {
    /// draft | open | closed | merged
    pub state: String,
    pub action: Action,
    /// The state counts as done for archiving.
    pub archive: bool,
}

/// Labels as GitHub lists them for one repo.
pub struct RemoteLabel {
    pub name: String,
    pub color: Option<String>,
    pub description: Option<String>,
}

// --------------------------------------------------------------- projects

fn repos_of(conn: &Connection, project_id: i64) -> AppResult<Vec<RepoRow>> {
    let mut stmt = conn.prepare(
        "SELECT pr.owner, pr.repo, pr.is_main, s.synced_at, s.error,
                (SELECT COUNT(*) FROM repo_labels rl WHERE rl.owner = pr.owner AND rl.repo = pr.repo)
         FROM project_repos pr
         LEFT JOIN repo_label_sync s ON s.owner = pr.owner AND s.repo = pr.repo
         WHERE pr.project_id = ?1
         ORDER BY pr.position",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok(RepoRow {
                owner: r.get(0)?,
                repo: r.get(1)?,
                is_main: r.get(2)?,
                labels_synced_at: r.get(3)?,
                labels_error: r.get(4)?,
                label_count: r.get(5)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn asana_projects_of(conn: &Connection, project_id: i64) -> AppResult<Vec<AsanaRef>> {
    let mut stmt = conn.prepare(
        "SELECT asana_project_gid, asana_project_name FROM project_asana_projects
         WHERE project_id = ?1 ORDER BY position",
    )?;
    let rows = stmt
        .query_map([project_id], |r| Ok(AsanaRef { gid: r.get(0)?, name: r.get(1)? }))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub fn get_project(conn: &Connection, id: i64) -> AppResult<ProjectRow> {
    let name = conn.query_row("SELECT name FROM projects WHERE id = ?1", [id], |r| r.get(0))?;
    Ok(ProjectRow {
        id,
        name,
        asana_projects: asana_projects_of(conn, id)?,
        repos: repos_of(conn, id)?,
    })
}

pub fn list_projects(conn: &Connection) -> AppResult<Vec<ProjectRow>> {
    let ids: Vec<i64> = {
        let mut stmt = conn.prepare("SELECT id FROM projects ORDER BY name COLLATE NOCASE, id")?;
        let rows = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
        rows
    };
    ids.into_iter().map(|id| get_project(conn, id)).collect()
}

/// Creates (`id` None) or updates a project and replaces its repo list.
pub fn save_project(
    conn: &Connection,
    id: Option<i64>,
    data: &ProjectData,
    now: &str,
) -> AppResult<i64> {
    if data.name.trim().is_empty() {
        return Err(AppError::msg("il progetto deve avere un nome"));
    }
    let mut repos: Vec<&RepoRef> = vec![data.main];
    for r in data.subs {
        if !repos.iter().any(|x| x.same_as(r)) {
            repos.push(r);
        }
    }

    let tx = conn.unchecked_transaction()?;
    let id = match id {
        Some(id) => {
            let n = tx.execute(
                "UPDATE projects SET name = ?2 WHERE id = ?1",
                params![id, data.name.trim()],
            )?;
            if n == 0 {
                return Err(AppError::msg("progetto non trovato"));
            }
            id
        }
        None => {
            tx.execute(
                "INSERT INTO projects (name, created_at) VALUES (?1, ?2)",
                params![data.name.trim(), now],
            )?;
            let id = tx.last_insert_rowid();
            for state in DEFAULT_DONE_STATES {
                tx.execute(
                    "INSERT INTO state_rules (project_id, state, action, archive, updated_at)
                     VALUES (?1, ?2, ?3, 1, ?4)",
                    params![id, state, serde_json::to_string(&Action::Noop)?, now],
                )?;
            }
            id
        }
    };

    tx.execute("DELETE FROM project_asana_projects WHERE project_id = ?1", [id])?;
    let mut seen: Vec<&str> = Vec::new();
    for a in data.asana_projects {
        if seen.contains(&a.gid.as_str()) {
            continue;
        }
        seen.push(&a.gid);
        tx.execute(
            "INSERT INTO project_asana_projects (project_id, asana_project_gid, asana_project_name, position)
             VALUES (?1, ?2, ?3, ?4)",
            params![id, a.gid, a.name, seen.len() as i64],
        )?;
    }

    tx.execute("DELETE FROM project_repos WHERE project_id = ?1", [id])?;
    for (pos, r) in repos.iter().enumerate() {
        let taken: Option<String> = tx
            .query_row(
                "SELECT p.name FROM project_repos pr JOIN projects p ON p.id = pr.project_id
                 WHERE pr.owner = ?1 AND pr.repo = ?2",
                params![r.owner, r.repo],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(other) = taken {
            return Err(AppError::msg(format!("il repo {r} fa già parte del progetto «{other}»")));
        }
        tx.execute(
            "INSERT INTO project_repos (project_id, owner, repo, is_main, position)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, r.owner, r.repo, pos == 0, pos as i64],
        )?;
    }
    tx.commit()?;
    Ok(id)
}

pub fn delete_project(conn: &Connection, id: i64) -> AppResult<()> {
    conn.execute("DELETE FROM projects WHERE id = ?1", [id])?;
    Ok(())
}

/// The project a repo belongs to, if any: (id, name).
pub fn project_for_repo(conn: &Connection, owner: &str, repo: &str) -> AppResult<Option<(i64, String)>> {
    Ok(conn
        .query_row(
            "SELECT p.id, p.name FROM project_repos pr JOIN projects p ON p.id = pr.project_id
             WHERE pr.owner = ?1 AND pr.repo = ?2",
            params![owner, repo],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?)
}

// ----------------------------------------------------------------- labels

pub fn replace_repo_labels(
    conn: &Connection,
    repo: &RepoRef,
    labels: &[RemoteLabel],
    now: &str,
) -> AppResult<()> {
    let tx = conn.unchecked_transaction()?;
    tx.execute(
        "DELETE FROM repo_labels WHERE owner = ?1 AND repo = ?2",
        params![repo.owner, repo.repo],
    )?;
    for l in labels {
        tx.execute(
            "INSERT OR REPLACE INTO repo_labels (owner, repo, name, color, description)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![repo.owner, repo.repo, l.name, l.color, l.description],
        )?;
    }
    tx.execute(
        "INSERT INTO repo_label_sync (owner, repo, synced_at, error) VALUES (?1, ?2, ?3, NULL)
         ON CONFLICT(owner, repo) DO UPDATE SET synced_at = excluded.synced_at, error = NULL",
        params![repo.owner, repo.repo, now],
    )?;
    tx.commit()?;
    Ok(())
}

/// Keeps the labels downloaded last time: a failed sync is not "no labels".
pub fn set_repo_labels_error(conn: &Connection, repo: &RepoRef, error: &str) -> AppResult<()> {
    conn.execute(
        "INSERT INTO repo_label_sync (owner, repo, error) VALUES (?1, ?2, ?3)
         ON CONFLICT(owner, repo) DO UPDATE SET error = excluded.error",
        params![repo.owner, repo.repo, error],
    )?;
    Ok(())
}

/// Union of the labels of every repo in the project, by name: the same
/// `ready-for-qa` in the main repo and in two submodules is one rule.
pub fn project_labels(conn: &Connection, project_id: i64) -> AppResult<Vec<ProjectLabel>> {
    let mut stmt = conn.prepare(
        "SELECT rl.name, rl.color, rl.description, pr.owner || '/' || pr.repo
         FROM repo_labels rl
         JOIN project_repos pr ON pr.owner = rl.owner AND pr.repo = rl.repo
         WHERE pr.project_id = ?1
         ORDER BY rl.name COLLATE NOCASE, pr.position",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;

    let mut out: Vec<ProjectLabel> = Vec::new();
    for (name, color, description, repo) in rows {
        match out.last_mut() {
            Some(last) if last.name.eq_ignore_ascii_case(&name) => {
                last.repos.push(repo);
                if last.description.is_none() {
                    last.description = description;
                }
            }
            _ => out.push(ProjectLabel { name, color, description, repos: vec![repo] }),
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------ rules

/// A rule's action against the project's Asana projects: sections and
/// fields need at least one, and a section target must be for one of them.
fn check_action(action: &Action, asana: &[AsanaRef]) -> Result<(), String> {
    action.validate()?;
    if action.needs_asana_project() && asana.is_empty() {
        return Err("per sezioni e campi il progetto deve avere almeno un progetto Asana".into());
    }
    if let Action::MoveSection { sections } = action {
        for t in sections {
            if !asana.iter().any(|a| a.gid == t.project_gid) {
                return Err(format!(
                    "la sezione «{}» è di «{}», che non è tra i progetti Asana del progetto",
                    t.section_name, t.project_name
                ));
            }
        }
    }
    Ok(())
}

pub fn list_rules(conn: &Connection, project_id: i64) -> AppResult<Vec<Rule>> {
    let mut stmt = conn.prepare(
        "SELECT label, on_change, action FROM label_rules WHERE project_id = ?1
         ORDER BY label COLLATE NOCASE, on_change",
    )?;
    let rows = stmt
        .query_map([project_id], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    rows.into_iter()
        .map(|(label, on, action)| Ok(Rule { label, on, action: serde_json::from_str(&action)? }))
        .collect()
}

/// Replaces every rule of the project. Noop rules are not stored: a
/// missing rule already means noop.
pub fn save_rules(conn: &Connection, project_id: i64, rules: &[Rule], now: &str) -> AppResult<()> {
    let asana = asana_projects_of(conn, project_id)?;
    for r in rules {
        if r.on != "added" && r.on != "removed" {
            return Err(AppError::msg(format!("evento non valido: {}", r.on)));
        }
        check_action(&r.action, &asana).map_err(|e| AppError::msg(format!("«{}»: {e}", r.label)))?;
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM label_rules WHERE project_id = ?1", [project_id])?;
    for r in rules.iter().filter(|r| !r.action.is_noop()) {
        tx.execute(
            "INSERT OR REPLACE INTO label_rules (project_id, label, on_change, action, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project_id, r.label, r.on, serde_json::to_string(&r.action)?, now],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn find_rule(conn: &Connection, project_id: i64, label: &str, on: &str) -> AppResult<Option<Action>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT action FROM label_rules WHERE project_id = ?1 AND label = ?2 AND on_change = ?3",
            params![project_id, label, on],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match raw {
        Some(s) => Some(serde_json::from_str(&s)?),
        None => None,
    })
}

// ------------------------------------------------------------ state rules

/// One entry per GitHub state, always all four, in lifecycle order.
pub fn list_state_rules(conn: &Connection, project_id: i64) -> AppResult<Vec<StateRule>> {
    let mut out = Vec::new();
    for state in STATES {
        let row: Option<(String, bool)> = conn
            .query_row(
                "SELECT action, archive FROM state_rules WHERE project_id = ?1 AND state = ?2",
                params![project_id, state],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        out.push(match row {
            Some((action, archive)) => {
                StateRule { state: state.into(), action: serde_json::from_str(&action)?, archive }
            }
            None => StateRule { state: state.into(), action: Action::Noop, archive: false },
        });
    }
    Ok(out)
}

pub fn save_state_rules(
    conn: &Connection,
    project_id: i64,
    rules: &[StateRule],
    now: &str,
) -> AppResult<()> {
    let asana = asana_projects_of(conn, project_id)?;
    for r in rules {
        if !STATES.contains(&r.state.as_str()) {
            return Err(AppError::msg(format!("stato non valido: {}", r.state)));
        }
        check_action(&r.action, &asana).map_err(|e| AppError::msg(format!("stato {}: {e}", r.state)))?;
    }

    let tx = conn.unchecked_transaction()?;
    tx.execute("DELETE FROM state_rules WHERE project_id = ?1", [project_id])?;
    for r in rules.iter().filter(|r| r.archive || !r.action.is_noop()) {
        tx.execute(
            "INSERT OR REPLACE INTO state_rules (project_id, state, action, archive, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![project_id, r.state, serde_json::to_string(&r.action)?, r.archive, now],
        )?;
    }
    tx.commit()?;
    Ok(())
}

pub fn find_state_rule(conn: &Connection, project_id: i64, state: &str) -> AppResult<Option<Action>> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT action FROM state_rules WHERE project_id = ?1 AND state = ?2",
            params![project_id, state],
            |r| r.get(0),
        )
        .optional()?;
    Ok(match raw {
        Some(s) => Some(serde_json::from_str(&s)?),
        None => None,
    })
}

/// States that count as done for PRs of this repo: the project's choice,
/// or DEFAULT_DONE_STATES when the repo is in no project.
pub fn done_states(conn: &Connection, owner: &str, repo: &str) -> AppResult<Vec<String>> {
    let Some((project_id, _)) = project_for_repo(conn, owner, repo)? else {
        return Ok(DEFAULT_DONE_STATES.iter().map(|s| s.to_string()).collect());
    };
    let mut stmt =
        conn.prepare("SELECT state FROM state_rules WHERE project_id = ?1 AND archive = 1")?;
    let rows = stmt.query_map([project_id], |r| r.get(0))?.collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db;

    const NOW: &str = "2026-12-02T10:00:00Z";

    fn label(name: &str) -> RemoteLabel {
        RemoteLabel { name: name.into(), color: Some("00ff00".into()), description: None }
    }

    fn aref(gid: &str, name: &str) -> AsanaRef {
        AsanaRef { gid: gid.into(), name: name.into() }
    }

    fn project(conn: &Connection, name: &str, main: &RepoRef, subs: &[RepoRef], asana: bool) -> AppResult<i64> {
        let ap = if asana { vec![aref("55", "Dev"), aref("66", "Ops"), aref("55", "Dev")] } else { vec![] };
        save_project(conn, None, &ProjectData { name, main, subs, asana_projects: &ap }, NOW)
    }

    #[test]
    fn save_and_lookup_projects() {
        let conn = db::memory();
        let app = RepoRef::new("acme", "app");
        let lib = RepoRef::new("acme", "lib");
        let id = project(&conn, "App", &app, &[lib.clone(), RepoRef::new("ACME", "LIB")], true).unwrap();

        let p = get_project(&conn, id).unwrap();
        assert_eq!(p.repos.len(), 2, "duplicate sub repo collapsed");
        assert!(p.repos[0].is_main);
        let names: Vec<&str> = p.asana_projects.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, vec!["Dev", "Ops"], "in order, duplicates dropped");
        assert_eq!(project_for_repo(&conn, "Acme", "Lib").unwrap(), Some((id, "App".into())));
        assert_eq!(project_for_repo(&conn, "acme", "other").unwrap(), None);

        let err = project(&conn, "Altro", &RepoRef::new("x", "y"), &[lib], false).unwrap_err();
        assert!(err.to_string().contains("fa già parte"), "{err}");
        assert_eq!(list_projects(&conn).unwrap().len(), 1, "failed save rolled back");

        // Update: drop the sub repo, detach Asana.
        save_project(&conn, Some(id), &ProjectData { name: "App 2", main: &app, subs: &[], asana_projects: &[] }, NOW)
            .unwrap();
        let p = get_project(&conn, id).unwrap();
        assert_eq!((p.name.as_str(), p.repos.len(), p.asana_projects.len()), ("App 2", 1, 0));

        delete_project(&conn, id).unwrap();
        assert!(project_for_repo(&conn, "acme", "app").unwrap().is_none());
    }

    #[test]
    fn labels_are_merged_across_repos() {
        let conn = db::memory();
        let app = RepoRef::new("acme", "app");
        let lib = RepoRef::new("acme", "lib");
        let id = project(&conn, "App", &app, std::slice::from_ref(&lib), false).unwrap();

        replace_repo_labels(&conn, &app, &[label("qa"), label("wip")], NOW).unwrap();
        replace_repo_labels(&conn, &lib, &[label("QA"), label("backend")], NOW).unwrap();
        set_repo_labels_error(&conn, &lib, "404").unwrap();

        let labels = project_labels(&conn, id).unwrap();
        let names: Vec<&str> = labels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, vec!["backend", "qa", "wip"]);
        assert_eq!(labels[1].repos, vec!["acme/app", "acme/lib"]);

        let p = get_project(&conn, id).unwrap();
        assert_eq!(p.repos[0].label_count, 2);
        assert_eq!(p.repos[1].labels_error.as_deref(), Some("404"));
        assert!(p.repos[1].labels_synced_at.is_some(), "last good sync kept");

        replace_repo_labels(&conn, &app, &[label("qa")], NOW).unwrap();
        assert_eq!(get_project(&conn, id).unwrap().repos[0].label_count, 1);
    }

    #[test]
    fn rules_roundtrip_and_validation() {
        let conn = db::memory();
        let id = project(&conn, "App", &RepoRef::new("acme", "app"), &[], false).unwrap();

        let rules = vec![
            Rule { label: "qa".into(), on: "added".into(), action: Action::Comment { text: "in QA".into() } },
            Rule { label: "qa".into(), on: "removed".into(), action: Action::Noop },
            Rule { label: "done".into(), on: "added".into(), action: Action::Complete },
        ];
        save_rules(&conn, id, &rules, NOW).unwrap();
        assert_eq!(list_rules(&conn, id).unwrap().len(), 2, "noop not stored");
        assert_eq!(find_rule(&conn, id, "QA", "added").unwrap(), Some(Action::Comment { text: "in QA".into() }));
        assert_eq!(find_rule(&conn, id, "qa", "removed").unwrap(), None);

        let mv = |project: &str| Rule {
            label: "qa".into(),
            on: "added".into(),
            action: Action::MoveSection {
                sections: vec![crate::rules::SectionTarget {
                    project_gid: project.into(),
                    project_name: "P".into(),
                    section_gid: "1".into(),
                    section_name: "QA".into(),
                }],
            },
        };
        assert!(save_rules(&conn, id, &[mv("55")], NOW).is_err(), "no Asana project");
        assert_eq!(list_rules(&conn, id).unwrap().len(), 2, "rejected save leaves rules alone");

        let with_asana = project(&conn, "Asana", &RepoRef::new("acme", "x"), &[], true).unwrap();
        save_rules(&conn, with_asana, &[mv("66")], NOW).unwrap();
        assert!(save_rules(&conn, with_asana, &[mv("77")], NOW).is_err(), "section of a foreign project");

        let bad = vec![Rule { label: "x".into(), on: "changed".into(), action: Action::Complete }];
        assert!(save_rules(&conn, id, &bad, NOW).is_err());
    }

    #[test]
    fn state_rules_defaults_and_roundtrip() {
        let conn = db::memory();
        let id = project(&conn, "App", &RepoRef::new("acme", "app"), &[], false).unwrap();

        let rules = list_state_rules(&conn, id).unwrap();
        let states: Vec<&str> = rules.iter().map(|r| r.state.as_str()).collect();
        assert_eq!(states, STATES);
        let archive: Vec<bool> = rules.iter().map(|r| r.archive).collect();
        assert_eq!(archive, vec![false, false, true, true], "new projects: merged and closed are done");
        assert_eq!(done_states(&conn, "acme", "app").unwrap(), vec!["closed", "merged"]);
        assert_eq!(done_states(&conn, "acme", "other").unwrap(), vec!["merged", "closed"]);

        save_state_rules(
            &conn,
            id,
            &[
                StateRule { state: "merged".into(), action: Action::Complete, archive: true },
                StateRule { state: "closed".into(), action: Action::Noop, archive: false },
                StateRule { state: "open".into(), action: Action::Comment { text: "{stato}".into() }, archive: false },
            ],
            NOW,
        )
        .unwrap();
        assert_eq!(done_states(&conn, "acme", "app").unwrap(), vec!["merged"]);
        assert_eq!(find_state_rule(&conn, id, "merged").unwrap(), Some(Action::Complete));
        assert_eq!(find_state_rule(&conn, id, "closed").unwrap(), None);
        assert!(!list_state_rules(&conn, id).unwrap()[2].archive);

        let bad = [StateRule { state: "approved".into(), action: Action::Noop, archive: true }];
        assert!(save_state_rules(&conn, id, &bad, NOW).is_err());
    }
}
