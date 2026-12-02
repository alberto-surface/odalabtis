import type { Action, AsanaProjectsDetails, AsanaRef, SectionTarget } from "../lib/types";

const TYPES: [Action["type"], string][] = [
  ["noop", "Nessuna azione"],
  ["comment", "Commento"],
  ["set_field", "Imposta campo"],
  ["move_section", "Sposta in sezione"],
  ["complete", "Completa task"],
  ["reopen", "Riapri task"],
];

export const TEMPLATE_VARS =
  "{label} {pr} {pr_title} {pr_url} {repo} {author} {stato} {stato_precedente}";

function defaultFor(type: Action["type"], comment: string): Action {
  switch (type) {
    case "comment":
      return { type, text: comment };
    case "set_field":
      return { type, field_gid: "", field_name: "", option_gid: "", option_name: "" };
    case "move_section":
      return { type, sections: [] };
    default:
      return { type } as Action;
  }
}

const sameName = (a: string, b: string) => a.trim().toLowerCase() === b.trim().toLowerCase();

interface Props {
  value: Action;
  /** Text proposed when the user switches to "Commento". */
  defaultComment: string;
  onChange: (a: Action) => void;
  /** The project's Asana projects, in order. */
  asanaProjects: AsanaRef[];
  /** Their sections and enum fields; null while loading or when there are none. */
  details: AsanaProjectsDetails | null;
}

export function ActionEditor({ value, defaultComment, onChange, asanaProjects, details }: Props) {
  const needsAsana = (t: Action["type"]) => t === "set_field" || t === "move_section";

  return (
    <div className={`action-editor ${value.type === "noop" ? "is-noop" : ""}`}>
      <select
        value={value.type}
        onChange={(e) => onChange(defaultFor(e.target.value as Action["type"], defaultComment))}
      >
        {TYPES.map(([t, label]) => (
          <option key={t} value={t} disabled={needsAsana(t) && !details}>
            {label}
            {needsAsana(t) && !details ? " (serve un progetto Asana)" : ""}
          </option>
        ))}
      </select>

      {value.type === "comment" && (
        <textarea
          rows={3}
          value={value.text}
          onChange={(e) => onChange({ ...value, text: e.target.value })}
          title={`Variabili: ${TEMPLATE_VARS}`}
        />
      )}

      {value.type === "move_section" && details && (
        <SectionTargets
          targets={value.sections}
          asanaProjects={asanaProjects}
          details={details}
          onChange={(sections) => onChange({ type: "move_section", sections })}
        />
      )}

      {value.type === "set_field" && details && (
        <>
          <select
            value={value.field_gid}
            onChange={(e) => {
              const f = details.enum_fields.find((x) => x.gid === e.target.value);
              onChange({
                ...value,
                field_gid: f?.gid ?? "",
                field_name: f?.name ?? "",
                option_gid: "",
                option_name: "",
              });
            }}
          >
            <option value="">— campo —</option>
            {details.enum_fields.map((f) => (
              <option key={f.gid} value={f.gid}>
                {f.name}
              </option>
            ))}
          </select>
          {value.field_gid && (
            <select
              value={value.option_gid}
              onChange={(e) => {
                const f = details.enum_fields.find((x) => x.gid === value.field_gid);
                const o = f?.options.find((x) => x.gid === e.target.value);
                onChange({ ...value, option_gid: o?.gid ?? "", option_name: o?.name ?? "" });
              }}
            >
              <option value="">— valore —</option>
              {details.enum_fields
                .find((x) => x.gid === value.field_gid)
                ?.options.map((o) => (
                  <option key={o.gid} value={o.gid}>
                    {o.name}
                  </option>
                ))}
            </select>
          )}
        </>
      )}

      {needsAsana(value.type) && !details && (
        <span className="warn small">associa almeno un progetto Asana per scegliere</span>
      )}
    </div>
  );
}

/**
 * One section per Asana project. Picking a section in one project fills
 * the projects still without one with the section of the same name, when
 * they have it; every choice stays editable.
 */
function SectionTargets({
  targets,
  asanaProjects,
  details,
  onChange,
}: {
  targets: SectionTarget[];
  asanaProjects: AsanaRef[];
  details: AsanaProjectsDetails;
  onChange: (t: SectionTarget[]) => void;
}) {
  const sectionsOf = (gid: string) => details.projects.find((p) => p.gid === gid)?.sections ?? [];

  const choose = (project: AsanaRef, sectionGid: string) => {
    const byProject = new Map(targets.map((t) => [t.project_gid, t]));
    byProject.delete(project.gid);
    const section = sectionsOf(project.gid).find((s) => s.gid === sectionGid);
    if (section) {
      byProject.set(project.gid, {
        project_gid: project.gid,
        project_name: project.name,
        section_gid: section.gid,
        section_name: section.name,
      });
      for (const other of asanaProjects) {
        if (byProject.has(other.gid)) continue;
        const match = sectionsOf(other.gid).find((s) => sameName(s.name, section.name));
        if (match) {
          byProject.set(other.gid, {
            project_gid: other.gid,
            project_name: other.name,
            section_gid: match.gid,
            section_name: match.name,
          });
        }
      }
    }
    // Keep the project order of the editor.
    onChange(asanaProjects.map((p) => byProject.get(p.gid)).filter((t): t is SectionTarget => !!t));
  };

  return (
    <div className="section-targets">
      {asanaProjects.map((p) => {
        const current = targets.find((t) => t.project_gid === p.gid);
        return (
          <label key={p.gid} className="section-target">
            <span className="muted small">{p.name}</span>
            <select value={current?.section_gid ?? ""} onChange={(e) => choose(p, e.target.value)}>
              <option value="">— non spostare —</option>
              {sectionsOf(p.gid).map((s) => (
                <option key={s.gid} value={s.gid}>
                  {s.name}
                </option>
              ))}
            </select>
          </label>
        );
      })}
    </div>
  );
}
