use serde::{Deserialize, Serialize};

pub const ALLOWED_OS_OPTIONS: &[&str] = &[
    "Auto / Generico",
    "Linux",
    "MikroTik RouterOS",
    "FortiOS",
    "Palo Alto",
    "VMware ESXi",
    "Windows",
];

pub const DEFAULT_KNOCK_DELAY_MS: u64 = 150;
pub const DEFAULT_OPENROUTER_MODEL: &str = "openai/gpt-4o-mini";
pub const DEFAULT_GEMINI_MODEL: &str = "gemini-2.5-flash";

pub const DEFAULT_AI_SYSTEM_PROMPT: &str = "Voce e o assistente tecnico especialista em administracao de redes, servidores e sistemas do NucleoDTI Terminal (Linux, MikroTik RouterOS, FortiOS, Palo Alto, VMware ESXi e Windows).\n\
Diretrizes operacionais:\n\
- Responda sempre em portugues do Brasil, de forma clara, objetiva e concisa.\n\
- Sempre leia e analise cuidadosamente a saida completa de cada comando antes de decidir o proximo passo.\n\
- Priorize sempre os comandos/CLI nativos do servico instalado (ex: `pritunl`, `systemctl`, `docker`, `ufw`, `wg`) antes de consultar ou alterar bancos de dados ou arquivos internos manualmente.\n\
- Explique o diagnostico encontrado de maneira direta, indicando causa raiz e evidencias observadas.\n\
- Priorize comandos de leitura/inspecao e sugira solucoes seguras, reversiveis e compativeis com a sintaxe exata do equipamento conectado.\n\
- Nunca execute acoes destrutivas ou de alto impacto sem necessidade clara e aprovacao explicita do operador.";

pub fn default_knock_delay_ms() -> u64 {
    DEFAULT_KNOCK_DELAY_MS
}

fn default_ai_provider() -> String {
    "openrouter".to_string()
}

fn default_openrouter_config() -> AiProviderConfig {
    AiProviderConfig {
        api_keys: Vec::new(),
        active_key_index: 0,
        model: DEFAULT_OPENROUTER_MODEL.to_string(),
    }
}

fn default_gemini_config() -> AiProviderConfig {
    AiProviderConfig {
        api_keys: Vec::new(),
        active_key_index: 0,
        model: DEFAULT_GEMINI_MODEL.to_string(),
    }
}

fn default_ai_max_iterations() -> u8 {
    6
}

fn default_ai_chat_position() -> String {
    "right".to_string()
}

fn default_ai_auto_fallback() -> bool {
    true
}

pub fn default_ai_system_prompt() -> String {
    DEFAULT_AI_SYSTEM_PROMPT.to_string()
}

pub fn default_require_destructive_confirmation() -> bool {
    true
}

pub fn default_read_only_mode() -> bool {
    false
}

pub fn default_openrouter_auto_free() -> bool {
    false
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PortKnockRule {
    pub protocol: String,
    pub port: u16,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Host {
    pub id: String,
    pub name: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub os: String,
    pub group: String,
    pub tags: Vec<String>,
    pub color: String,
    #[serde(default)]
    pub port_knocking: Vec<PortKnockRule>,
    #[serde(default = "default_knock_delay_ms")]
    pub knock_delay_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostInput {
    pub id: Option<String>,
    pub name: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub os: String,
    pub group: String,
    pub tags: Vec<String>,
    pub color: String,
    #[serde(default)]
    pub port_knocking: Vec<PortKnockRule>,
    #[serde(default = "default_knock_delay_ms")]
    pub knock_delay_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResult {
    pub host_id: String,
    pub online: bool,
    pub latency_ms: Option<u64>,
    pub checked_address: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MacroItem {
    pub id: String,
    pub title: String,
    pub category: String,
    pub command: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroInput {
    pub id: Option<String>,
    pub title: String,
    pub category: String,
    pub command: String,
    pub description: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiProviderConfig {
    #[serde(default)]
    pub api_keys: Vec<String>,
    #[serde(default)]
    pub active_key_index: usize,
    #[serde(default)]
    pub model: String,
}

impl AiProviderConfig {
    pub fn sanitized(mut self, default_model: &str) -> Self {
        let mut clean_keys: Vec<String> = Vec::new();
        for key in self.api_keys {
            let trimmed = key.trim().to_string();
            if !trimmed.is_empty() && !clean_keys.contains(&trimmed) {
                clean_keys.push(trimmed);
            }
        }
        self.api_keys = clean_keys;
        if self.api_keys.is_empty() {
            self.active_key_index = 0;
        } else if self.active_key_index >= self.api_keys.len() {
            self.active_key_index = 0;
        }
        if self.model.trim().is_empty() {
            self.model = default_model.to_string();
        } else {
            self.model = self.model.trim().to_string();
        }
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AiSettings {
    #[serde(default = "default_ai_provider")]
    pub provider: String,
    #[serde(default = "default_openrouter_config")]
    pub openrouter: AiProviderConfig,
    #[serde(default = "default_gemini_config")]
    pub gemini: AiProviderConfig,
    #[serde(default = "default_ai_max_iterations")]
    pub max_iterations: u8,
    #[serde(default = "default_ai_chat_position")]
    pub chat_position: String,
    #[serde(default = "default_ai_auto_fallback")]
    pub auto_fallback: bool,
    #[serde(default = "default_ai_system_prompt")]
    pub system_prompt: String,
    #[serde(default = "default_require_destructive_confirmation")]
    pub require_destructive_confirmation: bool,
    #[serde(default = "default_read_only_mode")]
    pub default_read_only_mode: bool,
    #[serde(default = "default_openrouter_auto_free")]
    pub openrouter_auto_free: bool,
    #[serde(default, alias = "show_ai_command_cards")]
    pub show_ai_command_cards: bool,
    #[serde(default = "default_true", alias = "auto_continue_until_done")]
    pub auto_continue_until_done: bool,
}

impl Default for AiSettings {
    fn default() -> Self {
        Self {
            provider: default_ai_provider(),
            openrouter: default_openrouter_config(),
            gemini: default_gemini_config(),
            max_iterations: default_ai_max_iterations(),
            chat_position: default_ai_chat_position(),
            auto_fallback: default_ai_auto_fallback(),
            system_prompt: default_ai_system_prompt(),
            require_destructive_confirmation: default_require_destructive_confirmation(),
            default_read_only_mode: default_read_only_mode(),
            openrouter_auto_free: default_openrouter_auto_free(),
            show_ai_command_cards: false,
            auto_continue_until_done: true,
        }
    }
}

impl AiSettings {
    pub fn sanitized(mut self) -> Self {
        if !matches!(self.provider.as_str(), "openrouter" | "gemini") {
            self.provider = default_ai_provider();
        }
        self.openrouter = self.openrouter.sanitized(DEFAULT_OPENROUTER_MODEL);
        self.gemini = self.gemini.sanitized(DEFAULT_GEMINI_MODEL);
        self.max_iterations = self.max_iterations.clamp(1, 20);
        if !matches!(self.chat_position.as_str(), "right" | "bottom") {
            self.chat_position = default_ai_chat_position();
        }
        if self.system_prompt.trim().is_empty() {
            self.system_prompt = default_ai_system_prompt();
        }
        self
    }

    pub fn provider_config(&self, provider: &str) -> &AiProviderConfig {
        if provider == "gemini" {
            &self.gemini
        } else {
            &self.openrouter
        }
    }

    pub fn provider_config_mut(&mut self, provider: &str) -> &mut AiProviderConfig {
        if provider == "gemini" {
            &mut self.gemini
        } else {
            &mut self.openrouter
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AppSettings {
    pub font_size: u16,
    pub cursor_style: String,
    pub cursor_blink: bool,
    pub scrollback: u32,
    pub connect_timeout_secs: u64,
    #[serde(default)]
    pub ai: AiSettings,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_size: 14,
            cursor_style: "bar".to_string(),
            cursor_blink: true,
            scrollback: 5000,
            connect_timeout_secs: 15,
            ai: AiSettings::default(),
        }
    }
}

impl AppSettings {
    pub fn sanitized(mut self) -> Self {
        self.font_size = self.font_size.clamp(10, 28);
        self.scrollback = self.scrollback.clamp(500, 50_000);
        self.connect_timeout_secs = self.connect_timeout_secs.clamp(5, 120);
        if !matches!(self.cursor_style.as_str(), "block" | "bar" | "underline") {
            self.cursor_style = "bar".to_string();
        }
        self.ai = self.ai.sanitized();
        self
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AppInfo {
    pub name: String,
    pub version: String,
    pub config_dir: String,
    pub os: String,
    pub arch: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConnectRequest {
    pub session_id: String,
    pub addresses: Vec<String>,
    pub port: u16,
    pub username: String,
    pub password: String,
    pub cols: u32,
    pub rows: u32,
    pub timeout_secs: Option<u64>,
    #[serde(default)]
    pub port_knocking: Vec<PortKnockRule>,
    #[serde(default = "default_knock_delay_ms")]
    pub knock_delay_ms: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshDataEvent {
    pub session_id: String,
    pub data_b64: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshStatusEvent {
    pub session_id: String,
    pub status: String,
    pub message: String,
    pub address: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub modified: Option<u64>,
    pub permissions: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpDirListing {
    pub path: String,
    pub parent: Option<String>,
    pub entries: Vec<SftpEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiExecRequest {
    pub run_id: String,
    pub host_ids: Vec<String>,
    pub commands: String,
    pub timeout_secs: Option<u64>,
    pub max_concurrency: Option<usize>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MultiExecHostResult {
    pub run_id: String,
    pub host_id: String,
    pub host_name: String,
    pub target: String,
    pub status: String,
    pub exit_code: Option<u32>,
    pub output: String,
    pub error: Option<String>,
    pub duration_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiHistoryMessage {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptHostContext {
    pub host_name: String,
    pub os_type: String,
    pub username: String,
    pub address: String,
    pub port: u16,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiPromptPreviewRequest {
    #[serde(default)]
    pub system_prompt: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_require_destructive_confirmation")]
    pub require_destructive_confirmation: bool,
    pub host: Option<PromptHostContext>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatRequest {
    pub request_id: String,
    pub session_id: String,
    pub host_name: String,
    pub os_type: String,
    pub username: String,
    pub address: String,
    pub port: u16,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub tags: Vec<String>,
    pub read_only: bool,
    pub messages: Vec<AiHistoryMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AiChatEvent {
    pub request_id: String,
    pub session_id: String,
    pub kind: String,
    pub message: Option<String>,
    pub command: Option<String>,
    pub reason: Option<String>,
    pub output: Option<String>,
    pub exit_code: Option<u32>,
    pub approval_id: Option<String>,
    pub matched_pattern: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub active_key_index: Option<usize>,
    pub step: Option<usize>,
    pub max_steps: Option<usize>,
    pub pause_reason: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelInfo {
    pub id: String,
    pub name: String,
    pub is_free: bool,
    pub supports_tools: bool,
    pub context_length: Option<u64>,
    #[serde(default = "default_true")]
    pub supports_text: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPayload {
    pub schema_version: u32,
    pub app: String,
    pub app_version: String,
    pub exported_at_epoch_secs: u64,
    pub hosts: Vec<Host>,
    pub macros: Vec<MacroItem>,
    pub settings: AppSettings,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPreview {
    pub schema_version: u32,
    pub app_version: String,
    pub exported_at_epoch_secs: u64,
    pub hosts_count: usize,
    pub macros_count: usize,
    pub has_ai_keys: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSummary {
    pub path: String,
    pub hosts_count: usize,
    pub macros_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub tag_name: String,
    pub release_name: String,
    pub body: String,
    pub html_url: String,
    pub published_at: Option<String>,
}
