use crate::error::AppResult;
use rusqlite::Connection;
use std::path::Path;

/// Append-only: the user's database is already at the latest version, so a
/// schema change is always a new numbered entry, never an edit.
pub const MIGRATIONS: &[(i64, &str)] = &[(
    1,
    r#"
    CREATE TABLE config (
        key TEXT PRIMARY KEY,
        value TEXT NOT NULL
    );

    -- One row per pull request the app has ever looked at, main or related.
    -- A PR can be shared by several links (two tasks on the same PR, or a
    -- PR that is "main" for one task and "related" for another), so the
    -- label snapshot lives here and is diffed once per run.
    --
    -- labels: JSON [{name,color}]. NULL means "never fetched": there is no
    -- baseline yet, and the first fetch must not be reported as a burst of
    -- label_added events.
    -- state: effective state, one of draft|open|closed|merged.
    -- etag: from the last 200, sent back as If-None-Match. A 304 costs no
    -- rate limit and means nothing changed.
    CREATE TABLE prs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        owner TEXT NOT NULL COLLATE NOCASE,
        repo TEXT NOT NULL COLLATE NOCASE,
        number INTEGER NOT NULL,
        title TEXT,
        html_url TEXT,
        state TEXT,
        author TEXT,
        labels TEXT,
        etag TEXT,
        checked_at TEXT,
        error TEXT,
        UNIQUE (owner, repo, number)
    );

    -- The association the user makes by hand: one Asana task, one main PR.
    -- Task name and permalink are denormalised so the list renders without
    -- calling Asana.
    CREATE TABLE links (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        pr_id INTEGER NOT NULL REFERENCES prs(id),
        asana_task_gid TEXT NOT NULL,
        asana_task_name TEXT NOT NULL,
        asana_permalink TEXT,
        active INTEGER NOT NULL DEFAULT 1,
        created_at TEXT NOT NULL,
        UNIQUE (pr_id, asana_task_gid)
    );
    CREATE INDEX idx_links_pr ON links(pr_id);

    -- PRs attached to a link besides its main one. source='body' rows are
    -- rewritten from the main PR's description on every fresh fetch;
    -- 'manual' rows (added by hand, not yet in the UI) are never touched by
    -- that sync.
    CREATE TABLE link_related (
        link_id INTEGER NOT NULL REFERENCES links(id) ON DELETE CASCADE,
        pr_id INTEGER NOT NULL REFERENCES prs(id),
        source TEXT NOT NULL CHECK (source IN ('body','manual')),
        created_at TEXT NOT NULL,
        PRIMARY KEY (link_id, pr_id)
    );
    CREATE INDEX idx_link_related_pr ON link_related(pr_id);

    -- What the poller saw change, one row per (link, change). Per link and
    -- not per PR because that is the unit the Asana-side actions will act
    -- on: the same label on a shared PR updates two different tasks.
    CREATE TABLE events (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at TEXT NOT NULL,
        link_id INTEGER REFERENCES links(id) ON DELETE SET NULL,
        pr_id INTEGER NOT NULL REFERENCES prs(id),
        role TEXT NOT NULL CHECK (role IN ('main','related')),
        kind TEXT NOT NULL CHECK (kind IN
            ('label_added','label_removed','state_changed','related_added','related_removed')),
        value TEXT NOT NULL,
        previous TEXT
    );
    CREATE INDEX idx_events_link ON events(link_id, id);

    INSERT INTO config (key, value) VALUES
        ('poll_enabled', 'true'),
        ('poll_minutes', '10');
    "#,
), (
    2,
    r#"
    -- A "progetto" groups the repos whose PRs follow the same rules: the
    -- main repo and its submodules. A repo belongs to one project at most
    -- (primary key on owner/repo), so finding the rules for a PR is a
    -- lookup, never a choice. The Asana project is where sections and
    -- custom fields for the actions come from.
    CREATE TABLE projects (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        name TEXT NOT NULL,
        asana_project_gid TEXT,
        asana_project_name TEXT,
        created_at TEXT NOT NULL
    );

    CREATE TABLE project_repos (
        project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        owner TEXT NOT NULL COLLATE NOCASE,
        repo TEXT NOT NULL COLLATE NOCASE,
        is_main INTEGER NOT NULL DEFAULT 0,
        position INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (owner, repo)
    );
    CREATE INDEX idx_project_repos_project ON project_repos(project_id, position);

    -- Cache of each repo's labels as GitHub lists them, rewritten on every
    -- sync. Kept per repo and not per project so that editing a project's
    -- repo list doesn't throw away what was downloaded.
    CREATE TABLE repo_labels (
        owner TEXT NOT NULL COLLATE NOCASE,
        repo TEXT NOT NULL COLLATE NOCASE,
        name TEXT NOT NULL COLLATE NOCASE,
        color TEXT,
        description TEXT,
        PRIMARY KEY (owner, repo, name)
    );

    CREATE TABLE repo_label_sync (
        owner TEXT NOT NULL COLLATE NOCASE,
        repo TEXT NOT NULL COLLATE NOCASE,
        synced_at TEXT,
        error TEXT,
        PRIMARY KEY (owner, repo)
    );

    -- What happens when a label appears on / disappears from a PR of the
    -- project. No row means noop, so only real actions are stored.
    -- action: JSON of rules::Action.
    CREATE TABLE label_rules (
        project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        label TEXT NOT NULL COLLATE NOCASE,
        on_change TEXT NOT NULL CHECK (on_change IN ('added','removed')),
        action TEXT NOT NULL,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (project_id, label, on_change)
    );

    -- The Asana action an event produced, at most one per event: the UNIQUE
    -- on event_id is what keeps a repeated run from commenting twice.
    -- action is stored already resolved (template rendered), so what runs
    -- is exactly what Attività showed. dry_run rows are never executed;
    -- pending rows are retried until done or out of attempts (failed).
    CREATE TABLE actions (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        event_id INTEGER NOT NULL UNIQUE REFERENCES events(id) ON DELETE CASCADE,
        task_gid TEXT NOT NULL,
        action TEXT NOT NULL,
        summary TEXT NOT NULL,
        status TEXT NOT NULL CHECK (status IN ('dry_run','pending','done','failed')),
        attempts INTEGER NOT NULL DEFAULT 0,
        error TEXT,
        created_at TEXT NOT NULL,
        done_at TEXT
    );
    CREATE INDEX idx_actions_status ON actions(status, id);

    INSERT INTO config (key, value) VALUES ('dry_run', 'true');
    "#,
), (
    3,
    r#"
    -- A link whose PRs are all merged or closed has done its job: it moves
    -- to the archive and stops being polled. archive_hold is set when the
    -- user restores a link by hand, so the next run doesn't archive it
    -- straight back; it clears itself as soon as one of the link's PRs is
    -- open again.
    ALTER TABLE links ADD COLUMN archived_at TEXT;
    ALTER TABLE links ADD COLUMN archive_hold INTEGER NOT NULL DEFAULT 0;
    CREATE INDEX idx_links_archived ON links(archived_at);
    "#,
), (
    4,
    r#"
    -- What happens when a PR of the project enters a GitHub state (draft,
    -- open = ready for review or reopened, closed without merge, merged).
    -- action: JSON of rules::Action, as for labels.
    -- archive: the state counts as "done" for archiving: a link goes to the
    -- archive when every one of its PRs is in such a state.
    -- No row = noop and not done.
    CREATE TABLE state_rules (
        project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        state TEXT NOT NULL CHECK (state IN ('draft','open','closed','merged')),
        action TEXT NOT NULL,
        archive INTEGER NOT NULL DEFAULT 0,
        updated_at TEXT NOT NULL,
        PRIMARY KEY (project_id, state)
    );

    -- Existing projects keep the behaviour they had: merged or closed = done.
    INSERT INTO state_rules (project_id, state, action, archive, updated_at)
        SELECT p.id, s.state, '{"type":"noop"}', 1, datetime('now')
        FROM projects p, (SELECT 'merged' AS state UNION ALL SELECT 'closed') s;
    "#,
), (
    5,
    r#"
    -- Technical log (applog.rs). Trimmed together with events after
    -- retention_days.
    CREATE TABLE logs (
        id INTEGER PRIMARY KEY AUTOINCREMENT,
        at TEXT NOT NULL,
        level TEXT NOT NULL CHECK (level IN ('info','warn','error')),
        source TEXT NOT NULL,
        message TEXT NOT NULL
    );
    CREATE INDEX idx_logs_at ON logs(at);
    CREATE INDEX idx_events_at ON events(at);

    INSERT INTO config (key, value) VALUES ('retention_days', '30');
    "#,
), (
    6,
    r#"
    -- PRs the user removed from a link although its main PR's description
    -- cites them. sync_related skips these, otherwise the next read of the
    -- description would bring them straight back.
    CREATE TABLE link_related_excluded (
        link_id INTEGER NOT NULL REFERENCES links(id) ON DELETE CASCADE,
        pr_id INTEGER NOT NULL REFERENCES prs(id),
        created_at TEXT NOT NULL,
        PRIMARY KEY (link_id, pr_id)
    );
    "#,
), (
    7,
    r#"
    -- An app project spans several Asana projects (one task may live in
    -- any of them), so the single association on projects becomes a list,
    -- and each link says which Asana project its task is followed in:
    -- that is where "Sposta in sezione" picks its section.
    CREATE TABLE project_asana_projects (
        project_id INTEGER NOT NULL REFERENCES projects(id) ON DELETE CASCADE,
        asana_project_gid TEXT NOT NULL,
        asana_project_name TEXT NOT NULL,
        position INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (project_id, asana_project_gid)
    );
    INSERT INTO project_asana_projects (project_id, asana_project_gid, asana_project_name, position)
        SELECT id, asana_project_gid, COALESCE(asana_project_name, ''), 0
        FROM projects WHERE asana_project_gid IS NOT NULL;
    ALTER TABLE projects DROP COLUMN asana_project_gid;
    ALTER TABLE projects DROP COLUMN asana_project_name;

    ALTER TABLE links ADD COLUMN asana_project_gid TEXT;
    ALTER TABLE links ADD COLUMN asana_project_name TEXT;

    -- A single-section rule can't say which project it is for: such rules
    -- (none existed when this shipped) fall back to noop.
    DELETE FROM label_rules WHERE action LIKE '%"type":"move_section"%';
    UPDATE state_rules SET action = '{"type":"noop"}' WHERE action LIKE '%"type":"move_section"%';
    "#,
), (
    8,
    r#"
    -- Set when Asana itself confirmed the link's task no longer exists
    -- (404 with Asana's own error body on GET /tasks/{gid}). While set,
    -- actions for the link are recorded as failed instead of being sent.
    ALTER TABLE links ADD COLUMN task_missing_at TEXT;
    "#,
)];

pub fn open(path: &Path) -> AppResult<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let conn = Connection::open(path)?;
    conn.pragma_update(None, "journal_mode", "WAL")?;
    conn.pragma_update(None, "foreign_keys", "ON")?;
    run_migrations(&conn)?;
    Ok(conn)
}

#[cfg(test)]
pub fn memory() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    conn.pragma_update(None, "foreign_keys", "ON").unwrap();
    run_migrations(&conn).unwrap();
    conn
}

pub fn run_migrations(conn: &Connection) -> AppResult<()> {
    conn.execute(
        "CREATE TABLE IF NOT EXISTS schema_migrations (
            version INTEGER PRIMARY KEY,
            applied_at TEXT NOT NULL
        )",
        [],
    )?;

    let current = schema_version(conn)?;
    for (version, sql) in MIGRATIONS {
        if *version > current {
            let tx = conn.unchecked_transaction()?;
            tx.execute_batch(sql)?;
            tx.execute(
                "INSERT INTO schema_migrations (version, applied_at) VALUES (?1, datetime('now'))",
                [version],
            )?;
            tx.commit()?;
        }
    }
    Ok(())
}

pub fn schema_version(conn: &Connection) -> AppResult<i64> {
    let v = conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )?;
    Ok(v)
}
