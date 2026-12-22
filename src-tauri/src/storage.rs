use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use uuid::Uuid;

use crate::models::{
    AppSettings, Host, HostInput, MacroInput, MacroItem, PortKnockRule, ALLOWED_OS_OPTIONS,
    DEFAULT_KNOCK_DELAY_MS,
};

const CONFIG_FOLDER_NAME: &str = ".nucleodti-terminal";
const HOSTS_FILE: &str = "hosts.json";
const SETTINGS_FILE: &str = "settings.json";
const MACROS_FILE: &str = "macros.json";

pub struct Storage {
    config_dir: PathBuf,
    lock: Mutex<()>,
}

impl Storage {
    /// Initializes local storage inside `.nucleodti-terminal` under the user's
    /// config directory (Windows `%APPDATA%\.nucleodti-terminal` / Linux `~/.config/.nucleodti-terminal`).
    pub fn new() -> Result<Self, String> {
        let base_dir = dirs::config_dir()
            .or_else(|| dirs::home_dir().map(|h| h.join(".config")))
            .ok_or_else(|| "Nao foi possivel localizar o diretorio de dados do usuario.".to_string())?;
        Self::with_dir(base_dir.join(CONFIG_FOLDER_NAME))
    }

    pub fn with_dir(config_dir: PathBuf) -> Result<Self, String> {
        fs::create_dir_all(&config_dir).map_err(|e| {
            format!(
                "Falha ao criar diretorio de configuracoes '{}': {}",
                config_dir.display(),
                e
            )
        })?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&config_dir, fs::Permissions::from_mode(0o700));
        }

        Ok(Self {
            config_dir,
            lock: Mutex::new(()),
        })
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    pub fn list_hosts(&self) -> Result<Vec<Host>, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar armazenamento local.")?;
        self.read_hosts_unlocked()
    }

    pub fn save_host(&self, input: HostInput) -> Result<Host, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar armazenamento local.")?;
        let host = sanitize_host_input(input)?;
        let mut hosts = self.read_hosts_unlocked()?;

        if let Some(existing) = hosts.iter_mut().find(|h| h.id == host.id) {
            *existing = host.clone();
        } else {
            hosts.push(host.clone());
        }

        self.write_json_atomic(HOSTS_FILE, &hosts)?;
        Ok(host)
    }

    pub fn delete_host(&self, host_id: &str) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar armazenamento local.")?;
        let mut hosts = self.read_hosts_unlocked()?;
        let before = hosts.len();
        hosts.retain(|h| h.id != host_id);

        if hosts.len() != before {
            self.write_json_atomic(HOSTS_FILE, &hosts)?;
        }
        Ok(())
    }

    pub fn list_macros(&self) -> Result<Vec<MacroItem>, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar macros locais.")?;
        self.read_or_seed_macros_unlocked()
    }

    pub fn save_macro(&self, input: MacroInput) -> Result<MacroItem, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao salvar macro.")?;
        let item = sanitize_macro_input(input)?;
        let mut macros = self.read_macros_unlocked()?;

        if let Some(existing) = macros.iter_mut().find(|m| m.id == item.id) {
            *existing = item.clone();
        } else {
            macros.push(item.clone());
        }

        self.write_json_atomic(MACROS_FILE, &macros)?;
        Ok(item)
    }

    pub fn delete_macro(&self, macro_id: &str) -> Result<(), String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao excluir macro.")?;
        let mut macros = self.read_macros_unlocked()?;
        let before = macros.len();
        macros.retain(|m| m.id != macro_id);
        if macros.len() != before {
            self.write_json_atomic(MACROS_FILE, &macros)?;
        }
        Ok(())
    }

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar configuracoes.")?;
        self.read_settings_unlocked()
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<AppSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao salvar configuracoes.")?;
        let clean = settings.sanitized();
        self.write_json_atomic(SETTINGS_FILE, &clean)?;
        Ok(clean)
    }

    /// Atomically persists a rotated active API key index for a provider after failover.
    pub fn update_provider_active_key(
        &self,
        provider: &str,
        new_index: usize,
    ) -> Result<AppSettings, String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Falha ao atualizar indice da chave de IA.")?;
        let mut settings = self.read_settings_unlocked()?;
        let cfg = settings.ai.provider_config_mut(provider);
        if !cfg.api_keys.is_empty() {
            cfg.active_key_index = new_index % cfg.api_keys.len();
        } else {
            cfg.active_key_index = 0;
        }
        let clean = settings.sanitized();
        self.write_json_atomic(SETTINGS_FILE, &clean)?;
        Ok(clean)
    }

    /// Replaces hosts, macros, and settings atomically (used by Backup Replace import).
    pub fn replace_all_data(
        &self,
        hosts: Vec<Host>,
        macros: Vec<MacroItem>,
        settings: AppSettings,
    ) -> Result<(usize, usize), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Falha ao acessar armazenamento local.")?;

        let clean_hosts = sanitize_hosts_list(hosts)?;
        let clean_macros = sanitize_macros_list(macros)?;
        let clean_settings = settings.sanitized();

        self.write_json_atomic(HOSTS_FILE, &clean_hosts)?;
        self.write_json_atomic(MACROS_FILE, &clean_macros)?;
        self.write_json_atomic(SETTINGS_FILE, &clean_settings)?;

        Ok((clean_hosts.len(), clean_macros.len()))
    }

    /// Merges imported hosts, macros, and settings into existing local data (Backup Merge import).
    pub fn merge_all_data(
        &self,
        imported_hosts: Vec<Host>,
        imported_macros: Vec<MacroItem>,
        imported_settings: AppSettings,
    ) -> Result<(usize, usize), String> {
        let _guard = self
            .lock
            .lock()
            .map_err(|_| "Falha ao acessar armazenamento local.")?;

        let mut hosts = self.read_hosts_unlocked()?;
        for incoming in sanitize_hosts_list(imported_hosts)? {
            if let Some(existing) = hosts.iter_mut().find(|h| h.id == incoming.id) {
                *existing = incoming;
            } else {
                hosts.push(incoming);
            }
        }

        let mut macros = self.read_or_seed_macros_unlocked()?;
        for incoming in sanitize_macros_list(imported_macros)? {
            if let Some(existing) = macros.iter_mut().find(|m| m.id == incoming.id) {
                *existing = incoming;
            } else if !macros.iter().any(|m| {
                m.title.eq_ignore_ascii_case(&incoming.title) && m.command == incoming.command
            }) {
                macros.push(incoming);
            }
        }

        let mut current_settings = self.read_settings_unlocked()?;
        let incoming_clean = imported_settings.sanitized();

        current_settings.font_size = incoming_clean.font_size;
        current_settings.cursor_style = incoming_clean.cursor_style;
        current_settings.cursor_blink = incoming_clean.cursor_blink;
        current_settings.scrollback = incoming_clean.scrollback;
        current_settings.connect_timeout_secs = incoming_clean.connect_timeout_secs;

        current_settings.ai.provider = incoming_clean.ai.provider;
        current_settings.ai.max_iterations = incoming_clean.ai.max_iterations;
        current_settings.ai.chat_position = incoming_clean.ai.chat_position;
        current_settings.ai.auto_fallback = incoming_clean.ai.auto_fallback;
        current_settings.ai.system_prompt = incoming_clean.ai.system_prompt;
        current_settings.ai.require_destructive_confirmation =
            incoming_clean.ai.require_destructive_confirmation;
        current_settings.ai.default_read_only_mode = incoming_clean.ai.default_read_only_mode;
        current_settings.ai.openrouter_auto_free = incoming_clean.ai.openrouter_auto_free;
        current_settings.ai.show_ai_command_cards = incoming_clean.ai.show_ai_command_cards;
        current_settings.ai.auto_continue_until_done = incoming_clean.ai.auto_continue_until_done;
        current_settings.ai.openrouter.model = incoming_clean.ai.openrouter.model;
        current_settings.ai.gemini.model = incoming_clean.ai.gemini.model;

        for key in incoming_clean.ai.openrouter.api_keys {
            if !current_settings.ai.openrouter.api_keys.contains(&key) {
                current_settings.ai.openrouter.api_keys.push(key);
            }
        }
        for key in incoming_clean.ai.gemini.api_keys {
            if !current_settings.ai.gemini.api_keys.contains(&key) {
                current_settings.ai.gemini.api_keys.push(key);
            }
        }

        let merged_settings = current_settings.sanitized();

        self.write_json_atomic(HOSTS_FILE, &hosts)?;
        self.write_json_atomic(MACROS_FILE, &macros)?;
        self.write_json_atomic(SETTINGS_FILE, &merged_settings)?;

        Ok((hosts.len(), macros.len()))
    }

    fn read_settings_unlocked(&self) -> Result<AppSettings, String> {
        let path = self.config_dir.join(SETTINGS_FILE);
        if !path.exists() {
            return Ok(AppSettings::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Falha ao ler '{}': {}", path.display(), e))?;
        let parsed: AppSettings = serde_json::from_str(&raw).unwrap_or_default();
        Ok(parsed.sanitized())
    }

    fn read_hosts_unlocked(&self) -> Result<Vec<Host>, String> {
        let path = self.config_dir.join(HOSTS_FILE);
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Falha ao ler '{}': {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str::<Vec<Host>>(&raw)
            .map_err(|e| format!("Arquivo de hosts invalido ('{}'): {}", path.display(), e))
    }

    fn read_macros_unlocked(&self) -> Result<Vec<MacroItem>, String> {
        let path = self.config_dir.join(MACROS_FILE);
        if !path.exists() {
            return Ok(Vec::new());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Falha ao ler '{}': {}", path.display(), e))?;
        if raw.trim().is_empty() {
            return Ok(Vec::new());
        }
        serde_json::from_str::<Vec<MacroItem>>(&raw)
            .map_err(|e| format!("Arquivo de macros invalido ('{}'): {}", path.display(), e))
    }

    fn read_or_seed_macros_unlocked(&self) -> Result<Vec<MacroItem>, String> {
        let path = self.config_dir.join(MACROS_FILE);
        if !path.exists() {
            let seeded = default_macros();
            self.write_json_atomic(MACROS_FILE, &seeded)?;
            return Ok(seeded);
        }
        let macros = self.read_macros_unlocked()?;
        if macros.is_empty() {
            let seeded = default_macros();
            self.write_json_atomic(MACROS_FILE, &seeded)?;
            return Ok(seeded);
        }
        Ok(macros)
    }

    fn write_json_atomic<T: serde::Serialize>(&self, file_name: &str, value: &T) -> Result<(), String> {
        let target = self.config_dir.join(file_name);
        let tmp = self.config_dir.join(format!("{file_name}.tmp"));

        let content = serde_json::to_string_pretty(value)
            .map_err(|e| format!("Falha ao serializar JSON: {}", e))?;

        fs::write(&tmp, &content)
            .map_err(|e| format!("Falha ao gravar arquivo temporario '{}': {}", tmp.display(), e))?;

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
        }

        if cfg!(windows) && target.exists() {
            let _ = fs::remove_file(&target);
        }

        fs::rename(&tmp, &target).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Falha ao salvar '{}': {}", target.display(), e)
        })
    }
}

pub fn sanitize_host_input(input: HostInput) -> Result<Host, String> {
    let name = input.name.trim().to_string();
    if name.is_empty() {
        return Err("O nome do host e obrigatorio.".to_string());
    }

    let addresses: Vec<String> = input
        .addresses
        .into_iter()
        .map(|a| a.trim().to_string())
        .filter(|a| !a.is_empty())
        .collect();

    if addresses.is_empty() {
        return Err("Informe ao menos um IP ou hostname valido.".to_string());
    }

    let port = if input.port == 0 { 22 } else { input.port };
    let username = input.username.trim().to_string();
    if username.is_empty() {
        return Err("O usuario SSH e obrigatorio.".to_string());
    }

    let os = if ALLOWED_OS_OPTIONS.contains(&input.os.as_str()) {
        input.os
    } else {
        "Auto / Generico".to_string()
    };

    let group = {
        let trimmed = input.group.trim();
        if trimmed.is_empty() {
            "Geral".to_string()
        } else {
            trimmed.to_string()
        }
    };

    let mut tags: Vec<String> = Vec::new();
    for raw_tag in input.tags {
        let clean = raw_tag.trim().to_string();
        if !clean.is_empty() && !tags.iter().any(|t| t.eq_ignore_ascii_case(&clean)) {
            tags.push(clean);
        }
    }

    let color = {
        let trimmed = input.color.trim();
        if trimmed.starts_with('#') && (trimmed.len() == 7 || trimmed.len() == 4) {
            trimmed.to_string()
        } else {
            "#3B82F6".to_string()
        }
    };

    let port_knocking: Vec<PortKnockRule> = input
        .port_knocking
        .into_iter()
        .filter(|rule| rule.port > 0)
        .map(|rule| {
            let protocol = if rule.protocol.trim().eq_ignore_ascii_case("udp") {
                "udp".to_string()
            } else {
                "tcp".to_string()
            };
            PortKnockRule {
                protocol,
                port: rule.port,
            }
        })
        .collect();

    let knock_delay_ms = if input.knock_delay_ms == 0 {
        DEFAULT_KNOCK_DELAY_MS
    } else {
        input.knock_delay_ms.clamp(20, 2000)
    };

    let id = input
        .id
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    Ok(Host {
        id,
        name,
        addresses,
        port,
        username,
        password: input.password,
        os,
        group,
        tags,
        color,
        port_knocking,
        knock_delay_ms,
    })
}

pub fn sanitize_macro_input(input: MacroInput) -> Result<MacroItem, String> {
    let title = input.title.trim().to_string();
    if title.is_empty() {
        return Err("O titulo da macro e obrigatorio.".to_string());
    }

    let command = input.command.trim().to_string();
    if command.is_empty() {
        return Err("O comando da macro e obrigatorio.".to_string());
    }

    let category = {
        let trimmed = input.category.trim();
        if trimmed.is_empty() {
            "Geral".to_string()
        } else {
            trimmed.to_string()
        }
    };

    let description = input.description.trim().to_string();
    let id = input
        .id
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| Uuid::new_v4().to_string());

    Ok(MacroItem {
        id,
        title,
        category,
        command,
        description,
    })
}

fn sanitize_hosts_list(hosts: Vec<Host>) -> Result<Vec<Host>, String> {
    let mut out = Vec::with_capacity(hosts.len());
    for h in hosts {
        out.push(sanitize_host_input(HostInput {
            id: Some(h.id),
            name: h.name,
            addresses: h.addresses,
            port: h.port,
            username: h.username,
            password: h.password,
            os: h.os,
            group: h.group,
            tags: h.tags,
            color: h.color,
            port_knocking: h.port_knocking,
            knock_delay_ms: h.knock_delay_ms,
        })?);
    }
    Ok(out)
}

fn sanitize_macros_list(macros: Vec<MacroItem>) -> Result<Vec<MacroItem>, String> {
    let mut out = Vec::with_capacity(macros.len());
    for m in macros {
        out.push(sanitize_macro_input(MacroInput {
            id: Some(m.id),
            title: m.title,
            category: m.category,
            command: m.command,
            description: m.description,
        })?);
    }
    Ok(out)
}

fn default_macros() -> Vec<MacroItem> {
    vec![
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Uso de Disco (df -hT)".to_string(),
            category: "Linux".to_string(),
            command: "df -hT".to_string(),
            description: "Mostra espaco ocupado, disponivel e tipo de sistema de arquivos.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Memoria e Top Processos".to_string(),
            category: "Linux".to_string(),
            command: "free -h && ps aux --sort=-%mem | head -n 10".to_string(),
            description: "Resumo de memoria RAM e processos com maior consumo.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Interfaces e IPs".to_string(),
            category: "Linux".to_string(),
            command: "ip -brief addr".to_string(),
            description: "Lista resumida das interfaces de rede e seus enderecos IP.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Recursos do Sistema".to_string(),
            category: "MikroTik".to_string(),
            command: "/system resource print".to_string(),
            description: "Exibe CPU, memoria, uptime e versao do RouterOS.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Tabela de Rotas".to_string(),
            category: "MikroTik".to_string(),
            command: "/ip route print".to_string(),
            description: "Mostra rotas estaticas e dinamicas ativas no MikroTik.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Status do Sistema".to_string(),
            category: "Fortinet".to_string(),
            command: "get system status".to_string(),
            description: "Informacoes de versao FortiOS, serial, licenca e hostname.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Performance e Sessoes".to_string(),
            category: "Fortinet".to_string(),
            command: "get system performance status".to_string(),
            description: "Consumo de CPU, memoria e total de sessoes simultaneas.".to_string(),
        },
        MacroItem {
            id: Uuid::new_v4().to_string(),
            title: "Portas em Escuta".to_string(),
            category: "Diagnostico".to_string(),
            command: "ss -tulpn".to_string(),
            description: "Lista sockets TCP/UDP abertos e servicos associados.".to_string(),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::AiSettings;

    fn temp_storage(label: &str) -> (Storage, PathBuf) {
        let dir = std::env::temp_dir().join(format!(
            "nucleodti-terminal-test-{}-{}",
            label,
            Uuid::new_v4()
        ));
        let storage = Storage::with_dir(dir.clone()).expect("failed to create temp storage");
        (storage, dir)
    }

    #[test]
    fn host_crud_and_port_knocking_validation() {
        let (storage, dir) = temp_storage("hosts");

        assert!(storage.list_hosts().unwrap().is_empty());

        let saved = storage
            .save_host(HostInput {
                id: None,
                name: "  Core Router  ".to_string(),
                addresses: vec![" 10.0.0.1 ".to_string(), "".to_string(), "10.0.0.2".to_string()],
                port: 2222,
                username: "admin".to_string(),
                password: "secret".to_string(),
                os: "MikroTik RouterOS".to_string(),
                group: "Core".to_string(),
                tags: vec!["bgp".to_string(), "BGP".to_string(), "prod".to_string()],
                color: "#EF4444".to_string(),
                port_knocking: vec![
                    PortKnockRule {
                        protocol: "UDP".to_string(),
                        port: 7000,
                    },
                    PortKnockRule {
                        protocol: "tcp".to_string(),
                        port: 0,
                    },
                    PortKnockRule {
                        protocol: "other".to_string(),
                        port: 8000,
                    },
                ],
                knock_delay_ms: 5,
            })
            .unwrap();

        assert_eq!(saved.name, "Core Router");
        assert_eq!(saved.addresses, vec!["10.0.0.1", "10.0.0.2"]);
        assert_eq!(saved.tags, vec!["bgp", "prod"]);
        assert_eq!(saved.port_knocking.len(), 2);
        assert_eq!(saved.port_knocking[0].protocol, "udp");
        assert_eq!(saved.port_knocking[0].port, 7000);
        assert_eq!(saved.port_knocking[1].protocol, "tcp");
        assert_eq!(saved.port_knocking[1].port, 8000);
        assert_eq!(saved.knock_delay_ms, 20);

        let updated = storage
            .save_host(HostInput {
                id: Some(saved.id.clone()),
                name: "Core Router SP".to_string(),
                addresses: vec!["10.0.0.1".to_string()],
                port: 0,
                username: "admin".to_string(),
                password: "secret".to_string(),
                os: "InvalidOS".to_string(),
                group: "".to_string(),
                tags: vec![],
                color: "invalid".to_string(),
                port_knocking: vec![],
                knock_delay_ms: 0,
            })
            .unwrap();

        assert_eq!(updated.id, saved.id);
        assert_eq!(updated.port, 22);
        assert_eq!(updated.os, "Auto / Generico");
        assert_eq!(updated.group, "Geral");
        assert_eq!(updated.color, "#3B82F6");
        assert!(updated.port_knocking.is_empty());
        assert_eq!(updated.knock_delay_ms, DEFAULT_KNOCK_DELAY_MS);

        storage.delete_host(&saved.id).unwrap();
        assert!(storage.list_hosts().unwrap().is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn macros_seeding_and_crud() {
        let (storage, dir) = temp_storage("macros");

        let seeded = storage.list_macros().unwrap();
        assert!(seeded.len() >= 6);
        assert!(seeded.iter().any(|m| m.category == "Linux"));
        assert!(seeded.iter().any(|m| m.category == "MikroTik"));
        assert!(seeded.iter().any(|m| m.category == "Fortinet"));

        let created = storage
            .save_macro(MacroInput {
                id: None,
                title: "Uptime".to_string(),
                category: "Diagnostico".to_string(),
                command: "uptime".to_string(),
                description: "Mostra tempo ligado".to_string(),
            })
            .unwrap();

        let after_create = storage.list_macros().unwrap();
        assert_eq!(after_create.len(), seeded.len() + 1);

        storage.delete_macro(&created.id).unwrap();
        assert_eq!(storage.list_macros().unwrap().len(), seeded.len());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_sanitization_and_roundtrip() {
        let (storage, dir) = temp_storage("settings");

        let defaults = storage.get_settings().unwrap();
        assert_eq!(defaults, AppSettings::default());

        let mut custom_ai = AiSettings::default();
        custom_ai.provider = "invalid".to_string();
        custom_ai.max_iterations = 99;
        custom_ai.chat_position = "left".to_string();
        custom_ai.openrouter.api_keys = vec![" key1 ".to_string(), "".to_string(), "key1".to_string(), "key2".to_string()];
        custom_ai.openrouter.active_key_index = 9;

        let saved = storage
            .save_settings(AppSettings {
                font_size: 99,
                cursor_style: "weird".to_string(),
                cursor_blink: false,
                scrollback: 100,
                connect_timeout_secs: 1,
                ai: custom_ai,
            })
            .unwrap();

        assert_eq!(saved.font_size, 28);
        assert_eq!(saved.cursor_style, "bar");
        assert!(!saved.cursor_blink);
        assert_eq!(saved.scrollback, 500);
        assert_eq!(saved.connect_timeout_secs, 5);
        assert_eq!(saved.ai.provider, "openrouter");
        assert_eq!(saved.ai.max_iterations, 20);
        assert_eq!(saved.ai.chat_position, "right");
        assert_eq!(saved.ai.openrouter.api_keys, vec!["key1", "key2"]);
        assert_eq!(saved.ai.openrouter.active_key_index, 0);

        let rotated = storage.update_provider_active_key("openrouter", 1).unwrap();
        assert_eq!(rotated.ai.openrouter.active_key_index, 1);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn legacy_settings_json_without_prompt_and_security_fields_loads_defaults() {
        let (storage, dir) = temp_storage("legacy-settings");

        // Simulates an existing settings.json saved before adding systemPrompt,
        // requireDestructiveConfirmation, and defaultReadOnlyMode
        let old_json = r#"{
          "fontSize": 15,
          "cursorStyle": "block",
          "cursorBlink": false,
          "scrollback": 8000,
          "connectTimeoutSecs": 20,
          "ai": {
            "provider": "gemini",
            "openrouter": {
              "apiKeys": ["sk-or-legacy"],
              "activeKeyIndex": 0,
              "model": "openai/gpt-4o-mini"
            },
            "gemini": {
              "apiKeys": ["AIza-legacy"],
              "activeKeyIndex": 0,
              "model": "gemini-2.5-flash"
            },
            "maxIterations": 8,
            "chatPosition": "bottom",
            "autoFallback": true
          }
        }"#;

        fs::write(dir.join(SETTINGS_FILE), old_json).unwrap();

        let loaded = storage.get_settings().unwrap();
        assert_eq!(loaded.font_size, 15);
        assert_eq!(loaded.cursor_style, "block");
        assert_eq!(loaded.ai.provider, "gemini");
        assert_eq!(loaded.ai.gemini.api_keys, vec!["AIza-legacy"]);
        assert_eq!(loaded.ai.chat_position, "bottom");
        assert_eq!(loaded.ai.system_prompt, crate::models::DEFAULT_AI_SYSTEM_PROMPT);
        assert!(loaded.ai.require_destructive_confirmation);
        assert!(!loaded.ai.default_read_only_mode);
        assert!(!loaded.ai.openrouter_auto_free);
        assert!(!loaded.ai.show_ai_command_cards);
        assert!(loaded.ai.auto_continue_until_done);

        // Also verify a JSON containing prompt/security fields but missing openrouterAutoFree, showAiCommandCards & autoContinueUntilDone
        let without_autofree_json = r#"{
          "fontSize": 14,
          "cursorStyle": "bar",
          "cursorBlink": true,
          "scrollback": 5000,
          "connectTimeoutSecs": 15,
          "ai": {
            "provider": "openrouter",
            "openrouter": {
              "apiKeys": ["sk-or-v4"],
              "activeKeyIndex": 0,
              "model": "openai/gpt-4o-mini"
            },
            "gemini": {
              "apiKeys": [],
              "activeKeyIndex": 0,
              "model": "gemini-2.5-flash"
            },
            "maxIterations": 6,
            "chatPosition": "right",
            "autoFallback": true,
            "systemPrompt": "Prompt personalizado",
            "requireDestructiveConfirmation": false,
            "defaultReadOnlyMode": true
          }
        }"#;
        fs::write(dir.join(SETTINGS_FILE), without_autofree_json).unwrap();
        let loaded_v4 = storage.get_settings().unwrap();
        assert_eq!(loaded_v4.ai.system_prompt, "Prompt personalizado");
        assert!(!loaded_v4.ai.require_destructive_confirmation);
        assert!(loaded_v4.ai.default_read_only_mode);
        assert!(!loaded_v4.ai.openrouter_auto_free);
        assert!(!loaded_v4.ai.show_ai_command_cards);
        assert!(loaded_v4.ai.auto_continue_until_done);

        // Also verify snake_case alias compatibility for show_ai_command_cards and auto_continue_until_done
        let snake_alias_json = r#"{
          "fontSize": 14,
          "cursorStyle": "bar",
          "cursorBlink": true,
          "scrollback": 5000,
          "connectTimeoutSecs": 15,
          "ai": {
            "show_ai_command_cards": true,
            "auto_continue_until_done": false
          }
        }"#;
        fs::write(dir.join(SETTINGS_FILE), snake_alias_json).unwrap();
        let loaded_snake = storage.get_settings().unwrap();
        assert!(loaded_snake.ai.show_ai_command_cards);
        assert!(!loaded_snake.ai.auto_continue_until_done);

        // Also verify explicit camelCase false roundtrip
        let camel_false_json = r#"{
          "fontSize": 14,
          "cursorStyle": "bar",
          "cursorBlink": true,
          "scrollback": 5000,
          "connectTimeoutSecs": 15,
          "ai": {
            "autoContinueUntilDone": false
          }
        }"#;
        fs::write(dir.join(SETTINGS_FILE), camel_false_json).unwrap();
        let loaded_camel = storage.get_settings().unwrap();
        assert!(!loaded_camel.ai.auto_continue_until_done);

        // Also verify an even older settings.json with no "ai" object at all
        let ancient_json = r#"{
          "fontSize": 13,
          "cursorStyle": "bar",
          "cursorBlink": true,
          "scrollback": 5000,
          "connectTimeoutSecs": 15
        }"#;
        fs::write(dir.join(SETTINGS_FILE), ancient_json).unwrap();
        let loaded_ancient = storage.get_settings().unwrap();
        assert_eq!(loaded_ancient.ai.system_prompt, crate::models::DEFAULT_AI_SYSTEM_PROMPT);
        assert!(loaded_ancient.ai.require_destructive_confirmation);
        assert!(!loaded_ancient.ai.default_read_only_mode);
        assert!(!loaded_ancient.ai.openrouter_auto_free);
        assert!(!loaded_ancient.ai.show_ai_command_cards);
        assert!(loaded_ancient.ai.auto_continue_until_done);

        let _ = fs::remove_dir_all(dir);
    }
}
