import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { toast } from "../lib/toast";
import type { AppStatus, AsanaWorkspace, Backend, Project } from "../lib/types";
import { ProjectEditor } from "./ProjectEditor";

const PRESETS = [1, 2, 5, 10, 15, 30, 60];

function BackendNote({ backend }: { backend: Backend }) {
  if (backend === "keyring") return <span className="muted small">salvato nel portachiavi di sistema</span>;
  if (backend === "database")
    return (
      <span className="warn small">
        portachiavi di sistema non disponibile: il token è salvato in chiaro nel database dell'app
      </span>
    );
  return null;
}

function TokenForm({
  placeholder,
  onSave,
}: {
  placeholder: string;
  onSave: (token: string) => Promise<unknown>;
}) {
  const [value, setValue] = useState("");
  const [busy, setBusy] = useState(false);
  const save = async () => {
    setBusy(true);
    try {
      await onSave(value);
      setValue("");
    } finally {
      setBusy(false);
    }
  };
  return (
    <div className="row">
      <input
        type="password"
        value={value}
        onChange={(e) => setValue(e.target.value)}
        onKeyDown={(e) => e.key === "Enter" && value.trim() && save()}
        placeholder={placeholder}
        disabled={busy}
      />
      <button className="primary" onClick={save} disabled={busy || !value.trim()}>
        {busy ? "Verifico…" : "Verifica e salva"}
      </button>
    </div>
  );
}

export function Settings({ status, onChanged }: { status: AppStatus; onChanged: () => void }) {
  const [editing, setEditing] = useState<Project | "new" | null>(null);
  const run = async <T,>(fn: () => Promise<T>, ok?: (r: T) => string) => {
    try {
      const r = await fn();
      if (ok) toast("success", ok(r));
      onChanged();
    } catch (e) {
      toast("error", String(e), 6000);
    }
  };

  if (editing) {
    return (
      <ProjectEditor
        project={editing === "new" ? null : editing}
        onClose={() => setEditing(null)}
      />
    );
  }

  return (
    <div className="view settings">
      <ProjectList onEdit={setEditing} ready={status.github.connected} />

      <section className="panel">
        <h3>GitHub</h3>
        {status.github.connected ? (
          <div className="row">
            <span>
              Connesso come <strong>{status.github.identity ?? "?"}</strong>
            </span>
            <BackendNote backend={status.github.backend} />
            <span className="spacer" />
            <button className="ghost" onClick={() => run(api.clearGithubToken)}>
              Disconnetti
            </button>
          </div>
        ) : (
          <p className="muted small">
            Serve un token con accesso alle pull request dei repository da seguire: fine-grained con{" "}
            <em>Pull requests: read</em> (<em>write</em> per riaprire le PR chiuse dall'app) e{" "}
            <em>Metadata: read</em>, oppure classic con scope <code>repo</code>.
          </p>
        )}
        <TokenForm
          placeholder={status.github.connected ? "Sostituisci il token" : "ghp_… / github_pat_…"}
          onSave={(t) => run(() => api.setGithubToken(t), (login) => `GitHub: connesso come ${login}`)}
        />
        <div className="row">
          <button
            className="ghost"
            onClick={() =>
              run(api.importGithubTokenFromGh, (login) => `Token importato da gh: ${login}`)
            }
          >
            Usa il token della GitHub CLI (gh)
          </button>
        </div>
      </section>

      <section className="panel">
        <h3>Asana</h3>
        {status.asana.connected ? (
          <div className="row">
            <span>
              Connesso come <strong>{status.asana.identity ?? "?"}</strong>
            </span>
            <BackendNote backend={status.asana.backend} />
            <span className="spacer" />
            <button className="ghost" onClick={() => run(api.clearAsanaToken)}>
              Disconnetti
            </button>
          </div>
        ) : (
          <p className="muted small">
            Personal Access Token da Asana → Impostazioni → App → Console sviluppatori.
          </p>
        )}
        <TokenForm
          placeholder={status.asana.connected ? "Sostituisci il token" : "Personal Access Token"}
          onSave={(t) => run(() => api.setAsanaToken(t), (name) => `Asana: connesso come ${name}`)}
        />
        {status.asana.connected && (
          <WorkspacePicker current={status.asana_workspace?.gid ?? null} onChanged={onChanged} />
        )}
      </section>

      <PollSettings status={status} onChanged={onChanged} />

      <section className="panel">
        <h3>Info</h3>
        <div className="kv small">
          <span className="muted">Versione</span>
          <span>{status.version}</span>
          <span className="muted">Database</span>
          <span className="mono">{status.db_path}</span>
        </div>
      </section>
    </div>
  );
}

function ProjectList({ onEdit, ready }: { onEdit: (p: Project | "new") => void; ready: boolean }) {
  const [projects, setProjects] = useState<Project[] | null>(null);

  useEffect(() => {
    api
      .listProjects()
      .then(setProjects)
      .catch((e) => toast("error", String(e)));
  }, []);

  return (
    <section className="panel">
      <h3>Progetti</h3>
      {projects === null ? (
        <p className="muted small">Caricamento…</p>
      ) : projects.length === 0 ? (
        <p className="muted small">
          Un progetto raggruppa il repo principale e i suoi sub repo, ne scarica le label da GitHub
          e definisce cosa fare in Asana quando una label compare o sparisce.
        </p>
      ) : (
        <div className="project-list">
          {projects.map((p) => (
            <button key={p.id} className="project-item" onClick={() => onEdit(p)}>
              <strong>{p.name}</strong>
              <span className="muted small mono">
                {p.repos.map((r) => `${r.owner}/${r.repo}`).join(" · ")}
              </span>
              <span className="small">
                {p.asana_projects.length > 0 ? (
                  <>
                    <span className="tag asana">Asana</span>{" "}
                    {p.asana_projects.map((a) => a.name).join(" · ")}
                  </>
                ) : (
                  <span className="muted">nessun progetto Asana</span>
                )}
                {p.repos.some((r) => r.labels_error) && <span className="error"> · ⚠ label</span>}
              </span>
            </button>
          ))}
        </div>
      )}
      <div className="row">
        <button className="primary" onClick={() => onEdit("new")} disabled={!ready}>
          Nuovo progetto
        </button>
        {!ready && <span className="muted small">collega prima GitHub</span>}
      </div>
    </section>
  );
}

function WorkspacePicker({ current, onChanged }: { current: string | null; onChanged: () => void }) {
  const [list, setList] = useState<AsanaWorkspace[] | null>(null);

  useEffect(() => {
    api
      .listAsanaWorkspaces()
      .then((ws) => {
        setList(ws);
        // A single workspace needs no choice.
        if (!current && ws.length === 1) {
          api.setAsanaWorkspace(ws[0].gid, ws[0].name).then(onChanged);
        }
      })
      .catch((e) => toast("error", String(e)));
  }, [current, onChanged]);

  if (!list) return <p className="muted small">Carico i workspace…</p>;

  return (
    <div className="row">
      <label>Workspace</label>
      <select
        value={current ?? ""}
        onChange={(e) => {
          const ws = list.find((w) => w.gid === e.target.value);
          if (ws) api.setAsanaWorkspace(ws.gid, ws.name).then(onChanged);
        }}
      >
        {!current && <option value="">— scegli —</option>}
        {list.map((w) => (
          <option key={w.gid} value={w.gid}>
            {w.name}
          </option>
        ))}
      </select>
    </div>
  );
}

function PollSettings({ status, onChanged }: { status: AppStatus; onChanged: () => void }) {
  const [enabled, setEnabled] = useState(status.settings.poll_enabled);
  const [minutes, setMinutes] = useState(status.settings.poll_minutes);
  const [dryRun, setDryRun] = useState(status.settings.dry_run);
  const [retention, setRetention] = useState(status.settings.retention_days);
  const [notifications, setNotifications] = useState(status.settings.notifications);
  const dirty =
    notifications !== status.settings.notifications ||
    enabled !== status.settings.poll_enabled ||
    minutes !== status.settings.poll_minutes ||
    dryRun !== status.settings.dry_run ||
    retention !== status.settings.retention_days;

  const save = async () => {
    try {
      await api.updateSettings({
        poll_enabled: enabled,
        poll_minutes: minutes,
        dry_run: dryRun,
        retention_days: retention,
        notifications,
      });
      toast("success", "Impostazioni salvate");
      onChanged();
    } catch (e) {
      toast("error", String(e));
    }
  };

  return (
    <section className="panel">
      <h3>Controllo periodico e azioni</h3>
      <div className="row">
        <label className="check">
          <input type="checkbox" checked={enabled} onChange={(e) => setEnabled(e.target.checked)} />
          Controlla le PR automaticamente
        </label>
      </div>
      <div className="row">
        <label>Ogni</label>
        <div className="chips">
          {PRESETS.map((m) => (
            <button
              key={m}
              className={`chip ${minutes === m ? "on" : ""}`}
              onClick={() => setMinutes(m)}
              disabled={!enabled}
            >
              {m} min
            </button>
          ))}
        </div>
        <input
          type="number"
          className="narrow"
          min={1}
          max={1440}
          value={minutes}
          onChange={(e) => setMinutes(Math.max(1, Number(e.target.value) || 1))}
          disabled={!enabled}
        />
        <span className="muted small">minuti</span>
      </div>
      <div className="row">
        <label className="check">
          <input type="checkbox" checked={dryRun} onChange={(e) => setDryRun(e.target.checked)} />
          Modalità prova
        </label>
        <span className="muted small">
          le azioni vengono registrate in Attività ma non eseguite su Asana
        </span>
      </div>
      <div className="row">
        <label className="check">
          <input
            type="checkbox"
            checked={notifications}
            onChange={(e) => setNotifications(e.target.checked)}
          />
          Notifiche desktop
        </label>
        <span className="muted small">una per controllo, quando trova cambiamenti</span>
        <button
          className="ghost small"
          onClick={() => api.testNotification().catch((e) => toast("error", String(e), 6000))}
        >
          Prova notifica
        </button>
      </div>
      <div className="row">
        <label>Conserva log e attività per</label>
        <input
          type="number"
          className="narrow"
          min={1}
          max={3650}
          value={retention}
          onChange={(e) => setRetention(Math.min(3650, Math.max(1, Number(e.target.value) || 1)))}
        />
        <span className="muted small">
          giorni (pulizia all'avvio e una volta al giorno; le azioni in attesa non vengono mai
          cancellate)
        </span>
      </div>
      <p className="muted small">
        Il controllo gira solo mentre l'app è aperta. Al riavvio confronta lo stato attuale con
        l'ultimo visto, quindi i cambiamenti avvenuti nel frattempo vengono comunque rilevati.
      </p>
      <div className="row">
        <button className="primary" onClick={save} disabled={!dirty}>
          Salva
        </button>
      </div>
    </section>
  );
}
