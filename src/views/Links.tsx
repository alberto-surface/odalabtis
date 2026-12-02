import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { open, time } from "../lib/format";
import { toast } from "../lib/toast";
import type { AsanaTask, Link, Pr } from "../lib/types";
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

  const submit = async () => {
    if (!task || !pr.trim()) return;
    setBusy(true);
    try {
      const link = await api.createLink(pr.trim(), task.gid);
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
        <button className="primary" onClick={submit} disabled={!ready || busy || !task || !pr.trim()}>
          {busy ? "Collego…" : "Collega"}
        </button>
      </div>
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
        <button className="linkish task-name" onClick={() => open(link.task.permalink_url)}>
          {link.task.name}
        </button>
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
      <PrLine pr={link.pr} onChanged={onChanged} />
      {link.related.length > 0 && (
        <div className="related">
          <div className="muted small">PR collegate ({link.related.length})</div>
          {link.related.map((p) => (
            <PrLine key={p.id} pr={p} compact onChanged={onChanged} />
          ))}
        </div>
      )}
      <footer className="muted small">
        creato {time(link.created_at)}
        {archived && ` · archiviato ${time(link.archived_at)}, non più controllato`}
      </footer>
    </article>
  );
}
