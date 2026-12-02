mod actions;
mod applog;
mod asana;
mod commands;
mod config;
mod db;
mod diff;
mod error;
mod github;
mod notify;
mod poller;
mod projects;
mod refs;
mod rules;
mod secret;
mod store;

use error::{AppError, AppResult};
use secret::{Service, Vault};
use std::sync::{Mutex, MutexGuard};
use tauri::Manager;

pub struct Db(pub Mutex<rusqlite::Connection>);
pub struct DbPath(pub String);
pub struct Http(pub reqwest::Client);
pub struct Secrets(pub Mutex<Vault>);

impl Db {
    pub fn conn(&self) -> AppResult<MutexGuard<'_, rusqlite::Connection>> {
        self.0.lock().map_err(|e| AppError::msg(e.to_string()))
    }
}

impl Secrets {
    pub fn lock(&self) -> AppResult<MutexGuard<'_, Vault>> {
        self.0.lock().map_err(|e| AppError::msg(e.to_string()))
    }

    pub fn token(&self, s: Service) -> AppResult<String> {
        self.lock()?.get(s).token.clone().ok_or(AppError::NoToken(s.label()))
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            let db_path = data_dir.join("odalabtis.db");
            let conn = db::open(&db_path)
                .map_err(|e| Box::<dyn std::error::Error>::from(format!("db init failed: {e}")))?;
            let vault = secret::load_all(&conn);

            app.manage(Db(Mutex::new(conn)));
            app.manage(DbPath(db_path.to_string_lossy().into_owned()));
            app.manage(Secrets(Mutex::new(vault)));
            app.manage(Http(
                reqwest::Client::builder()
                    // GitHub rejects requests without a User-Agent.
                    .user_agent(concat!("odalabtis/", env!("CARGO_PKG_VERSION")))
                    .timeout(std::time::Duration::from_secs(30))
                    .build()
                    .map_err(|e| {
                        Box::<dyn std::error::Error>::from(format!("http init failed: {e}"))
                    })?,
            ));
            app.manage(poller::Poller::default());
            poller::spawn(app.handle().clone());

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_status,
            commands::set_github_token,
            commands::import_github_token_from_gh,
            commands::clear_github_token,
            commands::set_asana_token,
            commands::clear_asana_token,
            commands::list_asana_workspaces,
            commands::set_asana_workspace,
            commands::search_asana_tasks,
            commands::create_link,
            commands::list_links,
            commands::reopen_pr,
            commands::change_link_task,
            commands::recheck_link_task,
            commands::add_related_pr,
            commands::remove_related_pr,
            commands::restore_related_pr,
            commands::count_archived_links,
            commands::archive_link,
            commands::restore_link,
            commands::set_link_active,
            commands::delete_link,
            commands::list_events,
            commands::list_logs,
            commands::clear_logs,
            commands::update_settings,
            commands::run_poll_now,
            commands::test_notification,
            commands::list_projects,
            commands::save_project,
            commands::sync_project_labels,
            commands::delete_project,
            commands::detect_submodules,
            commands::project_labels,
            commands::list_rules,
            commands::save_rules,
            commands::list_state_rules,
            commands::save_state_rules,
            commands::search_asana_projects,
            commands::asana_projects_details,
            commands::project_for_pr,
            commands::set_link_asana_project,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
