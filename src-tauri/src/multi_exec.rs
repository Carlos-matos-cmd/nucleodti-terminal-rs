use std::sync::Arc;
use std::time::{Duration, Instant};

use russh::client;
use russh::keys::PublicKeyOrCertificate;
use russh::{ChannelMsg, Disconnect};
use tauri::{AppHandle, Emitter};
use tokio::sync::Semaphore;

use crate::models::{Host, MultiExecHostResult};
use crate::network::execute_port_knocking;
use crate::ssh::authenticate_handle;

pub const EVENT_MULTI_EXEC_PROGRESS: &str = "multi-exec-progress";

struct ExecHandler;

impl client::Handler for ExecHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }
}

pub async fn run_multi_host_exec(
    app: AppHandle,
    run_id: String,
    hosts: Vec<Host>,
    commands: String,
    timeout_secs: u64,
    max_concurrency: usize,
) -> Vec<MultiExecHostResult> {
    let timeout = Duration::from_secs(timeout_secs.clamp(5, 180));
    let semaphore = Arc::new(Semaphore::new(max_concurrency.clamp(1, 16)));

    let mut handles = Vec::with_capacity(hosts.len());

    for host in hosts {
        let app_clone = app.clone();
        let run_id_clone = run_id.clone();
        let cmd_clone = commands.clone();
        let sem = Arc::clone(&semaphore);

        handles.push(tokio::spawn(async move {
            let _permit = sem.acquire_owned().await;
            let primary = host.addresses.first().cloned().unwrap_or_default();
            let target_label = format!("{}@{}:{}", host.username, primary, host.port);

            let running_evt = MultiExecHostResult {
                run_id: run_id_clone.clone(),
                host_id: host.id.clone(),
                host_name: host.name.clone(),
                target: target_label.clone(),
                status: "running".to_string(),
                exit_code: None,
                output: String::new(),
                error: None,
                duration_ms: 0,
            };
            let _ = app_clone.emit(EVENT_MULTI_EXEC_PROGRESS, &running_evt);

            let started = Instant::now();
            let result = match tokio::time::timeout(timeout, exec_on_single_host(&host, &cmd_clone)).await {
                Ok(Ok((connected_target, exit_code, output))) => {
                    let is_ok = exit_code.map(|c| c == 0).unwrap_or(true);
                    MultiExecHostResult {
                        run_id: run_id_clone,
                        host_id: host.id,
                        host_name: host.name,
                        target: connected_target,
                        status: if is_ok { "success" } else { "error" }.to_string(),
                        exit_code,
                        output,
                        error: if is_ok {
                            None
                        } else {
                            Some(format!("Comando retornou codigo {}", exit_code.unwrap_or(1)))
                        },
                        duration_ms: started.elapsed().as_millis() as u64,
                    }
                }
                Ok(Err(err)) => MultiExecHostResult {
                    run_id: run_id_clone,
                    host_id: host.id,
                    host_name: host.name,
                    target: target_label,
                    status: "error".to_string(),
                    exit_code: None,
                    output: String::new(),
                    error: Some(err),
                    duration_ms: started.elapsed().as_millis() as u64,
                },
                Err(_) => MultiExecHostResult {
                    run_id: run_id_clone,
                    host_id: host.id,
                    host_name: host.name,
                    target: target_label,
                    status: "error".to_string(),
                    exit_code: None,
                    output: String::new(),
                    error: Some(format!("Tempo limite de {}s excedido.", timeout.as_secs())),
                    duration_ms: started.elapsed().as_millis() as u64,
                },
            };

            let _ = app_clone.emit(EVENT_MULTI_EXEC_PROGRESS, &result);
            result
        }));
    }

    let mut results = Vec::with_capacity(handles.len());
    for handle in handles {
        if let Ok(item) = handle.await {
            results.push(item);
        }
    }
    results
}

async fn exec_on_single_host(
    host: &Host,
    commands: &str,
) -> Result<(String, Option<u32>, String), String> {
    let addresses: Vec<String> = host
        .addresses
        .iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();

    if addresses.is_empty() {
        return Err("Host sem endereco IP ou hostname.".to_string());
    }

    let port = if host.port == 0 { 22 } else { host.port };
    let mut connected: Option<(String, client::Handle<ExecHandler>)> = None;
    let mut last_err = String::from("Falha na conexao SSH.");

    for addr in &addresses {
        if !host.port_knocking.is_empty() {
            execute_port_knocking(addr, &host.port_knocking, host.knock_delay_ms).await;
        }

        let mut config = client::Config::default();
        config.nodelay = true;

        match client::connect(Arc::new(config), (addr.as_str(), port), ExecHandler).await {
            Ok(handle) => {
                connected = Some((addr.clone(), handle));
                break;
            }
            Err(err) => {
                last_err = format!("Erro ao conectar em {}:{}: {}", addr, port, err);
            }
        }
    }

    let Some((connected_addr, mut handle)) = connected else {
        return Err(last_err);
    };

    let target = format!("{}@{}:{}", host.username, connected_addr, port);

    match authenticate_handle(&mut handle, &host.username, &host.password).await {
        Ok(true) => {}
        Ok(false) => {
            let _ = handle
                .disconnect(Disconnect::ByApplication, "Auth failed", "pt-BR")
                .await;
            return Err(format!("Autenticacao recusada para '{}'.", host.username));
        }
        Err(err) => {
            return Err(format!("Erro de autenticacao: {}", err));
        }
    }

    let mut channel = handle
        .channel_open_session()
        .await
        .map_err(|e| format!("Falha ao abrir canal SSH: {}", e))?;

    let normalized_cmd = commands.replace("\r\n", "\n");
    channel
        .exec(true, normalized_cmd.as_bytes())
        .await
        .map_err(|e| format!("Falha ao executar comando remoto: {}", e))?;

    let mut raw_output: Vec<u8> = Vec::new();
    let mut exit_code: Option<u32> = None;

    while let Some(msg) = channel.wait().await {
        match msg {
            ChannelMsg::Data { data } => raw_output.extend_from_slice(data.as_ref()),
            ChannelMsg::ExtendedData { data, .. } => raw_output.extend_from_slice(data.as_ref()),
            ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
            ChannelMsg::Eof | ChannelMsg::Close => break,
            _ => {}
        }
    }

    let _ = channel.close().await;
    let _ = handle
        .disconnect(Disconnect::ByApplication, "Multi-exec finished", "pt-BR")
        .await;

    let text = String::from_utf8_lossy(&raw_output).into_owned();
    Ok((target, exit_code, text))
}
