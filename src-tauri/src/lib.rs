mod ai;
mod backup;
mod models;
mod multi_exec;
mod network;
mod sftp;
mod ssh;
mod storage;
mod updater;

use std::collections::HashSet;

use tauri::{AppHandle, Manager, State};

use crate::ai::AiManager;
use crate::models::{
    AiChatRequest, AiPromptPreviewRequest, AppInfo, AppSettings, BackupPreview, BackupSummary,
    Host, HostInput, HostStatusResult, MacroInput, MacroItem, MultiExecHostResult,
    MultiExecRequest, ProviderModelInfo, SftpDirListing, SshConnectRequest, UpdateInfo,
    DEFAULT_AI_SYSTEM_PROMPT,
};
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
async fn check_hosts_status(
    storage: State<'_, Storage>,
    host_ids: Option<Vec<String>>,
    timeout_ms: Option<u64>,
) -> Result<Vec<HostStatusResult>, String> {
    let all_hosts = storage.list_hosts()?;
    let hosts_to_check = match host_ids {
        Some(ids) if !ids.is_empty() => {
            let filter: HashSet<String> = ids.into_iter().collect();
            all_hosts
                .into_iter()
                .filter(|h| filter.contains(&h.id))
                .collect()
        }
        _ => all_hosts,
    };
    Ok(network::probe_hosts_tcp(hosts_to_check, timeout_ms).await)
}

#[tauri::command]
fn list_macros(storage: State<'_, Storage>) -> Result<Vec<MacroItem>, String> {
    storage.list_macros()
}

#[tauri::command]
fn save_macro(storage: State<'_, Storage>, item: MacroInput) -> Result<MacroItem, String> {
    storage.save_macro(item)
}

#[tauri::command]
fn delete_macro(storage: State<'_, Storage>, macro_id: String) -> Result<(), String> {
    storage.delete_macro(&macro_id)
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

#[tauri::command]
async fn ssh_disconnect_all(ssh: State<'_, SshManager>) -> Result<(), String> {
    ssh.disconnect_all().await;
    Ok(())
}

#[tauri::command]
async fn sftp_list_dir(
    ssh: State<'_, SshManager>,
    session_id: String,
    path: Option<String>,
) -> Result<SftpDirListing, String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    let res = sftp::list_dir(&sftp_session, path).await;
    if res.is_err() {
        ssh.reset_sftp(&session_id).await;
    }
    res
}

#[tauri::command]
async fn sftp_upload_file(
    ssh: State<'_, SshManager>,
    session_id: String,
    local_path: String,
    remote_dir: String,
) -> Result<String, String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    sftp::upload_file(&sftp_session, &local_path, &remote_dir).await
}

#[tauri::command]
async fn sftp_download_file(
    ssh: State<'_, SshManager>,
    session_id: String,
    remote_path: String,
    local_path: String,
) -> Result<u64, String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    sftp::download_file(&sftp_session, &remote_path, &local_path).await
}

#[tauri::command]
async fn sftp_create_dir(
    ssh: State<'_, SshManager>,
    session_id: String,
    path: String,
) -> Result<(), String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    sftp::create_dir(&sftp_session, &path).await
}

#[tauri::command]
async fn sftp_rename(
    ssh: State<'_, SshManager>,
    session_id: String,
    old_path: String,
    new_path: String,
) -> Result<(), String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    sftp::rename(&sftp_session, &old_path, &new_path).await
}

#[tauri::command]
async fn sftp_delete(
    ssh: State<'_, SshManager>,
    session_id: String,
    path: String,
    is_dir: bool,
) -> Result<(), String> {
    let sftp_session = ssh.get_or_open_sftp(&session_id).await?;
    sftp::delete(&sftp_session, &path, is_dir).await
}

#[tauri::command]
async fn exec_multi_host(
    app: AppHandle,
    storage: State<'_, Storage>,
    request: MultiExecRequest,
) -> Result<Vec<MultiExecHostResult>, String> {
    let commands = request.commands.trim().to_string();
    if commands.is_empty() {
        return Err("Informe ao menos um comando para executar.".to_string());
    }
    if request.host_ids.is_empty() {
        return Err("Selecione ao menos um host.".to_string());
    }

    let selected_ids: HashSet<String> = request.host_ids.iter().cloned().collect();
    let all_hosts = storage.list_hosts()?;
    let ordered_hosts: Vec<Host> = request
        .host_ids
        .iter()
        .filter_map(|id| {
            all_hosts
                .iter()
                .find(|h| &h.id == id && selected_ids.contains(&h.id))
                .cloned()
        })
        .collect();

    if ordered_hosts.is_empty() {
        return Err("Nenhum dos hosts selecionados foi encontrado.".to_string());
    }

    let timeout_secs = request.timeout_secs.unwrap_or(20);
    let max_concurrency = request.max_concurrency.unwrap_or(6);

    Ok(multi_exec::run_multi_host_exec(
        app,
        request.run_id,
        ordered_hosts,
        commands,
        timeout_secs,
        max_concurrency,
    )
    .await)
}

#[tauri::command]
async fn ai_chat_send(
    app: AppHandle,
    storage: State<'_, Storage>,
    ssh: State<'_, SshManager>,
    ai_manager: State<'_, AiManager>,
    request: AiChatRequest,
) -> Result<(), String> {
    ai_manager
        .run_chat(app, storage.inner(), ssh.inner(), request)
        .await
}

#[tauri::command]
async fn ai_chat_cancel(
    ai_manager: State<'_, AiManager>,
    session_id: String,
    request_id: Option<String>,
) -> Result<bool, String> {
    Ok(ai_manager
        .cancel_chat(&session_id, request_id.as_deref())
        .await)
}

#[tauri::command]
async fn ai_resolve_approval(
    ai_manager: State<'_, AiManager>,
    approval_id: String,
    approved: bool,
) -> Result<(), String> {
    ai_manager.resolve_approval(&approval_id, approved).await
}

#[tauri::command]
fn get_default_ai_system_prompt() -> String {
    DEFAULT_AI_SYSTEM_PROMPT.to_string()
}

#[tauri::command]
fn preview_ai_system_prompt(request: AiPromptPreviewRequest) -> String {
    let ctx = request.host.unwrap_or_else(ai::example_host_context);
    ai::compose_full_system_prompt(
        &request.system_prompt,
        &ctx,
        request.read_only,
        request.require_destructive_confirmation,
    )
}

#[tauri::command]
async fn fetch_provider_models(
    storage: State<'_, Storage>,
    ai_manager: State<'_, AiManager>,
    provider: String,
    force_refresh: bool,
    api_key: Option<String>,
) -> Result<Vec<ProviderModelInfo>, String> {
    ai_manager
        .fetch_provider_models(storage.inner(), &provider, force_refresh, api_key)
        .await
}

#[tauri::command]
fn export_backup(
    app: AppHandle,
    storage: State<'_, Storage>,
    file_path: String,
) -> Result<BackupSummary, String> {
    let version = app.package_info().version.to_string();
    backup::export_backup(storage.inner(), &version, &file_path)
}

#[tauri::command]
fn preview_backup(file_path: String) -> Result<BackupPreview, String> {
    backup::preview_backup(&file_path)
}

#[tauri::command]
fn import_backup(
    storage: State<'_, Storage>,
    file_path: String,
    mode: String,
) -> Result<BackupSummary, String> {
    backup::import_backup(storage.inner(), &file_path, &mode)
}

#[tauri::command]
fn open_config_dir(storage: State<'_, Storage>) -> Result<(), String> {
    backup::open_directory_in_os(storage.config_dir())
}

#[tauri::command]
fn open_external_url(url: String) -> Result<(), String> {
    backup::open_external_url(&url)
}

#[tauri::command]
async fn check_for_updates(app: AppHandle) -> Option<UpdateInfo> {
    let current_version = app.package_info().version.to_string();
    updater::check_latest_release(&current_version).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let storage = Storage::new().expect("Falha ao inicializar pasta .nucleodti-terminal");
    let ssh_manager = SshManager::new();
    let ai_manager = AiManager::new();

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(storage)
        .manage(ssh_manager)
        .manage(ai_manager)
        .invoke_handler(tauri::generate_handler![
            get_app_info,
            list_hosts,
            save_host,
            delete_host,
            check_hosts_status,
            list_macros,
            save_macro,
            delete_macro,
            get_settings,
            save_settings,
            ssh_connect,
            ssh_write,
            ssh_resize,
            ssh_disconnect,
            ssh_disconnect_all,
            sftp_list_dir,
            sftp_upload_file,
            sftp_download_file,
            sftp_create_dir,
            sftp_rename,
            sftp_delete,
            exec_multi_host,
            ai_chat_send,
            ai_chat_cancel,
            ai_resolve_approval,
            get_default_ai_system_prompt,
            preview_ai_system_prompt,
            fetch_provider_models,
            export_backup,
            preview_backup,
            import_backup,
            open_config_dir,
            open_external_url,
            check_for_updates,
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
