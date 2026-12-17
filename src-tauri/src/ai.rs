use std::collections::HashMap;
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};
use tokio::sync::{oneshot, Mutex};
use uuid::Uuid;

use crate::models::{
    AiChatEvent, AiChatRequest, AiSettings, PromptHostContext, DEFAULT_AI_SYSTEM_PROMPT,
};
use crate::ssh::SshManager;
use crate::storage::Storage;

pub const EVENT_AI_CHAT: &str = "ai-chat-event";

pub const OPENROUTER_ENDPOINT: &str = "https://openrouter.ai/api/v1/chat/completions";
pub const GEMINI_OPENAI_ENDPOINT: &str =
    "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions";

#[derive(Clone, Default)]
pub struct AiManager {
    pending_approvals: Arc<Mutex<HashMap<String, oneshot::Sender<bool>>>>,
}

impl AiManager {
    pub fn new() -> Self {
        Self::default()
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

            let call_outcome = call_with_failover_and_fallback(
                &settings.ai,
                |provider, api_key, model| {
                    let http = client.clone();
                    let mut payload = body_base.clone();
                    payload["model"] = json!(model);
                    async move { send_openai_compatible_request(&http, &provider, &api_key, &payload).await }
                },
            )
            .await;

            match call_outcome {
                Ok(success) => {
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

                    let parsed = parse_completion_choice(&success.body_json)?;

                    if !parsed.tool_calls.is_empty() && !req.read_only {
                        let assistant_tool_msg = json!({
                            "role": "assistant",
                            "content": parsed.content.clone().unwrap_or_default(),
                            "tool_calls": parsed.raw_tool_calls,
                        });
                        conversation.push(assistant_tool_msg);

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
                                .exec_command(&req.session_id, &command, 20)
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
}

#[derive(Debug)]
pub struct FailoverFailure {
    pub message: String,
    pub notices: Vec<String>,
    pub persisted_key_indices: Vec<(String, usize)>,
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

/// Core failover (key rotation with wrap-around) + cross-provider fallback state machine.
/// Never exposes raw API key strings in notices or error messages.
pub async fn call_with_failover_and_fallback<F, Fut>(
    ai_settings: &AiSettings,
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
    let mut last_error = String::from(
        "Nenhuma chave de API configurada. Abra Configuracoes > Inteligencia Artificial para adicionar sua chave.",
    );

    let total_providers = providers_to_try.len();

    for (prov_pos, prov_id) in providers_to_try.iter().enumerate() {
        let cfg = ai_settings.provider_config(prov_id);
        let keys = &cfg.api_keys;
        let model = cfg.model.clone();
        let label = provider_label(prov_id);

        if keys.is_empty() {
            if prov_pos + 1 < total_providers {
                let next_prov = providers_to_try[prov_pos + 1];
                let next_cfg = ai_settings.provider_config(next_prov);
                notices.push(format!(
                    "Nenhuma chave configurada em {}; alternando automaticamente para {} ({}).",
                    label,
                    provider_label(next_prov),
                    next_cfg.model
                ));
            }
            continue;
        }

        let key_count = keys.len();
        let start_idx = cfg.active_key_index % key_count;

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
                            let reason = is_failover_http_or_json_error(outcome.status, &outcome.body)
                                .unwrap_or("Erro retornado pela API");
                            last_error = format!(
                                "{} ({} • Chave #{})",
                                reason,
                                label,
                                idx + 1
                            );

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
                        return Ok(FailoverSuccess {
                            provider: (*prov_id).to_string(),
                            model,
                            active_key_index: idx,
                            body_json: parsed_json,
                            notices,
                            persisted_key_indices,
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

            if let Some(reason) = is_failover_http_or_json_error(outcome.status, &outcome.body) {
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

        // If another provider is available for automatic fallback, notify cleanly
        if prov_pos + 1 < total_providers {
            let next_prov = providers_to_try[prov_pos + 1];
            let next_cfg = ai_settings.provider_config(next_prov);
            notices.push(format!(
                "Falha no provedor {} ({}); alternando automaticamente para {} ({}).",
                label,
                last_error,
                provider_label(next_prov),
                next_cfg.model
            ));
        }
    }

    Err(FailoverFailure {
        message: last_error,
        notices,
        persisted_key_indices,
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
}
