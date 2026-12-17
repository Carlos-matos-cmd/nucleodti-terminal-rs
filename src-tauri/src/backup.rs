use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::models::{BackupPayload, BackupPreview, BackupSummary};
use crate::storage::Storage;

pub const BACKUP_SCHEMA_VERSION: u32 = 1;
pub const BACKUP_APP_NAME: &str = "NucleoDTI Terminal";

pub fn export_backup(
    storage: &Storage,
    app_version: &str,
    target_path: &str,
) -> Result<BackupSummary, String> {
    let hosts = storage.list_hosts()?;
    let macros = storage.list_macros()?;
    let settings = storage.get_settings()?;

    let exported_at_epoch_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let payload = BackupPayload {
        schema_version: BACKUP_SCHEMA_VERSION,
        app: BACKUP_APP_NAME.to_string(),
        app_version: app_version.to_string(),
        exported_at_epoch_secs,
        hosts,
        macros,
        settings,
    };

    let json = serde_json::to_string_pretty(&payload)
        .map_err(|e| format!("Falha ao serializar backup JSON: {}", e))?;

    fs::write(target_path, json)
        .map_err(|e| format!("Falha ao gravar arquivo de backup '{}': {}", target_path, e))?;

    Ok(BackupSummary {
        path: target_path.to_string(),
        hosts_count: payload.hosts.len(),
        macros_count: payload.macros.len(),
    })
}

pub fn read_and_validate_backup(file_path: &str) -> Result<BackupPayload, String> {
    let raw = fs::read_to_string(file_path)
        .map_err(|e| format!("Nao foi possivel ler '{}': {}", file_path, e))?;

    let payload: BackupPayload = serde_json::from_str(&raw)
        .map_err(|e| format!("Arquivo JSON invalido ou incompatível: {}", e))?;

    if payload.schema_version != BACKUP_SCHEMA_VERSION {
        return Err(format!(
            "Versao de schema de backup nao suportada (recebida: {}, suportada: {}).",
            payload.schema_version, BACKUP_SCHEMA_VERSION
        ));
    }

    if payload.app != BACKUP_APP_NAME {
        return Err(format!(
            "Arquivo de backup nao pertence ao {} (encontrado: '{}').",
            BACKUP_APP_NAME, payload.app
        ));
    }

    for (idx, host) in payload.hosts.iter().enumerate() {
        if host.name.trim().is_empty() {
            return Err(format!("Host #{} sem nome valido no arquivo de backup.", idx + 1));
        }
        if !host.addresses.iter().any(|a| !a.trim().is_empty()) {
            return Err(format!(
                "Host '{}' sem endereco IP ou hostname valido no arquivo de backup.",
                host.name
            ));
        }
        if host.username.trim().is_empty() {
            return Err(format!(
                "Host '{}' sem usuario SSH no arquivo de backup.",
                host.name
            ));
        }
    }

    for (idx, item) in payload.macros.iter().enumerate() {
        if item.title.trim().is_empty() || item.command.trim().is_empty() {
            return Err(format!(
                "Macro #{} invalida (titulo ou comando vazio) no arquivo de backup.",
                idx + 1
            ));
        }
    }

    Ok(payload)
}

pub fn preview_backup(file_path: &str) -> Result<BackupPreview, String> {
    let payload = read_and_validate_backup(file_path)?;
    let has_ai_keys = !payload.settings.ai.openrouter.api_keys.is_empty()
        || !payload.settings.ai.gemini.api_keys.is_empty();

    Ok(BackupPreview {
        schema_version: payload.schema_version,
        app_version: payload.app_version,
        exported_at_epoch_secs: payload.exported_at_epoch_secs,
        hosts_count: payload.hosts.len(),
        macros_count: payload.macros.len(),
        has_ai_keys,
    })
}

pub fn import_backup(
    storage: &Storage,
    file_path: &str,
    mode: &str,
) -> Result<BackupSummary, String> {
    let payload = read_and_validate_backup(file_path)?;
    let (hosts_count, macros_count) = match mode {
        "replace" => storage.replace_all_data(payload.hosts, payload.macros, payload.settings)?,
        "merge" => storage.merge_all_data(payload.hosts, payload.macros, payload.settings)?,
        other => {
            return Err(format!(
                "Modo de importacao invalido '{}'. Use 'merge' ou 'replace'.",
                other
            ));
        }
    };

    Ok(BackupSummary {
        path: file_path.to_string(),
        hosts_count,
        macros_count,
    })
}

pub fn open_directory_in_os(dir: &Path) -> Result<(), String> {
    if !dir.exists() {
        fs::create_dir_all(dir)
            .map_err(|e| format!("Falha ao criar pasta '{}': {}", dir.display(), e))?;
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("explorer")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o Explorer: {}", e))?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(dir)
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o Finder: {}", e))?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(dir)
            .env_remove("LD_LIBRARY_PATH")
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o gerenciador de arquivos: {}", e))?;
    }

    Ok(())
}

pub fn open_external_url(url: &str) -> Result<(), String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return Err("Apenas links HTTP/HTTPS sao permitidos.".to_string());
    }

    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", trimmed])
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o navegador: {}", e))?;
    }

    #[cfg(target_os = "macos")]
    {
        Command::new("open")
            .arg(trimmed)
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o navegador: {}", e))?;
    }

    #[cfg(all(unix, not(target_os = "macos")))]
    {
        Command::new("xdg-open")
            .arg(trimmed)
            .env_remove("LD_LIBRARY_PATH")
            .spawn()
            .map_err(|e| format!("Nao foi possivel abrir o navegador: {}", e))?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{HostInput, MacroInput};
    use std::path::PathBuf;
    use uuid::Uuid;

    fn temp_dir(label: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "nucleodti-backup-test-{}-{}",
            label,
            Uuid::new_v4()
        ))
    }

    #[test]
    fn backup_export_validate_and_import_merge_and_replace() {
        let dir_a = temp_dir("src");
        let dir_b = temp_dir("dst");
        let backup_file = temp_dir("file").with_extension("json");

        let storage_a = Storage::with_dir(dir_a.clone()).unwrap();
        let host1 = storage_a
            .save_host(HostInput {
                id: None,
                name: "SRV-Prod-01".to_string(),
                addresses: vec!["10.10.1.10".to_string()],
                port: 22,
                username: "root".to_string(),
                password: "pw".to_string(),
                os: "Linux".to_string(),
                group: "Producao".to_string(),
                tags: vec!["prod".to_string()],
                color: "#2563EB".to_string(),
                port_knocking: vec![],
                knock_delay_ms: 150,
            })
            .unwrap();

        let _macro1 = storage_a
            .save_macro(MacroInput {
                id: None,
                title: "Check Nginx".to_string(),
                category: "Linux".to_string(),
                command: "systemctl status nginx".to_string(),
                description: "Status nginx".to_string(),
            })
            .unwrap();

        let mut settings_a = storage_a.get_settings().unwrap();
        settings_a.ai.gemini.api_keys = vec!["AIza-backup-key".to_string()];
        settings_a.ai.provider = "gemini".to_string();
        storage_a.save_settings(settings_a).unwrap();

        let summary = export_backup(&storage_a, "0.3.0", backup_file.to_str().unwrap()).unwrap();
        assert_eq!(summary.hosts_count, 1);
        assert!(summary.macros_count >= 1);

        let preview = preview_backup(backup_file.to_str().unwrap()).unwrap();
        assert_eq!(preview.schema_version, BACKUP_SCHEMA_VERSION);
        assert_eq!(preview.hosts_count, 1);
        assert!(preview.has_ai_keys);

        // Destination already has a different host & OpenRouter key -> Merge preserves both
        let storage_b = Storage::with_dir(dir_b.clone()).unwrap();
        storage_b
            .save_host(HostInput {
                id: None,
                name: "Firewall-Borda".to_string(),
                addresses: vec!["192.168.0.1".to_string()],
                port: 22,
                username: "admin".to_string(),
                password: "pw".to_string(),
                os: "FortiOS".to_string(),
                group: "Rede".to_string(),
                tags: vec![],
                color: "#EF4444".to_string(),
                port_knocking: vec![],
                knock_delay_ms: 150,
            })
            .unwrap();
        let mut settings_b = storage_b.get_settings().unwrap();
        settings_b.ai.openrouter.api_keys = vec!["sk-or-existing".to_string()];
        storage_b.save_settings(settings_b).unwrap();

        let merged = import_backup(&storage_b, backup_file.to_str().unwrap(), "merge").unwrap();
        assert_eq!(merged.hosts_count, 2);
        let merged_settings = storage_b.get_settings().unwrap();
        assert_eq!(merged_settings.ai.openrouter.api_keys, vec!["sk-or-existing"]);
        assert_eq!(merged_settings.ai.gemini.api_keys, vec!["AIza-backup-key"]);

        // Replace mode leaves only the exported host
        let replaced = import_backup(&storage_b, backup_file.to_str().unwrap(), "replace").unwrap();
        assert_eq!(replaced.hosts_count, 1);
        let after_replace = storage_b.list_hosts().unwrap();
        assert_eq!(after_replace.len(), 1);
        assert_eq!(after_replace[0].id, host1.id);

        let _ = fs::remove_dir_all(dir_a);
        let _ = fs::remove_dir_all(dir_b);
        let _ = fs::remove_file(backup_file);
    }

    #[test]
    fn backup_rejects_invalid_or_unknown_schema() {
        let bad_file = temp_dir("bad").with_extension("json");
        fs::write(&bad_file, r#"{"schemaVersion":99,"app":"OtherApp","appVersion":"1.0","exportedAtEpochSecs":0,"hosts":[],"macros":[],"settings":{}}"#).unwrap();

        let err = preview_backup(bad_file.to_str().unwrap()).unwrap_err();
        assert!(err.contains("schema") || err.contains("invalido"));

        let _ = fs::remove_file(bad_file);
    }
}
