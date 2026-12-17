mod models;
mod ssh;
mod storage;

use tauri::{AppHandle, Manager, State};

use crate::models::{AppInfo, AppSettings, Host, HostInput, SshConnectRequest};
use crate::ssh::SshManager;
use crate::storage::Storage;

#[tauri::command]
fn get_app_info(app: AppHandle, storage: State<'_, Storage>) -> AppInfo {
    let pkg = app.package_info();
    AppInfo {
        name: pkg.name.clone(),
        version: pkg.version.to_string(),
        config_dir: storage.config_dir().display().to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

#[tauri::command]
fn list_hosts(storage: State<'_, Storage>) -> Result<Vec<Host>, String> {
    storage.list_hosts()
}

#[tauri::command]
fn save_host(storage: State<'_, Storage>, host: HostInput) -> Result<Host, String> {
    storage.save_host(host)
}

#[tauri::command]
fn delete_host(storage: State<'_, Storage>, host_id: String) -> Result<(), String> {
    storage.delete_host(&host_id)
}

#[tauri::command]
fn get_settings(storage: State<'_, Storage>) -> Result<AppSettings, String> {
    storage.get_settings()
}

#[tauri::command]
fn save_settings(storage: State<'_, Storage>, settings: AppSettings) -> Result<AppSettings, String> {
    storage.save_settings(settings)
}

#[tauri::command]
async fn ssh_connect(
    app: AppHandle,
    ssh: State<'_, SshManager>,
    request: SshConnectRequest,
) -> Result<(), String> {
    ssh.connect(app, request).await
}

#[tauri::command]
async fn ssh_write(
    ssh: State<'_, SshManager>,
    session_id: String,
    data: Vec<u8>,
) -> Result<(), String> {
    ssh.write_input(&session_id, data).await
}

#[tauri::command]
async fn ssh_resize(
    ssh: State<'_, SshManager>,
    session_id: String,
    cols: u32,
    rows: u32,
) -> Result<(), String> {
    ssh.resize(&session_id, cols, rows).await
}

#[tauri::command]
async fn ssh_disconnect(ssh: State<'_, SshManager>, session_id: String) -> Result<(), String> {
    ssh.disconnect(&session_id).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let storage = Storage::new().expect("Falha ao inicializar pasta .nucleodti-terminal");
    let ssh_manager = SshManager::new();

    tauri::Builder::default()
        .manage(storage)
        .manage(ssh_manager)
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            list_hosts,
            save_host,
            delete_host,
            get_settings,
            save_settings,
            ssh_connect,
            ssh_write,
            ssh_resize,
            ssh_disconnect,
        ])
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::Destroyed = event {
                let ssh = window.state::<SshManager>().inner().clone();
                tauri::async_runtime::spawn(async move {
                    ssh.disconnect_all().await;
                });
            }
        })
        .run(tauri::generate_context!())
        .expect("Erro ao executar NucleoDTI Terminal");
}
