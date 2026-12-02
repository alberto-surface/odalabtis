import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { open, time } from "../lib/format";
import { toast } from "../lib/toast";
import type { AsanaTask, Link, Pr, Project } from "../lib/types";
import { PrLine } from "../components/PrLine";
import { TaskPicker } from "../components/TaskPicker";

const isDone = (p: Pr) => p.state === "merged" || p.state === "closed";

export function Links({ ready, refreshKey }: { ready: boolean; refreshKey: number }) {
  const [archive, setArchive] = useState(false);
  const [links, setLinks] = useState<Link[] | null>(null);
  const [archivedCount, setArchivedCount] = useState(0);

  const reload = useCallback(async () => {
    try {
      const [l, n] = await Promise.all([api.listLinks(archive), api.countArchivedLinks()]);
      setLinks(l);
      setArchivedCount(n);
    } catch (e) {
      toast("error", String(e));
    }
  }, [archive]);

  useEffect(() => {
    reload();
  }, [reload, refreshKey]);

  return (
    <div className="view">
      <div className="segmented">
        <button className={!archive ? "on" : ""} onClick={() => setArchive(false)}>
          In corso
        </button>
        <button className={archive ? "on" : ""} onClick={() => setArchive(true)}>
          Archivio{archivedCount ? ` (${archivedCount})` : ""}
        </button>
      </div>

      {!archive && <NewLink ready={ready} onCreated={reload} />}

      {links === null ? (
        <p className="muted">Caricamento…</p>
      ) : links.length === 0 ? (
        <p className="muted empty">
          {archive
            ? "Archivio vuoto. Un collegamento finisce qui quando tutte le sue PR sono mergiate o chiuse, e da quel momento non viene più controllato."
            : "Nessun collegamento. Scegli un task Asana e la PR da seguire qui sopra."}
        </p>
      ) : (
        <div className="cards">
          {links.map((l) => (
            <LinkCard key={l.id} link={l} onChanged={reload} />
          ))}
        </div>
      )}
    </div>
  );
}

function NewLink({ ready, onCreated }: { ready: boolean; onCreated: () => void }) {
  const [task, setTask] = useState<AsanaTask | null>(null);
  const [pr, setPr] = useState("");
  const [busy, setBusy] = useState(false);
  // The app project the PR falls in (from its repo), and the Asana project
  // the task is followed in, chosen among that project's.
  const [project, setProject] = useState<Project | null | undefined>(undefined);
  const [asanaGid, setAsanaGid] = useState("");

  useEffect(() => {
    const q = pr.trim();
    if (!q) {
      setProject(undefined);
      return;
    }
    const t = setTimeout(() => {
      api
        .projectForPr(q)
        .then((p) => {
          setProject(p);
          const options = p?.asana_projects ?? [];
          setAsanaGid((cur) =>
            options.some((a) => a.gid === cur) ? cur : options.length === 1 ? options[0].gid : "",
          );
        })
        .catch(() => setProject(undefined));
    }, 250);
    return () => clearTimeout(t);
  }, [pr]);

  const needsAsana = (project?.asana_projects.length ?? 0) > 0;

  const submit = async () => {
    if (!task || !pr.trim() || (needsAsana && !asanaGid)) return;
    setBusy(true);
    try {
      const link = await api.createLink(pr.trim(), task.gid, needsAsana ? asanaGid : null);
      const all = [link.pr, ...link.related];
      const n = link.related.length;
      toast(
        "success",
        `Collegato a ${link.pr.owner}/${link.pr.repo}#${link.pr.number}` +
          (n ? ` (+${n} PR collegate)` : "") +
          (all.every(isDone) ? ". Tutte le PR sono già concluse: andrà in archivio al prossimo controllo" : ""),
        6000,
      );
      setTask(null);
      setPr("");
      setAsanaGid("");
      onCreated();
    } catch (e) {
      toast("error", String(e), 6000);
    } finally {
      setBusy(false);
    }
  };

  return (
    <section className="panel new-link">
      <h3>Nuovo collegamento</h3>
      <div className="new-link-grid">
        <TaskPicker value={task} onChange={setTask} disabled={!ready || busy} />
        <input
          value={pr}
          onChange={(e) => setPr(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && submit()}
          placeholder="URL della PR o owner/repo#123"
          disabled={!ready || busy}
        />
        <button
          className="primary"
          onClick={submit}
          disabled={!ready || busy || !task || !pr.trim() || (needsAsana && !asanaGid)}
        >
          {busy ? "Collego…" : "Collega"}
        </button>
      </div>
      {project !== undefined && (
        <div className="row tight new-link-project">
          {project === null ? (
            <span className="warn small">
              Il repo di questa PR non è in nessun progetto: il collegamento registrerà i cambiamenti
              ma non farà azioni.
            </span>
          ) : needsAsana ? (
            <>
              <span className="small">
                Progetto <span className="tag project">{project.name}</span> · il task sta in
              </span>
              <select value={asanaGid} onChange={(e) => setAsanaGid(e.target.value)} disabled={busy}>
                {project.asana_projects.length > 1 && <option value="">— scegli il progetto Asana —</option>}
                {project.asana_projects.map((a) => (
                  <option key={a.gid} value={a.gid}>
                    {a.name}
                  </option>
                ))}
              </select>
            </>
          ) : (
            <span className="small muted">
              Progetto <span className="tag project">{project.name}</span> (senza progetti Asana)
            </span>
          )}
        </div>
      )}
    </section>
  );
}

/** "2/3 concluse": merged or closed over all the PRs of the link. */
function Progress({ prs }: { prs: Pr[] }) {
  const done = prs.filter(isDone).length;
  const merged = prs.filter((p) => p.state === "merged").length;
  const closed = done - merged;
  const title = [`${merged} mergiate`, closed ? `${closed} chiuse` : null, `${prs.length - done} da concludere`]
    .filter(Boolean)
    .join(", ");
  return (
    <span className={`progress ${done === prs.length ? "complete" : ""}`} title={title}>
      {done}/{prs.length} concluse
    </span>
  );
}

function LinkCard({ link, onChanged }: { link: Link; onChanged: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const [editing, setEditing] = useState(false);
  const archived = link.archived_at !== null;

  useEffect(() => {
    if (!confirming) return;
    const t = setTimeout(() => setConfirming(false), 3000);
    return () => clearTimeout(t);
  }, [confirming]);

  const act = async (fn: () => Promise<void>) => {
    try {
      await fn();
      onChanged();
    } catch (e) {
      toast("error", String(e));
    }
  };

  const remove = () => {
    if (!confirming) return setConfirming(true);
    act(() => api.deleteLink(link.id));
  };

  return (
    <article className={`card ${link.active && !archived ? "" : "paused"}`}>
      <header className="card-head">
        <span className="tag asana">Asana</span>
        <button
          className={`linkish task-name ${link.task_missing_at ? "strike" : ""}`}
          onClick={() => open(link.task.permalink_url)}
        >
          {link.task.name}
        </button>
        {link.asana_project ? (
          <span className="muted small">in «{link.asana_project.name}»</span>
        ) : (
          (link.project?.asana_projects.length ?? 0) > 0 && (
            <span className="warn small" title="Serve per «Sposta in sezione»: sceglilo da «Modifica»">
              progetto Asana non scelto
            </span>
          )
        )}
        <span className="spacer" />
        <Progress prs={[link.pr, ...link.related]} />
        {link.project ? (
          <span className="tag project">{link.project.name}</span>
        ) : (
          <span className="warn small" title="Il repo della PR non fa parte di nessun progetto">
            nessun progetto: niente azioni
          </span>
        )}
        {archived ? (
          <button className="ghost small" onClick={() => act(() => api.restoreLink(link.id))}>
            Ripristina
          </button>
        ) : (
          <>
            <button className={`ghost small ${editing ? "on" : ""}`} onClick={() => setEditing(!editing)}>
              {editing ? "Fine" : "Modifica"}
            </button>
            {!link.active && <span className="muted small">in pausa</span>}
            <button className="ghost small" onClick={() => act(() => api.setLinkActive(link.id, !link.active))}>
              {link.active ? "Metti in pausa" : "Riattiva"}
            </button>
            <button className="ghost small" onClick={() => act(() => api.archiveLink(link.id))}>
              Archivia
            </button>
          </>
        )}
        <button className={`ghost small ${confirming ? "danger" : ""}`} onClick={remove}>
          {confirming ? "Conferma" : "Elimina"}
        </button>
      </header>
      {link.task_missing_at && (
        <div className="notice error-notice">
          <strong>Il task non esiste più su Asana</strong> (verificato {time(link.task_missing_at)}). Le
          azioni per questo collegamento vengono registrate in Attività ma non inviate. Scegli un altro
          task da «Modifica», elimina il collegamento, oppure, se l'hai ripristinato dal cestino di
          Asana,{" "}
          <button
            className="ghost small"
            onClick={() =>
              act(async () => {
                await api.recheckLinkTask(link.id);
                toast("success", "Il task è di nuovo disponibile");
              })
            }
          >
            Verifica di nuovo
          </button>
        </div>
      )}
      {editing && <TaskEditor link={link} onChanged={onChanged} />}
      <PrLine pr={link.pr} onChanged={onChanged} />
      {editing ? (
        <RelatedEditor link={link} onChanged={onChanged} />
      ) : (
        (link.related.length > 0 || link.excluded.length > 0) && (
          <div className="related">
            <div className="muted small">
              PR collegate ({link.related.length})
              {link.excluded.length > 0 && ` · ${link.excluded.length} escluse`}
            </div>
            {link.related.map((p) => (
              <div key={p.id} className="related-item">
                <PrLine pr={p} compact onChanged={onChanged} />
                {p.source === "manual" && <span className="muted small">aggiunta a mano</span>}
              </div>
            ))}
          </div>
        )
      )}
      <footer className="muted small">
        creato {time(link.created_at)}
        {archived && ` · archiviato ${time(link.archived_at)}, non più controllato`}
      </footer>
    </article>
  );
}

/** 1. Change the Asana task of a link. */
function TaskEditor({ link, onChanged }: { link: Link; onChanged: () => void }) {
  const [busy, setBusy] = useState(false);

  const pick = async (t: AsanaTask | null) => {
    if (!t || t.gid === link.task.gid) return;
    setBusy(true);
    try {
      await api.changeLinkTask(link.id, t.gid);
      toast("success", `Task cambiato in «${t.name}»`);
      onChanged();
    } catch (e) {
      toast("error", String(e), 6000);
    } finally {
      setBusy(false);
    }
  };

  const options = link.project?.asana_projects ?? [];
  const chooseProject = async (gid: string) => {
    if (!gid) return;
    setBusy(true);
    try {
      await api.setLinkAsanaProject(link.id, gid);
      onChanged();
    } catch (e) {
      toast("error", String(e), 6000);
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="edit-box">
      {options.length > 0 && (
        <div className="row tight">
          <span className="small">Il task sta nel progetto Asana</span>
          <select
            value={link.asana_project?.gid ?? ""}
            onChange={(e) => chooseProject(e.target.value)}
            disabled={busy}
          >
            {!link.asana_project && <option value="">— scegli —</option>}
            {options.map((a) => (
              <option key={a.gid} value={a.gid}>
                {a.name}
              </option>
            ))}
          </select>
        </div>
      )}
      <div className="muted small">
        Cambia task Asana: le azioni ancora in attesa passano al nuovo task, quelle già eseguite
        restano dove sono.
      </div>
      <TaskPicker value={null} onChange={pick} disabled={busy} />
    </div>
  );
}

/** 2 and 3. Add a related PR by hand, remove one, put an excluded one back. */
function RelatedEditor({ link, onChanged }: { link: Link; onChanged: () => void }) {
  const [input, setInput] = useState("");
  const [busy, setBusy] = useState(false);

  const run = async (fn: () => Promise<unknown>, ok?: string) => {
    setBusy(true);
    try {
      await fn();
      if (ok) toast("success", ok);
      onChanged();
      return true;
    } catch (e) {
      toast("error", String(e), 6000);
      return false;
    } finally {
      setBusy(false);
    }
  };

  const add = async () => {
    if (!input.trim()) return;
    if (await run(() => api.addRelatedPr(link.id, input.trim()), "PR collegata aggiunta")) setInput("");
  };

  return (
    <div className="related edit-box">
      <div className="muted small">PR collegate ({link.related.length})</div>
      {link.related.map((p) => (
        <div key={p.id} className="related-item">
          <PrLine pr={p} compact />
          <span className="muted small">{p.source === "manual" ? "aggiunta a mano" : "dalla descrizione"}</span>
          <button
            className="ghost small"
            disabled={busy}
            onClick={() => run(() => api.removeRelatedPr(link.id, p.id))}
            title={
              p.source === "body"
                ? "Non verrà più seguita, anche se la descrizione continua a citarla"
                : "Non verrà più seguita"
            }
          >
            Togli
          </button>
        </div>
      ))}
      {link.excluded.length > 0 && (
        <>
          <div className="muted small">Escluse (citate nella descrizione, non seguite)</div>
          {link.excluded.map((p) => (
            <div key={p.id} className="related-item excluded">
              <PrLine pr={p} compact />
              <button
                className="ghost small"
                disabled={busy}
                onClick={() => run(() => api.restoreRelatedPr(link.id, p.id))}
              >
                Rimetti
              </button>
            </div>
          ))}
        </>
      )}
      <div className="row tight">
        <input
          value={input}
          onChange={(e) => setInput(e.target.value)}
          onKeyDown={(e) => e.key === "Enter" && add()}
          placeholder="Aggiungi una PR collegata: URL o owner/repo#123"
          disabled={busy}
        />
        <button onClick={add} disabled={busy || !input.trim()}>
          {busy ? "…" : "Aggiungi"}
        </button>
      </div>
    </div>
  );
}
