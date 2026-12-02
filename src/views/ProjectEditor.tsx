import { useCallback, useEffect, useMemo, useState } from "react";
import { api } from "../lib/api";
import { inkFor, time } from "../lib/format";
import { toast } from "../lib/toast";
import type {
  Action,
  AsanaProjectsDetails,
  AsanaRef,
  Project,
  ProjectLabel,
  PrState,
  Rule,
  RuleOn,
  StateRule,
} from "../lib/types";
import { ActionEditor, TEMPLATE_VARS } from "../components/ActionEditor";
import { AsanaProjectPicker } from "../components/AsanaProjectPicker";

const NOOP: Action = { type: "noop" };

const LABEL_COMMENT: Record<RuleOn, string> = {
  added: "Label «{label}» aggiunta su {pr}: {pr_title}\n{pr_url}",
  removed: "Label «{label}» tolta da {pr}: {pr_title}\n{pr_url}",
};
const STATE_COMMENT = "La PR {pr} è {stato} (era {stato_precedente}): {pr_title}\n{pr_url}";

const STATE_ROWS: { state: PrState; label: string; hint: string }[] = [
  { state: "draft", label: "Bozza", hint: "rimessa in draft" },
  { state: "open", label: "Aperta", hint: "pronta per la review o riaperta" },
  { state: "closed", label: "Chiusa", hint: "chiusa senza merge" },
  { state: "merged", label: "Mergiata", hint: "" },
];
const key = (label: string, on: RuleOn) => `${label.toLowerCase()}|${on}`;

interface Props {
  project: Project | null;
  onClose: () => void;
}

export function ProjectEditor({ project: initial, onClose }: Props) {
  const [project, setProject] = useState<Project | null>(initial);
  const [name, setName] = useState(initial?.name ?? "");
  const [mainRepo, setMainRepo] = useState(
    initial?.repos.find((r) => r.is_main)
      ? `${initial.repos.find((r) => r.is_main)!.owner}/${initial.repos.find((r) => r.is_main)!.repo}`
      : "",
  );
  const [subs, setSubs] = useState(
    initial?.repos
      .filter((r) => !r.is_main)
      .map((r) => `${r.owner}/${r.repo}`)
      .join("\n") ?? "",
  );
  const [asana, setAsana] = useState<AsanaRef[]>(initial?.asana_projects ?? []);
  const [busy, setBusy] = useState(false);
  const [confirmDelete, setConfirmDelete] = useState(false);

  const save = async () => {
    setBusy(true);
    try {
      const p = await api.saveProject({
        id: project?.id ?? null,
        name,
        main_repo: mainRepo,
        sub_repos: subs.split("\n"),
        asana_projects: asana,
      });
      setProject(p);
      const errors = p.repos.filter((r) => r.labels_error).length;
      toast(
        errors ? "error" : "success",
        errors ? `Progetto salvato, ${errors} repo con errori sulle label` : "Progetto salvato, label scaricate",
      );
    } catch (e) {
      toast("error", String(e), 6000);
    } finally {
      setBusy(false);
    }
  };

  const detect = async () => {
    try {
      const found = await api.detectSubmodules(mainRepo);
      if (found.length === 0) return toast("info", "Nessun submodule GitHub in .gitmodules");
      const current = subs.split("\n").map((s) => s.trim().toLowerCase()).filter(Boolean);
      const added = found.filter((f) => !current.includes(f.toLowerCase()));
      setSubs([...subs.split("\n").filter((s) => s.trim()), ...added].join("\n"));
      toast("success", `${found.length} submodule trovati, ${added.length} aggiunti`);
    } catch (e) {
      toast("error", String(e));
    }
  };

  const remove = async () => {
    if (!project) return onClose();
    if (!confirmDelete) return setConfirmDelete(true);
    try {
      await api.deleteProject(project.id);
      onClose();
    } catch (e) {
      toast("error", String(e));
    }
  };

  return (
    <div className="view">
      <div className="row">
        <button className="ghost" onClick={onClose}>
          ← Impostazioni
        </button>
        <span className="spacer" />
        <button className={`ghost ${confirmDelete ? "danger" : ""}`} onClick={remove}>
          {project ? (confirmDelete ? "Conferma eliminazione" : "Elimina progetto") : "Annulla"}
        </button>
      </div>

      <section className="panel">
        <h3>{project ? "Progetto" : "Nuovo progetto"}</h3>
        <div className="form-grid">
          <label>Nome</label>
          <input value={name} onChange={(e) => setName(e.target.value)} placeholder="es. App mobile" />

          <label>Repo principale</label>
          <div className="row tight">
            <input
              value={mainRepo}
              onChange={(e) => setMainRepo(e.target.value)}
              placeholder="owner/repo o link GitHub"
            />
            <button className="ghost" onClick={detect} disabled={!mainRepo.trim()}>
              Rileva submodule
            </button>
          </div>

          <label>Sub repo</label>
          <textarea
            rows={4}
            value={subs}
            onChange={(e) => setSubs(e.target.value)}
            placeholder={"uno per riga: owner/repo o link GitHub"}
          />

          <label>Progetti Asana</label>
          <div className="asana-list">
            {asana.map((a) => (
              <span key={a.gid} className="chip-item">
                <span className="tag asana">Asana</span> {a.name}
                <button
                  className="ghost small"
                  title="Togli"
                  onClick={() => setAsana(asana.filter((x) => x.gid !== a.gid))}
                >
                  ✕
                </button>
              </span>
            ))}
            <AsanaProjectPicker
              value={null}
              onChange={(p) => p && !asana.some((x) => x.gid === p.gid) && setAsana([...asana, p])}
            />
          </div>
        </div>
        <p className="muted small">
          Le PR dei repo elencati usano le regole di questo progetto. I progetti Asana sono quelli
          in cui possono stare i task: ogni collegamento sceglie il suo, e da lì vengono sezioni e
          campi delle azioni.
        </p>
        <div className="row">
          <button className="primary" onClick={save} disabled={busy || !name.trim() || !mainRepo.trim()}>
            {busy ? "Salvo e scarico le label…" : "Salva e scarica le label"}
          </button>
        </div>
      </section>

      {project && <RulesPanel project={project} onProjectChange={setProject} />}
    </div>
  );
}

function RulesPanel({
  project,
  onProjectChange,
}: {
  project: Project;
  onProjectChange: (p: Project) => void;
}) {
  const [labels, setLabels] = useState<ProjectLabel[]>([]);
  const [rules, setRules] = useState<Map<string, Rule>>(new Map());
  const [saved, setSaved] = useState<string>("");
  const [stateRules, setStateRules] = useState<StateRule[]>([]);
  const [savedStates, setSavedStates] = useState<string>("[]");
  const [details, setDetails] = useState<AsanaProjectsDetails | null>(null);
  const [detailsError, setDetailsError] = useState<string | null>(null);
  const [detailsTry, setDetailsTry] = useState(0);
  const [syncing, setSyncing] = useState(false);
  const [filter, setFilter] = useState("");

  const loadRules = useCallback(async () => {
    try {
      const [r, s] = await Promise.all([api.listRules(project.id), api.listStateRules(project.id)]);
      setRules(new Map(r.map((x) => [key(x.label, x.on), x])));
      setSaved(JSON.stringify(r));
      setStateRules(s);
      setSavedStates(JSON.stringify(s));
    } catch (e) {
      toast("error", String(e));
    }
  }, [project.id]);

  useEffect(() => {
    loadRules();
  }, [loadRules]);

  // Labels reload whenever the project is saved or re-synced; rules being
  // edited are left alone.
  useEffect(() => {
    api
      .projectLabels(project.id)
      .then(setLabels)
      .catch((e) => toast("error", String(e)));
  }, [project]);

  useEffect(() => {
    setDetails(null);
    setDetailsError(null);
    if (project.asana_projects.length === 0) return;
    api
      .asanaProjectsDetails(project.asana_projects.map((a) => a.gid))
      .then(setDetails)
      .catch((e) => setDetailsError(String(e)));
    // The gid list is what matters, not the array identity.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [project.asana_projects.map((a) => a.gid).join(","), detailsTry]);

  const ruleList = useMemo(
    () => [...rules.values()].filter((r) => r.action.type !== "noop"),
    [rules],
  );
  const dirty =
    JSON.stringify(sortRules(ruleList)) !== JSON.stringify(sortRules(JSON.parse(saved || "[]"))) ||
    JSON.stringify(stateRules) !== savedStates;

  const setStateRule = (state: PrState, patch: Partial<StateRule>) =>
    setStateRules((prev) => prev.map((r) => (r.state === state ? { ...r, ...patch } : r)));

  // Labels with a rule but no longer on GitHub stay visible, flagged.
  const rows = useMemo(() => {
    const names = new Set(labels.map((l) => l.name.toLowerCase()));
    const orphans: ProjectLabel[] = [];
    for (const r of rules.values()) {
      if (r.action.type !== "noop" && !names.has(r.label.toLowerCase())) {
        names.add(r.label.toLowerCase());
        orphans.push({ name: r.label, color: null, description: null, repos: [] });
      }
    }
    const f = filter.trim().toLowerCase();
    return [...labels, ...orphans].filter((l) => !f || l.name.toLowerCase().includes(f));
  }, [labels, rules, filter]);

  const setRule = (label: string, on: RuleOn, action: Action) => {
    setRules((prev) => {
      const next = new Map(prev);
      next.set(key(label, on), { label, on, action });
      return next;
    });
  };

  const saveRules = async () => {
    try {
      const s = await api.saveStateRules(project.id, stateRules);
      setStateRules(s);
      setSavedStates(JSON.stringify(s));
      const r = await api.saveRules(project.id, ruleList);
      setRules(new Map(r.map((x) => [key(x.label, x.on), x])));
      setSaved(JSON.stringify(r));
      toast("success", "Regole salvate");
    } catch (e) {
      toast("error", String(e), 6000);
    }
  };

  const resync = async () => {
    setSyncing(true);
    try {
      onProjectChange(await api.syncProjectLabels(project.id));
    } catch (e) {
      toast("error", String(e));
    } finally {
      setSyncing(false);
    }
  };

  return (
    <section className="panel">
      <AsanaDetailsNotice
        project={project}
        details={details}
        error={detailsError}
        onRetry={() => setDetailsTry((n) => n + 1)}
      />

      <h3>Repo e label</h3>
      <div className="repo-list">
        {project.repos.map((r) => (
          <div key={`${r.owner}/${r.repo}`} className="small">
            <span className="mono">
              {r.owner}/{r.repo}
            </span>{" "}
            {r.is_main && <span className="muted">(principale)</span>}{" "}
            {r.labels_error ? (
              <span className="error" title={r.labels_error}>
                ⚠ {r.labels_error}
              </span>
            ) : (
              <span className="muted">
                {r.label_count} label · {time(r.labels_synced_at)}
              </span>
            )}
          </div>
        ))}
      </div>
      <div className="row">
        <button className="ghost" onClick={resync} disabled={syncing}>
          {syncing ? "Scarico…" : "Aggiorna label da GitHub"}
        </button>
      </div>

      <div className="row">
        <h3 className="grow">Regole</h3>
        <button className="primary" onClick={saveRules} disabled={!dirty}>
          Salva regole
        </button>
      </div>
      <p className="muted small">
        Variabili nei commenti: <code>{TEMPLATE_VARS}</code>
      </p>

      <h4>Stati della PR</h4>
      <p className="muted small">
        Cosa fare sul task Asana quando una PR entra in uno stato. Un collegamento va in archivio
        quando <strong>tutte</strong> le sue PR sono in uno stato con «Archivia».
      </p>
      <table className="rules">
        <thead>
          <tr>
            <th>Stato</th>
            <th>Quando la PR entra nello stato</th>
            <th>Archivia</th>
          </tr>
        </thead>
        <tbody>
          {STATE_ROWS.map(({ state, label, hint }) => {
            const rule = stateRules.find((r) => r.state === state);
            if (!rule) return null;
            return (
              <tr key={state}>
                <td className="rule-label">
                  <span className={`state state-${state}`}>{label}</span>
                  {hint && <div className="muted small">{hint}</div>}
                </td>
                <td>
                  <ActionEditor
                    defaultComment={STATE_COMMENT}
                    value={rule.action}
                    onChange={(a) => setStateRule(state, { action: a })}
                    asanaProjects={project.asana_projects}
                    details={details}
                  />
                </td>
                <td className="center">
                  <input
                    type="checkbox"
                    checked={rule.archive}
                    onChange={(e) => setStateRule(state, { archive: e.target.checked })}
                  />
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>

      <h4>Label</h4>
      <p className="muted small">
        Cosa fare sul task Asana quando una label compare su una PR o ne sparisce.
      </p>
      <div className="row">
        <input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Filtra label"
        />
      </div>

      {rows.length === 0 ? (
        <p className="muted small">Nessuna label: scaricale da GitHub.</p>
      ) : (
        <table className="rules">
          <thead>
            <tr>
              <th>Label</th>
              <th>Quando compare</th>
              <th>Quando sparisce</th>
            </tr>
          </thead>
          <tbody>
            {rows.map((l) => (
              <tr key={l.name}>
                <td className="rule-label">
                  <span
                    className="label"
                    style={l.color ? { background: `#${l.color}`, color: inkFor(l.color) } : undefined}
                    title={l.description ?? undefined}
                  >
                    {l.name}
                  </span>
                  <div className="muted small">
                    {l.repos.length === 0
                      ? "non più su GitHub"
                      : l.repos.length === project.repos.length && l.repos.length > 1
                        ? "tutti i repo"
                        : l.repos.join(", ")}
                  </div>
                </td>
                {(["added", "removed"] as RuleOn[]).map((on) => (
                  <td key={on}>
                    <ActionEditor
                      defaultComment={LABEL_COMMENT[on]}
                      value={rules.get(key(l.name, on))?.action ?? NOOP}
                      onChange={(a) => setRule(l.name, on, a)}
                      asanaProjects={project.asana_projects}
                      details={details}
                    />
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </section>
  );
}

function sortRules(r: Rule[]): Rule[] {
  return [...r].sort((a, b) => key(a.label, a.on).localeCompare(key(b.label, b.on)));
}

/** Why "Imposta campo" and "Sposta in sezione" are (not) available. */
function AsanaDetailsNotice({
  project,
  details,
  error,
  onRetry,
}: {
  project: Project;
  details: AsanaProjectsDetails | null;
  error: string | null;
  onRetry: () => void;
}) {
  if (project.asana_projects.length === 0) {
    return (
      <div className="notice">
        <strong>«Imposta campo» e «Sposta in sezione» non sono disponibili</strong>: questo progetto
        non ha progetti Asana. Aggiungili qui sopra in «Progetti Asana» e premi «Salva e scarica le
        label».
      </div>
    );
  }
  if (error) {
    return (
      <div className="notice error-notice">
        Non riesco a leggere sezioni e campi da Asana: {error}{" "}
        <button className="ghost small" onClick={onRetry}>
          Riprova
        </button>
      </div>
    );
  }
  if (!details) return <div className="notice muted small">Carico sezioni e campi da Asana…</div>;
  const sections = project.asana_projects
    .map((a) => `${a.name}: ${details.projects.find((p) => p.gid === a.gid)?.sections.length ?? 0}`)
    .join(", ");
  return (
    <div className="notice muted small">
      Sezioni per progetto Asana ({sections}); {details.enum_fields.length} campi a tendina
      {details.enum_fields.length === 0 && " (gli altri tipi di campo non sono ancora gestiti)"}.
      «Sposta in sezione» usa la sezione del progetto Asana scelto sul collegamento; dove scegli
      «non spostare» il task resta dov'è.
    </div>
  );
}
