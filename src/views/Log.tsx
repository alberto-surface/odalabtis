import { useCallback, useEffect, useState } from "react";
import { api } from "../lib/api";
import { time } from "../lib/format";
import { toast } from "../lib/toast";
import type { LogEntry } from "../lib/types";

const LEVEL: Record<LogEntry["level"], string> = { info: "info", warn: "avviso", error: "errore" };

export function Log({ refreshKey, retentionDays }: { refreshKey: number; retentionDays: number }) {
  const [problemsOnly, setProblemsOnly] = useState(false);
  const [entries, setEntries] = useState<LogEntry[] | null>(null);
  const [confirming, setConfirming] = useState(false);

  const load = useCallback(() => {
    api
      .listLogs(problemsOnly)
      .then(setEntries)
      .catch((e) => toast("error", String(e)));
  }, [problemsOnly]);

  useEffect(() => {
    load();
  }, [load, refreshKey]);

  useEffect(() => {
    if (!confirming) return;
    const t = setTimeout(() => setConfirming(false), 3000);
    return () => clearTimeout(t);
  }, [confirming]);

  const clear = async () => {
    if (!confirming) return setConfirming(true);
    try {
      await api.clearLogs();
      setConfirming(false);
      load();
    } catch (e) {
      toast("error", String(e));
    }
  };

  return (
    <div className="view">
      <div className="row">
        <div className="segmented">
          <button className={!problemsOnly ? "on" : ""} onClick={() => setProblemsOnly(false)}>
            Tutto
          </button>
          <button className={problemsOnly ? "on" : ""} onClick={() => setProblemsOnly(true)}>
            Avvisi ed errori
          </button>
        </div>
        <span className="muted small">conservato {retentionDays} giorni</span>
        <span className="spacer" />
        <button className="ghost" onClick={load}>
          Aggiorna
        </button>
        <button className={`ghost ${confirming ? "danger" : ""}`} onClick={clear}>
          {confirming ? "Conferma" : "Svuota log"}
        </button>
      </div>

      {entries === null ? (
        <p className="muted">Caricamento…</p>
      ) : entries.length === 0 ? (
        <p className="muted empty">Niente da mostrare.</p>
      ) : (
        <table className="events log">
          <thead>
            <tr>
              <th>Quando</th>
              <th>Livello</th>
              <th>Origine</th>
              <th>Messaggio</th>
            </tr>
          </thead>
          <tbody>
            {entries.map((e) => (
              <tr key={e.id} className={`lvl-${e.level}`}>
                <td className="muted nowrap">{time(e.at)}</td>
                <td className="nowrap">
                  <span className={`lvl lvl-${e.level}`}>{LEVEL[e.level]}</span>
                </td>
                <td className="muted nowrap">{e.source}</td>
                <td className="msg">{e.message}</td>
              </tr>
            ))}
          </tbody>
        </table>
      )}
    </div>
  );
}
