use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use russh::client::{self, AuthResult, KeyboardInteractiveAuthResponse};
use russh::keys::PublicKeyOrCertificate;
use russh::{ChannelMsg, Disconnect};
use russh_sftp::client::SftpSession;
use tauri::{AppHandle, Emitter};
use tokio::sync::{mpsc, watch, Mutex};

use crate::models::{PortKnockRule, SshConnectRequest, SshDataEvent, SshStatusEvent};
use crate::network::{execute_port_knocking, format_knock_sequence};

pub const EVENT_SSH_DATA: &str = "ssh-data";
pub const EVENT_SSH_STATUS: &str = "ssh-status";

/// Lightweight cooperative cancellation signal backed by an `Arc<AtomicBool>`
/// and a `tokio::sync::watch` channel for immediate wakeup inside `tokio::select!`.
#[derive(Clone)]
pub struct CancelSignal {
    cancelled: Arc<AtomicBool>,
    tx: Arc<watch::Sender<bool>>,
}

impl Default for CancelSignal {
    fn default() -> Self {
        Self::new()
    }
}

impl CancelSignal {
    pub fn new() -> Self {
        let (tx, _rx) = watch::channel(false);
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            tx: Arc::new(tx),
        }
    }

    pub fn cancel(&self) {
        if !self.cancelled.swap(true, Ordering::SeqCst) {
            let _ = self.tx.send_replace(true);
        }
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }

    pub async fn wait_cancelled(&self) {
        if self.is_cancelled() {
            return;
        }
        let mut rx = self.tx.subscribe();
        if *rx.borrow_and_update() || self.is_cancelled() {
            return;
        }
        let _ = rx.wait_for(|v| *v).await;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SshExecError {
    Cancelled,
    Timeout(u64),
    Failed(String),
}

enum SessionCommand {
    Input(Vec<u8>),
    Resize { cols: u32, rows: u32 },
    Close,
}

struct SessionEntry {
    cmd_tx: mpsc::UnboundedSender<SessionCommand>,
    handle: Arc<Mutex<Option<Arc<client::Handle<ClientHandler>>>>>,
    sftp: Arc<Mutex<Option<Arc<SftpSession>>>>,
}

#[derive(Clone)]
pub struct SshManager {
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
}

impl Default for SshManager {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) struct ClientHandler {
    app: AppHandle,
    session_id: String,
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        _server_public_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        Ok(true)
    }

    async fn auth_banner(
        &mut self,
        banner: &str,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        if !banner.is_empty() {
            let normalized = banner.replace("\r\n", "\n").replace('\n', "\r\n");
            emit_raw_bytes(&self.app, &self.session_id, normalized.as_bytes());
        }
        Ok(())
    }
}

impl SshManager {
    pub fn new() -> Self {
        Self {
            sessions: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub async fn connect(&self, app: AppHandle, req: SshConnectRequest) -> Result<(), String> {
        let addresses: Vec<String> = req
            .addresses
            .into_iter()
            .map(|a| a.trim().to_string())
            .filter(|a| !a.is_empty())
            .collect();

        if addresses.is_empty() {
            return Err("Nenhum endereco IP ou hostname disponivel para conexao.".to_string());
        }

        let port = if req.port == 0 { 22 } else { req.port };
        let cols = req.cols.max(20);
        let rows = req.rows.max(5);
        let timeout_secs = req.timeout_secs.unwrap_or(15).clamp(5, 120);
        let session_id = req.session_id.clone();

        let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<SessionCommand>();
        let handle_slot: Arc<Mutex<Option<Arc<client::Handle<ClientHandler>>>>> =
            Arc::new(Mutex::new(None));
        let sftp_slot: Arc<Mutex<Option<Arc<SftpSession>>>> = Arc::new(Mutex::new(None));

        {
            let mut guard = self.sessions.lock().await;
            if let Some(prev) = guard.insert(
                session_id.clone(),
                SessionEntry {
                    cmd_tx,
                    handle: Arc::clone(&handle_slot),
                    sftp: Arc::clone(&sftp_slot),
                },
            ) {
                let _ = prev.cmd_tx.send(SessionCommand::Close);
            }
        }

        let sessions = Arc::clone(&self.sessions);

        tokio::spawn(async move {
            run_ssh_session(
                app,
                sessions,
                handle_slot,
                session_id,
                addresses,
                port,
                req.username,
                req.password,
                cols,
                rows,
                Duration::from_secs(timeout_secs),
                req.port_knocking,
                req.knock_delay_ms,
                cmd_rx,
            )
            .await;
        });

        Ok(())
    }

    pub async fn write_input(&self, session_id: &str, data: Vec<u8>) -> Result<(), String> {
        let guard = self.sessions.lock().await;
        if let Some(entry) = guard.get(session_id) {
            entry
                .cmd_tx
                .send(SessionCommand::Input(data))
                .map_err(|_| "Sessao SSH encerrada.".to_string())?;
            Ok(())
        } else {
            Err("Sessao SSH nao encontrada.".to_string())
        }
    }

    pub async fn resize(&self, session_id: &str, cols: u32, rows: u32) -> Result<(), String> {
        let guard = self.sessions.lock().await;
        if let Some(entry) = guard.get(session_id) {
            let _ = entry.cmd_tx.send(SessionCommand::Resize {
                cols: cols.max(20),
                rows: rows.max(5),
            });
        }
        Ok(())
    }

    pub async fn disconnect(&self, session_id: &str) -> Result<(), String> {
        let removed = {
            let mut guard = self.sessions.lock().await;
            guard.remove(session_id)
        };
        if let Some(entry) = removed {
            let _ = entry.cmd_tx.send(SessionCommand::Close);
            close_cached_sftp(&entry.sftp).await;
        }
        Ok(())
    }

    pub async fn disconnect_all(&self) {
        let entries: Vec<SessionEntry> = {
            let mut guard = self.sessions.lock().await;
            guard.drain().map(|(_, entry)| entry).collect()
        };
        for entry in entries {
            let _ = entry.cmd_tx.send(SessionCommand::Close);
            close_cached_sftp(&entry.sftp).await;
        }
    }

    /// Returns a cached SFTP session bound to the active SSH tab, opening the SFTP
    /// subsystem channel lazily on the existing authenticated russh connection.
    pub async fn get_or_open_sftp(&self, session_id: &str) -> Result<Arc<SftpSession>, String> {
        let (handle_slot, sftp_slot) = {
            let guard = self.sessions.lock().await;
            let entry = guard
                .get(session_id)
                .ok_or_else(|| "Sessao SSH nao encontrada ou desconectada.".to_string())?;
            (Arc::clone(&entry.handle), Arc::clone(&entry.sftp))
        };

        let mut sftp_guard = sftp_slot.lock().await;
        if let Some(existing) = sftp_guard.as_ref() {
            return Ok(Arc::clone(existing));
        }

        let ssh_handle = {
            let h_guard = handle_slot.lock().await;
            h_guard
                .as_ref()
                .cloned()
                .ok_or_else(|| "Aguarde a autenticacao SSH concluir antes de abrir o SFTP.".to_string())?
        };

        let channel = ssh_handle
            .channel_open_session()
            .await
            .map_err(|e| format!("Falha ao abrir canal SFTP: {}", e))?;

        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(|e| {
                format!(
                    "Subsistema SFTP indisponivel neste servidor (detalhe: {}).",
                    e
                )
            })?;

        let sftp = SftpSession::new(channel.into_stream())
            .await
            .map_err(|e| format!("Falha ao inicializar sessao SFTP: {}", e))?;

        let arc = Arc::new(sftp);
        *sftp_guard = Some(Arc::clone(&arc));
        Ok(arc)
    }

    /// Resets cached SFTP session if a transport error occurs so the next attempt can re-open cleanly.
    pub async fn reset_sftp(&self, session_id: &str) {
        let sftp_slot = {
            let guard = self.sessions.lock().await;
            guard.get(session_id).map(|e| Arc::clone(&e.sftp))
        };
        if let Some(slot) = sftp_slot {
            close_cached_sftp(&slot).await;
        }
    }

    /// Executes a non-interactive diagnostic command on the already-authenticated SSH session,
    /// capturing stdout/stderr/exit code reliably while mirroring the command and live output
    /// into the active session's xterm.js terminal. Supports extended timeouts (up to 120s)
    /// and immediate cooperative cancellation via `CancelSignal`.
    pub async fn exec_command(
        &self,
        app: &AppHandle,
        session_id: &str,
        command: &str,
        timeout_secs: u64,
        cancel: Option<&CancelSignal>,
    ) -> Result<(Option<u32>, String), SshExecError> {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(SshExecError::Cancelled);
        }

        let handle_slot = {
            let guard = self.sessions.lock().await;
            let entry = guard
                .get(session_id)
                .ok_or_else(|| SshExecError::Failed("Sessao SSH nao encontrada ou desconectada.".to_string()))?;
            Arc::clone(&entry.handle)
        };

        let ssh_handle = {
            let guard = handle_slot.lock().await;
            guard
                .as_ref()
                .cloned()
                .ok_or_else(|| SshExecError::Failed("Sessao SSH ainda nao autenticada.".to_string()))?
        };

        let timeout = Duration::from_secs(timeout_secs.clamp(5, 120));
        let cmd_owned = command.replace("\r\n", "\n");
        let ended_with_newline = Arc::new(AtomicBool::new(true));

        let banner = format_ai_command_banner(&cmd_owned);
        emit_raw_bytes(app, session_id, banner.as_bytes());

        let app_for_stream = app.clone();
        let sid_for_stream = session_id.to_string();
        let nl_flag = Arc::clone(&ended_with_newline);
        let cancel_clone = cancel.cloned();

        let run_result = tokio::time::timeout(timeout, async move {
            let mut channel = if let Some(ref sig) = cancel_clone {
                tokio::select! {
                    biased;
                    _ = sig.wait_cancelled() => return Err(SshExecError::Cancelled),
                    res = ssh_handle.channel_open_session() => {
                        res.map_err(|e| SshExecError::Failed(format!("Falha ao abrir canal exec na sessao SSH: {}", e)))?
                    }
                }
            } else {
                ssh_handle
                    .channel_open_session()
                    .await
                    .map_err(|e| SshExecError::Failed(format!("Falha ao abrir canal exec na sessao SSH: {}", e)))?
            };

            if let Some(ref sig) = cancel_clone {
                tokio::select! {
                    biased;
                    _ = sig.wait_cancelled() => {
                        let _ = channel.close().await;
                        return Err(SshExecError::Cancelled);
                    }
                    res = channel.exec(true, cmd_owned.as_bytes()) => {
                        res.map_err(|e| SshExecError::Failed(format!("Falha ao executar comando via SSH exec: {}", e)))?;
                    }
                }
            } else {
                channel
                    .exec(true, cmd_owned.as_bytes())
                    .await
                    .map_err(|e| SshExecError::Failed(format!("Falha ao executar comando via SSH exec: {}", e)))?;
            }

            const MAX_OUTPUT_BYTES: usize = 32 * 1024;
            let mut output: Vec<u8> = Vec::new();
            let mut truncated = false;
            let mut exit_code: Option<u32> = None;
            let mut stdout_normalizer = TerminalCrlfNormalizer::default();
            let mut stderr_normalizer = TerminalCrlfNormalizer::default();

            loop {
                let next_msg = if let Some(ref sig) = cancel_clone {
                    tokio::select! {
                        biased;
                        _ = sig.wait_cancelled() => {
                            let _ = channel.close().await;
                            return Err(SshExecError::Cancelled);
                        }
                        msg = channel.wait() => msg,
                    }
                } else {
                    channel.wait().await
                };

                let Some(msg) = next_msg else {
                    break;
                };

                match msg {
                    ChannelMsg::Data { data } => {
                        let slice = data.as_ref();
                        append_capped_output(&mut output, slice, MAX_OUTPUT_BYTES, &mut truncated);
                        if !slice.is_empty() {
                            nl_flag.store(slice.ends_with(b"\n"), Ordering::Relaxed);
                            let normalized = stdout_normalizer.normalize_chunk(slice);
                            emit_raw_bytes(&app_for_stream, &sid_for_stream, &normalized);
                        }
                    }
                    ChannelMsg::ExtendedData { data, ext } => {
                        let slice = data.as_ref();
                        append_capped_output(&mut output, slice, MAX_OUTPUT_BYTES, &mut truncated);
                        if !slice.is_empty() {
                            nl_flag.store(slice.ends_with(b"\n"), Ordering::Relaxed);
                            let normalized = stderr_normalizer.normalize_chunk(slice);
                            if ext == 1 {
                                let styled = wrap_stderr_chunk(&normalized);
                                emit_raw_bytes(&app_for_stream, &sid_for_stream, &styled);
                            } else {
                                emit_raw_bytes(&app_for_stream, &sid_for_stream, &normalized);
                            }
                        }
                    }
                    ChannelMsg::ExitStatus { exit_status } => exit_code = Some(exit_status),
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }

            let _ = channel.close().await;
            let mut text = String::from_utf8_lossy(&output).into_owned();
            if truncated {
                text.push_str("\n...[saida truncada em 32 KB]");
            }
            Ok::<(Option<u32>, String), SshExecError>((exit_code, text))
        })
        .await;

        let ended_nl = ended_with_newline.load(Ordering::Relaxed);
        match run_result {
            Ok(Ok((exit_code, text))) => {
                let footer = format_ai_command_footer(exit_code, ended_nl);
                emit_raw_bytes(app, session_id, footer.as_bytes());
                Ok((exit_code, text))
            }
            Ok(Err(SshExecError::Cancelled)) => {
                let cancel_line = format_ai_command_cancelled(ended_nl);
                emit_raw_bytes(app, session_id, cancel_line.as_bytes());
                Err(SshExecError::Cancelled)
            }
            Ok(Err(SshExecError::Failed(err))) => {
                let err_line = format_ai_command_error(&err, ended_nl);
                emit_raw_bytes(app, session_id, err_line.as_bytes());
                Err(SshExecError::Failed(err))
            }
            Ok(Err(SshExecError::Timeout(secs))) => {
                let err = format!(
                    "Tempo limite de {}s excedido ao executar o comando SSH.",
                    secs
                );
                let err_line = format_ai_command_error(&err, ended_nl);
                emit_raw_bytes(app, session_id, err_line.as_bytes());
                Err(SshExecError::Timeout(secs))
            }
            Err(_) => {
                let secs = timeout.as_secs();
                let err = format!(
                    "Tempo limite de {}s excedido ao executar o comando SSH.",
                    secs
                );
                let err_line = format_ai_command_error(&err, ended_nl);
                emit_raw_bytes(app, session_id, err_line.as_bytes());
                Err(SshExecError::Timeout(secs))
            }
        }
    }
}

#[derive(Default)]
struct TerminalCrlfNormalizer {
    prev_was_cr: bool,
}

impl TerminalCrlfNormalizer {
    fn normalize_chunk(&mut self, bytes: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(bytes.len() + 8);
        for &b in bytes {
            if b == b'\n' {
                if !self.prev_was_cr {
                    out.push(b'\r');
                }
                out.push(b'\n');
                self.prev_was_cr = false;
            } else if b == b'\r' {
                out.push(b'\r');
                self.prev_was_cr = true;
            } else {
                out.push(b);
                self.prev_was_cr = false;
            }
        }
        out
    }
}

fn append_capped_output(
    output: &mut Vec<u8>,
    slice: &[u8],
    max_bytes: usize,
    truncated: &mut bool,
) {
    if output.len() < max_bytes {
        let remaining = max_bytes - output.len();
        if slice.len() <= remaining {
            output.extend_from_slice(slice);
        } else {
            output.extend_from_slice(&slice[..remaining]);
            *truncated = true;
        }
    } else {
        *truncated = true;
    }
}

fn wrap_stderr_chunk(normalized: &[u8]) -> Vec<u8> {
    let mut styled = Vec::with_capacity(normalized.len() + 24);
    styled.extend_from_slice(b"\x1b[38;2;248;113;113m");
    styled.extend_from_slice(normalized);
    styled.extend_from_slice(b"\x1b[0m");
    styled
}

fn format_ai_command_banner(command: &str) -> String {
    let display_cmd = command.replace("\r\n", "\n").replace('\n', "\r\n");
    format!("\r\n\x1b[1;38;2;56;189;248m[IA] $ {}\x1b[0m\r\n", display_cmd)
}

fn format_ai_command_footer(exit_code: Option<u32>, ended_with_newline: bool) -> String {
    let prefix = if ended_with_newline { "" } else { "\r\n" };
    match exit_code {
        Some(0) => format!(
            "{}\x1b[38;2;158;206;106m[IA] ✓ Concluido (exit 0)\x1b[0m\r\n",
            prefix
        ),
        Some(code) => format!(
            "{}\x1b[38;2;248;113;113m[IA] ✗ Finalizado (exit {})\x1b[0m\r\n",
            prefix, code
        ),
        None => format!(
            "{}\x1b[38;2;148;163;184m[IA] ✓ Concluido\x1b[0m\r\n",
            prefix
        ),
    }
}

fn format_ai_command_error(err: &str, ended_with_newline: bool) -> String {
    let prefix = if ended_with_newline { "" } else { "\r\n" };
    format!(
        "{}\x1b[38;2;248;113;113m[IA] ✗ Erro: {}\x1b[0m\r\n",
        prefix, err
    )
}

fn format_ai_command_cancelled(ended_with_newline: bool) -> String {
    let prefix = if ended_with_newline { "" } else { "\r\n" };
    format!(
        "{}\x1b[38;2;245;158;11m[IA] ■ Execucao interrompida pelo usuario\x1b[0m\r\n",
        prefix
    )
}

async fn close_cached_sftp(slot: &Arc<Mutex<Option<Arc<SftpSession>>>>) {
    let taken = {
        let mut guard = slot.lock().await;
        guard.take()
    };
    if let Some(sftp) = taken {
        let _ = sftp.close().await;
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_ssh_session(
    app: AppHandle,
    sessions: Arc<Mutex<HashMap<String, SessionEntry>>>,
    handle_slot: Arc<Mutex<Option<Arc<client::Handle<ClientHandler>>>>>,
    session_id: String,
    addresses: Vec<String>,
    port: u16,
    username: String,
    password: String,
    initial_cols: u32,
    initial_rows: u32,
    connect_timeout: Duration,
    port_knocking: Vec<PortKnockRule>,
    knock_delay_ms: u64,
    mut cmd_rx: mpsc::UnboundedReceiver<SessionCommand>,
) {
    let mut latest_cols = initial_cols;
    let mut latest_rows = initial_rows;

    let mut connected_handle: Option<(String, client::Handle<ClientHandler>)> = None;
    let mut last_error = String::from("Falha ao estabelecer conexao SSH.");

    for (idx, addr) in addresses.iter().enumerate() {
        if !port_knocking.is_empty() {
            let seq = format_knock_sequence(&port_knocking);
            let knock_msg = format!("Executando Port Knocking em {} ({})...", addr, seq);
            emit_status(&app, &session_id, "connecting", &knock_msg, Some(addr.clone()));
            emit_terminal_notice(&app, &session_id, &knock_msg);

            let mut cancelled = false;
            tokio::select! {
                _ = execute_port_knocking(addr, &port_knocking, knock_delay_ms) => {}
                should_cancel = wait_for_cancel_or_resize(&mut cmd_rx, &mut latest_cols, &mut latest_rows) => {
                    if should_cancel {
                        cancelled = true;
                    }
                }
            }

            if cancelled {
                cleanup_session(&sessions, &session_id).await;
                emit_status(&app, &session_id, "disconnected", "Conexao cancelada.", None);
                return;
            }
        }

        let attempt_msg = if addresses.len() > 1 {
            format!(
                "Conectando a {}:{} (endereco {}/{})...",
                addr,
                port,
                idx + 1,
                addresses.len()
            )
        } else {
            format!("Conectando a {}:{}...", addr, port)
        };

        emit_status(&app, &session_id, "connecting", &attempt_msg, Some(addr.clone()));
        emit_terminal_notice(&app, &session_id, &attempt_msg);

        let mut config = client::Config::default();
        config.nodelay = true;
        config.keepalive_interval = Some(Duration::from_secs(20));
        config.keepalive_max = 3;
        config.window_size = 2 * 1024 * 1024;
        config.maximum_packet_size = 32_768;

        let handler = ClientHandler {
            app: app.clone(),
            session_id: session_id.clone(),
        };

        let connect_fut = tokio::time::timeout(
            connect_timeout,
            client::connect(Arc::new(config), (addr.as_str(), port), handler),
        );

        let mut cancelled = false;
        let connect_result = tokio::select! {
            res = connect_fut => Some(res),
            maybe_cmd = wait_for_cancel_or_resize(&mut cmd_rx, &mut latest_cols, &mut latest_rows) => {
                if maybe_cmd {
                    cancelled = true;
                }
                None
            }
        };

        if cancelled {
            cleanup_session(&sessions, &session_id).await;
            emit_status(&app, &session_id, "disconnected", "Conexao cancelada.", None);
            return;
        }

        match connect_result {
            Some(Ok(Ok(handle))) => {
                connected_handle = Some((addr.clone(), handle));
                break;
            }
            Some(Ok(Err(err))) => {
                last_error = format!("Erro SSH em {}:{}: {}", addr, port, err);
                emit_terminal_error(&app, &session_id, &last_error);
            }
            Some(Err(_)) => {
                last_error = format!(
                    "Tempo esgotado ({}s) ao conectar em {}:{}.",
                    connect_timeout.as_secs(),
                    addr,
                    port
                );
                emit_terminal_error(&app, &session_id, &last_error);
            }
            None => {
                cleanup_session(&sessions, &session_id).await;
                return;
            }
        }
    }

    let Some((connected_addr, mut handle)) = connected_handle else {
        cleanup_session(&sessions, &session_id).await;
        emit_status(&app, &session_id, "error", &last_error, None);
        return;
    };

    emit_terminal_notice(
        &app,
        &session_id,
        &format!("Autenticando usuario '{}' em {}:{}...", username, connected_addr, port),
    );

    match authenticate_handle(&mut handle, &username, &password).await {
        Ok(true) => {}
        Ok(false) => {
            let msg = format!(
                "Autenticacao recusada para '{}' em {}:{}. Verifique usuario e senha.",
                username, connected_addr, port
            );
            emit_terminal_error(&app, &session_id, &msg);
            let _ = handle
                .disconnect(Disconnect::ByApplication, "Authentication failed", "pt-BR")
                .await;
            cleanup_session(&sessions, &session_id).await;
            emit_status(&app, &session_id, "error", &msg, Some(connected_addr));
            return;
        }
        Err(err) => {
            let msg = format!("Erro durante autenticacao SSH: {}", err);
            emit_terminal_error(&app, &session_id, &msg);
            cleanup_session(&sessions, &session_id).await;
            emit_status(&app, &session_id, "error", &msg, Some(connected_addr));
            return;
        }
    }

    let shared_handle = Arc::new(handle);
    {
        let mut slot = handle_slot.lock().await;
        *slot = Some(Arc::clone(&shared_handle));
    }

    let channel = match shared_handle.channel_open_session().await {
        Ok(ch) => ch,
        Err(err) => {
            let msg = format!("Falha ao abrir canal SSH: {}", err);
            emit_terminal_error(&app, &session_id, &msg);
            cleanup_session(&sessions, &session_id).await;
            emit_status(&app, &session_id, "error", &msg, Some(connected_addr));
            return;
        }
    };

    if let Err(err) = channel
        .request_pty(true, "xterm-256color", latest_cols, latest_rows, 0, 0, &[])
        .await
    {
        let msg = format!("Falha ao solicitar PTY interativo: {}", err);
        emit_terminal_error(&app, &session_id, &msg);
        cleanup_session(&sessions, &session_id).await;
        emit_status(&app, &session_id, "error", &msg, Some(connected_addr));
        return;
    }

    if let Err(err) = channel.request_shell(true).await {
        let msg = format!("Falha ao iniciar shell interativo: {}", err);
        emit_terminal_error(&app, &session_id, &msg);
        cleanup_session(&sessions, &session_id).await;
        emit_status(&app, &session_id, "error", &msg, Some(connected_addr));
        return;
    }

    emit_status(
        &app,
        &session_id,
        "connected",
        &format!("Conectado em {}:{}", connected_addr, port),
        Some(connected_addr.clone()),
    );

    let (mut read_half, write_half) = channel.split();
    let mut exit_reason = String::from("Sessao encerrada pelo host remoto.");

    loop {
        tokio::select! {
            remote_msg = read_half.wait() => {
                match remote_msg {
                    Some(ChannelMsg::Data { data }) => {
                        emit_raw_bytes(&app, &session_id, data.as_ref());
                    }
                    Some(ChannelMsg::ExtendedData { data, .. }) => {
                        emit_raw_bytes(&app, &session_id, data.as_ref());
                    }
                    Some(ChannelMsg::ExitStatus { exit_status }) => {
                        exit_reason = format!("Sessao encerrada (codigo de saida {}).", exit_status);
                    }
                    Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                        break;
                    }
                    _ => {}
                }
            }
            local_cmd = cmd_rx.recv() => {
                match local_cmd {
                    Some(SessionCommand::Input(bytes)) => {
                        if !bytes.is_empty() && write_half.data_bytes(bytes).await.is_err() {
                            exit_reason = String::from("Conexao perdida ao enviar dados.");
                            break;
                        }
                    }
                    Some(SessionCommand::Resize { cols, rows }) => {
                        let _ = write_half.window_change(cols, rows, 0, 0).await;
                    }
                    Some(SessionCommand::Close) | None => {
                        exit_reason = String::from("Sessao encerrada pelo usuario.");
                        let _ = write_half.eof().await;
                        let _ = write_half.close().await;
                        let _ = shared_handle
                            .disconnect(Disconnect::ByApplication, "User closed tab", "pt-BR")
                            .await;
                        break;
                    }
                }
            }
        }
    }

    emit_terminal_notice(&app, &session_id, &exit_reason);
    cleanup_session(&sessions, &session_id).await;
    emit_status(&app, &session_id, "disconnected", &exit_reason, Some(connected_addr));
}

async fn wait_for_cancel_or_resize(
    cmd_rx: &mut mpsc::UnboundedReceiver<SessionCommand>,
    latest_cols: &mut u32,
    latest_rows: &mut u32,
) -> bool {
    loop {
        match cmd_rx.recv().await {
            Some(SessionCommand::Resize { cols, rows }) => {
                *latest_cols = cols;
                *latest_rows = rows;
            }
            Some(SessionCommand::Input(_)) => {}
            Some(SessionCommand::Close) | None => return true,
        }
    }
}

pub(crate) async fn authenticate_handle<H: client::Handler>(
    handle: &mut client::Handle<H>,
    username: &str,
    password: &str,
) -> Result<bool, russh::Error> {
    if password.is_empty()
        && matches!(handle.authenticate_none(username).await?, AuthResult::Success)
    {
        return Ok(true);
    }

    if matches!(
        handle.authenticate_password(username, password).await?,
        AuthResult::Success
    ) {
        return Ok(true);
    }

    // Fallback to keyboard-interactive (FortiOS, Palo Alto, ESXi, PAM-backed Linux hosts).
    let mut response = handle
        .authenticate_keyboard_interactive_start(username, None)
        .await?;

    for _ in 0..4 {
        match response {
            KeyboardInteractiveAuthResponse::Success => return Ok(true),
            KeyboardInteractiveAuthResponse::Failure { .. } => return Ok(false),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                let answers = prompts
                    .iter()
                    .map(|_| password.to_string())
                    .collect::<Vec<_>>();
                response = handle
                    .authenticate_keyboard_interactive_respond(answers)
                    .await?;
            }
        }
    }

    Ok(false)
}

async fn cleanup_session(
    sessions: &Arc<Mutex<HashMap<String, SessionEntry>>>,
    session_id: &str,
) {
    let removed = {
        let mut guard = sessions.lock().await;
        guard.remove(session_id)
    };
    if let Some(entry) = removed {
        close_cached_sftp(&entry.sftp).await;
    }
}

fn emit_raw_bytes(app: &AppHandle, session_id: &str, bytes: &[u8]) {
    if bytes.is_empty() {
        return;
    }
    let payload = SshDataEvent {
        session_id: session_id.to_string(),
        data_b64: BASE64.encode(bytes),
    };
    let _ = app.emit(EVENT_SSH_DATA, payload);
}

fn emit_terminal_notice(app: &AppHandle, session_id: &str, message: &str) {
    let line = format!("\x1b[38;2;148;163;184m[NucleoDTI] {}\x1b[0m\r\n", message);
    emit_raw_bytes(app, session_id, line.as_bytes());
}

fn emit_terminal_error(app: &AppHandle, session_id: &str, message: &str) {
    let line = format!("\x1b[38;2;248;113;113m[NucleoDTI] {}\x1b[0m\r\n", message);
    emit_raw_bytes(app, session_id, line.as_bytes());
}

fn emit_status(
    app: &AppHandle,
    session_id: &str,
    status: &str,
    message: &str,
    address: Option<String>,
) {
    let payload = SshStatusEvent {
        session_id: session_id.to_string(),
        status: status.to_string(),
        message: message.to_string(),
        address,
    };
    let _ = app.emit(EVENT_SSH_STATUS, payload);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_normalizer_handles_lf_crlf_and_split_chunks() {
        let mut norm = TerminalCrlfNormalizer::default();
        assert_eq!(norm.normalize_chunk(b"line1\nline2\r\n"), b"line1\r\nline2\r\n");

        let mut split = TerminalCrlfNormalizer::default();
        let mut combined = split.normalize_chunk(b"part1\r");
        combined.extend_from_slice(&split.normalize_chunk(b"\npart2\n"));
        assert_eq!(combined, b"part1\r\npart2\r\n");

        let mut progress = TerminalCrlfNormalizer::default();
        let mut p = progress.normalize_chunk(b"50%\r");
        p.extend_from_slice(&progress.normalize_chunk(b"100%\n"));
        assert_eq!(p, b"50%\r100%\r\n");
    }

    #[test]
    fn ai_terminal_banner_and_footer_format_cleanly() {
        let banner = format_ai_command_banner("uname -a");
        assert!(banner.starts_with("\r\n\x1b["));
        assert!(banner.contains("[IA] $ uname -a"));
        assert!(banner.ends_with("\x1b[0m\r\n"));

        let ok_footer = format_ai_command_footer(Some(0), true);
        assert!(!ok_footer.starts_with("\r\n"));
        assert!(ok_footer.contains("exit 0"));

        let err_footer = format_ai_command_footer(Some(127), false);
        assert!(err_footer.starts_with("\r\n"));
        assert!(err_footer.contains("exit 127"));

        let err_msg = format_ai_command_error("timeout", false);
        assert!(err_msg.starts_with("\r\n"));
        assert!(err_msg.contains("timeout"));

        let cancel_msg = format_ai_command_cancelled(false);
        assert!(cancel_msg.starts_with("\r\n"));
        assert!(cancel_msg.contains("interrompida"));
    }

    #[tokio::test]
    async fn cancel_signal_wakes_waiters_immediately() {
        let sig = CancelSignal::new();
        assert!(!sig.is_cancelled());

        let sig_clone = sig.clone();
        let waiter = tokio::spawn(async move {
            sig_clone.wait_cancelled().await;
            true
        });

        tokio::time::sleep(Duration::from_millis(10)).await;
        sig.cancel();
        assert!(sig.is_cancelled());

        let woken = tokio::time::timeout(Duration::from_secs(1), waiter)
            .await
            .expect("waiter should wake promptly")
            .expect("task should join cleanly");
        assert!(woken);

        // Waiting on an already-cancelled signal resolves immediately
        tokio::time::timeout(Duration::from_millis(100), sig.wait_cancelled())
            .await
            .expect("already cancelled signal should return immediately");
    }
}
