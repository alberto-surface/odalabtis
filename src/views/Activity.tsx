import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { open, STATE_LABEL, time } from "../lib/format";
import { toast } from "../lib/toast";
import type { ActionStatus, EventItem, PrState } from "../lib/types";

const STATUS_LABEL: Record<ActionStatus, string> = {
  dry_run: "prova",
  pending: "in attesa",
  done: "eseguita",
  failed: "fallita",
};

function ActionCell({ e }: { e: EventItem }) {
  if (!e.action_status) return <span className="muted">—</span>;
  return (
    <span title={e.action_error ?? undefined}>
      <span className={`status status-${e.action_status}`}>{STATUS_LABEL[e.action_status]}</span>{" "}
      {e.action_summary}
      {e.action_error && <div className="error small">{e.action_error}</div>}
    </span>
  );
}

function describe(e: EventItem) {
  switch (e.kind) {
    case "label_added":
      return <span className="ev-add">+ {e.value}</span>;
    case "label_removed":
      return <span className="ev-del">− {e.value}</span>;
    case "state_changed": {
      const s = (v: string | null) => (v ? STATE_LABEL[v as PrState] ?? v : "?");
      return (
        <span>
          stato: {s(e.previous)} → <strong>{s(e.value)}</strong>
        </span>
      );
    }
    case "related_added":
      return <span>nuova PR collegata</span>;
    case "related_removed":
      return <span className="muted">PR collegata rimossa</span>;
  }
}

export function Activity({ refreshKey }: { refreshKey: number }) {
  const [events, setEvents] = useState<EventItem[] | null>(null);

  useEffect(() => {
    api
      .listEvents(300)
      .then(setEvents)
      .catch((e) => toast("error", String(e)));
  }, [refreshKey]);

  if (events === null) return <p className="muted pad">Caricamento…</p>;

  return (
    <div className="view">
      {events.length === 0 ? (
        <p className="muted empty">
          Nessun cambiamento rilevato finora. Il primo controllo di una PR fissa la situazione di
          partenza; da lì ogni label aggiunta o tolta e ogni cambio di stato compare qui.
        </p>
      ) : (
        <table className="events">
          <thead>
            <tr>
              <th>Quando</th>
              <th>Task</th>
              <th>PR</th>
              <th>Cambiamento</th>
              <th>Azione Asana</th>
            </tr>
          </thead>
          <tbody>
            {events.map((e) => (
              <tr key={e.id}>
                <td className="muted nowrap">{time(e.at)}</td>
                <td>
                  {e.task_name ? (
                    <button className="linkish" onClick={() => open(e.task_url)}>
                      {e.task_name}
                    </button>
                  ) : (
                    <span className="muted">(collegamento eliminato)</span>
                  )}
                </td>
                <td>
                  <button className="linkish mono" onClick={() => open(e.pr_url)} title={e.pr_title ?? ""}>
                    {e.pr_label}
                  </button>
                  {e.role === "related" && <span className="muted small"> collegata</span>}
                </td>
                <td>{describe(e)}</td>
                <td>
                  <ActionCell e={e} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
