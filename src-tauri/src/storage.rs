use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use uuid::Uuid;

use crate::models::{AppSettings, Host, HostInput, ALLOWED_OS_OPTIONS};

const CONFIG_FOLDER_NAME: &str = ".nucleodti-terminal";
const HOSTS_FILE: &str = "hosts.json";
const SETTINGS_FILE: &str = "settings.json";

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

        let mut hosts = self.read_hosts_unlocked()?;

        let id = input
            .id
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
            .unwrap_or_else(|| Uuid::new_v4().to_string());

        let host = Host {
            id: id.clone(),
            name,
            addresses,
            port,
            username,
            password: input.password,
            os,
            group,
            tags,
            color,
        };

        if let Some(existing) = hosts.iter_mut().find(|h| h.id == id) {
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

    pub fn get_settings(&self) -> Result<AppSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao acessar configuracoes.")?;
        let path = self.config_dir.join(SETTINGS_FILE);
        if !path.exists() {
            return Ok(AppSettings::default());
        }
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Falha ao ler '{}': {}", path.display(), e))?;
        let parsed: AppSettings = serde_json::from_str(&raw).unwrap_or_default();
        Ok(parsed.sanitized())
    }

    pub fn save_settings(&self, settings: AppSettings) -> Result<AppSettings, String> {
        let _guard = self.lock.lock().map_err(|_| "Falha ao salvar configuracoes.")?;
        let clean = settings.sanitized();
        self.write_json_atomic(SETTINGS_FILE, &clean)?;
        Ok(clean)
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

        // On Windows, fs::rename fails if the target file already exists.
        if cfg!(windows) && target.exists() {
            let _ = fs::remove_file(&target);
        }

        fs::rename(&tmp, &target).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Falha ao salvar '{}': {}", target.display(), e)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn host_crud_and_validation() {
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
            })
            .unwrap();

        assert_eq!(saved.name, "Core Router");
        assert_eq!(saved.addresses, vec!["10.0.0.1", "10.0.0.2"]);
        assert_eq!(saved.tags, vec!["bgp", "prod"]);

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
            })
            .unwrap();

        assert_eq!(updated.id, saved.id);
        assert_eq!(updated.port, 22);
        assert_eq!(updated.os, "Auto / Generico");
        assert_eq!(updated.group, "Geral");
        assert_eq!(updated.color, "#3B82F6");

        let list = storage.list_hosts().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].name, "Core Router SP");

        storage.delete_host(&saved.id).unwrap();
        assert!(storage.list_hosts().unwrap().is_empty());

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn settings_sanitization_and_roundtrip() {
        let (storage, dir) = temp_storage("settings");

        let defaults = storage.get_settings().unwrap();
        assert_eq!(defaults, AppSettings::default());

        let saved = storage
            .save_settings(AppSettings {
                font_size: 99,
                cursor_style: "weird".to_string(),
                cursor_blink: false,
                scrollback: 100,
                connect_timeout_secs: 1,
            })
            .unwrap();

        assert_eq!(saved.font_size, 28);
        assert_eq!(saved.cursor_style, "bar");
        assert!(!saved.cursor_blink);
        assert_eq!(saved.scrollback, 500);
        assert_eq!(saved.connect_timeout_secs, 5);

        let loaded = storage.get_settings().unwrap();
        assert_eq!(loaded, saved);

        let _ = fs::remove_dir_all(dir);
    }
}
