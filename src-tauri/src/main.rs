#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod catalog;
mod config;
mod copilot;
mod kiro;
#[cfg(debug_assertions)]
mod dev_server;
mod models;
mod usage;

use crate::models::{AppConfig, Overview};

#[tauri::command]
fn load_config() -> Result<AppConfig, String> {
    config::load_config()
}

#[tauri::command]
fn save_config(config: AppConfig) -> Result<(), String> {
    config::save_config(&config)
}

#[tauri::command]
async fn refresh_catalog() -> Result<usize, String> {
    catalog::refresh_catalog().await
}

#[tauri::command]
async fn connect_github(token: String) -> Result<String, String> {
    copilot::connect(token).await
}

#[tauri::command]
fn github_is_connected() -> Result<bool, String> {
    copilot::is_connected()
}

#[tauri::command]
fn disconnect_github() -> Result<(), String> {
    copilot::disconnect()
}

#[tauri::command]
async fn get_copilot_usage(period: String) -> Result<copilot::CopilotUsage, String> {
    copilot::get_usage(&period).await
}

#[tauri::command]
fn get_overview(period: String) -> Result<Overview, String> {
    usage::get_overview(&period)
}

#[tauri::command]
fn get_kiro_usage() -> Result<kiro::KiroUsage, String> {
    kiro::get_usage()
}

#[tauri::command]
async fn github_login_start() -> Result<copilot::DeviceLogin, String> {
    copilot::login_start().await
}

#[tauri::command]
async fn github_login_poll(device_code: String) -> Result<copilot::LoginPoll, String> {
    copilot::login_poll(device_code).await
}

#[tauri::command]
async fn get_copilot_quotas() -> Result<Vec<copilot::AccountQuota>, String> {
    copilot::get_quotas().await
}

#[tauri::command]
async fn github_accounts() -> Result<Vec<String>, String> {
    copilot::list_accounts().await
}

#[tauri::command]
fn github_remove_account(username: String) -> Result<(), String> {
    copilot::remove_account(username)
}

fn main() {
    #[cfg(debug_assertions)]
    dev_server::start();
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            load_config,
            save_config,
            refresh_catalog,
            connect_github,
            github_is_connected,
            disconnect_github,
            get_copilot_usage,
            get_overview,
            get_kiro_usage,
            github_login_start,
            github_login_poll,
            get_copilot_quotas,
            github_accounts,
            github_remove_account
        ])
        .run(tauri::generate_context!())
        .expect("No se pudo iniciar Token Manager");
}
