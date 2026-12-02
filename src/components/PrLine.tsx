import { useEffect, useState } from "react";
import { api } from "../lib/api";
import { inkFor, open, STATE_LABEL, time } from "../lib/format";
import { toast } from "../lib/toast";
import type { Pr } from "../lib/types";

/** Closed-not-merged PRs only: merged ones can't be reopened on GitHub. */
function ReopenButton({ pr, onDone }: { pr: Pr; onDone: () => void }) {
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);

  useEffect(() => {
    if (!confirming) return;
    const t = setTimeout(() => setConfirming(false), 3000);
    return () => clearTimeout(t);
  }, [confirming]);

  const click = async () => {
    if (!confirming) return setConfirming(true);
    setBusy(true);
    try {
      const restored = await api.reopenPr(pr.id);
      toast(
        "success",
        `${pr.owner}/${pr.repo}#${pr.number} riaperta su GitHub` +
          (restored ? ", collegamento riportato in corso" : ""),
      );
      onDone();
    } catch (e) {
      toast("error", String(e), 8000);
    } finally {
      setBusy(false);
      setConfirming(false);
    }
  };

  return (
    <button
      className={`ghost small ${confirming ? "danger" : ""}`}
      onClick={click}
      disabled={busy}
      title="Riapre la PR su GitHub"
    >
      {busy ? "Riapro…" : confirming ? "Conferma riapertura" : "Riapri"}
    </button>
  );
}

export function PrLine({
  pr,
  compact = false,
  onChanged,
}: {
  pr: Pr;
  compact?: boolean;
  /** When given, closed PRs get a "Riapri" button. */
  onChanged?: () => void;
}) {
  const ref = `${pr.owner}/${pr.repo}#${pr.number}`;
  return (
    <div className={`pr-line ${compact ? "compact" : ""}`}>
      <div className="pr-head">
        {pr.state && <span className={`state state-${pr.state}`}>{STATE_LABEL[pr.state]}</span>}
        <button className="linkish mono" onClick={() => open(pr.html_url)} title="Apri su GitHub">
          {ref}
        </button>
        <span className="pr-title">{pr.title ?? <em className="muted">non ancora letta</em>}</span>
        {pr.author && <span className="muted small">@{pr.author}</span>}
        {pr.state === "closed" && onChanged && <ReopenButton pr={pr} onDone={onChanged} />}
      </div>
      <div className="labels">
        {pr.labels === null ? null : pr.labels.length === 0 ? (
          <span className="muted small">nessuna label</span>
        ) : (
          pr.labels.map((l) => (
            <span
              key={l.name}
              className="label"
              style={l.color ? { background: `#${l.color}`, color: inkFor(l.color) } : undefined}
            >
              {l.name}
            </span>
          ))
        )}
        {pr.error ? (
          <span className="error small" title={pr.error}>
            ⚠ {pr.error}
          </span>
        ) : (
          !compact && pr.checked_at && <span className="muted small">controllata {time(pr.checked_at)}</span>
        )}
      </div>
    </div>
  );
}
