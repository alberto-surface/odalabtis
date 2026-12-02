//! What changed on a PR between two fetches. Pure, so the interesting part
//! of the poller is testable without the network.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    LabelAdded(String),
    LabelRemoved(String),
    StateChanged { from: String, to: String },
}

impl Change {
    pub fn kind(&self) -> &'static str {
        match self {
            Change::LabelAdded(_) => "label_added",
            Change::LabelRemoved(_) => "label_removed",
            Change::StateChanged { .. } => "state_changed",
        }
    }

    pub fn value(&self) -> &str {
        match self {
            Change::LabelAdded(l) | Change::LabelRemoved(l) => l,
            Change::StateChanged { to, .. } => to,
        }
    }

    /// For label changes, the rule side it triggers: "added" | "removed".
    pub fn label_on(&self) -> Option<&'static str> {
        match self {
            Change::LabelAdded(_) => Some("added"),
            Change::LabelRemoved(_) => Some("removed"),
            Change::StateChanged { .. } => None,
        }
    }

    pub fn previous(&self) -> Option<&str> {
        match self {
            Change::StateChanged { from, .. } => Some(from),
            _ => None,
        }
    }
}

/// GitHub spreads the lifecycle over three fields (`state`, `draft`,
/// `merged`); the app reasons on one.
pub fn effective_state(state: &str, draft: bool, merged: bool) -> &'static str {
    if merged {
        "merged"
    } else if state == "closed" {
        "closed"
    } else if draft {
        "draft"
    } else {
        "open"
    }
}

/// Label names are compared case-insensitively, as GitHub does: renaming
/// `Ready` to `ready` is not a remove plus an add. `old_state` is None
/// when there is no previous fetch, and then no state change is reported.
pub fn diff(old: &[String], new: &[String], old_state: Option<&str>, new_state: &str) -> Vec<Change> {
    let has = |set: &[String], l: &str| set.iter().any(|x| x.eq_ignore_ascii_case(l));
    let mut out = Vec::new();
    for l in old {
        if !has(new, l) {
            out.push(Change::LabelRemoved(l.clone()));
        }
    }
    for l in new {
        if !has(old, l) {
            out.push(Change::LabelAdded(l.clone()));
        }
    }
    if let Some(from) = old_state {
        if from != new_state {
            out.push(Change::StateChanged { from: from.to_string(), to: new_state.to_string() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(xs: &[&str]) -> Vec<String> {
        xs.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn label_and_state_changes() {
        let changes = diff(
            &v(&["wip", "backend"]),
            &v(&["Backend", "ready-for-qa"]),
            Some("open"),
            "merged",
        );
        assert_eq!(
            changes,
            vec![
                Change::LabelRemoved("wip".into()),
                Change::LabelAdded("ready-for-qa".into()),
                Change::StateChanged { from: "open".into(), to: "merged".into() },
            ]
        );
    }

    #[test]
    fn nothing_changed() {
        assert!(diff(&v(&["a"]), &v(&["a"]), Some("open"), "open").is_empty());
        assert!(diff(&[], &[], None, "open").is_empty());
    }

    #[test]
    fn effective_state_precedence() {
        assert_eq!(effective_state("closed", false, true), "merged");
        assert_eq!(effective_state("closed", true, false), "closed");
        assert_eq!(effective_state("open", true, false), "draft");
        assert_eq!(effective_state("open", false, false), "open");
    }
}
