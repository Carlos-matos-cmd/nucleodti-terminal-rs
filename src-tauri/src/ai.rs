use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;

use crate::models::{
    AiChatEvent, AiChatRequest, AiSettings, PromptHostContext, ProviderModelInfo,
    DEFAULT_AI_SYSTEM_PROMPT,
};
use crate::ssh::{CancelSignal, SshExecError, SshManager};
use crate::storage::Storage;

pub const EVENT_AI_CHAT: &str = "ai-chat-event";

pub const OPENROUTER_ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";
pub const OPENROUTER_MODELS_ENDPOINT: &str = "https://openrouter.ai/api/v1/models";
pub const GEMINI_OPENAI_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";
pub const GEMINI_MODELS_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/models";
pub const OPENROUTER_FREE_ROUTER_ID: &str = "openrouter/free";
pub const AUTO_FREE_MAX_MODELS: usize = 8;
pub const AUTO_FREE_COOLDOWN_SECS: u64 = 180;
pub const AI_CONTINUOUS_SAFETY_CEILING: usize = 30;
pub const AI_REPEAT_FAILURE_THRESHOLD: usize = 3;
pub const AI_SSH_COMMAND_TIMEOUT_SECS: u64 = 120;

#[derive(Clone, Default)]
pub struct AiManager {
    pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
    models_cache: Arc<Mutex<HashMap<String, Vec<ProviderModelInfo>>>>,
    model_cooldowns: Arc<Mutex<HashMap<String, Instant>>>,
    broken_tool_models: Arc<Mutex<HashSet<String>>>,
    active_requests: Arc<Mutex<HashMap<String, (String, CancelSignal)>>>,
}

impl AiManager {
    pub fn new() -> Self {
        Self::default()
    }

    pub async fn cancel_chat(&self, session_id: &str, request_id: Option<&str>) -> bool {
        let mut target: Option<CancelSignal> = None;
        {
            let guard = self.active_requests.lock().await;
            if let Some((active_req_id, sig)) = guard.get(session_id) {
                if request_id.is_none() || request_id == Some(active_req_id.as_str()) {
                    target = Some(sig.clone());
                }
            }
            if target.is_none() {
                if let Some(req_id) = request_id {
                    for (active_req_id, sig) in guard.values() {
                        if active_req_id == req_id {
                            target = Some(sig.clone());
                            break;
                        }
                    }
                }
            }
        }
        if let Some(sig) = target {
            sig.cancel();
            true
        } else {
            false
        }
    }

    async fn register_active_request(&self, session_id: &str, request_id: &str) -> CancelSignal {
        let sig = CancelSignal::new();
        let prev = {
            let mut guard = self.active_requests.lock().await;
            guard.insert(session_id.to_string(), (request_id.to_string(), sig.clone()))
        };
        if let Some((_, old_sig)) = prev {
            old_sig.cancel();
        }
        sig
    }

    async fn unregister_active_request(&self, session_id: &str, request_id: &str) {
        let mut guard = self.active_requests.lock().await;
        if let Some((active_req_id, _)) = guard.get(session_id) {
            if active_req_id == request_id {
                guard.remove(session_id);
            }
        }
    }

    pub async fn fetch_provider_models(
        &self,
        storage: &Storage,
        provider: &str,
        force_refresh: bool,
        api_key_override: Option<String>,
    ) -> Result<Vec<ProviderModelInfo>, String> {
        let prov = if provider.eq_ignore_ascii_case("gemini") {
            "gemini"
        } else {
            "openrouter"
        };

        if !force_refresh {
            let guard = self.models_cache.lock().await;
            if let Some(cached) = guard.get(prov) {
                if !cached.is_empty() {
                    return Ok(cached.clone());
                }
            }
        }

        let settings = storage.get_settings()?;
        let active_key = api_key_override
            .map(|k| k.trim().to_string())
            .filter(|k| !k.is_empty())
            .or_else(|| {
                let cfg = settings.ai.provider_config(prov);
                if cfg.api_keys.is_empty() {
                    None
                } else {
                    Some(cfg.api_keys[cfg.active_key_index % cfg.api_keys.len()].clone())
                }
            });

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent("NucleoDTI-Terminal")
            .build()
            .map_err(|e| format!("Falha ao inicializar cliente HTTP: {}", e))?;

        let models = if prov == "gemini" {
            let key = active_key.ok_or_else(|| {
                "Cadastre ao menos uma chave de API do Google Gemini para listar os modelos."
                    .to_string()
            })?;
            let resp = client
                .get(GEMINI_MODELS_ENDPOINT)
                .query(&[("pageSize", "100")])
                .header("x-goog-api-key", &key)
                .send()
                .await
                .map_err(|e| {
                    format!(
                        "Falha de rede ao listar modelos do Google Gemini: {}",
                        scrub_secret(&e.to_string(), std::slice::from_ref(&key))
                    )
                })?;

            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let snippet = extract_error_summary(&body, std::slice::from_ref(&key));
                return Err(format!(
                    "Erro HTTP {} ao consultar modelos do Google Gemini: {}",
                    status, snippet
                ));
            }
            parse_gemini_models_json(&body)?
        } else {
            let mut req = client
                .get(OPENROUTER_MODELS_ENDPOINT)
                .header(
                    "HTTP-Referer",
                    "https://github.com/Carlos-matos-cmd/nucleodti-terminal-rs",
                )
                .header("X-Title", "NucleoDTI Terminal");

            let keys_for_scrub: Vec<String> = match active_key {
                Some(ref key) => {
                    req = req.bearer_auth(key);
                    vec![key.clone()]
                }
                None => Vec::new(),
            };

            let resp = req.send().await.map_err(|e| {
                format!(
                    "Falha de rede ao listar modelos da OpenRouter: {}",
                    scrub_secret(&e.to_string(), &keys_for_scrub)
                )
            })?;

            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            if !(200..300).contains(&status) {
                let snippet = extract_error_summary(&body, &keys_for_scrub);
                return Err(format!(
                    "Erro HTTP {} ao consultar modelos da OpenRouter: {}",
                    status, snippet
                ));
            }
            parse_openrouter_models_json(&body)?
        };

        if !models.is_empty() {
            let mut guard = self.models_cache.lock().await;
            guard.insert(prov.to_string(), models.clone());
        }

        Ok(models)
    }

    async fn snapshot_active_cooldowns(&self) -> HashMap<String, Instant> {
        let now = Instant::now();
        let mut guard = self.model_cooldowns.lock().await;
        guard.retain(|_, expires_at| *expires_at > now);
        guard.clone()
    }

    async fn mark_models_in_cooldown(&self, model_ids: &[String]) {
        if model_ids.is_empty() {
            return;
        }
        let now = Instant::now();
        let expires_at = now + Duration::from_secs(AUTO_FREE_COOLDOWN_SECS);
        let mut guard = self.model_cooldowns.lock().await;
        guard.retain(|_, exp| *exp > now);
        for id in model_ids {
            guard.insert(id.clone(), expires_at);
        }
    }

    async fn snapshot_broken_tool_models(&self) -> HashSet<String> {
        let guard = self.broken_tool_models.lock().await;
        guard.clone()
    }

    async fn mark_broken_tool_models(&self, model_ids: &[String]) {
        if model_ids.is_empty() {
            return;
        }
        let mut guard = self.broken_tool_models.lock().await;
        for id in model_ids {
            if !id.trim().is_empty() {
                guard.insert(id.clone());
            }
        }
    }

    pub async fn resolve_approval(&self, approval_id: &str, approved: bool) -> Result<(), String> {
        let sender = {
            let mut guard = self.pending_approvals.lock().await;
            guard.remove(approval_id)
        };
        if let Some(tx) = sender {
            let _ = tx.send(approved);
            Ok(())
        } else {
            Err("Solicitacao de aprovacao nao encontrada ou expirada.".to_string())
        }
    }

    async fn request_user_approval(
        &self,
        app: &AppHandle,
        req: &AiChatRequest,
        command: &str,
        reason: &str,
        matched_pattern: &str,
        cancel: &CancelSignal,
    ) -> Option<bool> {
        if cancel.is_cancelled() {
            return None;
        }

        let approval_id = Uuid::new_v4().to_string();
        let (tx, rx) = oneshot::channel::<bool>();

        {
            let mut guard = self.pending_approvals.lock().await;
            guard.insert(approval_id.clone(), tx);
        }

        emit_event(
            app,
            AiChatEvent {
                request_id: req.request_id.clone(),
                session_id: req.session_id.clone(),
                kind: "approval_required".to_string(),
                message: None,
                command: Some(command.to_string()),
                reason: Some(reason.to_string()),
                output: None,
                exit_code: None,
                approval_id: Some(approval_id.clone()),
                matched_pattern: Some(matched_pattern.to_string()),
                provider: None,
                model: None,
                active_key_index: None,
                step: None,
                max_steps: None,
                pause_reason: None,
            },
        );

        tokio::select! {
            biased;
            _ = cancel.wait_cancelled() => {
                let mut guard = self.pending_approvals.lock().await;
                guard.remove(&approval_id);
                None
            }
            res = rx => match res {
                Ok(approved) => Some(approved),
                Err(_) => {
                    let mut guard = self.pending_approvals.lock().await;
                    guard.remove(&approval_id);
                    Some(false)
                }
            }
        }
    }

    pub async fn run_chat(
        &self,
        app: AppHandle,
        storage: &Storage,
        ssh: &SshManager,
        req: AiChatRequest,
    ) -> Result<(), String> {
        let mut settings = storage.get_settings()?;
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(90))
            .user_agent("NucleoDTI-Terminal")
            .build()
            .map_err(|e| format!("Falha ao inicializar cliente HTTP da IA: {}", e))?;

        let cancel = self
            .register_active_request(&req.session_id, &req.request_id)
            .await;

        let host_ctx = PromptHostContext {
            host_name: req.host_name.clone(),
            os_type: req.os_type.clone(),
            username: req.username.clone(),
            address: req.address.clone(),
            port: req.port,
            group: req.group.clone(),
            tags: req.tags.clone(),
        };
        let system_prompt = compose_full_system_prompt(
            &settings.ai.system_prompt,
            &host_ctx,
            req.read_only,
            settings.ai.require_destructive_confirmation,
        );

        let openrouter_auto_free_may_run = settings.ai.openrouter_auto_free
            && (settings.ai.provider == "openrouter"
                || (settings.ai.auto_fallback && !settings.ai.openrouter.api_keys.is_empty()));

        let openrouter_models = if openrouter_auto_free_may_run && !cancel.is_cancelled() {
            tokio::select! {
                biased;
                _ = cancel.wait_cancelled() => Vec::new(),
                res = self.fetch_provider_models(storage, "openrouter", false, None) => res.unwrap_or_default(),
            }
        } else {
            Vec::new()
        };

        let initial_cooldowns = self.snapshot_active_cooldowns().await;
        let initial_broken_tools = self.snapshot_broken_tool_models().await;
        let cooldowns_added = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let broken_added = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));

        let cd_sink = Arc::clone(&cooldowns_added);
        let br_sink = Arc::clone(&broken_added);

        let app_for_ssh = app.clone();
        let app_for_approval = app.clone();
        let app_for_emit = app.clone();
        let req_for_approval = req.clone();
        let sid_for_ssh = req.session_id.clone();
        let cancel_for_ssh = cancel.clone();
        let cancel_for_approval = cancel.clone();

        let result = execute_agent_loop(
            &mut settings.ai,
            &req,
            system_prompt,
            &openrouter_models,
            &initial_cooldowns,
            &initial_broken_tools,
            &cancel,
            |prov, new_idx| {
                let _ = storage.update_provider_active_key(prov, new_idx);
            },
            |models| {
                if let Ok(mut guard) = cd_sink.lock() {
                    guard.extend(models.iter().cloned());
                }
            },
            |models| {
                if let Ok(mut guard) = br_sink.lock() {
                    guard.extend(models.iter().cloned());
                }
            },
            |provider, api_key, payload| {
                let http = client.clone();
                async move { send_openai_compatible_request(&http, &provider, &api_key, &payload).await }
            },
            |command, timeout_secs| {
                let app_ref = app_for_ssh.clone();
                let sid = sid_for_ssh.clone();
                let sig = cancel_for_ssh.clone();
                async move {
                    ssh.exec_command(&app_ref, &sid, &command, timeout_secs, Some(&sig))
                        .await
                }
            },
            |command, reason, matched| {
                let app_ref = app_for_approval.clone();
                let req_ref = req_for_approval.clone();
                let sig = cancel_for_approval.clone();
                async move {
                    self.request_user_approval(&app_ref, &req_ref, &command, &reason, &matched, &sig)
                        .await
                }
            },
            |event| {
                emit_event(&app_for_emit, event);
            },
        )
        .await;

        let recorded_cd = cooldowns_added
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if !recorded_cd.is_empty() {
            self.mark_models_in_cooldown(&recorded_cd).await;
        }
        let recorded_broken = broken_added
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();
        if !recorded_broken.is_empty() {
            self.mark_broken_tool_models(&recorded_broken).await;
        }

        self.unregister_active_request(&req.session_id, &req.request_id)
            .await;

        result
    }
}

/// Detects repeated consecutive failures of the exact same command to protect
/// continuous execution against stuck loops.
#[derive(Debug, Clone)]
pub struct RepeatFailureDetector {
    last_failed_command: Option<String>,
    consecutive_failures: usize,
    threshold: usize,
}

impl RepeatFailureDetector {
    pub fn new(threshold: usize) -> Self {
        Self {
            last_failed_command: None,
            consecutive_failures: 0,
            threshold: threshold.max(1),
        }
    }

    /// Records the outcome of a command. Returns `true` when the exact same command
    /// has failed `threshold` times in a row.
    pub fn record(&mut self, command: &str, succeeded: bool) -> bool {
        if succeeded {
            self.last_failed_command = None;
            self.consecutive_failures = 0;
            return false;
        }
        let normalized = command.trim();
        if self.last_failed_command.as_deref() == Some(normalized) {
            self.consecutive_failures += 1;
        } else {
            self.last_failed_command = Some(normalized.to_string());
            self.consecutive_failures = 1;
        }
        self.consecutive_failures >= self.threshold
    }

    pub fn consecutive_failures(&self) -> usize {
        self.consecutive_failures
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PauseReason {
    MaxIterations { steps: usize },
    SafetyCeiling { steps: usize },
    RepeatLoop { command: String, failures: usize },
}

impl PauseReason {
    pub fn code(&self) -> &'static str {
        match self {
            Self::MaxIterations { .. } => "max_iterations",
            Self::SafetyCeiling { .. } => "safety_ceiling",
            Self::RepeatLoop { .. } => "repeat_loop",
        }
    }

    pub fn command(&self) -> Option<String> {
        match self {
            Self::RepeatLoop { command, .. } => Some(command.clone()),
            _ => None,
        }
    }

    pub fn summary_prompt(&self) -> String {
        match self {
            Self::MaxIterations { steps } => format!(
                "O limite configurado de {} iteracoes foi atingido antes da resposta final. \
                 NAO execute novos comandos. Forneca agora um resumo objetivo em portugues do Brasil contendo:\n\
                 1. O que ja foi coletado e verificado ate o momento (com as evidencias principais);\n\
                 2. O que ainda falta investigar ou executar para concluir o diagnostico.",
                steps
            ),
            Self::SafetyCeiling { steps } => format!(
                "O teto interno de seguranca de {} passos foi atingido antes da resposta final. \
                 NAO execute novos comandos. Forneca agora um resumo objetivo em portugues do Brasil contendo:\n\
                 1. O que ja foi coletado e verificado ate o momento (com as evidencias principais);\n\
                 2. O que ainda falta investigar ou executar para concluir o diagnostico.",
                steps
            ),
            Self::RepeatLoop { command, failures } => format!(
                "A execucao foi pausada pela protecao anti-loop porque o comando `{}` falhou {} vezes seguidas. \
                 NAO execute novos comandos. Forneca agora um resumo objetivo em portugues do Brasil contendo:\n\
                 1. O que ja foi coletado ate o momento e por que esse comando falhou;\n\
                 2. Qual abordagem alternativa falta executar para concluir o diagnostico.",
                command, failures
            ),
        }
    }

    pub fn notice_message(&self) -> String {
        match self {
            Self::MaxIterations { steps } => format!(
                "Diagnostico pausado ao atingir o limite configurado ({} passos).",
                steps
            ),
            Self::SafetyCeiling { steps } => format!(
                "Diagnostico pausado no teto de seguranca anti-loop ({} passos).",
                steps
            ),
            Self::RepeatLoop { command, failures } => format!(
                "Diagnostico pausado pela protecao anti-loop: `{}` falhou {} vezes seguidas.",
                command, failures
            ),
        }
    }
}

/// Core agent execution engine decoupled from Tauri/HTTP/SSH concrete implementations
/// for deterministic end-to-end unit testing.
#[allow(clippy::too_many_arguments)]
pub async fn execute_agent_loop<
    CallFn,
    CallFut,
    ExecFn,
    ExecFut,
    ApproveFn,
    ApproveFut,
    PersistKeyFn,
    RecordCooldownFn,
    RecordBrokenFn,
    EmitFn,
>(
    ai_settings: &mut AiSettings,
    req: &AiChatRequest,
    system_prompt: String,
    openrouter_models: &[ProviderModelInfo],
    initial_cooldowns: &HashMap<String, Instant>,
    initial_broken_tool_models: &HashSet<String>,
    cancel: &CancelSignal,
    mut persist_key: PersistKeyFn,
    mut record_cooldowns: RecordCooldownFn,
    mut record_broken_tool_models: RecordBrokenFn,
    call_provider: CallFn,
    mut exec_ssh: ExecFn,
    mut request_approval: ApproveFn,
    mut emit: EmitFn,
) -> Result<(), String>
where
    CallFn: Fn(String, String, Value) -> CallFut,
    CallFut: Future<Output = ProviderHttpOutcome>,
    ExecFn: FnMut(String, u64) -> ExecFut,
    ExecFut: Future<Output = Result<(Option<u32>, String), SshExecError>>,
    ApproveFn: FnMut(String, String, String) -> ApproveFut,
    ApproveFut: Future<Output = Option<bool>>,
    PersistKeyFn: FnMut(&str, usize),
    RecordCooldownFn: FnMut(&[String]),
    RecordBrokenFn: FnMut(&[String]),
    EmitFn: FnMut(AiChatEvent),
{
    let mut conversation: Vec<Value> = Vec::with_capacity(req.messages.len() + 4);
    conversation.push(json!({
        "role": "system",
        "content": system_prompt,
    }));

    for msg in &req.messages {
        let role = match msg.role.as_str() {
            "assistant" => "assistant",
            _ => "user",
        };
        conversation.push(json!({
            "role": role,
            "content": msg.content,
        }));
    }

    let openrouter_auto_free_may_run = ai_settings.openrouter_auto_free
        && (ai_settings.provider == "openrouter"
            || (ai_settings.auto_fallback && !ai_settings.openrouter.api_keys.is_empty()));

    let effective_max_steps: usize = if ai_settings.auto_continue_until_done {
        AI_CONTINUOUS_SAFETY_CEILING
    } else {
        ai_settings.max_iterations.clamp(1, 20) as usize
    };

    let mut local_cooldowns = initial_cooldowns.clone();
    let mut local_broken_tools = initial_broken_tool_models.clone();
    let mut last_auto_free_model: Option<String> = None;
    let mut last_success_provider: Option<String> = None;
    let mut repeat_detector = RepeatFailureDetector::new(AI_REPEAT_FAILURE_THRESHOLD);
    let mut pause_reason: Option<PauseReason> = None;
    let mut steps_executed: usize = 0;
    let mut executed_commands_log: Vec<String> = Vec::new();

    let make_event = |kind: &str| AiChatEvent {
        request_id: req.request_id.clone(),
        session_id: req.session_id.clone(),
        kind: kind.to_string(),
        message: None,
        command: None,
        reason: None,
        output: None,
        exit_code: None,
        approval_id: None,
        matched_pattern: None,
        provider: None,
        model: None,
        active_key_index: None,
        step: None,
        max_steps: None,
        pause_reason: None,
    };

    let emit_cancelled_now = |emit: &mut EmitFn| {
        let mut ev = make_event("cancelled");
        ev.message = Some("Execucao interrompida pelo usuario".to_string());
        emit(ev);
    };

    for step_idx in 0..effective_max_steps {
        if cancel.is_cancelled() {
            emit_cancelled_now(&mut emit);
            return Ok(());
        }

        let step_num = step_idx + 1;
        steps_executed = step_num;

        let mut progress_ev = make_event("progress");
        progress_ev.step = Some(step_num);
        progress_ev.max_steps = Some(effective_max_steps);
        progress_ev.message = Some(
            if req.read_only {
                "Elaborando resposta..."
            } else if step_num == 1 {
                "Analisando solicitacao..."
            } else {
                "Analisando resultados e decidindo proximo passo..."
            }
            .to_string(),
        );
        emit(progress_ev);

        let allow_tools_this_turn = !req.read_only;

        let call_outcome = invoke_turn_with_resilience(
            ai_settings,
            &conversation,
            allow_tools_this_turn,
            openrouter_auto_free_may_run,
            openrouter_models,
            &local_cooldowns,
            &local_broken_tools,
            last_auto_free_model.as_deref(),
            last_success_provider.as_deref(),
            cancel,
            &call_provider,
        )
        .await;

        let resolved_outcome = match call_outcome {
            Ok(ok) => Ok(ok),
            Err(fail) if fail.cancelled => {
                emit_cancelled_now(&mut emit);
                return Ok(());
            }
            Err(fail) if fail.leaked_raw_tool_call && allow_tools_this_turn => {
                // Record cooldowns, broken tool models, and notices before corrective retry
                apply_failover_side_effects(
                    ai_settings,
                    &fail.persisted_key_indices,
                    &fail.cooldown_models,
                    &fail.broken_tool_models,
                    &mut local_cooldowns,
                    &mut local_broken_tools,
                    &mut persist_key,
                    &mut record_cooldowns,
                    &mut record_broken_tool_models,
                );
                for notice in &fail.notices {
                    let mut ev = make_event("notice");
                    ev.message = Some(notice.clone());
                    emit(ev);
                }

                if cancel.is_cancelled() {
                    emit_cancelled_now(&mut emit);
                    return Ok(());
                }

                let mut retry_notice = make_event("notice");
                retry_notice.message = Some(
                    "O modelo retornou chamada de ferramenta em texto bruto (<tool_call>); tentando 1 reenvio corretivo..."
                        .to_string(),
                );
                emit(retry_notice);

                let mut retry_conversation = conversation.clone();
                retry_conversation.push(json!({
                    "role": "user",
                    "content": "Sua resposta anterior emitiu marcacao textual bruta de chamada de ferramenta (<tool_call>/XML/JSON) em vez de usar o protocolo nativo de function calling (tools). Use EXCLUSIVAMENTE o campo nativo tool_calls para invocar `run_ssh_command`, ou responda apenas em texto claro sem tags <tool_call>."
                }));

                let retry_outcome = invoke_turn_with_resilience(
                    ai_settings,
                    &retry_conversation,
                    allow_tools_this_turn,
                    openrouter_auto_free_may_run,
                    openrouter_models,
                    &local_cooldowns,
                    &local_broken_tools,
                    last_auto_free_model.as_deref(),
                    last_success_provider.as_deref(),
                    cancel,
                    &call_provider,
                )
                .await;

                match retry_outcome {
                    Ok(ok) => Ok(ok),
                    Err(retry_fail) if retry_fail.cancelled => {
                        emit_cancelled_now(&mut emit);
                        return Ok(());
                    }
                    Err(retry_fail) if retry_fail.leaked_raw_tool_call => {
                        apply_failover_side_effects(
                            ai_settings,
                            &retry_fail.persisted_key_indices,
                            &retry_fail.cooldown_models,
                            &retry_fail.broken_tool_models,
                            &mut local_cooldowns,
                            &mut local_broken_tools,
                            &mut persist_key,
                            &mut record_cooldowns,
                            &mut record_broken_tool_models,
                        );
                        let bad_model = retry_fail
                            .leaked_model
                            .or(fail.leaked_model)
                            .unwrap_or_else(|| "atual".to_string());
                        let mut warn_ev = make_event("notice");
                        warn_ev.message = Some(format!(
                            "O modelo '{}' insistiu em retornar chamada de ferramenta em texto bruto (<tool_call>) sem suporte nativo compativel. Recomendacao: troque o modelo em Configuracoes > IA (ou ative Auto-Free / Google Gemini).",
                            bad_model
                        ));
                        emit(warn_ev);
                        emit(make_event("done"));
                        return Ok(());
                    }
                    Err(retry_fail) => Err(retry_fail),
                }
            }
            Err(fail) => Err(fail),
        };

        match resolved_outcome {
            Ok(success) => {
                apply_failover_side_effects(
                    ai_settings,
                    &success.persisted_key_indices,
                    &success.cooldown_models,
                    &success.broken_tool_models,
                    &mut local_cooldowns,
                    &mut local_broken_tools,
                    &mut persist_key,
                    &mut record_cooldowns,
                    &mut record_broken_tool_models,
                );

                for notice in &success.notices {
                    let mut ev = make_event("notice");
                    ev.message = Some(notice.clone());
                    ev.provider = Some(success.provider.clone());
                    ev.model = Some(success.model.clone());
                    ev.active_key_index = Some(success.active_key_index);
                    emit(ev);
                }

                if success.used_auto_free {
                    let already_announced = success
                        .notices
                        .iter()
                        .any(|n| n.contains(&success.model));
                    if last_auto_free_model.as_deref() != Some(success.model.as_str())
                        && !already_announced
                    {
                        let mut ev = make_event("notice");
                        ev.message = Some(format!(
                            "Auto-Free: respondido por {} (free).",
                            success.model
                        ));
                        ev.provider = Some(success.provider.clone());
                        ev.model = Some(success.model.clone());
                        ev.active_key_index = Some(success.active_key_index);
                        emit(ev);
                    }
                    last_auto_free_model = Some(success.model.clone());
                }

                last_success_provider = Some(success.provider.clone());

                let parsed = parse_completion_choice(&success.body_json)?;

                if !parsed.tool_calls.is_empty() && !req.read_only {
                    let assistant_tool_msg = build_preserved_assistant_tool_message(&parsed);
                    conversation.push(assistant_tool_msg);

                    if ai_settings.show_ai_command_cards {
                        if let Some(ref pre_text) = parsed.content {
                            if !pre_text.trim().is_empty() && !detect_leaked_raw_tool_call(pre_text)
                            {
                                let mut ev = make_event("assistant_message");
                                ev.message = Some(pre_text.clone());
                                ev.provider = Some(success.provider.clone());
                                ev.model = Some(success.model.clone());
                                ev.active_key_index = Some(success.active_key_index);
                                ev.step = Some(step_num);
                                emit(ev);
                            }
                        }
                    }

                    let mut loop_triggered_in_turn = false;

                    for tool_call in parsed.tool_calls {
                        if cancel.is_cancelled() {
                            emit_cancelled_now(&mut emit);
                            return Ok(());
                        }

                        if loop_triggered_in_turn {
                            conversation.push(json!({
                                "role": "tool",
                                "tool_call_id": tool_call.id,
                                "content": "Execucao pausada pela protecao anti-loop.",
                            }));
                            continue;
                        }

                        let command = tool_call.command.trim().to_string();
                        let reason = tool_call.reason.trim().to_string();

                        if command.is_empty() {
                            conversation.push(json!({
                                "role": "tool",
                                "tool_call_id": tool_call.id,
                                "content": "Erro: comando vazio.",
                            }));
                            continue;
                        }

                        if ai_settings.require_destructive_confirmation {
                            if let Some(matched) = detect_critical_command(&command) {
                                let mut wait_ev = make_event("progress");
                                wait_ev.step = Some(step_num);
                                wait_ev.max_steps = Some(effective_max_steps);
                                wait_ev.message =
                                    Some("Aguardando autorizacao de comando critico...".to_string());
                                emit(wait_ev);

                                match request_approval(
                                    command.clone(),
                                    reason.clone(),
                                    matched.to_string(),
                                )
                                .await
                                {
                                    None => {
                                        emit_cancelled_now(&mut emit);
                                        return Ok(());
                                    }
                                    Some(false) => {
                                        let mut ev = make_event("tool_blocked");
                                        ev.message = Some(format!(
                                            "Comando bloqueado pela trava de seguranca ({}).",
                                            matched
                                        ));
                                        ev.command = Some(command.clone());
                                        ev.reason = Some(reason.clone());
                                        ev.matched_pattern = Some(matched.to_string());
                                        ev.step = Some(step_num);
                                        emit(ev);

                                        conversation.push(json!({
                                            "role": "tool",
                                            "tool_call_id": tool_call.id,
                                            "content": format!(
                                                "Execucao bloqueada pelo usuario pela trava de seguranca (padrao critico: {}). Nao tente executar este comando novamente sem solicitacao explicita.",
                                                matched
                                            ),
                                        }));
                                        continue;
                                    }
                                    Some(true) => {}
                                }
                            }
                        }

                        let mut run_prog = make_event("progress");
                        run_prog.step = Some(step_num);
                        run_prog.max_steps = Some(effective_max_steps);
                        run_prog.message = Some("Executando comando no servidor...".to_string());
                        emit(run_prog);

                        let mut start_ev = make_event("tool_start");
                        start_ev.command = Some(command.clone());
                        start_ev.reason = Some(reason.clone());
                        start_ev.step = Some(step_num);
                        start_ev.max_steps = Some(effective_max_steps);
                        emit(start_ev);

                        executed_commands_log.push(command.clone());

                        let (tool_output_text, cmd_succeeded) =
                            match exec_ssh(command.clone(), AI_SSH_COMMAND_TIMEOUT_SECS).await {
                                Ok((exit_code, out)) => {
                                    let display_out = if out.trim().is_empty() {
                                        "(Sem saida)".to_string()
                                    } else {
                                        out.clone()
                                    };
                                    let mut res_ev = make_event("tool_result");
                                    res_ev.command = Some(command.clone());
                                    res_ev.reason = Some(reason.clone());
                                    res_ev.output = Some(display_out);
                                    res_ev.exit_code = exit_code;
                                    res_ev.step = Some(step_num);
                                    emit(res_ev);

                                    let ok_flag = exit_code.map(|c| c == 0).unwrap_or(true);
                                    let formatted = format!(
                                        "Exit code: {}\nOutput:\n{}",
                                        exit_code
                                            .map(|c| c.to_string())
                                            .unwrap_or_else(|| "desconhecido".to_string()),
                                        out
                                    );
                                    (formatted, ok_flag)
                                }
                                Err(SshExecError::Cancelled) => {
                                    emit_cancelled_now(&mut emit);
                                    return Ok(());
                                }
                                Err(SshExecError::Timeout(secs)) => {
                                    let err = format!(
                                        "Timeout: o comando excedeu o tempo limite de {}s sem concluir. Verifique se o comando aguarda entrada interativa ou executa uma transferencia/teste demorado.",
                                        secs
                                    );
                                    let mut res_ev = make_event("tool_result");
                                    res_ev.message = Some(err.clone());
                                    res_ev.command = Some(command.clone());
                                    res_ev.reason = Some(reason.clone());
                                    res_ev.output = Some(format!("[Timeout {}s] {}", secs, err));
                                    res_ev.exit_code = Some(124);
                                    res_ev.step = Some(step_num);
                                    emit(res_ev);
                                    (err, false)
                                }
                                Err(SshExecError::Failed(err)) => {
                                    let mut res_ev = make_event("tool_result");
                                    res_ev.message = Some(err.clone());
                                    res_ev.command = Some(command.clone());
                                    res_ev.reason = Some(reason.clone());
                                    res_ev.output = Some(format!("[Erro] {}", err));
                                    res_ev.exit_code = Some(1);
                                    res_ev.step = Some(step_num);
                                    emit(res_ev);
                                    (format!("Erro ao executar comando no host: {}", err), false)
                                }
                            };

                        conversation.push(json!({
                            "role": "tool",
                            "tool_call_id": tool_call.id,
                            "content": tool_output_text,
                        }));

                        if repeat_detector.record(&command, cmd_succeeded) {
                            pause_reason = Some(PauseReason::RepeatLoop {
                                command: command.clone(),
                                failures: repeat_detector.consecutive_failures(),
                            });
                            loop_triggered_in_turn = true;
                        }
                    }

                    if pause_reason.is_some() {
                        break;
                    }
                    continue;
                }

                let final_text = parsed
                    .content
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| "Diagnostico concluido sem texto adicional.".to_string());

                let mut msg_ev = make_event("assistant_message");
                msg_ev.message = Some(final_text);
                msg_ev.provider = Some(success.provider);
                msg_ev.model = Some(success.model);
                msg_ev.active_key_index = Some(success.active_key_index);
                msg_ev.step = Some(step_num);
                emit(msg_ev);
                emit(make_event("done"));
                return Ok(());
            }
            Err(fail) => {
                apply_failover_side_effects(
                    ai_settings,
                    &fail.persisted_key_indices,
                    &fail.cooldown_models,
                    &fail.broken_tool_models,
                    &mut local_cooldowns,
                    &mut local_broken_tools,
                    &mut persist_key,
                    &mut record_cooldowns,
                    &mut record_broken_tool_models,
                );
                for notice in &fail.notices {
                    let mut ev = make_event("notice");
                    ev.message = Some(notice.clone());
                    emit(ev);
                }
                let mut err_ev = make_event("error");
                err_ev.message = Some(fail.message.clone());
                emit(err_ev);
                return Err(fail.message);
            }
        }
    }

    // Reached step limit (configured or 30-step safety ceiling) or anti-loop pause:
    // NEVER stop silently — always execute a mandatory text-only summary call without tools.
    if cancel.is_cancelled() {
        emit_cancelled_now(&mut emit);
        return Ok(());
    }

    let final_pause = pause_reason.unwrap_or_else(|| {
        if ai_settings.auto_continue_until_done {
            PauseReason::SafetyCeiling {
                steps: steps_executed,
            }
        } else {
            PauseReason::MaxIterations {
                steps: steps_executed,
            }
        }
    });

    let mut sum_prog = make_event("progress");
    sum_prog.step = Some(steps_executed);
    sum_prog.max_steps = Some(effective_max_steps);
    sum_prog.message = Some("Gerando resumo parcial do diagnostico...".to_string());
    emit(sum_prog);

    conversation.push(json!({
        "role": "user",
        "content": final_pause.summary_prompt(),
    }));

    let summary_outcome = invoke_turn_with_resilience(
        ai_settings,
        &conversation,
        false, // Mandatory summary call WITHOUT tools
        openrouter_auto_free_may_run,
        openrouter_models,
        &local_cooldowns,
        &local_broken_tools,
        last_auto_free_model.as_deref(),
        last_success_provider.as_deref(),
        cancel,
        &call_provider,
    )
    .await;

    match summary_outcome {
        Ok(summary_ok) => {
            apply_failover_side_effects(
                ai_settings,
                &summary_ok.persisted_key_indices,
                &summary_ok.cooldown_models,
                &summary_ok.broken_tool_models,
                &mut local_cooldowns,
                &mut local_broken_tools,
                &mut persist_key,
                &mut record_cooldowns,
                &mut record_broken_tool_models,
            );
            for notice in &summary_ok.notices {
                let mut ev = make_event("notice");
                ev.message = Some(notice.clone());
                emit(ev);
            }
            let summary_text = parse_completion_choice(&summary_ok.body_json)
                .ok()
                .and_then(|p| p.content)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && !detect_leaked_raw_tool_call(s))
                .unwrap_or_else(|| {
                    build_local_fallback_summary(&final_pause, &executed_commands_log)
                });

            let mut msg_ev = make_event("assistant_message");
            msg_ev.message = Some(summary_text);
            msg_ev.provider = Some(summary_ok.provider);
            msg_ev.model = Some(summary_ok.model);
            msg_ev.active_key_index = Some(summary_ok.active_key_index);
            msg_ev.step = Some(steps_executed);
            emit(msg_ev);

            let mut paused_ev = make_event("paused");
            paused_ev.message = Some(final_pause.notice_message());
            paused_ev.pause_reason = Some(final_pause.code().to_string());
            paused_ev.command = final_pause.command();
            paused_ev.step = Some(steps_executed);
            paused_ev.max_steps = Some(effective_max_steps);
            emit(paused_ev);

            emit(make_event("done"));
            Ok(())
        }
        Err(fail) if fail.cancelled => {
            emit_cancelled_now(&mut emit);
            Ok(())
        }
        Err(fail) => {
            apply_failover_side_effects(
                ai_settings,
                &fail.persisted_key_indices,
                &fail.cooldown_models,
                &fail.broken_tool_models,
                &mut local_cooldowns,
                &mut local_broken_tools,
                &mut persist_key,
                &mut record_cooldowns,
                &mut record_broken_tool_models,
            );
            for notice in &fail.notices {
                let mut ev = make_event("notice");
                ev.message = Some(notice.clone());
                emit(ev);
            }
            let fallback_summary =
                build_local_fallback_summary(&final_pause, &executed_commands_log);
            let mut msg_ev = make_event("assistant_message");
            msg_ev.message = Some(fallback_summary);
            msg_ev.step = Some(steps_executed);
            emit(msg_ev);

            let mut err_ev = make_event("error");
            err_ev.message = Some(format!(
                "Nao foi possivel gerar o resumo final via API: {}",
                fail.message
            ));
            emit(err_ev);

            let mut paused_ev = make_event("paused");
            paused_ev.message = Some(final_pause.notice_message());
            paused_ev.pause_reason = Some(final_pause.code().to_string());
            paused_ev.command = final_pause.command();
            paused_ev.step = Some(steps_executed);
            paused_ev.max_steps = Some(effective_max_steps);
            emit(paused_ev);

            emit(make_event("done"));
            Ok(())
        }
    }
}

fn build_local_fallback_summary(pause: &PauseReason, commands: &[String]) -> String {
    let mut lines = vec![format!("**Resumo parcial ({})**", pause.notice_message())];
    if commands.is_empty() {
        lines.push("Nenhum comando chegou a ser concluido nesta rodada.".to_string());
    } else {
        lines.push(format!(
            "Foram executados {} comando(s) no servidor:",
            commands.len()
        ));
        for cmd in commands.iter().rev().take(8).rev() {
            lines.push(format!("- `{}`", cmd));
        }
    }
    lines.push(
        "Clique em **Continuar diagnostico** abaixo para retomar exatamente deste ponto."
            .to_string(),
    );
    lines.join("\n")
}

#[allow(clippy::too_many_arguments)]
fn apply_failover_side_effects<PersistKeyFn, RecordCooldownFn, RecordBrokenFn>(
    ai_settings: &mut AiSettings,
    persisted_key_indices: &[(String, usize)],
    cooldown_models: &[String],
    broken_tool_models: &[String],
    local_cooldowns: &mut HashMap<String, Instant>,
    local_broken_tools: &mut HashSet<String>,
    persist_key: &mut PersistKeyFn,
    record_cooldowns: &mut RecordCooldownFn,
    record_broken_tool_models: &mut RecordBrokenFn,
) where
    PersistKeyFn: FnMut(&str, usize),
    RecordCooldownFn: FnMut(&[String]),
    RecordBrokenFn: FnMut(&[String]),
{
    if !cooldown_models.is_empty() {
        let expires_at = Instant::now() + Duration::from_secs(AUTO_FREE_COOLDOWN_SECS);
        for m in cooldown_models {
            local_cooldowns.insert(m.clone(), expires_at);
        }
        record_cooldowns(cooldown_models);
    }

    if !broken_tool_models.is_empty() {
        for m in broken_tool_models {
            local_broken_tools.insert(m.clone());
        }
        record_broken_tool_models(broken_tool_models);
    }

    for (prov, new_idx) in persisted_key_indices {
        let cfg = ai_settings.provider_config_mut(prov);
        if !cfg.api_keys.is_empty() {
            cfg.active_key_index = *new_idx % cfg.api_keys.len();
        }
        persist_key(prov, *new_idx);
    }
}

#[allow(clippy::too_many_arguments)]
async fn invoke_turn_with_resilience<CallFn, CallFut>(
    ai_settings: &AiSettings,
    conversation: &[Value],
    allow_tools: bool,
    openrouter_auto_free_may_run: bool,
    openrouter_models: &[ProviderModelInfo],
    local_cooldowns: &HashMap<String, Instant>,
    local_broken_tools: &HashSet<String>,
    last_auto_free_model: Option<&str>,
    previous_provider: Option<&str>,
    cancel: &CancelSignal,
    call_provider: &CallFn,
) -> Result<FailoverSuccess, FailoverFailure>
where
    CallFn: Fn(String, String, Value) -> CallFut,
    CallFut: Future<Output = ProviderHttpOutcome>,
{
    let auto_free_candidates = if openrouter_auto_free_may_run {
        select_auto_free_candidates_filtered(
            openrouter_models,
            !allow_tools,
            local_cooldowns,
            local_broken_tools,
            Instant::now(),
            last_auto_free_model,
            AUTO_FREE_MAX_MODELS,
        )
    } else {
        Vec::new()
    };

    let prev_prov_owned = previous_provider.map(|s| s.to_string());
    let tools_payload = if allow_tools {
        Some(ssh_tool_definition())
    } else {
        None
    };

    call_with_failover_fallback_and_autofree_ext(
        ai_settings,
        &auto_free_candidates,
        allow_tools,
        Some(cancel),
        |provider, api_key, model| {
            let messages = prepare_messages_for_provider(
                conversation,
                &provider,
                prev_prov_owned.as_deref(),
                false,
            );
            let mut payload = json!({
                "model": model,
                "messages": messages,
                "temperature": 0.2,
            });
            if let Some(ref tools) = tools_payload {
                payload["tools"] = tools.clone();
                payload["tool_choice"] = json!("auto");
            }

            let conv_clone = if provider == "gemini" {
                Some(conversation.to_vec())
            } else {
                None
            };
            let prev_for_retry = prev_prov_owned.clone();

            async move {
                let outcome = call_provider(provider.clone(), api_key.clone(), payload.clone()).await;
                if provider == "gemini"
                    && is_gemini_thought_signature_error(outcome.status, &outcome.body)
                {
                    if let Some(conv) = conv_clone {
                        let compacted = prepare_messages_for_provider(
                            &conv,
                            "gemini",
                            prev_for_retry.as_deref(),
                            true,
                        );
                        let mut retry_payload = payload;
                        retry_payload["messages"] = Value::Array(compacted);
                        return call_provider(provider, api_key, retry_payload).await;
                    }
                }
                outcome
            }
        },
    )
    .await
}

#[derive(Debug, Clone)]
pub struct ProviderHttpOutcome {
    pub status: u16,
    pub body: String,
    pub network_error: Option<String>,
}

#[derive(Debug)]
pub struct FailoverSuccess {
    pub provider: String,
    pub model: String,
    pub active_key_index: usize,
    pub body_json: Value,
    pub notices: Vec<String>,
    pub persisted_key_indices: Vec<(String, usize)>,
    pub cooldown_models: Vec<String>,
    pub broken_tool_models: Vec<String>,
    pub used_auto_free: bool,
}

#[derive(Debug)]
pub struct FailoverFailure {
    pub message: String,
    pub notices: Vec<String>,
    pub persisted_key_indices: Vec<(String, usize)>,
    pub cooldown_models: Vec<String>,
    pub broken_tool_models: Vec<String>,
    pub leaked_raw_tool_call: bool,
    pub leaked_model: Option<String>,
    pub cancelled: bool,
}

pub fn provider_label(provider: &str) -> &'static str {
    if provider == "gemini" {
        "Google Gemini"
    } else {
        "OpenRouter"
    }
}

pub fn provider_endpoint(provider: &str) -> &'static str {
    if provider == "gemini" {
        GEMINI_OPENAI_ENDPOINT
    } else {
        OPENROUTER_ENDPOINT
    }
}

pub fn other_provider(provider: &str) -> &'static str {
    if provider == "gemini" {
        "openrouter"
    } else {
        "gemini"
    }
}

fn is_zero_price_value(val: Option<&Value>) -> bool {
    match val {
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return false;
            }
            trimmed.parse::<f64>().map(|n| n == 0.0).unwrap_or(false)
        }
        Some(Value::Number(n)) => n.as_f64().map(|v| v == 0.0).unwrap_or(false),
        _ => false,
    }
}

fn model_supports_text_chat(item: &Value, id_lower: &str) -> bool {
    if let Some(arch) = item.get("architecture") {
        let mut checked_explicit_modalities = false;

        if let Some(outputs) = arch.get("output_modalities").and_then(|v| v.as_array()) {
            if !outputs.is_empty() {
                checked_explicit_modalities = true;
                let has_text_out = outputs
                    .iter()
                    .any(|m| m.as_str().is_some_and(|s| s.eq_ignore_ascii_case("text")));
                if !has_text_out {
                    return false;
                }
            }
        }

        if let Some(inputs) = arch.get("input_modalities").and_then(|v| v.as_array()) {
            if !inputs.is_empty() {
                checked_explicit_modalities = true;
                let has_text_in = inputs
                    .iter()
                    .any(|m| m.as_str().is_some_and(|s| s.eq_ignore_ascii_case("text")));
                if !has_text_in {
                    return false;
                }
            }
        }

        if !checked_explicit_modalities {
            if let Some(modality) = arch.get("modality").and_then(|v| v.as_str()) {
                let lower = modality.to_lowercase();
                if let Some((inp, out)) = lower.split_once("->") {
                    if !inp.contains("text") || !out.contains("text") {
                        return false;
                    }
                } else if !lower.contains("text") {
                    return false;
                }
            }
        }
    } else {
        // Fallback heuristic when architecture metadata is absent
        for blocked in [
            "embedding",
            "whisper",
            "dall-e",
            "stable-diffusion",
            "flux-",
            "/flux",
            "-tts",
            "/tts",
            "audio-only",
            "image-generation",
        ] {
            if id_lower.contains(blocked) {
                return false;
            }
        }
    }

    true
}

/// Parses OpenRouter `GET /api/v1/models` JSON response into sorted `ProviderModelInfo` items.
pub fn parse_openrouter_models_json(body: &str) -> Result<Vec<ProviderModelInfo>, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| format!("Resposta JSON invalida da OpenRouter: {}", e))?;

    let arr = root
        .get("data")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Resposta da OpenRouter sem lista 'data' de modelos.".to_string())?;

    let mut seen = HashSet::new();
    let mut models = Vec::with_capacity(arr.len());

    for item in arr {
        let Some(id_raw) = item.get("id").and_then(|v| v.as_str()) else {
            continue;
        };
        let id = id_raw.trim().to_string();
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }

        let id_lower = id.to_lowercase();
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&id)
            .to_string();

        let pricing = item.get("pricing");
        let zero_pricing = pricing.is_some()
            && is_zero_price_value(pricing.and_then(|p| p.get("prompt")))
            && is_zero_price_value(pricing.and_then(|p| p.get("completion")));

        let is_free = id_lower == OPENROUTER_FREE_ROUTER_ID
            || id_lower.ends_with(":free")
            || zero_pricing;

        let supports_tools = item
            .get("supported_parameters")
            .and_then(|v| v.as_array())
            .map(|params| {
                params
                    .iter()
                    .any(|p| p.as_str().is_some_and(|s| s.eq_ignore_ascii_case("tools")))
            })
            .unwrap_or(false);

        let context_length = item
            .get("context_length")
            .and_then(|v| v.as_u64())
            .or_else(|| {
                item.get("top_provider")
                    .and_then(|tp| tp.get("context_length"))
                    .and_then(|v| v.as_u64())
            });

        let supports_text = model_supports_text_chat(item, &id_lower);

        models.push(ProviderModelInfo {
            id,
            name,
            is_free,
            supports_tools,
            context_length,
            supports_text,
        });
    }

    // Highlight free models first (with openrouter/free & tool-capable text models at top)
    models.sort_by(|a, b| {
        let a_router = a.id.eq_ignore_ascii_case(OPENROUTER_FREE_ROUTER_ID);
        let b_router = b.id.eq_ignore_ascii_case(OPENROUTER_FREE_ROUTER_ID);

        b.is_free
            .cmp(&a.is_free)
            .then_with(|| b_router.cmp(&a_router))
            .then_with(|| {
                if a.is_free && b.is_free {
                    b.supports_text
                        .cmp(&a.supports_text)
                        .then_with(|| b.supports_tools.cmp(&a.supports_tools))
                } else {
                    std::cmp::Ordering::Equal
                }
            })
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(models)
}

/// Parses Google Gemini `GET /v1beta/models` JSON response, keeping only `generateContent` models
/// and stripping the `"models/"` prefix for OpenAI-compatible endpoint usage.
pub fn parse_gemini_models_json(body: &str) -> Result<Vec<ProviderModelInfo>, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|e| format!("Resposta JSON invalida do Google Gemini: {}", e))?;

    let arr = root
        .get("models")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "Resposta do Google Gemini sem lista 'models'.".to_string())?;

    let mut seen = HashSet::new();
    let mut models = Vec::new();

    for item in arr {
        let supports_generate = item
            .get("supportedGenerationMethods")
            .and_then(|v| v.as_array())
            .map(|methods| {
                methods
                    .iter()
                    .any(|m| m.as_str().is_some_and(|s| s == "generateContent"))
            })
            .unwrap_or(false);

        if !supports_generate {
            continue;
        }

        let Some(raw_name) = item.get("name").and_then(|v| v.as_str()) else {
            continue;
        };
        let normalized_id = raw_name
            .trim()
            .strip_prefix("models/")
            .unwrap_or(raw_name.trim())
            .trim()
            .to_string();

        if normalized_id.is_empty() || !seen.insert(normalized_id.clone()) {
            continue;
        }

        let name = item
            .get("displayName")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or(&normalized_id)
            .to_string();

        let id_lower = normalized_id.to_lowercase();
        let supports_text = !id_lower.contains("embedding")
            && !id_lower.contains("imagen")
            && !id_lower.contains("veo")
            && !id_lower.contains("-tts");
        let supports_tools =
            supports_text && !id_lower.contains("gemma") && !id_lower.contains("-image");

        let context_length = item.get("inputTokenLimit").and_then(|v| v.as_u64());

        models.push(ProviderModelInfo {
            id: normalized_id,
            name,
            is_free: true,
            supports_tools,
            context_length,
            supports_text,
        });
    }

    models.sort_by(|a, b| {
        let rank = |id: &str| -> u8 {
            let l = id.to_lowercase();
            if l == "gemini-2.5-flash" {
                0
            } else if l.starts_with("gemini-2.5-") {
                1
            } else if l.starts_with("gemini-2.0-") {
                2
            } else if l.starts_with("gemini-") {
                3
            } else {
                4
            }
        };
        rank(&a.id)
            .cmp(&rank(&b.id))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.id.cmp(&b.id))
    });

    Ok(models)
}

/// Builds the ordered Auto-Free model queue for OpenRouter, honoring read-only mode,
/// tool-calling support, text capability, session cooldowns, and safe attempt ceiling.
#[cfg(test)]
pub fn select_auto_free_candidates(
    models: &[ProviderModelInfo],
    read_only: bool,
    cooldowns: &HashMap<String, Instant>,
    now: Instant,
    preferred_first: Option<&str>,
    max_candidates: usize,
) -> Vec<String> {
    let empty_blacklist = HashSet::new();
    select_auto_free_candidates_filtered(
        models,
        read_only,
        cooldowns,
        &empty_blacklist,
        now,
        preferred_first,
        max_candidates,
    )
}

/// Builds the ordered Auto-Free model queue while also excluding models blacklisted
/// in memory during the session for leaking raw `<tool_call>` markup instead of native tools.
pub fn select_auto_free_candidates_filtered(
    models: &[ProviderModelInfo],
    read_only: bool,
    cooldowns: &HashMap<String, Instant>,
    broken_tool_models: &HashSet<String>,
    now: Instant,
    preferred_first: Option<&str>,
    max_candidates: usize,
) -> Vec<String> {
    let limit = max_candidates.clamp(1, AUTO_FREE_MAX_MODELS);

    let mut eligible: Vec<&ProviderModelInfo> = models
        .iter()
        .filter(|m| {
            if !m.is_free || !m.supports_text {
                return false;
            }
            if !read_only && broken_tool_models.contains(&m.id) {
                return false;
            }
            if read_only {
                true
            } else {
                m.supports_tools || m.id.eq_ignore_ascii_case(OPENROUTER_FREE_ROUTER_ID)
            }
        })
        .collect();

    eligible.sort_by(|a, b| {
        let rank = |m: &ProviderModelInfo| -> u8 {
            if preferred_first.is_some_and(|p| p == m.id) {
                0
            } else if m.id.eq_ignore_ascii_case(OPENROUTER_FREE_ROUTER_ID) {
                1
            } else if m.supports_tools {
                2
            } else {
                3
            }
        };

        rank(a)
            .cmp(&rank(b))
            .then_with(|| b.context_length.unwrap_or(0).cmp(&a.context_length.unwrap_or(0)))
            .then_with(|| a.id.cmp(&b.id))
    });

    let mut active: Vec<String> = Vec::new();
    let mut cooled: Vec<(Instant, String)> = Vec::new();

    for m in eligible {
        match cooldowns.get(&m.id) {
            Some(expires_at) if *expires_at > now => cooled.push((*expires_at, m.id.clone())),
            _ => active.push(m.id.clone()),
        }
    }

    if !active.is_empty() {
        active.truncate(limit);
        return active;
    }

    if !cooled.is_empty() {
        cooled.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
        return cooled.into_iter().take(limit).map(|(_, id)| id).collect();
    }

    // Fallback router only if not itself blacklisted when tools are needed
    if !read_only && broken_tool_models.contains(OPENROUTER_FREE_ROUTER_ID) {
        return Vec::new();
    }
    if !models.is_empty() && !read_only && !broken_tool_models.is_empty() {
        // Catalog was loaded, and every tool-capable free model is blacklisted -> let fallback provider run
        return Vec::new();
    }

    vec![OPENROUTER_FREE_ROUTER_ID.to_string()]
}

pub fn is_failover_http_or_json_error(status: u16, body: &str) -> Option<&'static str> {
    match status {
        429 => return Some("Limite atingido (HTTP 429)"),
        402 => return Some("Creditos insuficientes (HTTP 402)"),
        401 => return Some("Chave invalida (HTTP 401)"),
        403 => return Some("Acesso negado (HTTP 403)"),
        _ => {}
    }

    if let Ok(val) = serde_json::from_str::<Value>(body) {
        let err_obj = val.get("error").unwrap_or(&val);
        if let Some(code_num) = err_obj.get("code").and_then(|c| c.as_u64()) {
            match code_num {
                429 => return Some("Limite atingido (429)"),
                402 => return Some("Creditos insuficientes (402)"),
                401 => return Some("Chave invalida (401)"),
                403 => return Some("Acesso negado (403)"),
                _ => {}
            }
        }
        let combined = format!(
            "{} {} {}",
            err_obj.get("status").and_then(|v| v.as_str()).unwrap_or(""),
            err_obj.get("type").and_then(|v| v.as_str()).unwrap_or(""),
            err_obj.get("message").and_then(|v| v.as_str()).unwrap_or(""),
        )
        .to_lowercase();

        if combined.contains("resource_exhausted")
            || combined.contains("rate_limit")
            || combined.contains("rate limit")
            || combined.contains("quota")
        {
            return Some("Limite ou cota atingida");
        }
        if combined.contains("insufficient_credits")
            || combined.contains("payment required")
            || combined.contains("billing")
        {
            return Some("Creditos insuficientes");
        }
        if combined.contains("invalid_api_key")
            || combined.contains("api key not valid")
            || combined.contains("unauthenticated")
            || combined.contains("incorrect api key")
        {
            return Some("Chave de API invalida");
        }
        if combined.contains("permission_denied") || combined.contains("forbidden") {
            return Some("Permissao negada");
        }
    }

    None
}

/// Hard key/billing/auth failures that require API key rotation rather than model rotation.
fn is_hard_key_error(status: u16, body: &str) -> Option<&'static str> {
    match status {
        401 => return Some("Chave invalida (HTTP 401)"),
        402 => return Some("Creditos insuficientes (HTTP 402)"),
        403 => return Some("Acesso negado (HTTP 403)"),
        _ => {}
    }

    if let Ok(val) = serde_json::from_str::<Value>(body) {
        let err_obj = val.get("error").unwrap_or(&val);
        if let Some(code_num) = err_obj.get("code").and_then(|c| c.as_u64()) {
            match code_num {
                401 => return Some("Chave invalida (401)"),
                402 => return Some("Creditos insuficientes (402)"),
                403 => return Some("Acesso negado (403)"),
                _ => {}
            }
        }
        let combined = format!(
            "{} {} {}",
            err_obj.get("status").and_then(|v| v.as_str()).unwrap_or(""),
            err_obj.get("type").and_then(|v| v.as_str()).unwrap_or(""),
            err_obj.get("message").and_then(|v| v.as_str()).unwrap_or(""),
        )
        .to_lowercase();

        if combined.contains("insufficient_credits")
            || combined.contains("payment required")
            || combined.contains("billing")
        {
            return Some("Creditos insuficientes");
        }
        if combined.contains("invalid_api_key")
            || combined.contains("api key not valid")
            || combined.contains("unauthenticated")
            || combined.contains("incorrect api key")
        {
            return Some("Chave de API invalida");
        }
        if combined.contains("permission_denied") || combined.contains("forbidden") {
            return Some("Permissao negada");
        }
    }

    None
}

/// Distinguishes account/key-scoped 429 quota errors from upstream free-model rate limits.
fn is_account_level_429(status: u16, body: &str) -> bool {
    let lower = body.to_lowercase();
    let is_429 = status == 429
        || serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_u64()))
            == Some(429);

    if !is_429 {
        return false;
    }

    if lower.contains("upstream") || lower.contains("provider returned error") {
        return false;
    }

    lower.contains("api key")
        || lower.contains("key limit")
        || lower.contains("account")
        || lower.contains("credits")
        || lower.contains("daily limit")
        || lower.contains("free-models-per-day")
        || lower.contains("user rate limit")
}

/// Classifies errors that should trigger Auto-Free rotation to the next free OpenRouter model.
pub fn classify_auto_free_model_error(status: u16, body: &str) -> Option<&'static str> {
    let effective_code = if status == 0 || (200..300).contains(&status) {
        serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| {
                v.get("error")
                    .and_then(|e| e.get("code"))
                    .and_then(|c| c.as_u64())
            })
            .unwrap_or(0) as u16
    } else {
        status
    };

    match effective_code {
        429 => return Some("atingiu limite (HTTP 429)"),
        404 => return Some("indisponivel (HTTP 404)"),
        500 => return Some("erro interno (HTTP 500)"),
        502 => return Some("indisponivel (HTTP 502)"),
        503 => return Some("sobrecarregado/indisponivel (HTTP 503)"),
        400 => {
            let lower = body.to_lowercase();
            let unsupported = [
                "tool",
                "tools",
                "function",
                "tool_choice",
                "unsupported",
                "not supported",
                "does not support",
                "no endpoints",
                "provider returned error",
                "invalid parameter",
                "unknown parameter",
            ];
            if unsupported.iter().any(|p| lower.contains(p)) {
                return Some("nao suporta ferramentas/parametros (HTTP 400)");
            }
        }
        _ => {}
    }

    if let Ok(val) = serde_json::from_str::<Value>(body) {
        if let Some(err_obj) = val.get("error") {
            let msg = err_obj
                .get("message")
                .and_then(|m| m.as_str())
                .unwrap_or("")
                .to_lowercase();
            if msg.contains("rate limit")
                || msg.contains("rate_limit")
                || msg.contains("temporarily rate-limited")
            {
                return Some("atingiu limite");
            }
            if msg.contains("no endpoints found") || msg.contains("model not found") {
                return Some("indisponivel");
            }
            if msg.contains("does not support tool")
                || msg.contains("tools are not supported")
                || msg.contains("unsupported parameter")
            {
                return Some("nao suporta ferramentas/parametros");
            }
        }
    }

    None
}

/// Core failover (key rotation with wrap-around) + cross-provider fallback state machine.
/// Never exposes raw API key strings in notices or error messages.
#[cfg(test)]
pub async fn call_with_failover_and_fallback<F, Fut>(
    ai_settings: &AiSettings,
    caller: F,
) -> Result<FailoverSuccess, FailoverFailure>
where
    F: FnMut(String, String, String) -> Fut,
    Fut: Future<Output = ProviderHttpOutcome>,
{
    call_with_failover_fallback_and_autofree(ai_settings, &[], caller).await
}

/// Generalized failover + cross-provider fallback + OpenRouter Auto-Free rotation engine.
#[cfg(test)]
pub async fn call_with_failover_fallback_and_autofree<F, Fut>(
    ai_settings: &AiSettings,
    auto_free_candidates: &[String],
    caller: F,
) -> Result<FailoverSuccess, FailoverFailure>
where
    F: FnMut(String, String, String) -> Fut,
    Fut: Future<Output = ProviderHttpOutcome>,
{
    call_with_failover_fallback_and_autofree_ext(
        ai_settings,
        auto_free_candidates,
        false,
        None,
        caller,
    )
    .await
}

/// Extended failover + cross-provider fallback + Auto-Free engine with cooperative
/// cancellation and raw `<tool_call>` leak rejection/blacklisting.
pub async fn call_with_failover_fallback_and_autofree_ext<F, Fut>(
    ai_settings: &AiSettings,
    auto_free_candidates: &[String],
    reject_leaked_raw_tool_calls: bool,
    cancel: Option<&CancelSignal>,
    mut caller: F,
) -> Result<FailoverSuccess, FailoverFailure>
where
    F: FnMut(String, String, String) -> Fut,
    Fut: Future<Output = ProviderHttpOutcome>,
{
    let primary = if ai_settings.provider == "gemini" {
        "gemini"
    } else {
        "openrouter"
    };
    let secondary = other_provider(primary);

    let mut providers_to_try: Vec<&str> = vec![primary];
    if ai_settings.auto_fallback && !ai_settings.provider_config(secondary).api_keys.is_empty() {
        providers_to_try.push(secondary);
    }

    let mut notices: Vec<String> = Vec::new();
    let mut persisted_key_indices: Vec<(String, usize)> = Vec::new();
    let mut cooldown_models: Vec<String> = Vec::new();
    let mut broken_tool_models: Vec<String> = Vec::new();
    let mut last_leaked_raw_tool_call = false;
    let mut last_leaked_model: Option<String> = None;
    let mut last_error = String::from(
        "Nenhuma chave de API configurada. Abra Configuracoes > IA para adicionar sua chave.",
    );

    let total_providers = providers_to_try.len();

    for (prov_pos, prov_id) in providers_to_try.iter().enumerate() {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            return Err(FailoverFailure {
                message: "Execucao interrompida pelo usuario".to_string(),
                notices,
                persisted_key_indices,
                cooldown_models,
                broken_tool_models,
                leaked_raw_tool_call: false,
                leaked_model: None,
                cancelled: true,
            });
        }

        let cfg = ai_settings.provider_config(prov_id);
        let keys = &cfg.api_keys;
        let label = provider_label(prov_id);
        let use_auto_free = *prov_id == "openrouter" && ai_settings.openrouter_auto_free;

        if keys.is_empty() {
            if prov_pos + 1 < total_providers {
                let next_prov = providers_to_try[prov_pos + 1];
                let next_cfg = ai_settings.provider_config(next_prov);
                let next_model_label =
                    if next_prov == "openrouter" && ai_settings.openrouter_auto_free {
                        "Auto-Free"
                    } else {
                        next_cfg.model.as_str()
                    };
                notices.push(format!(
                    "Nenhuma chave configurada em {}; alternando automaticamente para {} ({}).",
                    label,
                    provider_label(next_prov),
                    next_model_label
                ));
            }
            continue;
        }

        let key_count = keys.len();
        let start_idx = cfg.active_key_index % key_count;

        if use_auto_free {
            let candidates: Vec<String> = auto_free_candidates
                .iter()
                .take(AUTO_FREE_MAX_MODELS)
                .cloned()
                .collect();

            if candidates.is_empty() {
                last_error = "Nenhum modelo gratuito compativel com ferramentas disponivel na OpenRouter nesta sessao.".to_string();
                last_leaked_raw_tool_call = true;
            }

            let mut key_offset = 0usize;
            let mut model_idx = 0usize;

            while model_idx < candidates.len() && key_offset < key_count {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    return Err(FailoverFailure {
                        message: "Execucao interrompida pelo usuario".to_string(),
                        notices,
                        persisted_key_indices,
                        cooldown_models,
                        broken_tool_models,
                        leaked_raw_tool_call: false,
                        leaked_model: None,
                        cancelled: true,
                    });
                }

                let idx = (start_idx + key_offset) % key_count;
                let api_key = &keys[idx];
                let candidate_model = &candidates[model_idx];
                let call_fut = caller((*prov_id).to_string(), api_key.clone(), candidate_model.clone());
                let outcome = if let Some(sig) = cancel {
                    tokio::select! {
                        biased;
                        _ = sig.wait_cancelled() => {
                            return Err(FailoverFailure {
                                message: "Execucao interrompida pelo usuario".to_string(),
                                notices,
                                persisted_key_indices,
                                cooldown_models,
                                broken_tool_models,
                                leaked_raw_tool_call: false,
                                leaked_model: None,
                                cancelled: true,
                            });
                        }
                        res = call_fut => res,
                    }
                } else {
                    call_fut.await
                };

                last_leaked_raw_tool_call = false;

                if outcome.network_error.is_none() && (200..300).contains(&outcome.status) {
                    match serde_json::from_str::<Value>(&outcome.body) {
                        Ok(parsed_json) => {
                            if parsed_json.get("error").is_some()
                                && parsed_json.get("choices").is_none()
                            {
                                // HTTP 200 with error envelope
                                if let Some(key_reason) =
                                    is_hard_key_error(outcome.status, &outcome.body)
                                {
                                    last_error = format!(
                                        "{} em {} (Chave #{})",
                                        key_reason,
                                        label,
                                        idx + 1
                                    );
                                    if key_offset + 1 < key_count {
                                        let next_idx = (idx + 1) % key_count;
                                        persisted_key_indices
                                            .push(((*prov_id).to_string(), next_idx));
                                        notices.push(format!(
                                            "{} na chave #{} ({}), alternando para a chave #{}",
                                            key_reason,
                                            idx + 1,
                                            label,
                                            next_idx + 1
                                        ));
                                        key_offset += 1;
                                        continue;
                                    }
                                    break;
                                }

                                if is_account_level_429(outcome.status, &outcome.body)
                                    && key_offset + 1 < key_count
                                {
                                    let next_idx = (idx + 1) % key_count;
                                    persisted_key_indices.push(((*prov_id).to_string(), next_idx));
                                    notices.push(format!(
                                        "Limite de conta atingido na chave #{} ({}), alternando para a chave #{}",
                                        idx + 1,
                                        label,
                                        next_idx + 1
                                    ));
                                    key_offset += 1;
                                    continue;
                                }

                                if let Some(model_reason) =
                                    classify_auto_free_model_error(outcome.status, &outcome.body)
                                {
                                    cooldown_models.push(candidate_model.clone());
                                    last_error = format!(
                                        "Modelo {} {} ({})",
                                        candidate_model, model_reason, label
                                    );
                                    if model_idx + 1 < candidates.len() {
                                        let next_model = &candidates[model_idx + 1];
                                        notices.push(format!(
                                            "Modelo {} {}, alternando para {} (free).",
                                            candidate_model, model_reason, next_model
                                        ));
                                        model_idx += 1;
                                        continue;
                                    }
                                    break;
                                }

                                let snippet = extract_error_summary(&outcome.body, keys);
                                last_error = format!(
                                    "Erro em {} ({}): {}",
                                    label, candidate_model, snippet
                                );
                                break;
                            }

                            let effective_model = parsed_json
                                .get("model")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| candidate_model.clone());

                            // Guard against free models leaking raw `<tool_call>` markup in text content
                            if reject_leaked_raw_tool_calls
                                && is_leaked_raw_tool_call_response(&parsed_json)
                            {
                                cooldown_models.push(candidate_model.clone());
                                if effective_model != *candidate_model {
                                    cooldown_models.push(effective_model.clone());
                                }
                                broken_tool_models.push(effective_model.clone());
                                if !candidate_model.eq_ignore_ascii_case(OPENROUTER_FREE_ROUTER_ID) {
                                    broken_tool_models.push(candidate_model.clone());
                                }

                                last_leaked_raw_tool_call = true;
                                last_leaked_model = Some(effective_model.clone());
                                last_error = format!(
                                    "Modelo {} retornou chamada de ferramenta em texto bruto (<tool_call>) sem suporte nativo valido",
                                    effective_model
                                );

                                if model_idx + 1 < candidates.len() {
                                    let next_model = &candidates[model_idx + 1];
                                    notices.push(format!(
                                        "Modelo {} retornou <tool_call> bruto (incompativel com tools); ignorando nesta sessao e alternando para {} (free).",
                                        effective_model, next_model
                                    ));
                                    model_idx += 1;
                                    continue;
                                }
                                break;
                            }

                            if idx != start_idx {
                                persisted_key_indices.push(((*prov_id).to_string(), idx));
                            }

                            return Ok(FailoverSuccess {
                                provider: (*prov_id).to_string(),
                                model: effective_model,
                                active_key_index: idx,
                                body_json: parsed_json,
                                notices,
                                persisted_key_indices,
                                cooldown_models,
                                broken_tool_models,
                                used_auto_free: true,
                            });
                        }
                        Err(err) => {
                            last_error = format!("Resposta JSON invalida de {}: {}", label, err);
                            break;
                        }
                    }
                }

                if let Some(net_err) = outcome.network_error {
                    last_error = format!(
                        "Falha de rede ao consultar {}: {}",
                        label,
                        scrub_secret(&net_err, keys)
                    );
                    break;
                }

                // 1) Hard API key/billing errors (401/402/403) -> rotate API key, not model
                if let Some(key_reason) = is_hard_key_error(outcome.status, &outcome.body) {
                    last_error = format!("{} em {} (Chave #{})", key_reason, label, idx + 1);
                    if key_offset + 1 < key_count {
                        let next_idx = (idx + 1) % key_count;
                        persisted_key_indices.push(((*prov_id).to_string(), next_idx));
                        notices.push(format!(
                            "{} na chave #{} ({}), alternando para a chave #{}",
                            key_reason,
                            idx + 1,
                            label,
                            next_idx + 1
                        ));
                        key_offset += 1;
                        continue;
                    }
                    break;
                }

                // 2) Account-level 429 -> rotate API key first if another key exists
                if is_account_level_429(outcome.status, &outcome.body) {
                    last_error = format!(
                        "Limite de conta atingido (HTTP 429) em {} (Chave #{})",
                        label,
                        idx + 1
                    );
                    if key_offset + 1 < key_count {
                        let next_idx = (idx + 1) % key_count;
                        persisted_key_indices.push(((*prov_id).to_string(), next_idx));
                        notices.push(format!(
                            "Limite de conta atingido na chave #{} ({}), alternando para a chave #{}",
                            idx + 1,
                            label,
                            next_idx + 1
                        ));
                        key_offset += 1;
                        continue;
                    }
                    break;
                }

                // 3) Model-level rotatable errors (429/404/500/502/503 or 400 unsupported tools/params)
                if let Some(model_reason) =
                    classify_auto_free_model_error(outcome.status, &outcome.body)
                {
                    cooldown_models.push(candidate_model.clone());
                    last_error = format!(
                        "Modelo {} {} ({})",
                        candidate_model, model_reason, label
                    );
                    if model_idx + 1 < candidates.len() {
                        let next_model = &candidates[model_idx + 1];
                        notices.push(format!(
                            "Modelo {} {}, alternando para {} (free).",
                            candidate_model, model_reason, next_model
                        ));
                        model_idx += 1;
                        continue;
                    }
                    last_error = format!(
                        "Todos os {} modelos gratuitos tentados na OpenRouter falharam (ultimo: {} — {}).",
                        candidates.len(),
                        candidate_model,
                        model_reason
                    );
                    break;
                }

                // 4) Other non-rotatable errors
                let snippet = extract_error_summary(&outcome.body, keys);
                last_error = format!(
                    "Erro HTTP {} em {} ({}): {}",
                    outcome.status, label, candidate_model, snippet
                );
                break;
            }
        } else {
            let model = cfg.model.clone();

            for offset in 0..key_count {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    return Err(FailoverFailure {
                        message: "Execucao interrompida pelo usuario".to_string(),
                        notices,
                        persisted_key_indices,
                        cooldown_models,
                        broken_tool_models,
                        leaked_raw_tool_call: false,
                        leaked_model: None,
                        cancelled: true,
                    });
                }

                let idx = (start_idx + offset) % key_count;
                let api_key = &keys[idx];
                let call_fut = caller((*prov_id).to_string(), api_key.clone(), model.clone());
                let outcome = if let Some(sig) = cancel {
                    tokio::select! {
                        biased;
                        _ = sig.wait_cancelled() => {
                            return Err(FailoverFailure {
                                message: "Execucao interrompida pelo usuario".to_string(),
                                notices,
                                persisted_key_indices,
                                cooldown_models,
                                broken_tool_models,
                                leaked_raw_tool_call: false,
                                leaked_model: None,
                                cancelled: true,
                            });
                        }
                        res = call_fut => res,
                    }
                } else {
                    call_fut.await
                };

                last_leaked_raw_tool_call = false;

                if outcome.network_error.is_none() && (200..300).contains(&outcome.status) {
                    match serde_json::from_str::<Value>(&outcome.body) {
                        Ok(parsed_json) => {
                            // Some OpenAI-compatible gateways return HTTP 200 with an error JSON envelope
                            if parsed_json.get("error").is_some()
                                && parsed_json.get("choices").is_none()
                            {
                                let reason =
                                    is_failover_http_or_json_error(outcome.status, &outcome.body)
                                        .unwrap_or("Erro retornado pela API");
                                last_error =
                                    format!("{} ({} • Chave #{})", reason, label, idx + 1);

                                if offset + 1 < key_count {
                                    let next_idx = (idx + 1) % key_count;
                                    persisted_key_indices.push(((*prov_id).to_string(), next_idx));
                                    notices.push(format!(
                                        "{} na chave #{} ({}), alternando para a chave #{}",
                                        reason,
                                        idx + 1,
                                        label,
                                        next_idx + 1
                                    ));
                                    continue;
                                }
                                break;
                            }

                            let effective_model = parsed_json
                                .get("model")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| model.clone());

                            if reject_leaked_raw_tool_calls
                                && is_leaked_raw_tool_call_response(&parsed_json)
                            {
                                broken_tool_models.push(effective_model.clone());
                                last_leaked_raw_tool_call = true;
                                last_leaked_model = Some(effective_model.clone());
                                last_error = format!(
                                    "Modelo {} retornou chamada de ferramenta em texto bruto (<tool_call>) sem suporte nativo valido",
                                    effective_model
                                );
                                break;
                            }

                            if idx != start_idx {
                                persisted_key_indices.push(((*prov_id).to_string(), idx));
                            }

                            return Ok(FailoverSuccess {
                                provider: (*prov_id).to_string(),
                                model: effective_model,
                                active_key_index: idx,
                                body_json: parsed_json,
                                notices,
                                persisted_key_indices,
                                cooldown_models,
                                broken_tool_models,
                                used_auto_free: false,
                            });
                        }
                        Err(err) => {
                            last_error = format!("Resposta JSON invalida de {}: {}", label, err);
                            break;
                        }
                    }
                }

                if let Some(net_err) = outcome.network_error {
                    last_error = format!(
                        "Falha de rede ao consultar {}: {}",
                        label,
                        scrub_secret(&net_err, keys)
                    );
                    break;
                }

                if let Some(reason) = is_failover_http_or_json_error(outcome.status, &outcome.body)
                {
                    last_error = format!("{} em {} (Chave #{})", reason, label, idx + 1);
                    if offset + 1 < key_count {
                        let next_idx = (idx + 1) % key_count;
                        persisted_key_indices.push(((*prov_id).to_string(), next_idx));
                        notices.push(format!(
                            "{} na chave #{} ({}), alternando para a chave #{}",
                            reason,
                            idx + 1,
                            label,
                            next_idx + 1
                        ));
                        continue;
                    }
                    // All keys for this provider failed
                    break;
                } else {
                    let snippet = extract_error_summary(&outcome.body, keys);
                    last_error = format!(
                        "Erro HTTP {} em {} ({}): {}",
                        outcome.status, label, model, snippet
                    );
                    break;
                }
            }
        }

        // If another provider is available for automatic fallback, notify cleanly
        if prov_pos + 1 < total_providers {
            let next_prov = providers_to_try[prov_pos + 1];
            let next_cfg = ai_settings.provider_config(next_prov);
            let next_model_label = if next_prov == "openrouter" && ai_settings.openrouter_auto_free
            {
                "Auto-Free"
            } else {
                next_cfg.model.as_str()
            };
            notices.push(format!(
                "Falha no provedor {} ({}); alternando automaticamente para {} ({}).",
                label,
                last_error,
                provider_label(next_prov),
                next_model_label
            ));
        }
    }

    Err(FailoverFailure {
        message: last_error,
        notices,
        persisted_key_indices,
        cooldown_models,
        broken_tool_models,
        leaked_raw_tool_call: last_leaked_raw_tool_call,
        leaked_model: last_leaked_model,
        cancelled: false,
    })
}

async fn send_openai_compatible_request(
    client: &reqwest::Client,
    provider: &str,
    api_key: &str,
    payload: &Value,
) -> ProviderHttpOutcome {
    let endpoint = provider_endpoint(provider);
    let mut req = client
        .post(endpoint)
        .bearer_auth(api_key)
        .header("Content-Type", "application/json");

    if provider == "openrouter" {
        req = req
            .header("HTTP-Referer", "https://github.com/Carlos-matos-cmd/nucleodti-terminal-rs")
            .header("X-Title", "NucleoDTI Terminal");
    }

    match req.json(payload).send().await {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let body = resp.text().await.unwrap_or_default();
            ProviderHttpOutcome {
                status,
                body,
                network_error: None,
            }
        }
        Err(err) => ProviderHttpOutcome {
            status: 0,
            body: String::new(),
            network_error: Some(err.to_string()),
        },
    }
}

fn scrub_secret(text: &str, keys: &[String]) -> String {
    let mut out = text.to_string();
    for key in keys {
        if key.len() >= 6 && out.contains(key) {
            out = out.replace(key, "[REDACTED]");
        }
    }
    out
}

fn extract_error_summary(body: &str, keys: &[String]) -> String {
    if let Ok(val) = serde_json::from_str::<Value>(body) {
        if let Some(msg) = val
            .get("error")
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
        {
            return scrub_secret(msg, keys);
        }
    }
    let clean = scrub_secret(body.trim(), keys);
    if clean.chars().count() > 220 {
        let prefix: String = clean.chars().take(220).collect();
        format!("{}...", prefix)
    } else if clean.is_empty() {
        "Resposta vazia".to_string()
    } else {
        clean
    }
}

struct ParsedToolCall {
    id: String,
    command: String,
    reason: String,
}

struct ParsedCompletion {
    content: Option<String>,
    tool_calls: Vec<ParsedToolCall>,
    raw_tool_calls: Value,
    raw_message: Value,
}

fn extract_message_content(message: &Value) -> Option<String> {
    match message.get("content") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(parts)) => {
            let joined = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            if joined.is_empty() {
                None
            } else {
                Some(joined)
            }
        }
        _ => None,
    }
}

fn parse_completion_choice(root: &Value) -> Result<ParsedCompletion, String> {
    let message = root
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
        .ok_or_else(|| "Resposta da IA sem campo choices[0].message.".to_string())?;

    let content = extract_message_content(message);

    let raw_tool_calls = message
        .get("tool_calls")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));

    let mut tool_calls = Vec::new();
    if let Some(arr) = raw_tool_calls.as_array() {
        for item in arr {
            let id = item
                .get("id")
                .and_then(|v| v.as_str())
                .unwrap_or("call_0")
                .to_string();
            let fn_obj = item.get("function");
            let fn_name = fn_obj
                .and_then(|f| f.get("name"))
                .and_then(|n| n.as_str())
                .unwrap_or("");

            if fn_name != "run_ssh_command" {
                continue;
            }

            let args_val = match fn_obj.and_then(|f| f.get("arguments")) {
                Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                Some(v) => v.clone(),
                None => Value::Null,
            };

            let command = args_val
                .get("command")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let reason = args_val
                .get("reason")
                .and_then(|v| v.as_str())
                .unwrap_or("Diagnostico solicitado pelo agente")
                .to_string();

            tool_calls.push(ParsedToolCall { id, command, reason });
        }
    }

    Ok(ParsedCompletion {
        content,
        tool_calls,
        raw_tool_calls,
        raw_message: message.clone(),
    })
}

/// Preserves the assistant's original JSON message verbatim (including proprietary fields
/// such as `extra_content.google.thought_signature` on the message and each `tool_calls` item)
/// so multi-turn Gemini thinking / `gemini-4-hydrogen` tool calls never lose their signature.
fn build_preserved_assistant_tool_message(parsed: &ParsedCompletion) -> Value {
    let mut obj = match parsed.raw_message.as_object() {
        Some(map) => map.clone(),
        None => serde_json::Map::new(),
    };
    obj.insert("role".to_string(), json!("assistant"));
    if !obj.contains_key("content") {
        obj.insert("content".to_string(), Value::Null);
    }
    if !obj.contains_key("tool_calls") {
        obj.insert("tool_calls".to_string(), parsed.raw_tool_calls.clone());
    }
    Value::Object(obj)
}

fn non_empty_str(val: Option<&Value>) -> bool {
    val.and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty())
}

fn value_has_thought_signature(val: &Value) -> bool {
    if non_empty_str(val.get("thought_signature")) || non_empty_str(val.get("thoughtSignature")) {
        return true;
    }
    if let Some(extra) = val.get("extra_content") {
        if non_empty_str(extra.get("thought_signature"))
            || non_empty_str(extra.get("thoughtSignature"))
        {
            return true;
        }
        if let Some(google) = extra.get("google") {
            if non_empty_str(google.get("thought_signature"))
                || non_empty_str(google.get("thoughtSignature"))
            {
                return true;
            }
        }
    }
    if let Some(google) = val.get("google") {
        if non_empty_str(google.get("thought_signature"))
            || non_empty_str(google.get("thoughtSignature"))
        {
            return true;
        }
    }
    if let Some(func) = val.get("function") {
        if non_empty_str(func.get("thought_signature"))
            || non_empty_str(func.get("thoughtSignature"))
        {
            return true;
        }
    }
    false
}

pub fn assistant_tool_turn_has_thought_signature(msg: &Value) -> bool {
    if value_has_thought_signature(msg) {
        return true;
    }
    if let Some(arr) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        return arr.iter().any(value_has_thought_signature);
    }
    false
}

pub fn conversation_has_unsigned_tool_calls(messages: &[Value]) -> bool {
    messages.iter().any(|msg| {
        let is_assistant = msg.get("role").and_then(|r| r.as_str()) == Some("assistant");
        let has_tools = msg
            .get("tool_calls")
            .and_then(|tc| tc.as_array())
            .is_some_and(|arr| !arr.is_empty());
        is_assistant && has_tools && !assistant_tool_turn_has_thought_signature(msg)
    })
}

pub fn is_gemini_thought_signature_error(status: u16, body: &str) -> bool {
    let is_400 = status == 400
        || serde_json::from_str::<Value>(body)
            .ok()
            .and_then(|v| v.get("error").and_then(|e| e.get("code")).and_then(|c| c.as_u64()))
            == Some(400);
    if !is_400 {
        return false;
    }
    let lower = body.to_lowercase();
    lower.contains("thought_signature") || lower.contains("thoughtsignature")
}

fn strip_gemini_proprietary_fields(msg: &Value) -> Value {
    let mut cloned = msg.clone();
    if let Some(obj) = cloned.as_object_mut() {
        obj.remove("extra_content");
        obj.remove("thought_signature");
        obj.remove("thoughtSignature");
        obj.remove("google");

        let has_tools = obj
            .get("tool_calls")
            .and_then(|v| v.as_array())
            .is_some_and(|a| !a.is_empty());

        if has_tools && obj.get("content").is_none_or(|v| v.is_null()) {
            obj.insert("content".to_string(), json!(""));
        }

        if let Some(Value::Array(tool_calls)) = obj.get_mut("tool_calls") {
            for tc in tool_calls.iter_mut() {
                if let Some(tc_obj) = tc.as_object_mut() {
                    tc_obj.remove("extra_content");
                    tc_obj.remove("thought_signature");
                    tc_obj.remove("thoughtSignature");
                    tc_obj.remove("google");
                    if let Some(func_obj) =
                        tc_obj.get_mut("function").and_then(|f| f.as_object_mut())
                    {
                        func_obj.remove("extra_content");
                        func_obj.remove("thought_signature");
                        func_obj.remove("thoughtSignature");
                        func_obj.remove("google");
                    }
                }
            }
        }
    }
    cloned
}

fn strip_non_gemini_fields(msg: &Value) -> Value {
    let mut cloned = msg.clone();
    if let Some(obj) = cloned.as_object_mut() {
        for key in [
            "reasoning",
            "reasoning_details",
            "reasoning_content",
            "refusal",
            "annotations",
            "logprobs",
            "audio",
        ] {
            obj.remove(key);
        }
    }
    cloned
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let prefix: String = text.chars().take(max_chars).collect();
        format!("{}...[truncado]", prefix)
    }
}

fn push_or_merge_text_message(out: &mut Vec<Value>, role: &str, text: String) {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        let same_role = last.get("role").and_then(|r| r.as_str()) == Some(role);
        let no_tools = last.get("tool_calls").is_none();
        if same_role && no_tools {
            if let Some(prev) = last.get("content").and_then(|c| c.as_str()) {
                let merged = format!("{}\n\n{}", prev, trimmed);
                last["content"] = json!(merged);
                return;
            }
        }
    }
    out.push(json!({
        "role": role,
        "content": trimmed,
    }));
}

/// Compacts prior assistant `tool_calls` and their `role: "tool"` outputs into plain textual
/// context turns (without unsigned `functionCall` parts) so Gemini accepts mid-loop fallbacks
/// cleanly without HTTP 400 `thought_signature` errors.
pub fn compact_tool_history_to_text(messages: &[Value]) -> Vec<Value> {
    let mut out: Vec<Value> = Vec::with_capacity(messages.len());
    let mut i = 0usize;

    while i < messages.len() {
        let msg = &messages[i];
        let role = msg.get("role").and_then(|r| r.as_str()).unwrap_or("user");
        let has_tools = role == "assistant"
            && msg
                .get("tool_calls")
                .and_then(|tc| tc.as_array())
                .is_some_and(|arr| !arr.is_empty());

        if has_tools {
            let pre_text = extract_message_content(msg)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());

            let tool_calls = msg
                .get("tool_calls")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();

            // Collect immediately following `role: "tool"` messages matched by tool_call_id
            let mut j = i + 1;
            let mut results_by_id: HashMap<String, String> = HashMap::new();
            let mut ordered_results: Vec<String> = Vec::new();
            while j < messages.len()
                && messages[j].get("role").and_then(|r| r.as_str()) == Some("tool")
            {
                let tc_id = messages[j]
                    .get("tool_call_id")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string();
                let content = extract_message_content(&messages[j]).unwrap_or_default();
                if !tc_id.is_empty() {
                    results_by_id.insert(tc_id, content.clone());
                }
                ordered_results.push(content);
                j += 1;
            }

            let mut assistant_lines: Vec<String> = Vec::new();
            if let Some(txt) = pre_text {
                assistant_lines.push(txt);
            }
            let mut tool_summary_lines: Vec<String> = Vec::new();

            for (idx, tc) in tool_calls.iter().enumerate() {
                let tc_id = tc.get("id").and_then(|v| v.as_str()).unwrap_or("");
                let fn_obj = tc.get("function");
                let args_val = match fn_obj.and_then(|f| f.get("arguments")) {
                    Some(Value::String(s)) => serde_json::from_str::<Value>(s).unwrap_or(Value::Null),
                    Some(v) => v.clone(),
                    None => Value::Null,
                };
                let cmd = args_val
                    .get("command")
                    .and_then(|v| v.as_str())
                    .unwrap_or("(comando)")
                    .trim();
                let reason = args_val
                    .get("reason")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();

                if reason.is_empty() {
                    assistant_lines.push(format!("Executei no servidor: `{}`", cmd));
                } else {
                    assistant_lines.push(format!("Executei no servidor: `{}` ({})", cmd, reason));
                }

                let output = results_by_id
                    .get(tc_id)
                    .or_else(|| ordered_results.get(idx))
                    .map(|s| truncate_chars(s.trim(), 4000))
                    .unwrap_or_else(|| "(Sem saida registrada)".to_string());

                tool_summary_lines.push(format!("$ {}\n{}", cmd, output));
            }

            push_or_merge_text_message(&mut out, "assistant", assistant_lines.join("\n"));

            let context_block = format!(
                "[Contexto compactado de comandos ja executados]\n{}",
                tool_summary_lines.join("\n---\n")
            );
            push_or_merge_text_message(&mut out, "user", context_block);

            i = j;
            continue;
        }

        if role == "tool" {
            // Orphan tool message: fold safely into user context
            let content = extract_message_content(msg).unwrap_or_default();
            push_or_merge_text_message(
                &mut out,
                "user",
                format!(
                    "[Saida de comando anterior]\n{}",
                    truncate_chars(content.trim(), 4000)
                ),
            );
            i += 1;
            continue;
        }

        if role == "system" {
            out.push(json!({
                "role": "system",
                "content": extract_message_content(msg).unwrap_or_default(),
            }));
        } else {
            let content = extract_message_content(msg).unwrap_or_default();
            push_or_merge_text_message(&mut out, role, content);
        }
        i += 1;
    }

    if out
        .last()
        .and_then(|m| m.get("role"))
        .and_then(|r| r.as_str())
        == Some("assistant")
    {
        push_or_merge_text_message(
            &mut out,
            "user",
            "Continue o diagnostico a partir dos dados coletados acima.".to_string(),
        );
    }

    out
}

/// Adapts conversation history for a target provider (`"gemini"` or `"openrouter"`):
/// - Preserves Gemini `extra_content`/`thought_signature` when targeting Gemini natively.
/// - Strips proprietary Google/Gemini fields when switching to OpenRouter.
/// - Compacts unsigned `tool_calls` into textual context when switching mid-loop to Gemini
///   or when `force_compact_tools` is requested after an HTTP 400 `thought_signature` error.
pub fn prepare_messages_for_provider(
    conversation: &[Value],
    target_provider: &str,
    previous_provider: Option<&str>,
    force_compact_tools: bool,
) -> Vec<Value> {
    if target_provider == "gemini" {
        let switched_from_other = previous_provider.is_some_and(|p| p != "gemini");
        if force_compact_tools
            || (switched_from_other && conversation_has_unsigned_tool_calls(conversation))
        {
            return compact_tool_history_to_text(conversation);
        }
        return conversation.iter().map(strip_non_gemini_fields).collect();
    }

    conversation
        .iter()
        .map(strip_gemini_proprietary_fields)
        .collect()
}

/// Detects raw leaked tool-calling markup in textual `content` when an API response
/// failed to return structured native `tool_calls` (common on smaller/misconfigured free models).
pub fn detect_leaked_raw_tool_call(content: &str) -> bool {
    let trimmed = content.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_lowercase();

    for raw_tag in [
        "<tool_call>",
        "<tool_call ",
        "</tool_call>",
        "<arg_key>",
        "</arg_key>",
        "<arg_value>",
        "</arg_value>",
        "<function=",
        "<|tool_call|>",
        "<|tool_calls_section_begin|>",
        "[tool_calls]",
        "<invoke name=\"run_ssh_command\"",
        "<invoke name='run_ssh_command'",
        "<run_ssh_command",
        "</run_ssh_command>",
    ] {
        if lower.contains(raw_tag) {
            return true;
        }
    }

    if lower.contains("<tool_code>") && lower.contains("run_ssh_command") {
        return true;
    }

    if lower.contains("run_ssh_command") {
        if lower.contains("run_ssh_command(") {
            return true;
        }
        let compact: String = lower.chars().filter(|c| !c.is_whitespace()).collect();
        for json_sig in [
            "\"name\":\"run_ssh_command\"",
            "'name':'run_ssh_command'",
            "\"function\":\"run_ssh_command\"",
            "\"tool\":\"run_ssh_command\"",
            "\"tool_name\":\"run_ssh_command\"",
        ] {
            if compact.contains(json_sig) {
                return true;
            }
        }
        if (compact.contains("\"arguments\":{") || compact.contains("\"parameters\":{"))
            && compact.contains("\"command\":")
        {
            return true;
        }
        if compact.contains('{')
            && compact.contains('}')
            && compact.contains("\"command\":")
            && compact.contains("\"reason\":")
        {
            return true;
        }
    }

    false
}

/// Returns `true` if a chat completion JSON response has no structured `tool_calls`
/// but its textual `content` leaks raw tool-call markup.
pub fn is_leaked_raw_tool_call_response(body_json: &Value) -> bool {
    let Some(message) = body_json
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
    else {
        return false;
    };

    let has_structured_tool_calls = message
        .get("tool_calls")
        .and_then(|v| v.as_array())
        .is_some_and(|arr| !arr.is_empty());

    if has_structured_tool_calls {
        return false;
    }

    extract_message_content(message)
        .map(|text| detect_leaked_raw_tool_call(&text))
        .unwrap_or(false)
}

fn ssh_tool_definition() -> Value {
    json!([
        {
            "type": "function",
            "function": {
                "name": "run_ssh_command",
                "description": "Executa um comando na sessao SSH ativa do servidor selecionado e retorna a saida (stdout/stderr) para diagnostico.",
                "parameters": {
                    "type": "object",
                    "properties": {
                        "command": {
                            "type": "string",
                            "description": "Comando exato na sintaxe do sistema operacional do host conectado."
                        },
                        "reason": {
                            "type": "string",
                            "description": "Explicacao curta em portugues do motivo da execucao deste comando."
                        }
                    },
                    "required": ["command", "reason"]
                }
            }
        }
    ])
}

pub fn example_host_context() -> PromptHostContext {
    PromptHostContext {
        host_name: "SRV-Exemplo-01".to_string(),
        os_type: "Linux".to_string(),
        username: "admin".to_string(),
        address: "192.168.10.25".to_string(),
        port: 22,
        group: "Producao".to_string(),
        tags: vec!["web".to_string(), "prod".to_string()],
    }
}

/// Canonical system prompt composer shared between real AI API calls and the live Settings preview.
pub fn compose_full_system_prompt(
    base_prompt: &str,
    ctx: &PromptHostContext,
    read_only: bool,
    require_destructive_confirmation: bool,
) -> String {
    let base = if base_prompt.trim().is_empty() {
        DEFAULT_AI_SYSTEM_PROMPT
    } else {
        base_prompt.trim()
    };

    let os_name = if ctx.os_type.trim().is_empty() {
        "Auto / Generico"
    } else {
        ctx.os_type.trim()
    };

    let os_guidance = match os_name {
        "MikroTik RouterOS" => {
            "Use EXCLUSIVAMENTE a sintaxe CLI do MikroTik RouterOS (ex: `/system resource print`, `/ip address print`, `/interface print`, `/ip route print`). Nunca use comandos bash/Linux."
        }
        "FortiOS" => {
            "Use EXCLUSIVAMENTE a sintaxe CLI do Fortinet FortiOS (ex: `get system status`, `diagnose sys top`, `show firewall policy`, `get router info routing-table all`)."
        }
        "Palo Alto" => {
            "Use EXCLUSIVAMENTE a sintaxe CLI do Palo Alto PAN-OS (ex: `show system info`, `show interface all`, `show routing route`, `show session info`)."
        }
        "VMware ESXi" => {
            "Use comandos compativeis com VMware ESXi Shell (`esxcli`, `vim-cmd`, `vmkping`, `esxtop`)."
        }
        "Windows" => {
            "Use comandos compativeis com Windows OpenSSH (PowerShell ou CMD, ex: `Get-Service`, `ipconfig /all`, `systeminfo`)."
        }
        "Linux" => {
            "Use comandos padrao Linux (bash, systemd, `ip`, `ss`, `df`, `free`, `journalctl`, `ps`)."
        }
        _ => {
            "Adapte os comandos ao sistema detectado no host; quando em duvida, prefira comandos portaveis de leitura."
        }
    };

    let group_label = if ctx.group.trim().is_empty() {
        "Geral"
    } else {
        ctx.group.trim()
    };

    let tags_label = if ctx.tags.is_empty() {
        "Nenhuma".to_string()
    } else {
        ctx.tags
            .iter()
            .map(|t| t.trim())
            .filter(|t| !t.is_empty())
            .map(|t| format!("#{}", t))
            .collect::<Vec<_>>()
            .join(", ")
    };

    let mode_guidance = if read_only {
        "MODO SOMENTE LEITURA ATIVO: Voce NAO pode executar comandos na sessao SSH. Apenas explique o diagnostico e sugira os comandos exatos em blocos de codigo markdown para o usuario revisar e copiar."
    } else if require_destructive_confirmation {
        "Voce pode usar a ferramenta `run_ssh_command` para coletar diagnosticos e executar acoes solicitadas na sessao SSH ativa. Comandos criticos/destrutivos exigem confirmacao explicita do operador antes de rodar."
    } else {
        "Voce pode usar a ferramenta `run_ssh_command` para coletar diagnosticos e executar acoes solicitadas na sessao SSH ativa. Prefira comandos objetivos de leitura primeiro e evite acoes destrutivas sem pedido explicito."
    };

    format!(
        "{base}\n\n\
         === Contexto do Host Conectado (injetado automaticamente) ===\n\
         - Host: {host}\n\
         - Endereco: {user}@{addr}:{port}\n\
         - Sistema / OS: {os}\n\
         - Pasta / Grupo: {group}\n\
         - Tags: {tags}\n\n\
         === Diretrizes do Equipamento e Politica de Execucao ===\n\
         - Sintaxe ({os}): {os_guidance}\n\
         - Politica: {mode_guidance}",
        base = base,
        host = ctx.host_name,
        user = ctx.username,
        addr = ctx.address,
        port = ctx.port,
        os = os_name,
        group = group_label,
        tags = tags_label,
        os_guidance = os_guidance,
        mode_guidance = mode_guidance
    )
}

/// Security guard detecting critical/destructive commands before execution.
/// Returns `Some(matched_pattern)` when explicit user confirmation is mandatory.
pub fn detect_critical_command(command: &str) -> Option<&'static str> {
    let lower = command.to_lowercase();
    let normalized = collapse_whitespace(&lower);

    // 1. Direct disk device overwrite (> /dev/sd, >/dev/sd, > /dev/nvme, > /dev/vd)
    if normalized.contains("> /dev/sd")
        || normalized.contains(">/dev/sd")
        || normalized.contains("> /dev/nvme")
        || normalized.contains(">/dev/nvme")
        || normalized.contains("> /dev/vd")
        || normalized.contains(">/dev/vd")
    {
        return Some("> /dev/sd");
    }

    // 2. dd if=
    if normalized.contains("dd if=") {
        return Some("dd if=");
    }

    // 3. MikroTik / FortiOS factory reset
    if normalized.contains("reset-configuration") {
        return Some("reset-configuration");
    }
    if normalized.contains("execute factoryreset") {
        return Some("execute factoryreset");
    }

    // 4. nft flush
    if normalized.contains("nft flush") {
        return Some("nft flush");
    }

    // 5. Split chained shell segments (`;`, `&&`, `||`, `|`, `\n`) for precise command-level checks
    for segment in split_command_segments(&normalized) {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }

        // Skip leading wrappers like `sudo`, `doas`, `env`, `FOO=bar`
        let mut idx = 0;
        while idx < tokens.len() {
            let t = tokens[idx];
            if t == "sudo" || t == "doas" || t == "env" || t == "nohup" || t.contains('=') {
                idx += 1;
            } else if t.starts_with('-') && idx > 0 {
                // sudo flags like `sudo -u root`
                idx += 1;
            } else {
                break;
            }
        }
        if idx >= tokens.len() {
            continue;
        }

        let cmd_raw = tokens[idx];
        let cmd_base = cmd_raw.rsplit('/').next().unwrap_or(cmd_raw);
        let args = &tokens[idx + 1..];

        // mkfs / mkfs.ext4 / mkfs.xfs ...
        if cmd_base == "mkfs" || cmd_base.starts_with("mkfs.") {
            return Some("mkfs");
        }

        // rm -rf / rm -fr / rm -r -f / rm --recursive --force
        if cmd_base == "rm" {
            let mut has_r = false;
            let mut has_f = false;
            for arg in args {
                if *arg == "--recursive" {
                    has_r = true;
                } else if *arg == "--force" {
                    has_f = true;
                } else if arg.starts_with('-') && !arg.starts_with("--") {
                    if arg.contains('r') {
                        has_r = true;
                    }
                    if arg.contains('f') {
                        has_f = true;
                    }
                }
            }
            if has_r && has_f {
                return Some("rm -rf");
            }
        }

        // reboot / shutdown / poweroff / halt
        if cmd_base == "reboot" {
            return Some("reboot");
        }
        if cmd_base == "shutdown" {
            return Some("shutdown");
        }
        if cmd_base == "poweroff" {
            return Some("poweroff");
        }
        if cmd_base == "halt" {
            return Some("halt");
        }

        // systemctl reboot / poweroff / halt
        if cmd_base == "systemctl" {
            if let Some(sub) = args.first().copied() {
                if sub == "reboot" {
                    return Some("reboot");
                }
                if sub == "poweroff" {
                    return Some("poweroff");
                }
                if sub == "halt" {
                    return Some("halt");
                }
            }
        }

        // iptables -F / ip6tables -F / iptables --flush
        if cmd_base == "iptables" || cmd_base == "ip6tables" {
            // Note: `lower` already lowercased `-F` to `-f`, so check raw case in original command or `--flush`
            if args.iter().any(|a| *a == "--flush") {
                return Some("iptables -F");
            }
            // Re-check original command segment preserving case for `-F` (avoid matching `-f` fragment flag)
            if command.contains("iptables") && (command.contains(" -F") || command.ends_with("-F")) {
                return Some("iptables -F");
            }
        }

        // format (standalone command like `format C:` or `format /fs:ntfs`)
        if cmd_base == "format" || cmd_base == "format.com" {
            return Some("format");
        }

        // chmod -R 777 /
        if cmd_base == "chmod" {
            let has_recursive = args.iter().any(|a| *a == "-r" || *a == "--recursive");
            let has_777 = args.iter().any(|a| *a == "777" || *a == "0777");
            let targets_root = args.iter().any(|a| *a == "/" || *a == "/*");
            if has_recursive && has_777 && targets_root {
                return Some("chmod -R 777 /");
            }
        }
    }

    None
}

fn collapse_whitespace(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for ch in input.chars() {
        if ch == '\n' {
            out.push('\n');
            prev_space = false;
        } else if ch.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(ch);
            prev_space = false;
        }
    }
    out
}

fn split_command_segments(input: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b';' || b == b'\n' {
            parts.push(&input[start..i]);
            start = i + 1;
        } else if b == b'&' && i + 1 < bytes.len() && bytes[i + 1] == b'&' {
            parts.push(&input[start..i]);
            i += 1;
            start = i + 1;
        } else if b == b'|' {
            parts.push(&input[start..i]);
            if i + 1 < bytes.len() && bytes[i + 1] == b'|' {
                i += 1;
            }
            start = i + 1;
        }
        i += 1;
    }
    if start <= input.len() {
        parts.push(&input[start..]);
    }
    parts
}

fn emit_event(app: &AppHandle, event: AiChatEvent) {
    let _ = app.emit(EVENT_AI_CHAT, event);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AiProviderConfig;
    use std::sync::Mutex;

    fn ok_completion(text: &str) -> ProviderHttpOutcome {
        ProviderHttpOutcome {
            status: 200,
            body: json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": text
                    }
                }]
            })
            .to_string(),
            network_error: None,
        }
    }

    #[tokio::test]
    async fn failover_rotates_keys_on_429_402_401_with_wrap_around_and_never_leaks_keys() {
        let settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec![
                    "sk-or-secret-key-alpha".to_string(),
                    "sk-or-secret-key-beta".to_string(),
                    "sk-or-secret-key-gamma".to_string(),
                ],
                active_key_index: 1, // starts at key #2 -> tries #2 (429), #3 (402), wraps to #1 (200)
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec![],
                active_key_index: 0,
                model: "gemini-2.5-flash".to_string(),
            },
            max_iterations: 6,
            chat_position: "right".to_string(),
            auto_fallback: true,
            ..AiSettings::default()
        };

        let calls = Arc::new(Mutex::new(Vec::<(String, String)>::new()));
        let calls_ref = Arc::clone(&calls);

        let result = call_with_failover_and_fallback(&settings, move |prov, key, _model| {
            let log = Arc::clone(&calls_ref);
            async move {
                log.lock().unwrap().push((prov, key.clone()));
                if key == "sk-or-secret-key-beta" {
                    ProviderHttpOutcome {
                        status: 429,
                        body: r#"{"error":{"code":429,"message":"Rate limit exceeded"}}"#.to_string(),
                        network_error: None,
                    }
                } else if key == "sk-or-secret-key-gamma" {
                    ProviderHttpOutcome {
                        status: 402,
                        body: r#"{"error":{"code":402,"message":"Insufficient credits"}}"#.to_string(),
                        network_error: None,
                    }
                } else {
                    ok_completion("Diagnostico concluido")
                }
            }
        })
        .await
        .expect("should succeed after wrap-around failover");

        assert_eq!(result.provider, "openrouter");
        assert_eq!(result.active_key_index, 0);
        assert_eq!(result.notices.len(), 2);
        assert!(result.notices[0].contains("chave #2") && result.notices[0].contains("chave #3"));
        assert!(result.notices[1].contains("chave #3") && result.notices[1].contains("chave #1"));

        // Verify zero secret leakage in notices
        for notice in &result.notices {
            assert!(!notice.contains("sk-or-secret"));
        }

        // Verify exact call order with wrap-around
        let recorded = calls.lock().unwrap();
        assert_eq!(recorded.len(), 3);
        assert_eq!(recorded[0].1, "sk-or-secret-key-beta");
        assert_eq!(recorded[1].1, "sk-or-secret-key-gamma");
        assert_eq!(recorded[2].1, "sk-or-secret-key-alpha");

        // Verify active key index persistence entries end at index 0
        assert_eq!(
            result.persisted_key_indices.last(),
            Some(&("openrouter".to_string(), 0))
        );
    }

    #[tokio::test]
    async fn fallback_switches_to_other_provider_when_all_active_keys_fail() {
        let settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-bad-1".to_string(), "sk-or-bad-2".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-good-gemini-key".to_string()],
                active_key_index: 0,
                model: "gemini-2.5-flash".to_string(),
            },
            max_iterations: 6,
            chat_position: "right".to_string(),
            auto_fallback: true,
            ..AiSettings::default()
        };

        let result = call_with_failover_and_fallback(&settings, |prov, key, model| async move {
            if prov == "openrouter" {
                let status = if key == "sk-or-bad-1" { 401 } else { 429 };
                ProviderHttpOutcome {
                    status,
                    body: r#"{"error":{"message":"failed"}}"#.to_string(),
                    network_error: None,
                }
            } else {
                assert_eq!(prov, "gemini");
                assert_eq!(model, "gemini-2.5-flash");
                ok_completion("Resposta via Google Gemini")
            }
        })
        .await
        .expect("should fallback to Google Gemini");

        assert_eq!(result.provider, "gemini");
        assert_eq!(result.model, "gemini-2.5-flash");
        assert_eq!(result.active_key_index, 0);
        assert!(result
            .notices
            .iter()
            .any(|n| n.contains("Google Gemini") && n.contains("gemini-2.5-flash")));
    }

    #[tokio::test]
    async fn fallback_disabled_does_not_call_secondary_provider() {
        let settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-only".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-unused".to_string()],
                active_key_index: 0,
                model: "gemini-2.5-flash".to_string(),
            },
            max_iterations: 6,
            chat_position: "right".to_string(),
            auto_fallback: false,
            ..AiSettings::default()
        };

        let err = call_with_failover_and_fallback(&settings, |prov, _key, _model| async move {
            assert_eq!(prov, "openrouter", "secondary provider must not be invoked");
            ProviderHttpOutcome {
                status: 403,
                body: r#"{"error":{"code":403,"message":"Forbidden"}}"#.to_string(),
                network_error: None,
            }
        })
        .await
        .expect_err("should fail without fallback");

        assert!(err.message.contains("403") || err.message.contains("Acesso negado"));
    }

    #[test]
    fn critical_command_guard_detects_all_destructive_patterns_and_allows_safe_commands() {
        let destructive = [
            ("rm -rf /var/www", "rm -rf"),
            ("sudo rm -fr /tmp/test", "rm -rf"),
            ("mkfs.ext4 /dev/sdb1", "mkfs"),
            ("sudo mkfs /dev/nvme0n1", "mkfs"),
            ("dd if=/dev/zero of=/dev/sda bs=4M", "dd if="),
            ("sudo reboot", "reboot"),
            ("shutdown -h now", "shutdown"),
            ("poweroff", "poweroff"),
            ("halt", "halt"),
            ("iptables -F", "iptables -F"),
            ("nft flush ruleset", "nft flush"),
            ("/system reset-configuration no-defaults=yes", "reset-configuration"),
            ("execute factoryreset", "execute factoryreset"),
            ("format C: /fs:ntfs", "format"),
            ("chmod -R 777 /", "chmod -R 777 /"),
            ("echo wipe > /dev/sda", "> /dev/sd"),
        ];

        for (cmd, expected) in destructive {
            assert_eq!(
                detect_critical_command(cmd),
                Some(expected),
                "expected critical guard to catch: {}",
                cmd
            );
        }

        let safe = [
            "df -hT",
            "ls -la /var/log",
            "docker ps --format '{{.Names}}'",
            "journalctl -u nginx -n 50",
            "iptables -L -n -v",
            "/system resource print",
            "get system status",
            "chmod 644 /etc/hosts",
            "rm /tmp/old.tmp",
        ];

        for cmd in safe {
            assert_eq!(
                detect_critical_command(cmd),
                None,
                "safe command should NOT be flagged: {}",
                cmd
            );
        }
    }

    #[test]
    fn unified_prompt_composer_includes_custom_prompt_and_host_context() {
        let ctx = PromptHostContext {
            host_name: "Core-Borda-SP".to_string(),
            os_type: "MikroTik RouterOS".to_string(),
            username: "admin".to_string(),
            address: "10.20.0.1".to_string(),
            port: 2222,
            group: "Backbone".to_string(),
            tags: vec!["bgp".to_string(), "core".to_string()],
        };

        let custom = compose_full_system_prompt("Regra customizada NOC.", &ctx, false, true);
        assert!(custom.contains("Regra customizada NOC."));
        assert!(custom.contains("Core-Borda-SP"));
        assert!(custom.contains("admin@10.20.0.1:2222"));
        assert!(custom.contains("MikroTik RouterOS"));
        assert!(custom.contains("Backbone"));
        assert!(custom.contains("#bgp, #core"));
        assert!(custom.contains("RouterOS"));
        assert!(custom.contains("confirmacao explicita"));

        let fallback_ro = compose_full_system_prompt("   ", &ctx, true, false);
        assert!(fallback_ro.contains(DEFAULT_AI_SYSTEM_PROMPT));
        assert!(fallback_ro.contains("MODO SOMENTE LEITURA ATIVO"));
    }

    #[test]
    fn openrouter_parser_identifies_free_tools_text_and_sorts_free_first() {
        let payload = json!({
            "data": [
                {
                    "id": "openai/gpt-4o-mini",
                    "name": "OpenAI GPT-4o Mini",
                    "context_length": 128000,
                    "pricing": { "prompt": "0.00000015", "completion": "0.0000006" },
                    "supported_parameters": ["tools", "temperature"],
                    "architecture": { "modality": "text+image->text" }
                },
                {
                    "id": "meta-llama/llama-3.3-70b-instruct:free",
                    "name": "Llama 3.3 70B Instruct (free)",
                    "context_length": 131072,
                    "pricing": { "prompt": "0", "completion": "0" },
                    "supported_parameters": ["tools", "top_p"],
                    "architecture": { "input_modalities": ["text"], "output_modalities": ["text"] }
                },
                {
                    "id": "qwen/qwen-zero-priced",
                    "name": "Qwen Zero Priced",
                    "context_length": 32768,
                    "pricing": { "prompt": "0.0000", "completion": "0" },
                    "supported_parameters": ["temperature"],
                    "architecture": { "modality": "text->text" }
                },
                {
                    "id": "openrouter/free",
                    "name": "Free Models Router",
                    "context_length": 200000,
                    "pricing": { "prompt": "0", "completion": "0" },
                    "supported_parameters": ["tools"],
                    "architecture": { "modality": "text->text" }
                },
                {
                    "id": "stability/image-gen:free",
                    "name": "Image Only Free",
                    "context_length": 4096,
                    "pricing": { "prompt": "0", "completion": "0" },
                    "supported_parameters": [],
                    "architecture": { "input_modalities": ["text"], "output_modalities": ["image"] }
                }
            ]
        })
        .to_string();

        let models = parse_openrouter_models_json(&payload).expect("should parse openrouter json");
        assert_eq!(models.len(), 5);

        // openrouter/free highlighted first among free models, paid model last
        assert_eq!(models[0].id, "openrouter/free");
        assert!(models[0].is_free && models[0].supports_tools && models[0].supports_text);

        let llama = models.iter().find(|m| m.id.contains("llama-3.3")).unwrap();
        assert!(llama.is_free);
        assert!(llama.supports_tools);
        assert!(llama.supports_text);
        assert_eq!(llama.context_length, Some(131072));

        let qwen = models.iter().find(|m| m.id == "qwen/qwen-zero-priced").unwrap();
        assert!(qwen.is_free);
        assert!(!qwen.supports_tools);
        assert!(qwen.supports_text);

        let img = models.iter().find(|m| m.id == "stability/image-gen:free").unwrap();
        assert!(img.is_free);
        assert!(!img.supports_text);

        let paid = models.last().unwrap();
        assert_eq!(paid.id, "openai/gpt-4o-mini");
        assert!(!paid.is_free);
        assert!(paid.supports_tools);
    }

    #[test]
    fn gemini_parser_filters_generate_content_and_strips_models_prefix() {
        let payload = json!({
            "models": [
                {
                    "name": "models/gemini-2.5-flash",
                    "displayName": "Gemini 2.5 Flash",
                    "inputTokenLimit": 1048576,
                    "supportedGenerationMethods": ["generateContent", "countTokens"]
                },
                {
                    "name": "models/text-embedding-004",
                    "displayName": "Text Embedding 004",
                    "inputTokenLimit": 2048,
                    "supportedGenerationMethods": ["embedContent"]
                },
                {
                    "name": "models/gemini-2.5-pro",
                    "displayName": "Gemini 2.5 Pro",
                    "inputTokenLimit": 2097152,
                    "supportedGenerationMethods": ["generateContent"]
                }
            ]
        })
        .to_string();

        let models = parse_gemini_models_json(&payload).expect("should parse gemini models");
        assert_eq!(models.len(), 2);
        assert_eq!(models[0].id, "gemini-2.5-flash");
        assert_eq!(models[0].name, "Gemini 2.5 Flash");
        assert!(models[0].is_free);
        assert!(models[0].supports_tools);
        assert_eq!(models[0].context_length, Some(1048576));

        assert_eq!(models[1].id, "gemini-2.5-pro");
        assert!(!models[1].id.starts_with("models/"));
        assert!(models[1].is_free);
    }

    #[test]
    fn auto_free_candidate_selector_respects_tools_readonly_cooldown_and_cap() {
        let now = Instant::now();
        let models = vec![
            ProviderModelInfo {
                id: "openrouter/free".to_string(),
                name: "OpenRouter Free".to_string(),
                is_free: true,
                supports_tools: true,
                context_length: Some(200_000),
                supports_text: true,
            },
            ProviderModelInfo {
                id: "vendor/tool-a:free".to_string(),
                name: "Tool A".to_string(),
                is_free: true,
                supports_tools: true,
                context_length: Some(128_000),
                supports_text: true,
            },
            ProviderModelInfo {
                id: "vendor/notools-b:free".to_string(),
                name: "No Tools B".to_string(),
                is_free: true,
                supports_tools: false,
                context_length: Some(64_000),
                supports_text: true,
            },
            ProviderModelInfo {
                id: "vendor/audio-only:free".to_string(),
                name: "Audio Only".to_string(),
                is_free: true,
                supports_tools: true,
                context_length: Some(32_000),
                supports_text: false,
            },
            ProviderModelInfo {
                id: "vendor/paid-pro".to_string(),
                name: "Paid Pro".to_string(),
                is_free: false,
                supports_tools: true,
                context_length: Some(200_000),
                supports_text: true,
            },
        ];

        // Read-only OFF: excludes non-tool model, audio-only model, and paid model
        let mut cooldowns = HashMap::new();
        let active_tools =
            select_auto_free_candidates(&models, false, &cooldowns, now, None, AUTO_FREE_MAX_MODELS);
        assert_eq!(active_tools, vec!["openrouter/free", "vendor/tool-a:free"]);

        // Read-only ON: includes text free model without tools, still excludes audio-only & paid
        let active_ro =
            select_auto_free_candidates(&models, true, &cooldowns, now, None, AUTO_FREE_MAX_MODELS);
        assert_eq!(
            active_ro,
            vec!["openrouter/free", "vendor/tool-a:free", "vendor/notools-b:free"]
        );

        // Put openrouter/free in cooldown -> skipped in favor of healthy tool-a:free
        cooldowns.insert("openrouter/free".to_string(), now + Duration::from_secs(120));
        let after_cd =
            select_auto_free_candidates(&models, false, &cooldowns, now, None, AUTO_FREE_MAX_MODELS);
        assert_eq!(after_cd, vec!["vendor/tool-a:free"]);
    }

    #[tokio::test]
    async fn auto_free_rotates_on_429_404_unsupported_tools_and_records_cooldowns() {
        let settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-free-key".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec![],
                active_key_index: 0,
                model: "gemini-2.5-flash".to_string(),
            },
            auto_fallback: true,
            openrouter_auto_free: true,
            ..AiSettings::default()
        };

        let candidates = vec![
            "model-a:free".to_string(),
            "model-b:free".to_string(),
            "model-c:free".to_string(),
            "model-d:free".to_string(),
        ];

        let tried = Arc::new(Mutex::new(Vec::<String>::new()));
        let tried_ref = Arc::clone(&tried);

        let result = call_with_failover_fallback_and_autofree(
            &settings,
            &candidates,
            move |_prov, _key, model| {
                let log = Arc::clone(&tried_ref);
                async move {
                    log.lock().unwrap().push(model.clone());
                    match model.as_str() {
                        "model-a:free" => ProviderHttpOutcome {
                            status: 429,
                            body: r#"{"error":{"code":429,"message":"Provider returned error: temporarily rate-limited upstream"}}"#.to_string(),
                            network_error: None,
                        },
                        "model-b:free" => ProviderHttpOutcome {
                            status: 404,
                            body: r#"{"error":{"code":404,"message":"No endpoints found for model-b:free"}}"#.to_string(),
                            network_error: None,
                        },
                        "model-c:free" => ProviderHttpOutcome {
                            status: 400,
                            body: r#"{"error":{"code":400,"message":"This model does not support tools parameter"}}"#.to_string(),
                            network_error: None,
                        },
                        _ => ProviderHttpOutcome {
                            status: 200,
                            body: json!({
                                "model": "model-d:free",
                                "choices": [{
                                    "message": { "role": "assistant", "content": "OK via D" }
                                }]
                            })
                            .to_string(),
                            network_error: None,
                        },
                    }
                }
            },
        )
        .await
        .expect("Auto-Free should rotate to model-d:free");

        assert!(result.used_auto_free);
        assert_eq!(result.provider, "openrouter");
        assert_eq!(result.model, "model-d:free");
        assert_eq!(
            *tried.lock().unwrap(),
            vec!["model-a:free", "model-b:free", "model-c:free", "model-d:free"]
        );
        assert_eq!(
            result.cooldown_models,
            vec!["model-a:free", "model-b:free", "model-c:free"]
        );
        assert_eq!(result.notices.len(), 3);
        assert!(result.notices[0].contains("model-a:free") && result.notices[0].contains("model-b:free"));
        assert!(result.notices[1].contains("model-b:free") && result.notices[1].contains("model-c:free"));
        assert!(result.notices[2].contains("model-c:free") && result.notices[2].contains("model-d:free"));
    }

    #[tokio::test]
    async fn auto_free_rotates_keys_on_401_and_falls_back_to_gemini_when_all_free_fail() {
        let settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-bad".to_string(), "sk-or-good".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-backup".to_string()],
                active_key_index: 0,
                model: "gemini-2.5-flash".to_string(),
            },
            auto_fallback: true,
            openrouter_auto_free: true,
            ..AiSettings::default()
        };

        let candidates = vec!["free-1:free".to_string(), "free-2:free".to_string()];

        let result = call_with_failover_fallback_and_autofree(
            &settings,
            &candidates,
            |prov, key, model| async move {
                if prov == "openrouter" {
                    if key == "sk-or-bad" {
                        // Bad key should trigger key rotation, not model cooldown
                        return ProviderHttpOutcome {
                            status: 401,
                            body: r#"{"error":{"code":401,"message":"Invalid API key"}}"#.to_string(),
                            network_error: None,
                        };
                    }
                    // Good key, but both free models return 503 -> exhausts OpenRouter -> Gemini fallback
                    ProviderHttpOutcome {
                        status: 503,
                        body: format!(r#"{{"error":{{"code":503,"message":"{} overloaded"}}}}"#, model),
                        network_error: None,
                    }
                } else {
                    assert_eq!(prov, "gemini");
                    assert_eq!(model, "gemini-2.5-flash");
                    ok_completion("Respondido pelo fallback Gemini")
                }
            },
        )
        .await
        .expect("should rotate key then fallback to Gemini");

        assert_eq!(result.provider, "gemini");
        assert_eq!(result.model, "gemini-2.5-flash");
        assert!(!result.used_auto_free);
        assert_eq!(result.cooldown_models, vec!["free-1:free", "free-2:free"]);
        assert_eq!(
            result.persisted_key_indices,
            vec![("openrouter".to_string(), 1)]
        );
        assert!(result.notices.iter().any(|n| n.contains("chave #1") && n.contains("chave #2")));
        assert!(result.notices.iter().any(|n| n.contains("free-1:free") && n.contains("free-2:free")));
        assert!(result.notices.iter().any(|n| n.contains("Google Gemini")));
    }

    fn sample_chat_request(read_only: bool) -> AiChatRequest {
        AiChatRequest {
            request_id: "req-1".to_string(),
            session_id: "sess-1".to_string(),
            host_name: "SRV-APP-01".to_string(),
            os_type: "Linux".to_string(),
            username: "admin".to_string(),
            address: "10.0.0.10".to_string(),
            port: 22,
            group: "Producao".to_string(),
            tags: vec!["vpn".to_string()],
            read_only,
            messages: vec![crate::models::AiHistoryMessage {
                role: "user".to_string(),
                content: "Diagnostique o servico".to_string(),
            }],
        }
    }

    fn tool_call_completion(call_id: &str, command: &str, reason: &str) -> ProviderHttpOutcome {
        ProviderHttpOutcome {
            status: 200,
            body: json!({
                "model": "test-model",
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": "",
                        "tool_calls": [{
                            "id": call_id,
                            "type": "function",
                            "function": {
                                "name": "run_ssh_command",
                                "arguments": json!({ "command": command, "reason": reason }).to_string()
                            }
                        }]
                    }
                }]
            })
            .to_string(),
            network_error: None,
        }
    }

    #[test]
    fn default_system_prompt_prioritizes_native_service_clis() {
        assert!(DEFAULT_AI_SYSTEM_PROMPT.contains("pritunl"));
        assert!(DEFAULT_AI_SYSTEM_PROMPT.contains("systemctl"));
        assert!(DEFAULT_AI_SYSTEM_PROMPT.contains("docker"));
        assert!(DEFAULT_AI_SYSTEM_PROMPT.contains("ufw"));
        assert!(DEFAULT_AI_SYSTEM_PROMPT.contains("wg"));
    }

    #[test]
    fn repeat_failure_detector_triggers_after_three_identical_failures_and_resets() {
        let mut det = RepeatFailureDetector::new(AI_REPEAT_FAILURE_THRESHOLD);
        assert!(!det.record("systemctl status pritunl", false));
        assert!(!det.record("systemctl status pritunl", false));
        assert!(det.record("  systemctl status pritunl  ", false));
        assert_eq!(det.consecutive_failures(), 3);

        // Success resets streak
        assert!(!det.record("systemctl status pritunl", true));
        assert_eq!(det.consecutive_failures(), 0);

        // Different commands failing do not trip consecutive detector
        assert!(!det.record("cmd-a", false));
        assert!(!det.record("cmd-a", false));
        assert!(!det.record("cmd-b", false));
        assert_eq!(det.consecutive_failures(), 1);
    }

    #[tokio::test]
    async fn continuous_mode_runs_past_default_max_iterations_until_done() {
        let mut settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-test".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            max_iterations: 6,
            auto_continue_until_done: true,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let turn_counter = Arc::new(Mutex::new(0usize));
        let turn_ref = Arc::clone(&turn_counter);
        let mut events: Vec<AiChatEvent> = Vec::new();
        let mut ssh_cmds: Vec<String> = Vec::new();

        execute_agent_loop(
            &mut settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, _payload| {
                let c = Arc::clone(&turn_ref);
                async move {
                    let mut n = c.lock().unwrap();
                    *n += 1;
                    if *n <= 8 {
                        tool_call_completion(
                            &format!("call_{}", *n),
                            &format!("echo step-{}", *n),
                            "Coleta continua",
                        )
                    } else {
                        ok_completion("Diagnostico completo apos 8 comandos.")
                    }
                }
            },
            |cmd, timeout_secs| {
                assert_eq!(timeout_secs, AI_SSH_COMMAND_TIMEOUT_SECS);
                ssh_cmds.push(cmd.clone());
                async move { Ok((Some(0), format!("ok {}", cmd))) }
            },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("continuous loop should succeed");

        assert_eq!(ssh_cmds.len(), 8, "should run beyond default max_iterations=6");
        assert!(events
            .iter()
            .any(|e| e.kind == "assistant_message"
                && e.message.as_deref() == Some("Diagnostico completo apos 8 comandos.")));
        assert!(!events.iter().any(|e| e.kind == "paused"));
        assert!(events.iter().any(|e| e.kind == "done"));
    }

    #[tokio::test]
    async fn fixed_limit_and_safety_ceiling_trigger_mandatory_text_only_summary_and_paused() {
        // 1) Fixed limit (auto_continue_until_done = false, max_iterations = 2)
        let mut fixed_settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-test".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            max_iterations: 2,
            auto_continue_until_done: false,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let payloads = Arc::new(Mutex::new(Vec::<Value>::new()));
        let payloads_ref = Arc::clone(&payloads);
        let mut events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut fixed_settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, payload| {
                let log = Arc::clone(&payloads_ref);
                async move {
                    let call_num = {
                        let mut g = log.lock().unwrap();
                        g.push(payload.clone());
                        g.len()
                    };
                    if call_num <= 2 {
                        tool_call_completion(&format!("c{}", call_num), &format!("uname -a #{}", call_num), "step")
                    } else {
                        assert!(
                            payload.get("tools").is_none(),
                            "mandatory summary call must NOT pass tools"
                        );
                        ok_completion("Resumo parcial: coletamos uname e falta checar logs.")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "Linux srv".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("fixed limit should finish with summary");

        assert_eq!(payloads.lock().unwrap().len(), 3);
        assert!(events.iter().any(|e| e.kind == "assistant_message"
            && e.message
                .as_deref()
                .is_some_and(|m| m.contains("Resumo parcial"))));
        assert!(events.iter().any(|e| e.kind == "paused"
            && e.pause_reason.as_deref() == Some("max_iterations")));
        assert!(events.iter().any(|e| e.kind == "done"));

        // 2) Continuous mode hitting internal 30-step safety ceiling
        let mut cont_settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-test".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            max_iterations: 6,
            auto_continue_until_done: true,
            auto_fallback: false,
            ..AiSettings::default()
        };
        let call_count = Arc::new(Mutex::new(0usize));
        let call_count_ref = Arc::clone(&call_count);
        let mut cont_events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut cont_settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, payload| {
                let c = Arc::clone(&call_count_ref);
                async move {
                    let n = {
                        let mut g = c.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    if n <= AI_CONTINUOUS_SAFETY_CEILING {
                        tool_call_completion(&format!("s{}", n), &format!("echo {}", n), "step")
                    } else {
                        assert!(payload.get("tools").is_none());
                        ok_completion("Resumo apos teto de 30 passos.")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "ok".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| cont_events.push(ev),
        )
        .await
        .expect("safety ceiling should pause cleanly with summary");

        assert_eq!(*call_count.lock().unwrap(), AI_CONTINUOUS_SAFETY_CEILING + 1);
        assert!(cont_events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref() == Some("Resumo apos teto de 30 passos.")));
        assert!(cont_events.iter().any(|e| e.kind == "paused"
            && e.pause_reason.as_deref() == Some("safety_ceiling")));
    }

    #[tokio::test]
    async fn repeat_loop_detector_pauses_after_three_identical_command_failures_with_summary() {
        let mut settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-test".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            auto_continue_until_done: true,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let calls = Arc::new(Mutex::new(0usize));
        let calls_ref = Arc::clone(&calls);
        let mut events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, payload| {
                let c = Arc::clone(&calls_ref);
                async move {
                    let n = {
                        let mut g = c.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    if n <= 3 {
                        tool_call_completion(&format!("fail_{}", n), "pritunl bad-cmd", "teste")
                    } else {
                        assert!(payload.get("tools").is_none());
                        ok_completion("Resumo: o comando pritunl bad-cmd falhou 3 vezes.")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(1), "unknown subcommand".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("repeat loop pause should succeed with summary");

        assert_eq!(*calls.lock().unwrap(), 4);
        assert!(events.iter().any(|e| e.kind == "assistant_message"
            && e.message
                .as_deref()
                .is_some_and(|m| m.contains("falhou 3 vezes"))));
        assert!(events.iter().any(|e| e.kind == "paused"
            && e.pause_reason.as_deref() == Some("repeat_loop")
            && e.command.as_deref() == Some("pritunl bad-cmd")));
    }

    #[tokio::test]
    async fn cancellation_via_signal_stops_agent_loop_immediately() {
        let mut settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-test".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            auto_continue_until_done: true,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let cancel_on_step_2 = cancel.clone();
        let api_calls = Arc::new(Mutex::new(0usize));
        let api_calls_ref = Arc::clone(&api_calls);
        let mut events: Vec<AiChatEvent> = Vec::new();
        let mut ssh_runs = 0usize;

        execute_agent_loop(
            &mut settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, _payload| {
                let c = Arc::clone(&api_calls_ref);
                async move {
                    let n = {
                        let mut g = c.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    tool_call_completion(&format!("c{}", n), &format!("sleep {}", n), "wait")
                }
            },
            |_cmd, _timeout| {
                ssh_runs += 1;
                let sig = cancel_on_step_2.clone();
                let run_idx = ssh_runs;
                async move {
                    if run_idx == 2 {
                        sig.cancel();
                        return Err(SshExecError::Cancelled);
                    }
                    Ok((Some(0), "ok".to_string()))
                }
            },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("cancelled loop should return Ok cleanly");

        assert_eq!(*api_calls.lock().unwrap(), 2, "must not start step 3 after cancel");
        assert!(events.iter().any(|e| e.kind == "cancelled"
            && e.message.as_deref() == Some("Execucao interrompida pelo usuario")));
        assert!(!events.iter().any(|e| e.kind == "paused"));

        // Verify AiManager::cancel_chat triggers the registered session signal
        let manager = AiManager::new();
        let reg_sig = manager.register_active_request("sess-x", "req-x").await;
        assert!(!reg_sig.is_cancelled());
        assert!(manager.cancel_chat("sess-x", Some("req-x")).await);
        assert!(reg_sig.is_cancelled());
        manager.unregister_active_request("sess-x", "req-x").await;
        assert!(!manager.cancel_chat("sess-x", Some("req-x")).await);
    }

    #[tokio::test]
    async fn gemini_thought_signature_preserved_across_turns_and_stripped_on_openrouter_fallback() {
        let mut settings = AiSettings {
            provider: "gemini".to_string(),
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-key".to_string()],
                active_key_index: 0,
                model: "gemini-4-hydrogen".to_string(),
            },
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-key".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            auto_fallback: true,
            auto_continue_until_done: true,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let captured = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let captured_ref = Arc::clone(&captured);
        let mut events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |prov, _key, payload| {
                let log = Arc::clone(&captured_ref);
                async move {
                    let count = {
                        let mut g = log.lock().unwrap();
                        g.push((prov.clone(), payload.clone()));
                        g.len()
                    };
                    if count == 1 {
                        // Turn 1: Gemini returns a tool_call WITH extra_content.google.thought_signature
                        ProviderHttpOutcome {
                            status: 200,
                            body: json!({
                                "model": "gemini-4-hydrogen",
                                "choices": [{
                                    "message": {
                                        "role": "assistant",
                                        "content": null,
                                        "extra_content": {
                                            "google": { "thought_signature": "msg-sig-001" }
                                        },
                                        "tool_calls": [{
                                            "id": "call_gem_1",
                                            "type": "function",
                                            "function": {
                                                "name": "run_ssh_command",
                                                "arguments": "{\"command\":\"uptime\",\"reason\":\"checar carga\"}"
                                            },
                                            "extra_content": {
                                                "google": { "thought_signature": "tc-sig-xyz-999" }
                                            }
                                        }]
                                    }
                                }]
                            })
                            .to_string(),
                            network_error: None,
                        }
                    } else if count == 2 {
                        // Turn 2: Gemini still active -> verify thought_signature is preserved verbatim!
                        assert_eq!(prov, "gemini");
                        let msgs = payload["messages"].as_array().unwrap();
                        let asst = msgs
                            .iter()
                            .find(|m| m["role"] == "assistant")
                            .expect("assistant turn must exist");
                        assert_eq!(
                            asst["extra_content"]["google"]["thought_signature"],
                            json!("msg-sig-001")
                        );
                        assert_eq!(
                            asst["tool_calls"][0]["extra_content"]["google"]["thought_signature"],
                            json!("tc-sig-xyz-999")
                        );
                        // Simulate Gemini quota 429 on turn 2 -> triggers mid-loop fallback to OpenRouter!
                        ProviderHttpOutcome {
                            status: 429,
                            body: r#"{"error":{"code":429,"message":"RESOURCE_EXHAUSTED"}}"#
                                .to_string(),
                            network_error: None,
                        }
                    } else {
                        // Turn 2 fallback: OpenRouter -> proprietary Gemini fields MUST be stripped!
                        assert_eq!(prov, "openrouter");
                        let msgs = payload["messages"].as_array().unwrap();
                        let asst = msgs
                            .iter()
                            .find(|m| m["role"] == "assistant")
                            .expect("assistant turn must exist");
                        assert!(asst.get("extra_content").is_none());
                        assert!(asst["tool_calls"][0].get("extra_content").is_none());
                        ok_completion("Diagnostico finalizado via fallback OpenRouter.")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "up 10 days".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("thought_signature preservation and OpenRouter fallback should succeed");

        assert_eq!(captured.lock().unwrap().len(), 3);
        assert!(events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref() == Some("Diagnostico finalizado via fallback OpenRouter.")));
    }

    #[tokio::test]
    async fn openrouter_to_gemini_fallback_compacts_unsigned_tool_calls_and_recovers_http_400() {
        // Case A: Mid-loop fallback OpenRouter -> Gemini proactively compacts unsigned tool_calls
        let mut settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-key".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-key".to_string()],
                active_key_index: 0,
                model: "gemini-4-hydrogen".to_string(),
            },
            auto_fallback: true,
            auto_continue_until_done: true,
            ..AiSettings::default()
        };

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let step = Arc::new(Mutex::new(0usize));
        let step_ref = Arc::clone(&step);
        let mut events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |prov, _key, payload| {
                let s = Arc::clone(&step_ref);
                async move {
                    let n = {
                        let mut g = s.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    if n == 1 {
                        assert_eq!(prov, "openrouter");
                        tool_call_completion("call_or_1", "df -h", "checar disco")
                    } else if n == 2 {
                        assert_eq!(prov, "openrouter");
                        ProviderHttpOutcome {
                            status: 429,
                            body: r#"{"error":{"code":429,"message":"Rate limit"}}"#.to_string(),
                            network_error: None,
                        }
                    } else {
                        assert_eq!(prov, "gemini");
                        let msgs = payload["messages"].as_array().unwrap();
                        assert!(
                            !conversation_has_unsigned_tool_calls(msgs),
                            "unsigned tool_calls must be compacted before sending to Gemini"
                        );
                        assert!(
                            msgs.iter().all(|m| m["role"] != "tool"),
                            "no orphan tool role messages after compaction"
                        );
                        let joined: String = msgs
                            .iter()
                            .filter_map(|m| m["content"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n");
                        assert!(joined.contains("df -h") && joined.contains("42% /"));
                        ok_completion("Disco em 42% (concluido pelo Gemini).")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "42% /".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| events.push(ev),
        )
        .await
        .expect("OpenRouter -> Gemini compaction fallback should succeed");

        assert!(events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref() == Some("Disco em 42% (concluido pelo Gemini).")));

        // Case B: Reactive recovery when Gemini returns HTTP 400 citing thought_signature
        let mut gem_settings = AiSettings {
            provider: "gemini".to_string(),
            gemini: AiProviderConfig {
                api_keys: vec!["AIza-key".to_string()],
                active_key_index: 0,
                model: "gemini-4-hydrogen".to_string(),
            },
            auto_fallback: false,
            auto_continue_until_done: true,
            ..AiSettings::default()
        };

        let gem_calls = Arc::new(Mutex::new(0usize));
        let gem_calls_ref = Arc::clone(&gem_calls);
        let mut gem_events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut gem_settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |prov, _key, payload| {
                let c = Arc::clone(&gem_calls_ref);
                async move {
                    assert_eq!(prov, "gemini");
                    let n = {
                        let mut g = c.lock().unwrap();
                        *g += 1;
                        *g
                    };
                    if n == 1 {
                        // Tool call returned WITHOUT thought_signature
                        tool_call_completion("call_no_sig", "free -h", "memoria")
                    } else if n == 2 {
                        // Gemini rejects unsigned history with HTTP 400 thought_signature error
                        ProviderHttpOutcome {
                            status: 400,
                            body: r#"{"error":{"code":400,"message":"Function call is missing a thought_signature in functionCall parts"}}"#.to_string(),
                            network_error: None,
                        }
                    } else {
                        // Transparent retry MUST have compacted tool history!
                        let msgs = payload["messages"].as_array().unwrap();
                        assert!(!conversation_has_unsigned_tool_calls(msgs));
                        assert!(msgs.iter().all(|m| m.get("tool_calls").is_none()));
                        ok_completion("Memoria analisada apos compactacao transparente.")
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "Mem: 8Gi / 16Gi".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| gem_events.push(ev),
        )
        .await
        .expect("HTTP 400 thought_signature reactive retry should succeed");

        assert_eq!(*gem_calls.lock().unwrap(), 3);
        assert!(gem_events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref() == Some("Memoria analisada apos compactacao transparente.")));
    }

    #[tokio::test]
    async fn raw_tool_call_leak_detection_autofree_blacklist_and_manual_corrective_retry() {
        // 1) Unit checks for raw leaked tool call patterns vs clean text
        assert!(detect_leaked_raw_tool_call(
            "<tool_call>{\"name\":\"run_ssh_command\",\"arguments\":{\"command\":\"df -h\"}}</tool_call>"
        ));
        assert!(detect_leaked_raw_tool_call(
            "<tool_call>run_ssh_command<arg_key>command</arg_key><arg_value>ls -la</arg_value></tool_call>"
        ));
        assert!(detect_leaked_raw_tool_call(
            "<function=run_ssh_command>{\"command\":\"uptime\"}</function>"
        ));
        assert!(detect_leaked_raw_tool_call(
            "```json\n{\"name\": \"run_ssh_command\", \"arguments\": {\"command\": \"ip a\", \"reason\": \"rede\"}}\n```"
        ));
        assert!(!detect_leaked_raw_tool_call(
            "O servidor esta saudavel. Voce pode rodar:\n```bash\nsystemctl status nginx\n```"
        ));
        assert!(!detect_leaked_raw_tool_call(
            "Usei a ferramenta run_ssh_command e o disco esta com 20% de uso."
        ));

        // 2) Auto-Free skips raw <tool_call> model, blacklists it, and uses next healthy candidate
        let mut af_settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-af".to_string()],
                active_key_index: 0,
                model: "openai/gpt-4o-mini".to_string(),
            },
            openrouter_auto_free: true,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let catalog = vec![
            ProviderModelInfo {
                id: "broken/xml-leak:free".to_string(),
                name: "Broken XML Free".to_string(),
                is_free: true,
                supports_tools: true,
                context_length: Some(128_000),
                supports_text: true,
            },
            ProviderModelInfo {
                id: "healthy/native-tools:free".to_string(),
                name: "Healthy Native Free".to_string(),
                is_free: true,
                supports_tools: true,
                context_length: Some(64_000),
                supports_text: true,
            },
        ];

        let req = sample_chat_request(false);
        let cancel = CancelSignal::new();
        let mut recorded_broken: Vec<String> = Vec::new();
        let mut af_events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut af_settings,
            &req,
            "sys".to_string(),
            &catalog,
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |models| recorded_broken.extend(models.iter().cloned()),
            |_prov, _key, payload| async move {
                let model = payload["model"].as_str().unwrap_or("");
                if model == "broken/xml-leak:free" {
                    ProviderHttpOutcome {
                        status: 200,
                        body: json!({
                            "model": "broken/xml-leak:free",
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "<tool_call>run_ssh_command<arg_key>command</arg_key><arg_value>df -h</arg_value></tool_call>"
                                }
                            }]
                        })
                        .to_string(),
                        network_error: None,
                    }
                } else {
                    ok_completion("Resposta limpa pelo modelo saudavel.")
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "ok".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| af_events.push(ev),
        )
        .await
        .expect("Auto-Free should skip broken tool_call model");

        assert!(recorded_broken.contains(&"broken/xml-leak:free".to_string()));
        assert!(!af_events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref().is_some_and(|m| m.contains("<tool_call>"))));
        assert!(af_events.iter().any(|e| e.kind == "assistant_message"
            && e.message.as_deref() == Some("Resposta limpa pelo modelo saudavel.")));

        // Verify broken_tool_models blacklist excludes the leaked model on subsequent selection
        let blacklist: HashSet<String> = recorded_broken.into_iter().collect();
        let next_candidates = select_auto_free_candidates_filtered(
            &catalog,
            false,
            &HashMap::new(),
            &blacklist,
            Instant::now(),
            None,
            AUTO_FREE_MAX_MODELS,
        );
        assert_eq!(next_candidates, vec!["healthy/native-tools:free"]);

        // 3) Manual fixed model (no fallback): tries 1 corrective retry; if still leaking,
        // never shows raw <tool_call> and emits model-switch recommendation notice
        let mut manual_settings = AiSettings {
            provider: "openrouter".to_string(),
            openrouter: AiProviderConfig {
                api_keys: vec!["sk-or-manual".to_string()],
                active_key_index: 0,
                model: "manual/broken-model".to_string(),
            },
            openrouter_auto_free: false,
            auto_fallback: false,
            ..AiSettings::default()
        };

        let manual_calls = Arc::new(Mutex::new(0usize));
        let manual_calls_ref = Arc::clone(&manual_calls);
        let mut manual_events: Vec<AiChatEvent> = Vec::new();

        execute_agent_loop(
            &mut manual_settings,
            &req,
            "sys".to_string(),
            &[],
            &HashMap::new(),
            &HashSet::new(),
            &cancel,
            |_, _| {},
            |_| {},
            |_| {},
            move |_prov, _key, _payload| {
                let c = Arc::clone(&manual_calls_ref);
                async move {
                    *c.lock().unwrap() += 1;
                    ProviderHttpOutcome {
                        status: 200,
                        body: json!({
                            "model": "manual/broken-model",
                            "choices": [{
                                "message": {
                                    "role": "assistant",
                                    "content": "<tool_call>{\"name\":\"run_ssh_command\",\"arguments\":{\"command\":\"uptime\"}}</tool_call>"
                                }
                            }]
                        })
                        .to_string(),
                        network_error: None,
                    }
                }
            },
            |_cmd, _timeout| async { Ok((Some(0), "ok".to_string())) },
            |_, _, _| async { Some(true) },
            |ev| manual_events.push(ev),
        )
        .await
        .expect("manual leaked model should end cleanly with notice");

        assert_eq!(
            *manual_calls.lock().unwrap(),
            2,
            "must run initial call + 1 corrective retry"
        );
        assert!(!manual_events.iter().any(|e| e.kind == "assistant_message"));
        assert!(manual_events.iter().any(|e| e.kind == "notice"
            && e.message
                .as_deref()
                .is_some_and(|m| m.contains("troque o modelo"))));
        assert!(manual_events.iter().any(|e| e.kind == "done"));
    }
}
