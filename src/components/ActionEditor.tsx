import type { Action, AsanaProjectDetails } from "../lib/types";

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
      return { type, section_gid: "", section_name: "" };
    default:
      return { type } as Action;
  }
}

interface Props {
  value: Action;
  /** Text proposed when the user switches to "Commento". */
  defaultComment: string;
  onChange: (a: Action) => void;
  /** Sections and enum fields of the project's Asana project; null = none attached. */
  details: AsanaProjectDetails | null;
}

export function ActionEditor({ value, defaultComment, onChange, details }: Props) {
  return (
    <div className={`action-editor ${value.type === "noop" ? "is-noop" : ""}`}>
      <select
        value={value.type}
        onChange={(e) => onChange(defaultFor(e.target.value as Action["type"], defaultComment))}
      >
        {TYPES.map(([t, label]) => (
          <option
            key={t}
            value={t}
            disabled={(t === "set_field" || t === "move_section") && !details}
          >
            {label}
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
        <select
          value={value.section_gid}
          onChange={(e) => {
            const s = details.sections.find((x) => x.gid === e.target.value);
            onChange({ ...value, section_gid: s?.gid ?? "", section_name: s?.name ?? "" });
          }}
        >
          <option value="">— sezione —</option>
          {details.sections.map((s) => (
            <option key={s.gid} value={s.gid}>
              {s.name}
            </option>
          ))}
        </select>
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

      {(value.type === "set_field" || value.type === "move_section") && !details && (
        <span className="warn small">associa un progetto Asana per scegliere</span>
      )}
    </div>
  );
}
