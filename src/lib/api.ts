import { invoke } from "@tauri-apps/api/core";
import type {
  AppSettings,
  AppStatus,
  AsanaProjectsDetails,
  AsanaRef,
  AsanaTask,
  AsanaWorkspace,
  EventItem,
  Link,
  LogEntry,
  PollReport,
  Project,
  ProjectInput,
  ProjectLabel,
  Rule,
  StateRule,
} from "./types";

export const api = {
  getStatus: () => invoke<AppStatus>("get_status"),

  setGithubToken: (token: string) => invoke<string>("set_github_token", { token }),
  importGithubTokenFromGh: () => invoke<string>("import_github_token_from_gh"),
  clearGithubToken: () => invoke<void>("clear_github_token"),

  setAsanaToken: (token: string) => invoke<string>("set_asana_token", { token }),
  clearAsanaToken: () => invoke<void>("clear_asana_token"),
  listAsanaWorkspaces: () => invoke<AsanaWorkspace[]>("list_asana_workspaces"),
  setAsanaWorkspace: (gid: string, name: string) =>
    invoke<void>("set_asana_workspace", { gid, name }),
  searchAsanaTasks: (query: string) => invoke<AsanaTask[]>("search_asana_tasks", { query }),

  createLink: (pr: string, taskGid: string, asanaProjectGid: string | null) =>
    invoke<Link>("create_link", { pr, taskGid, asanaProjectGid }),
  listLinks: (archived = false) => invoke<Link[]>("list_links", { archived }),
  changeLinkTask: (id: number, taskGid: string) =>
    invoke<Link>("change_link_task", { id, taskGid }),
  recheckLinkTask: (id: number) => invoke<Link>("recheck_link_task", { id }),
  addRelatedPr: (id: number, pr: string) => invoke<Link>("add_related_pr", { id, pr }),
  removeRelatedPr: (id: number, prId: number) => invoke<Link>("remove_related_pr", { id, prId }),
  restoreRelatedPr: (id: number, prId: number) =>
    invoke<Link>("restore_related_pr", { id, prId }),
  reopenPr: (prId: number) => invoke<number>("reopen_pr", { prId }),
  countArchivedLinks: () => invoke<number>("count_archived_links"),
  archiveLink: (id: number) => invoke<void>("archive_link", { id }),
  restoreLink: (id: number) => invoke<void>("restore_link", { id }),
  setLinkActive: (id: number, active: boolean) =>
    invoke<void>("set_link_active", { id, active }),
  deleteLink: (id: number) => invoke<void>("delete_link", { id }),
  listEvents: (limit?: number) => invoke<EventItem[]>("list_events", { limit: limit ?? null }),

  listLogs: (problemsOnly: boolean, limit?: number) =>
    invoke<LogEntry[]>("list_logs", { problemsOnly, limit: limit ?? null }),
  clearLogs: () => invoke<void>("clear_logs"),

  updateSettings: (settings: AppSettings) =>
    invoke<AppSettings>("update_settings", { settings }),
  testNotification: () => invoke<void>("test_notification"),
  runPollNow: () => invoke<PollReport>("run_poll_now"),

  listProjects: () => invoke<Project[]>("list_projects"),
  saveProject: (input: ProjectInput) => invoke<Project>("save_project", { input }),
  syncProjectLabels: (id: number) => invoke<Project>("sync_project_labels", { id }),
  deleteProject: (id: number) => invoke<void>("delete_project", { id }),
  detectSubmodules: (mainRepo: string) => invoke<string[]>("detect_submodules", { mainRepo }),
  projectLabels: (id: number) => invoke<ProjectLabel[]>("project_labels", { id }),
  listRules: (projectId: number) => invoke<Rule[]>("list_rules", { projectId }),
  saveRules: (projectId: number, rules: Rule[]) =>
    invoke<Rule[]>("save_rules", { projectId, rules }),
  listStateRules: (projectId: number) => invoke<StateRule[]>("list_state_rules", { projectId }),
  saveStateRules: (projectId: number, rules: StateRule[]) =>
    invoke<StateRule[]>("save_state_rules", { projectId, rules }),

  searchAsanaProjects: (query: string) => invoke<AsanaRef[]>("search_asana_projects", { query }),
  asanaProjectsDetails: (gids: string[]) =>
    invoke<AsanaProjectsDetails>("asana_projects_details", { gids }),
  projectForPr: (pr: string) => invoke<Project | null>("project_for_pr", { pr }),
  setLinkAsanaProject: (id: number, asanaProjectGid: string) =>
    invoke<Link>("set_link_asana_project", { id, asanaProjectGid }),
};
