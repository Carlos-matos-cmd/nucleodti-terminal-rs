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

pub fn default_knock_delay_ms() -> u64 {
    DEFAULT_KNOCK_DELAY_MS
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
pub struct AppSettings {
    pub font_size: u16,
    pub cursor_style: String,
    pub cursor_blink: bool,
    pub scrollback: u32,
    pub connect_timeout_secs: u64,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            font_size: 14,
            cursor_style: "bar".to_string(),
            cursor_blink: true,
            scrollback: 5000,
            connect_timeout_secs: 15,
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
