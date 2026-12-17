use std::path::Path;

use russh_sftp::client::SftpSession;
use tokio::fs::File as LocalFile;
use tokio::io::AsyncWriteExt;

use crate::models::{SftpDirListing, SftpEntry};

pub async fn list_dir(sftp: &SftpSession, path: Option<String>) -> Result<SftpDirListing, String> {
    let requested = path
        .map(|p| p.trim().to_string())
        .filter(|p| !p.is_empty())
        .unwrap_or_else(|| ".".to_string());

    let canonical: String = sftp
        .canonicalize(requested.clone())
        .await
        .map(|s| s.to_string())
        .unwrap_or(requested);

    let read_dir = sftp
        .read_dir(canonical.clone())
        .await
        .map_err(|e| format!("Falha ao listar diretorio '{}': {}", canonical, e))?;

    let mut entries: Vec<SftpEntry> = Vec::new();
    for entry in read_dir {
        let name = entry.file_name().to_string();
        if name == "." || name == ".." {
            continue;
        }
        let full_path = join_remote_path(&canonical, &name);
        let meta = entry.metadata();
        let file_type = entry.file_type();
        let is_symlink = file_type.is_symlink();
        let is_dir = if is_symlink {
            sftp.metadata(full_path.clone())
                .await
                .map(|m| m.is_dir())
                .unwrap_or(false)
        } else {
            file_type.is_dir()
        };

        entries.push(SftpEntry {
            name,
            path: full_path,
            is_dir,
            is_symlink,
            size: meta.len(),
            modified: meta.mtime.map(|m| m as u64),
            permissions: format_permissions(meta.permissions.unwrap_or(0)),
        });
    }

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent = compute_parent_path(&canonical);

    Ok(SftpDirListing {
        path: canonical,
        parent,
        entries,
    })
}

pub async fn upload_file(
    sftp: &SftpSession,
    local_path: &str,
    remote_dir: &str,
) -> Result<String, String> {
    let local = Path::new(local_path);
    let file_name = local
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|n| !n.is_empty())
        .ok_or_else(|| "Nome de arquivo local invalido.".to_string())?;

    let remote_path = join_remote_path(remote_dir, file_name);

    let mut local_file = LocalFile::open(local)
        .await
        .map_err(|e| format!("Falha ao abrir arquivo local '{}': {}", local_path, e))?;

    let mut remote_file = sftp
        .create(remote_path.clone())
        .await
        .map_err(|e| format!("Falha ao criar arquivo remoto '{}': {}", remote_path, e))?;

    tokio::io::copy(&mut local_file, &mut remote_file)
        .await
        .map_err(|e| format!("Falha durante upload para '{}': {}", remote_path, e))?;

    remote_file
        .shutdown()
        .await
        .map_err(|e| format!("Falha ao finalizar upload '{}': {}", remote_path, e))?;

    Ok(remote_path)
}

pub async fn download_file(
    sftp: &SftpSession,
    remote_path: &str,
    local_path: &str,
) -> Result<u64, String> {
    let mut remote_file = sftp
        .open(remote_path.to_string())
        .await
        .map_err(|e| format!("Falha ao abrir arquivo remoto '{}': {}", remote_path, e))?;

    let mut local_file = LocalFile::create(local_path)
        .await
        .map_err(|e| format!("Falha ao criar arquivo local '{}': {}", local_path, e))?;

    let bytes = tokio::io::copy(&mut remote_file, &mut local_file)
        .await
        .map_err(|e| format!("Falha durante download de '{}': {}", remote_path, e))?;

    local_file
        .flush()
        .await
        .map_err(|e| format!("Falha ao gravar arquivo local '{}': {}", local_path, e))?;

    Ok(bytes)
}

pub async fn create_dir(sftp: &SftpSession, path: &str) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err("Caminho da pasta invalido.".to_string());
    }
    sftp.create_dir(trimmed.to_string())
        .await
        .map_err(|e| format!("Falha ao criar pasta '{}': {}", trimmed, e))
}

pub async fn rename(sftp: &SftpSession, old_path: &str, new_path: &str) -> Result<(), String> {
    let old_trimmed = old_path.trim();
    let new_trimmed = new_path.trim();
    if old_trimmed.is_empty() || new_trimmed.is_empty() {
        return Err("Informe caminhos validos para renomear.".to_string());
    }
    sftp.rename(old_trimmed.to_string(), new_trimmed.to_string())
        .await
        .map_err(|e| format!("Falha ao renomear '{}' para '{}': {}", old_trimmed, new_trimmed, e))
}

pub async fn delete(sftp: &SftpSession, path: &str, is_dir: bool) -> Result<(), String> {
    let trimmed = path.trim();
    if trimmed.is_empty() || trimmed == "/" {
        return Err("Nao e permitido excluir a raiz do sistema.".to_string());
    }

    if !is_dir {
        return sftp
            .remove_file(trimmed.to_string())
            .await
            .map_err(|e| format!("Falha ao excluir arquivo '{}': {}", trimmed, e));
    }

    // Fast path for empty directory
    if sftp.remove_dir(trimmed.to_string()).await.is_ok() {
        return Ok(());
    }

    // Iterative recursive removal for non-empty directories confirmed by user
    let mut dirs_to_visit: Vec<String> = vec![trimmed.to_string()];
    let mut dirs_to_remove: Vec<String> = Vec::new();

    while let Some(dir_path) = dirs_to_visit.pop() {
        let listing = sftp
            .read_dir(dir_path.clone())
            .await
            .map_err(|e| format!("Falha ao ler pasta '{}' para exclusao: {}", dir_path, e))?;

        for entry in listing {
            let name = entry.file_name().to_string();
            if name == "." || name == ".." {
                continue;
            }
            let child_path = join_remote_path(&dir_path, &name);
            let ft = entry.file_type();
            if ft.is_dir() && !ft.is_symlink() {
                dirs_to_visit.push(child_path);
            } else {
                sftp.remove_file(child_path.clone())
                    .await
                    .map_err(|e| format!("Falha ao excluir '{}': {}", child_path, e))?;
            }
        }
        dirs_to_remove.push(dir_path);
    }

    for dir_path in dirs_to_remove.into_iter().rev() {
        sftp.remove_dir(dir_path.clone())
            .await
            .map_err(|e| format!("Falha ao excluir pasta '{}': {}", dir_path, e))?;
    }

    Ok(())
}

pub fn join_remote_path(base: &str, name: &str) -> String {
    let clean_name = name.trim_start_matches('/');
    if base.is_empty() || base == "/" {
        format!("/{}", clean_name)
    } else if base.ends_with('/') {
        format!("{}{}", base, clean_name)
    } else {
        format!("{}/{}", base, clean_name)
    }
}

pub fn compute_parent_path(path: &str) -> Option<String> {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() {
        return None;
    }
    match trimmed.rfind('/') {
        Some(0) => Some("/".to_string()),
        Some(idx) => Some(trimmed[..idx].to_string()),
        None => None,
    }
}

fn format_permissions(mode: u32) -> String {
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    bits.iter()
        .map(|(mask, ch)| if mode & mask != 0 { *ch } else { '-' })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_path_helpers_work() {
        assert_eq!(join_remote_path("/", "etc"), "/etc");
        assert_eq!(join_remote_path("/home/admin", "test.txt"), "/home/admin/test.txt");
        assert_eq!(join_remote_path("/var/log/", "syslog"), "/var/log/syslog");

        assert_eq!(compute_parent_path("/"), None);
        assert_eq!(compute_parent_path("/home"), Some("/".to_string()));
        assert_eq!(compute_parent_path("/home/admin"), Some("/home".to_string()));
        assert_eq!(compute_parent_path("/home/admin/"), Some("/home".to_string()));

        assert_eq!(format_permissions(0o100755), "rwxr-xr-x");
        assert_eq!(format_permissions(0o100644), "rw-r--r--");
    }
}
