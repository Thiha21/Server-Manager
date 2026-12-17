#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
mod backup;
mod builds;
mod credentials;
mod database;
mod deployment;
mod files;
mod process;
mod progress;
mod proxy;
mod servers;
mod ssh;
mod storage;
mod terminal;
#[cfg(test)]
mod tests;
use crate::credentials::IMPORTED_ACCOUNTS;
use crate::storage::{initialize, Store};
use crate::terminal::Terms;
use std::fs;
use std::path::Path;
use tauri::Manager;

type Result<T> = std::result::Result<T, String>;

pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            fs::create_dir_all(&dir)?;
            let imported = dir.join("imported-accounts.json");
            if imported.exists() {
                let accounts = serde_json::from_slice(&fs::read(imported)?)?;
                let _ = IMPORTED_ACCOUNTS.set(accounts);
            }
            let store = Store(Path::new(&dir).join("manager.sqlite"));
            initialize(&store.db()?)?;
            app.manage(store);
            app.manage(Terms::default());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            servers::servers,
            servers::save_server,
            servers::delete_server,
            servers::clear_password,
            database::mongo::save_mongo,
            database::mongo::clear_mongo_password,
            database::redis::redis_save,
            database::redis::redis_forget,
            database::redis::redis_check,
            database::mongo_backup::mongo_backup,
            database::mongo_backup::mongo_backup_dir,
            database::mongo_backup::mongo_backup_list,
            database::mongo_backup::mongo_restore,
            database::mongo::mongo_databases,
            database::mongo::mongo_query,
            deployment::deploy::deploy_service,
            deployment::backup::backup_service,
            deployment::backup::backup_list,
            deployment::backup::restore_service,
            deployment::environment::env_read,
            deployment::environment::env_write,
            storage::setting,
            storage::save_setting,
            storage::history,
            builds::build_mac,
            deployment::dotnet::check_publish,
            database::postgres::postgres_action,
            database::postgres::postgres_backups,
            deployment::services::process_action,
            deployment::node::build_service,
            builds::build_windows_installer,
            files::fs_list,
            files::fs_download,
            files::fs_upload,
            proxy::proxy_get,
            proxy::proxy_set,
            ssh::fix_key_permissions,
            terminal::term_open,
            terminal::term_write,
            terminal::term_resize,
            terminal::term_close
        ])
        .run(tauri::generate_context!())
        .expect("Unable to start Server Manager")
}
