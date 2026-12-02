import { useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import { open } from "../lib/format";
import type { AsanaTask } from "../lib/types";

interface Props {
  value: AsanaTask | null;
  onChange: (t: AsanaTask | null) => void;
  disabled?: boolean;
}

/** Search by name in the workspace, or paste a task URL / gid. */
export function TaskPicker({ value, onChange, disabled }: Props) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<AsanaTask[]>([]);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);

  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setResults([]);
      setError(null);
      return;
    }
    const mine = ++seq.current;
    const t = setTimeout(async () => {
      setBusy(true);
      try {
        const r = await api.searchAsanaTasks(q);
        if (mine === seq.current) {
          setResults(r);
          setError(null);
        }
      } catch (e) {
        if (mine === seq.current) setError(String(e));
      } finally {
        if (mine === seq.current) setBusy(false);
      }
    }, 300);
    return () => clearTimeout(t);
  }, [query]);

  if (value) {
    return (
      <div className="picked">
        <span className="tag asana">Asana</span>
        <button className="linkish" onClick={() => open(value.permalink_url)}>
          {value.name}
        </button>
        {value.completed && <span className="muted small">(completato)</span>}
        <button className="ghost small" onClick={() => onChange(null)} disabled={disabled}>
          cambia
        </button>
      </div>
    );
  }

  return (
    <div className="picker">
      <input
        value={query}
        onChange={(e) => setQuery(e.target.value)}
        placeholder="Cerca un task Asana o incolla il suo link"
        disabled={disabled}
      />
      {(busy || error || results.length > 0) && (
        <div className="picker-results">
          {busy && <div className="muted small pad-s">Cerco…</div>}
          {error && <div className="error small pad-s">{error}</div>}
          {results.map((t) => (
            <button
              key={t.gid}
              className="picker-item"
              onClick={() => {
                onChange(t);
                setQuery("");
                setResults([]);
              }}
            >
              <span className={t.completed ? "muted strike" : ""}>{t.name}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
