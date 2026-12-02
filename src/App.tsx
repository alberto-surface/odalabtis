import { useCallback, useEffect, useRef, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import { api } from "./lib/api";
import { time } from "./lib/format";
import { toast } from "./lib/toast";
import type { AppStatus, PollStatus } from "./lib/types";
import { Toaster } from "./components/Toaster";
import { Links } from "./views/Links";
import { Activity } from "./views/Activity";
import { Log } from "./views/Log";
import { Settings } from "./views/Settings";
import logo from "./assets/logo.png";
import "./App.css";

type Tab = "links" | "activity" | "log" | "settings";

export default function App() {
  const [status, setStatus] = useState<AppStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [tab, setTab] = useState<Tab>("links");
  // Bumped after every finished poll run: the lists reload from the DB.
  const [refreshKey, setRefreshKey] = useState(0);
  const wasRunning = useRef(false);

  const reload = useCallback(async () => {
    try {
      setStatus(await api.getStatus());
    } catch (e) {
      setError(String(e));
    }
  }, []);

  useEffect(() => {
    reload();
  }, [reload]);

  useEffect(() => {
    const un = listen<PollStatus>("poll-status", (ev) => {
      setStatus((s) => (s ? { ...s, poll: ev.payload } : s));
      if (wasRunning.current && !ev.payload.running) setRefreshKey((k) => k + 1);
      wasRunning.current = ev.payload.running;
    });
    return () => {
      un.then((f) => f());
    };
  }, []);

  if (error) return <p className="error pad">Errore: {error}</p>;
  if (!status) return <p className="muted pad">Caricamento…</p>;

  const ready = status.github.connected && status.asana.connected && !!status.asana_workspace;

  const runNow = async () => {
    try {
      const r = await api.runPollNow();
      const parts = [
        `Controllate ${r.checked + r.not_modified} PR`,
        r.events ? `${r.events} cambiamenti` : "nessun cambiamento",
      ];
      if (r.actions_planned) parts.push(`${r.actions_planned} azioni pianificate`);
      if (r.actions_done) parts.push(`${r.actions_done} eseguite su Asana`);
      if (r.archived) parts.push(`${r.archived} collegamenti archiviati`);
      if (r.failed || r.actions_failed) parts.push(`${r.failed + r.actions_failed} errori`);
      toast(r.failed || r.actions_failed ? "error" : "success", parts.join(", "), 5000);
    } catch (e) {
      toast("error", String(e), 6000);
    }
  };

  return (
    <div className="app">
      <header className="topbar">
        <span className="brand">
          <img src={logo} alt="" />
          Odalabtis
        </span>
        <nav className="tabs">
          {(
            [
              ["links", "Collegamenti"],
              ["activity", "Attività"],
              ["log", "Log"],
              ["settings", "Impostazioni"],
            ] as [Tab, string][]
          ).map(([k, label]) => (
            <button key={k} className={tab === k ? "on" : ""} onClick={() => setTab(k)}>
              {label}
            </button>
          ))}
        </nav>
        <span className="spacer" />
        {status.settings.dry_run && (
          <span className="status status-dry_run" title="Le azioni non vengono eseguite su Asana">
            modalità prova
          </span>
        )}
        <PollIndicator poll={status.poll} enabled={status.settings.poll_enabled} />
        <button className="ghost" onClick={runNow} disabled={status.poll.running || !status.github.connected}>
          Controlla ora
        </button>
      </header>

      {!ready && tab !== "settings" && (
        <div className="banner">
          Per iniziare collega GitHub e Asana e scegli il workspace.{" "}
          <button className="linkish" onClick={() => setTab("settings")}>
            Vai alle impostazioni
          </button>
        </div>
      )}

      <main className="main">
        {tab === "links" && <Links ready={ready} refreshKey={refreshKey} />}
        {tab === "activity" && <Activity refreshKey={refreshKey} />}
        {tab === "log" && <Log refreshKey={refreshKey} retentionDays={status.settings.retention_days} />}
        {tab === "settings" && <Settings status={status} onChanged={reload} />}
      </main>
      <Toaster />
    </div>
  );
}

function PollIndicator({ poll, enabled }: { poll: PollStatus; enabled: boolean }) {
  if (poll.running) return <span className="poll running">Controllo in corso…</span>;
  return (
    <span className="poll" title={poll.last_error ?? undefined}>
      {poll.last_error && <span className="error">⚠ </span>}
      {poll.last_run_at && <span className="muted">ultimo {time(poll.last_run_at)} · </span>}
      {enabled ? (
        <span>prossimo {time(poll.next_run_at)}</span>
      ) : (
        <span className="muted">controllo automatico spento</span>
      )}
    </span>
  );
}
