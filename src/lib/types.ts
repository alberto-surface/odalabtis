export type Backend = "keyring" | "database" | "none";

export interface ServiceStatus {
  connected: boolean;
  backend: Backend;
  identity: string | null;
}

export interface AppSettings {
  poll_enabled: boolean;
  poll_minutes: number;
  dry_run: boolean;
  retention_days: number;
}

export interface PollReport {
  checked: number;
  not_modified: number;
  failed: number;
  events: number;
  actions_planned: number;
  actions_done: number;
  actions_failed: number;
  archived: number;
}

export interface PollStatus {
  running: boolean;
  last_run_at: string | null;
  next_run_at: string | null;
  last_report: PollReport | null;
  last_error: string | null;
}

export interface AppStatus {
  github: ServiceStatus;
  asana: ServiceStatus;
  asana_workspace: { gid: string; name: string } | null;
  settings: AppSettings;
  poll: PollStatus;
  db_path: string;
  version: string;
}

export interface Label {
  name: string;
  color: string | null;
}

export type PrState = "draft" | "open" | "closed" | "merged";

export interface Pr {
  id: number;
  owner: string;
  repo: string;
  number: number;
  title: string | null;
  html_url: string | null;
  state: PrState | null;
  author: string | null;
  labels: Label[] | null;
  checked_at: string | null;
  error: string | null;
}

export interface AsanaTask {
  gid: string;
  name: string;
  permalink_url: string | null;
  completed: boolean;
}

export interface AsanaWorkspace {
  gid: string;
  name: string;
}

export interface Link {
  id: number;
  active: boolean;
  created_at: string;
  archived_at: string | null;
  task: { gid: string; name: string; permalink_url: string | null };
  project: { id: number; name: string } | null;
  pr: Pr;
  related: Pr[];
}

export type EventKind =
  | "label_added"
  | "label_removed"
  | "state_changed"
  | "related_added"
  | "related_removed";

export interface EventItem {
  id: number;
  at: string;
  kind: EventKind;
  value: string;
  previous: string | null;
  role: "main" | "related";
  link_id: number | null;
  task_name: string | null;
  task_url: string | null;
  pr_label: string;
  pr_title: string | null;
  pr_url: string | null;
  action_summary: string | null;
  action_status: ActionStatus | null;
  action_error: string | null;
}

export type ActionStatus = "dry_run" | "pending" | "done" | "failed";

export interface AsanaRef {
  gid: string;
  name: string;
}

export interface RepoRow {
  owner: string;
  repo: string;
  is_main: boolean;
  labels_synced_at: string | null;
  labels_error: string | null;
  label_count: number;
}

export interface Project {
  id: number;
  name: string;
  asana_project_gid: string | null;
  asana_project_name: string | null;
  repos: RepoRow[];
}

export interface ProjectInput {
  id: number | null;
  name: string;
  main_repo: string;
  sub_repos: string[];
  asana_project_gid: string | null;
  asana_project_name: string | null;
}

export interface ProjectLabel {
  name: string;
  color: string | null;
  description: string | null;
  repos: string[];
}

export type Action =
  | { type: "noop" }
  | { type: "comment"; text: string }
  | {
      type: "set_field";
      field_gid: string;
      field_name: string;
      option_gid: string;
      option_name: string;
    }
  | { type: "move_section"; section_gid: string; section_name: string }
  | { type: "complete" }
  | { type: "reopen" };

export type RuleOn = "added" | "removed";

export interface Rule {
  label: string;
  on: RuleOn;
  action: Action;
}

export interface LogEntry {
  id: number;
  at: string;
  level: "info" | "warn" | "error";
  source: string;
  message: string;
}

export interface StateRule {
  state: PrState;
  action: Action;
  /** The state counts as done: the link is archived when all its PRs are done. */
  archive: boolean;
}

export interface AsanaProjectDetails {
  sections: AsanaRef[];
  enum_fields: { gid: string; name: string; options: AsanaRef[] }[];
}
