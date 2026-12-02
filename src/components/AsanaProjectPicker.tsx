import { useEffect, useRef, useState } from "react";
import { api } from "../lib/api";
import type { AsanaRef } from "../lib/types";

export function AsanaProjectPicker({
  value,
  onChange,
}: {
  value: AsanaRef | null;
  onChange: (p: AsanaRef | null) => void;
}) {
  const [query, setQuery] = useState("");
  const [results, setResults] = useState<AsanaRef[]>([]);
  const [error, setError] = useState<string | null>(null);
  const seq = useRef(0);

  useEffect(() => {
    const q = query.trim();
    if (!q) {
      setResults([]);
      return;
    }
    const mine = ++seq.current;
    const t = setTimeout(() => {
      api
        .searchAsanaProjects(q)
        .then((r) => mine === seq.current && (setResults(r), setError(null)))
        .catch((e) => mine === seq.current && setError(String(e)));
    }, 300);
    return () => clearTimeout(t);
  }, [query]);

  if (value) {
    return (
      <div className="picked">
        <span className="tag asana">Asana</span>
        <span>{value.name}</span>
        <button className="ghost small" onClick={() => onChange(null)}>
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
        placeholder="Cerca un progetto Asana (facoltativo)"
      />
      {(error || results.length > 0) && (
        <div className="picker-results">
          {error && <div className="error small pad-s">{error}</div>}
          {results.map((p) => (
            <button
              key={p.gid}
              className="picker-item"
              onClick={() => {
                onChange(p);
                setQuery("");
                setResults([]);
              }}
            >
              {p.name}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}
