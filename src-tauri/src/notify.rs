//! Desktop notifications: one per poll run that found changes, never one
//! per event. The text is built by a pure function so it can be tested.

use crate::rules::state_label;
use crate::store::EventView;
use tauri::AppHandle;
use tauri_plugin_notification::NotificationExt;

/// More lines than this and the notification becomes a wall of text; the
/// rest is in Attività.
const MAX_LINES: usize = 5;

fn change_text(e: &EventView) -> String {
    match e.kind.as_str() {
        "label_added" => format!("+ {}", e.value),
        "label_removed" => format!("− {}", e.value),
        "state_changed" => format!(
            "{} → {}",
            state_label(e.previous.as_deref().unwrap_or("?")),
            state_label(&e.value)
        ),
        "related_added" => "nuova PR collegata".into(),
        "related_removed" => "PR collegata rimossa".into(),
        other => other.into(),
    }
}

/// Title and body for the changes of one run (`events` in the order they
/// happened), or None when there is nothing to say. Changes on the same
/// task and PR share a line.
pub fn summary(events: &[EventView], archived: u32) -> Option<(String, String)> {
    if events.is_empty() && archived == 0 {
        return None;
    }

    let mut lines: Vec<(String, Vec<String>)> = Vec::new();
    for e in events {
        let head = format!(
            "«{}» {}",
            e.task_name.as_deref().unwrap_or("collegamento eliminato"),
            e.pr_label
        );
        match lines.iter_mut().find(|(h, _)| *h == head) {
            Some((_, changes)) => changes.push(change_text(e)),
            None => lines.push((head, vec![change_text(e)])),
        }
    }

    let mut title = match events.len() {
        0 => String::new(),
        1 => "1 cambiamento".to_string(),
        n => format!("{n} cambiamenti"),
    };
    if archived > 0 {
        let a = if archived == 1 { "1 collegamento archiviato".to_string() } else { format!("{archived} collegamenti archiviati") };
        title = if title.is_empty() { a } else { format!("{title}, {a}") };
    }

    let mut body: Vec<String> =
        lines.iter().take(MAX_LINES).map(|(h, c)| format!("{h}: {}", c.join(", "))).collect();
    if lines.len() > MAX_LINES {
        body.push(format!("…e altri {}", lines.len() - MAX_LINES));
    }
    Some((format!("Odalabtis: {title}"), body.join("\n")))
}

pub fn send(app: &AppHandle, title: &str, body: &str) -> Result<(), String> {
    app.notification()
        .builder()
        .title(title)
        .body(body)
        .show()
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ev(task: &str, pr: &str, kind: &str, value: &str, previous: Option<&str>) -> EventView {
        EventView {
            id: 0,
            at: String::new(),
            kind: kind.into(),
            value: value.into(),
            previous: previous.map(Into::into),
            role: "main".into(),
            link_id: Some(1),
            task_name: Some(task.into()),
            task_url: None,
            pr_label: pr.into(),
            pr_title: None,
            pr_url: None,
            action_summary: None,
            action_status: None,
            action_error: None,
        }
    }

    #[test]
    fn groups_by_task_and_pr() {
        let events = vec![
            ev("Fix login", "acme/api#1", "label_added", "qa", None),
            ev("Fix login", "acme/api#1", "label_removed", "wip", None),
            ev("Fix login", "acme/web#2", "state_changed", "merged", Some("open")),
        ];
        let (title, body) = summary(&events, 1).unwrap();
        assert_eq!(title, "Odalabtis: 3 cambiamenti, 1 collegamento archiviato");
        assert_eq!(body, "«Fix login» acme/api#1: + qa, − wip\n«Fix login» acme/web#2: aperta → mergiata");
    }

    #[test]
    fn long_lists_are_cut_and_empty_runs_are_silent() {
        let events: Vec<EventView> =
            (0..8).map(|i| ev(&format!("T{i}"), "acme/api#1", "label_added", "qa", None)).collect();
        let (title, body) = summary(&events, 0).unwrap();
        assert_eq!(title, "Odalabtis: 8 cambiamenti");
        assert_eq!(body.lines().count(), 6);
        assert!(body.ends_with("…e altri 3"));

        assert!(summary(&[], 0).is_none());
        assert_eq!(summary(&[], 2).unwrap().0, "Odalabtis: 2 collegamenti archiviati");
    }
}
