//! The Asana side of a rule: what an action is, how its template is
//! rendered for a concrete change, how it reads in the UI. Pure.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Action {
    Noop,
    Comment {
        text: String,
    },
    /// Enum custom fields only, for now: the common "Stato dev" case.
    SetField {
        field_gid: String,
        field_name: String,
        option_gid: String,
        option_name: String,
    },
    MoveSection {
        section_gid: String,
        section_name: String,
    },
    Complete,
    Reopen,
}

impl Action {
    pub fn is_noop(&self) -> bool {
        matches!(self, Action::Noop)
    }

    /// Sections and fields belong to an Asana project: these actions make
    /// sense only when the app project is attached to one.
    pub fn needs_asana_project(&self) -> bool {
        matches!(self, Action::SetField { .. } | Action::MoveSection { .. })
    }

    pub fn validate(&self) -> Result<(), String> {
        match self {
            Action::Comment { text } if text.trim().is_empty() => {
                Err("il testo del commento è vuoto".into())
            }
            Action::SetField { field_gid, option_gid, .. }
                if field_gid.is_empty() || option_gid.is_empty() =>
            {
                Err("scegli il campo e il valore".into())
            }
            Action::MoveSection { section_gid, .. } if section_gid.is_empty() => {
                Err("scegli la sezione".into())
            }
            _ => Ok(()),
        }
    }

    pub fn summary(&self) -> String {
        match self {
            Action::Noop => "nessuna azione".into(),
            Action::Comment { text } => {
                let first = text.lines().next().unwrap_or("").trim();
                let short: String = first.chars().take(80).collect();
                let cut = short.len() < first.len() || text.trim().lines().count() > 1;
                format!("commento: {short}{}", if cut { "…" } else { "" })
            }
            Action::SetField { field_name, option_name, .. } => {
                format!("{field_name} = {option_name}")
            }
            Action::MoveSection { section_name, .. } => format!("sposta in «{section_name}»"),
            Action::Complete => "completa il task".into(),
            Action::Reopen => "riapri il task".into(),
        }
    }
}

/// What a comment template can refer to.
pub struct Context<'a> {
    pub label: &'a str,
    pub pr: String,
    pub pr_title: &'a str,
    pub pr_url: &'a str,
    pub repo: String,
    pub author: &'a str,
    pub state: &'a str,
    /// For state changes, the state the PR left; empty otherwise.
    pub previous_state: &'a str,
}

pub fn state_label(state: &str) -> &str {
    match state {
        "draft" => "bozza",
        "open" => "aperta",
        "closed" => "chiusa",
        "merged" => "mergiata",
        other => other,
    }
}

/// `{name}` placeholders; unknown ones are left as typed, so a typo shows
/// up in the comment rather than vanishing.
pub fn render(template: &str, ctx: &Context) -> String {
    [
        ("{label}", ctx.label),
        ("{pr}", ctx.pr.as_str()),
        ("{pr_title}", ctx.pr_title),
        ("{pr_url}", ctx.pr_url),
        ("{repo}", ctx.repo.as_str()),
        ("{author}", ctx.author),
        ("{stato}", state_label(ctx.state)),
        ("{stato_precedente}", state_label(ctx.previous_state)),
    ]
    .iter()
    .fold(template.to_string(), |acc, (k, v)| acc.replace(k, v))
}

/// The action as it will run for this change.
pub fn resolve(action: &Action, ctx: &Context) -> Action {
    match action {
        Action::Comment { text } => Action::Comment { text: render(text, ctx) },
        other => other.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx() -> Context<'static> {
        Context {
            label: "qa",
            pr: "acme/api#7".into(),
            pr_title: "Fix login",
            pr_url: "https://github.com/acme/api/pull/7",
            repo: "acme/api".into(),
            author: "al",
            state: "merged",
            previous_state: "open",
        }
    }

    #[test]
    fn renders_placeholders() {
        let out = render(
            "«{label}» su {pr} ({pr_title}, {stato_precedente} → {stato}) di @{author} {pr_url} {nope}",
            &ctx(),
        );
        assert_eq!(
            out,
            "«qa» su acme/api#7 (Fix login, aperta → mergiata) di @al https://github.com/acme/api/pull/7 {nope}"
        );
    }

    #[test]
    fn resolve_only_touches_comments() {
        let c = resolve(&Action::Comment { text: "{label}!".into() }, &ctx());
        assert_eq!(c, Action::Comment { text: "qa!".into() });
        assert_eq!(resolve(&Action::Complete, &ctx()), Action::Complete);
    }

    #[test]
    fn json_shape_is_tagged() {
        let a = Action::MoveSection { section_gid: "1".into(), section_name: "QA".into() };
        let j = serde_json::to_string(&a).unwrap();
        assert_eq!(j, r#"{"type":"move_section","section_gid":"1","section_name":"QA"}"#);
        assert_eq!(serde_json::from_str::<Action>(r#"{"type":"noop"}"#).unwrap(), Action::Noop);
    }

    #[test]
    fn validation_and_summary() {
        assert!(Action::Comment { text: "  ".into() }.validate().is_err());
        assert!(Action::MoveSection { section_gid: "".into(), section_name: "".into() }
            .validate()
            .is_err());
        assert!(Action::Noop.validate().is_ok());
        assert_eq!(Action::Comment { text: "riga uno\nriga due".into() }.summary(), "commento: riga uno…");
    }
}
