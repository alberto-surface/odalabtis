//! The Asana side of a rule: what an action is, how its template is
//! rendered for a concrete change, how it reads in the UI. Pure.

use serde::{Deserialize, Serialize};

/// Where "Sposta in sezione" sends a task followed in a given Asana
/// project. Sections belong to one project, so a rule carries one target
/// per project; a project without a target means "don't move".
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SectionTarget {
    pub project_gid: String,
    pub project_name: String,
    pub section_gid: String,
    pub section_name: String,
}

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
    /// In a rule: one target per Asana project. Once resolved for a link:
    /// exactly the one target of the link's Asana project.
    MoveSection {
        sections: Vec<SectionTarget>,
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
            Action::MoveSection { sections }
                if sections.is_empty() || sections.iter().any(|s| s.section_gid.is_empty()) =>
            {
                Err("scegli la sezione in almeno un progetto Asana".into())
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
            Action::MoveSection { sections } => match sections.as_slice() {
                [one] => format!("sposta in «{}» ({})", one.section_name, one.project_name),
                many => format!("sposta in sezione ({} progetti Asana)", many.len()),
            },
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

/// The action as it will run for this change on a link followed in
/// `asana_project` (gid). Ok(None): nothing to do (no section chosen for
/// that project). Err: the action can't run, and the reason is what
/// Attività should show.
pub fn resolve(action: &Action, ctx: &Context, asana_project: Option<&str>) -> Result<Option<Action>, String> {
    match action {
        Action::Noop => Ok(None),
        Action::Comment { text } => Ok(Some(Action::Comment { text: render(text, ctx) })),
        Action::MoveSection { sections } => {
            let Some(project) = asana_project else {
                return Err("il collegamento non ha un progetto Asana: sceglilo da «Modifica»".into());
            };
            Ok(sections
                .iter()
                .find(|s| s.project_gid == project)
                .map(|s| Action::MoveSection { sections: vec![s.clone()] }))
        }
        other => Ok(Some(other.clone())),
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

    fn target(project: &str, section: &str) -> SectionTarget {
        SectionTarget {
            project_gid: project.into(),
            project_name: format!("P{project}"),
            section_gid: section.into(),
            section_name: format!("S{section}"),
        }
    }

    #[test]
    fn resolve_renders_comments_and_picks_the_section() {
        let c = resolve(&Action::Comment { text: "{label}!".into() }, &ctx(), None).unwrap();
        assert_eq!(c, Some(Action::Comment { text: "qa!".into() }));
        assert_eq!(resolve(&Action::Complete, &ctx(), None).unwrap(), Some(Action::Complete));
        assert_eq!(resolve(&Action::Noop, &ctx(), Some("1")).unwrap(), None);

        let mv = Action::MoveSection { sections: vec![target("1", "10"), target("2", "20")] };
        assert_eq!(
            resolve(&mv, &ctx(), Some("2")).unwrap(),
            Some(Action::MoveSection { sections: vec![target("2", "20")] })
        );
        assert_eq!(resolve(&mv, &ctx(), Some("3")).unwrap(), None, "no target: don't move");
        assert!(resolve(&mv, &ctx(), None).is_err(), "link without Asana project");
        assert_eq!(
            resolve(&mv, &ctx(), Some("1")).unwrap().unwrap().summary(),
            "sposta in «S10» (P1)"
        );
    }

    #[test]
    fn json_shape_is_tagged() {
        let a = Action::MoveSection { sections: vec![target("1", "10")] };
        let j = serde_json::to_string(&a).unwrap();
        assert_eq!(
            j,
            r#"{"type":"move_section","sections":[{"project_gid":"1","project_name":"P1","section_gid":"10","section_name":"S10"}]}"#
        );
        assert_eq!(serde_json::from_str::<Action>(r#"{"type":"noop"}"#).unwrap(), Action::Noop);
    }

    #[test]
    fn validation_and_summary() {
        assert!(Action::Comment { text: "  ".into() }.validate().is_err());
        assert!(Action::MoveSection { sections: vec![] }.validate().is_err());
        assert!(Action::MoveSection { sections: vec![target("1", "")] }.validate().is_err());
        assert!(Action::Noop.validate().is_ok());
        assert_eq!(Action::Comment { text: "riga uno\nriga due".into() }.summary(), "commento: riga uno…");
    }
}
