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
use crate::ssh::SshManager;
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

#[derive(Clone, Default)]
pub struct AiManager {
    pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
    models_cache: Arc<Mutex<HashMap<String, Vec<ProviderModelInfo>>>>,
    model_cooldowns: Arc<Mutex<HashMap<String, Instant>>>,
}

impl AiManager {
    pub fn new() -> Self {
        Self::default()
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
    ) -> bool {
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
            },
        );

        match rx.await {
            Ok(approved) => approved,
            Err(_) => {
                let mut guard = self.pending_approvals.lock().await;
                guard.remove(&approval_id);
                false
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
            .timeout(Duration::from_secs(60))
            .user_agent("NucleoDTI-Terminal")
            .build()
            .map_err(|e| format!("Falha ao inicializar cliente HTTP da IA: {}", e))?;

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
        let mut conversation: Vec<Value> = Vec::with_capacity(req.messages.len() + 2);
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

        let openrouter_auto_free_may_run = settings.ai.openrouter_auto_free
            && (settings.ai.provider == "openrouter"
                || (settings.ai.auto_fallback && !settings.ai.openrouter.api_keys.is_empty()));

        let openrouter_models = if openrouter_auto_free_may_run {
            self.fetch_provider_models(storage, "openrouter", false, None)
                .await
                .unwrap_or_default()
        } else {
            Vec::new()
        };

        let mut last_auto_free_model: Option<String> = None;

        let max_iterations = settings.ai.max_iterations.clamp(1, 20) as usize;
        let tools_payload = if req.read_only {
            None
        } else {
            Some(ssh_tool_definition())
        };

        for iteration in 0..max_iterations {
            let allow_tools_this_turn = !req.read_only && iteration + 1 < max_iterations;
            let mut body_base = json!({
                "messages": conversation,
                "temperature": 0.2,
            });
            if allow_tools_this_turn {
                if let Some(ref tools) = tools_payload {
                    body_base["tools"] = tools.clone();
                    body_base["tool_choice"] = json!("auto");
                }
            }

            let auto_free_candidates = if openrouter_auto_free_may_run {
                let cooldowns = self.snapshot_active_cooldowns().await;
                select_auto_free_candidates(
                    &openrouter_models,
                    req.read_only,
                    &cooldowns,
                    Instant::now(),
                    last_auto_free_model.as_deref(),
                    AUTO_FREE_MAX_MODELS,
                )
            } else {
                Vec::new()
            };

            let call_outcome = call_with_failover_fallback_and_autofree(
                &settings.ai,
                &auto_free_candidates,
                |provider, api_key, model| {
                    let http = client.clone();
                    let mut payload = body_base.clone();
                    payload["model"] = json!(model);
                    async move {
                        send_openai_compatible_request(&http, &provider, &api_key, &payload).await
                    }
                },
            )
            .await;

            match call_outcome {
                Ok(success) => {
                    self.mark_models_in_cooldown(&success.cooldown_models).await;

                    for (prov, new_idx) in &success.persisted_key_indices {
                        if let Ok(updated) = storage.update_provider_active_key(prov, *new_idx) {
                            settings = updated;
                        }
                    }

                    for notice in &success.notices {
                        emit_notice(
                            &app,
                            &req,
                            notice,
                            Some(success.provider.clone()),
                            Some(success.model.clone()),
                            Some(success.active_key_index),
                        );
                    }

                    if success.used_auto_free {
                        let already_announced = success
                            .notices
                            .iter()
                            .any(|n| n.contains(&success.model));
                        if last_auto_free_model.as_deref() != Some(success.model.as_str())
                            && !already_announced
                        {
                            emit_notice(
                                &app,
                                &req,
                                &format!("Auto-Free: respondido por {} (free).", success.model),
                                Some(success.provider.clone()),
                                Some(success.model.clone()),
                                Some(success.active_key_index),
                            );
                        }
                        last_auto_free_model = Some(success.model.clone());
                    }

                    let parsed = parse_completion_choice(&success.body_json)?;

                    if !parsed.tool_calls.is_empty() && !req.read_only {
                        let assistant_tool_msg = json!({
                            "role": "assistant",
                            "content": parsed.content.clone().unwrap_or_default(),
                            "tool_calls": parsed.raw_tool_calls,
                        });
                        conversation.push(assistant_tool_msg);

                        if settings.ai.show_ai_command_cards {
                            if let Some(ref pre_text) = parsed.content {
                                if !pre_text.trim().is_empty() {
                                    emit_event(
                                        &app,
                                        AiChatEvent {
                                            request_id: req.request_id.clone(),
                                            session_id: req.session_id.clone(),
                                            kind: "assistant_message".to_string(),
                                            message: Some(pre_text.clone()),
                                            command: None,
                                            reason: None,
                                            output: None,
                                            exit_code: None,
                                            approval_id: None,
                                            matched_pattern: None,
                                            provider: Some(success.provider.clone()),
                                            model: Some(success.model.clone()),
                                            active_key_index: Some(success.active_key_index),
                                        },
                                    );
                                }
                            }
                        }

                        for tool_call in parsed.tool_calls {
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

                            if settings.ai.require_destructive_confirmation {
                                if let Some(matched) = detect_critical_command(&command) {
                                    let approved = self
                                        .request_user_approval(&app, &req, &command, &reason, matched)
                                        .await;

                                    if !approved {
                                        emit_event(
                                            &app,
                                            AiChatEvent {
                                                request_id: req.request_id.clone(),
                                                session_id: req.session_id.clone(),
                                                kind: "tool_blocked".to_string(),
                                                message: Some(format!(
                                                    "Comando bloqueado pela trava de seguranca ({}).",
                                                    matched
                                                )),
                                                command: Some(command.clone()),
                                                reason: Some(reason.clone()),
                                                output: None,
                                                exit_code: None,
                                                approval_id: None,
                                                matched_pattern: Some(matched.to_string()),
                                                provider: None,
                                                model: None,
                                                active_key_index: None,
                                            },
                                        );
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
                                }
                            }

                            emit_event(
                                &app,
                                AiChatEvent {
                                    request_id: req.request_id.clone(),
                                    session_id: req.session_id.clone(),
                                    kind: "tool_start".to_string(),
                                    message: None,
                                    command: Some(command.clone()),
                                    reason: Some(reason.clone()),
                                    output: None,
                                    exit_code: None,
                                    approval_id: None,
                                    matched_pattern: None,
                                    provider: None,
                                    model: None,
                                    active_key_index: None,
                                },
                            );

                            let tool_output_text = match ssh
                                .exec_command(&app, &req.session_id, &command, 20)
                                .await
                            {
                                Ok((exit_code, out)) => {
                                    let display_out = if out.trim().is_empty() {
                                        "(Sem saida)".to_string()
                                    } else {
                                        out.clone()
                                    };
                                    emit_event(
                                        &app,
                                        AiChatEvent {
                                            request_id: req.request_id.clone(),
                                            session_id: req.session_id.clone(),
                                            kind: "tool_result".to_string(),
                                            message: None,
                                            command: Some(command.clone()),
                                            reason: Some(reason.clone()),
                                            output: Some(display_out),
                                            exit_code,
                                            approval_id: None,
                                            matched_pattern: None,
                                            provider: None,
                                            model: None,
                                            active_key_index: None,
                                        },
                                    );
                                    format!(
                                        "Exit code: {}\nOutput:\n{}",
                                        exit_code
                                            .map(|c| c.to_string())
                                            .unwrap_or_else(|| "desconhecido".to_string()),
                                        out
                                    )
                                }
                                Err(err) => {
                                    emit_event(
                                        &app,
                                        AiChatEvent {
                                            request_id: req.request_id.clone(),
                                            session_id: req.session_id.clone(),
                                            kind: "tool_result".to_string(),
                                            message: Some(err.clone()),
                                            command: Some(command.clone()),
                                            reason: Some(reason.clone()),
                                            output: Some(format!("[Erro] {}", err)),
                                            exit_code: Some(1),
                                            approval_id: None,
                                            matched_pattern: None,
                                            provider: None,
                                            model: None,
                                            active_key_index: None,
                                        },
                                    );
                                    format!("Erro ao executar comando no host: {}", err)
                                }
                            };

                            conversation.push(json!({
                                "role": "tool",
                                "tool_call_id": tool_call.id,
                                "content": tool_output_text,
                            }));
                        }
                        continue;
                    }

                    let final_text = parsed
                        .content
                        .filter(|s| !s.trim().is_empty())
                        .unwrap_or_else(|| "Concluido sem texto adicional.".to_string());

                    emit_event(
                        &app,
                        AiChatEvent {
                            request_id: req.request_id.clone(),
                            session_id: req.session_id.clone(),
                            kind: "assistant_message".to_string(),
                            message: Some(final_text),
                            command: None,
                            reason: None,
                            output: None,
                            exit_code: None,
                            approval_id: None,
                            matched_pattern: None,
                            provider: Some(success.provider),
                            model: Some(success.model),
                            active_key_index: Some(success.active_key_index),
                        },
                    );
                    emit_done(&app, &req);
                    return Ok(());
                }
                Err(fail) => {
                    self.mark_models_in_cooldown(&fail.cooldown_models).await;
                    for (prov, new_idx) in &fail.persisted_key_indices {
                        let _ = storage.update_provider_active_key(prov, *new_idx);
                    }
                    for notice in &fail.notices {
                        emit_notice(&app, &req, notice, None, None, None);
                    }
                    emit_error(&app, &req, &fail.message);
                    return Err(fail.message);
                }
            }
        }

        emit_done(&app, &req);
        Ok(())
    }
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
    pub used_auto_free: bool,
}

#[derive(Debug)]
pub struct FailoverFailure {
    pub message: String,
    pub notices: Vec<String>,
    pub persisted_key_indices: Vec<(String, usize)>,
    pub cooldown_models: Vec<String>,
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
pub fn select_auto_free_candidates(
    models: &[ProviderModelInfo],
    read_only: bool,
    cooldowns: &HashMap<String, Instant>,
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
pub async fn call_with_failover_fallback_and_autofree<F, Fut>(
    ai_settings: &AiSettings,
    auto_free_candidates: &[String],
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
    let mut last_error = String::from(
        "Nenhuma chave de API configurada. Abra Configuracoes > IA para adicionar sua chave.",
    );

    let total_providers = providers_to_try.len();

    for (prov_pos, prov_id) in providers_to_try.iter().enumerate() {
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
            let candidates: Vec<String> = if auto_free_candidates.is_empty() {
                vec![OPENROUTER_FREE_ROUTER_ID.to_string()]
            } else {
                auto_free_candidates
                    .iter()
                    .take(AUTO_FREE_MAX_MODELS)
                    .cloned()
                    .collect()
            };

            let mut key_offset = 0usize;
            let mut model_idx = 0usize;

            while model_idx < candidates.len() && key_offset < key_count {
                let idx = (start_idx + key_offset) % key_count;
                let api_key = &keys[idx];
                let candidate_model = &candidates[model_idx];
                let outcome =
                    caller((*prov_id).to_string(), api_key.clone(), candidate_model.clone()).await;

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

                            if idx != start_idx {
                                persisted_key_indices.push(((*prov_id).to_string(), idx));
                            }
                            let effective_model = parsed_json
                                .get("model")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| candidate_model.clone());

                            return Ok(FailoverSuccess {
                                provider: (*prov_id).to_string(),
                                model: effective_model,
                                active_key_index: idx,
                                body_json: parsed_json,
                                notices,
                                persisted_key_indices,
                                cooldown_models,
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
                let idx = (start_idx + offset) % key_count;
                let api_key = &keys[idx];
                let outcome = caller((*prov_id).to_string(), api_key.clone(), model.clone()).await;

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

                            if idx != start_idx {
                                persisted_key_indices.push(((*prov_id).to_string(), idx));
                            }
                            let effective_model = parsed_json
                                .get("model")
                                .and_then(|v| v.as_str())
                                .map(|s| s.trim())
                                .filter(|s| !s.is_empty())
                                .map(|s| s.to_string())
                                .unwrap_or_else(|| model.clone());

                            return Ok(FailoverSuccess {
                                provider: (*prov_id).to_string(),
                                model: effective_model,
                                active_key_index: idx,
                                body_json: parsed_json,
                                notices,
                                persisted_key_indices,
                                cooldown_models,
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
    if clean.len() > 220 {
        format!("{}...", &clean[..220])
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
}

fn parse_completion_choice(root: &Value) -> Result<ParsedCompletion, String> {
    let message = root
        .get("choices")
        .and_then(|c| c.as_array())
        .and_then(|arr| arr.first())
        .and_then(|first| first.get("message"))
        .ok_or_else(|| "Resposta da IA sem campo choices[0].message.".to_string())?;

    let content = match message.get("content") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(parts)) => {
            let joined = parts
                .iter()
                .filter_map(|p| p.get("text").and_then(|t| t.as_str()))
                .collect::<Vec<_>>()
                .join("\n");
            if joined.is_empty() { None } else { Some(joined) }
        }
        _ => None,
    };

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
    })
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

fn emit_notice(
    app: &AppHandle,
    req: &AiChatRequest,
    text: &str,
    provider: Option<String>,
    model: Option<String>,
    active_key_index: Option<usize>,
) {
    emit_event(
        app,
        AiChatEvent {
            request_id: req.request_id.clone(),
            session_id: req.session_id.clone(),
            kind: "notice".to_string(),
            message: Some(text.to_string()),
            command: None,
            reason: None,
            output: None,
            exit_code: None,
            approval_id: None,
            matched_pattern: None,
            provider,
            model,
            active_key_index,
        },
    );
}

fn emit_error(app: &AppHandle, req: &AiChatRequest, text: &str) {
    emit_event(
        app,
        AiChatEvent {
            request_id: req.request_id.clone(),
            session_id: req.session_id.clone(),
            kind: "error".to_string(),
            message: Some(text.to_string()),
            command: None,
            reason: None,
            output: None,
            exit_code: None,
            approval_id: None,
            matched_pattern: None,
            provider: None,
            model: None,
            active_key_index: None,
        },
    );
}

fn emit_done(app: &AppHandle, req: &AiChatRequest) {
    emit_event(
        app,
        AiChatEvent {
            request_id: req.request_id.clone(),
            session_id: req.session_id.clone(),
            kind: "done".to_string(),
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
        },
    );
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
}
