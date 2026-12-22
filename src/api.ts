import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";

import type {
  AiChatEvent,
  AiChatRequest,
  AiPromptPreviewRequest,
  AppInfo,
  AppSettings,
  BackupPreview,
  BackupSummary,
  Host,
  HostInput,
  HostStatusResult,
  MacroInput,
  MacroItem,
  MultiExecHostResult,
  MultiExecRequest,
  ProviderModelInfo,
  SftpDirListing,
  SshConnectRequest,
  SshDataEvent,
  SshStatusEvent,
  UpdateInfo,
} from "./types";

const encoder = new TextEncoder();

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

export async function getAppInfo(): Promise<AppInfo> {
  if (!isTauriRuntime()) {
    return {
      name: "NucleoDTI Terminal",
      version: "0.1.0",
      configDir: "~/.config/.nucleodti-terminal",
      os: "linux",
      arch: "x86_64",
    };
  }
  const [info, dynamicVersion] = await Promise.all([
    invoke<AppInfo>("get_app_info"),
    getVersion().catch(() => null),
  ]);
  return {
    ...info,
    version: dynamicVersion || info.version,
  };
}

export async function listHosts(): Promise<Host[]> {
  return invoke<Host[]>("list_hosts");
}

export async function saveHost(host: HostInput): Promise<Host> {
  return invoke<Host>("save_host", { host });
}

export async function deleteHost(hostId: string): Promise<void> {
  return invoke<void>("delete_host", { hostId });
}

export async function checkHostsStatus(
  hostIds?: string[],
  timeoutMs = 1500,
): Promise<HostStatusResult[]> {
  return invoke<HostStatusResult[]>("check_hosts_status", {
    hostIds: hostIds && hostIds.length > 0 ? hostIds : null,
    timeoutMs,
  });
}

export async function listMacros(): Promise<MacroItem[]> {
  return invoke<MacroItem[]>("list_macros");
}

export async function saveMacro(item: MacroInput): Promise<MacroItem> {
  return invoke<MacroItem>("save_macro", { item });
}

export async function deleteMacro(macroId: string): Promise<void> {
  return invoke<void>("delete_macro", { macroId });
}

export async function getSettings(): Promise<AppSettings> {
  return invoke<AppSettings>("get_settings");
}

export async function saveSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>("save_settings", { settings });
}

export async function sshConnect(request: SshConnectRequest): Promise<void> {
  return invoke<void>("ssh_connect", { request });
}

export async function sshWriteText(sessionId: string, text: string): Promise<void> {
  const bytes = Array.from(encoder.encode(text));
  return invoke<void>("ssh_write", { sessionId, data: bytes });
}

export async function sshResize(sessionId: string, cols: number, rows: number): Promise<void> {
  return invoke<void>("ssh_resize", { sessionId, cols, rows });
}

export async function sshDisconnect(sessionId: string): Promise<void> {
  return invoke<void>("ssh_disconnect", { sessionId });
}

export async function sshDisconnectAll(): Promise<void> {
  if (!isTauriRuntime()) return;
  return invoke<void>("ssh_disconnect_all");
}

export async function sftpListDir(sessionId: string, path?: string): Promise<SftpDirListing> {
  return invoke<SftpDirListing>("sftp_list_dir", {
    sessionId,
    path: path ?? null,
  });
}

export async function sftpUploadFile(
  sessionId: string,
  localPath: string,
  remoteDir: string,
): Promise<string> {
  return invoke<string>("sftp_upload_file", {
    sessionId,
    localPath,
    remoteDir,
  });
}

export async function sftpDownloadFile(
  sessionId: string,
  remotePath: string,
  localPath: string,
): Promise<number> {
  return invoke<number>("sftp_download_file", {
    sessionId,
    remotePath,
    localPath,
  });
}

export async function sftpCreateDir(sessionId: string, path: string): Promise<void> {
  return invoke<void>("sftp_create_dir", { sessionId, path });
}

export async function sftpRename(
  sessionId: string,
  oldPath: string,
  newPath: string,
): Promise<void> {
  return invoke<void>("sftp_rename", { sessionId, oldPath, newPath });
}

export async function sftpDelete(
  sessionId: string,
  path: string,
  isDir: boolean,
): Promise<void> {
  return invoke<void>("sftp_delete", { sessionId, path, isDir });
}

export async function pickUploadFiles(): Promise<string[]> {
  if (!isTauriRuntime()) return [];
  const selected = await openDialog({
    multiple: true,
    directory: false,
    title: "Selecionar arquivo(s) para envio SFTP",
  });
  if (!selected) return [];
  return Array.isArray(selected) ? selected : [selected];
}

export async function pickDownloadDestination(defaultFileName: string): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const target = await saveDialog({
    title: "Salvar arquivo baixado via SFTP",
    defaultPath: defaultFileName,
  });
  return target ?? null;
}

export async function pickBackupExportPath(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const target = await saveDialog({
    title: "Exportar backup de dados (.json)",
    defaultPath: "nucleodti-terminal-backup.json",
    filters: [{ name: "Backup JSON", extensions: ["json"] }],
  });
  return target ?? null;
}

export async function pickBackupImportPath(): Promise<string | null> {
  if (!isTauriRuntime()) return null;
  const selected = await openDialog({
    multiple: false,
    directory: false,
    title: "Selecionar arquivo de backup (.json)",
    filters: [{ name: "Backup JSON", extensions: ["json"] }],
  });
  if (!selected) return null;
  return Array.isArray(selected) ? (selected[0] ?? null) : selected;
}

export async function exportBackup(filePath: string): Promise<BackupSummary> {
  return invoke<BackupSummary>("export_backup", { filePath });
}

export async function previewBackup(filePath: string): Promise<BackupPreview> {
  return invoke<BackupPreview>("preview_backup", { filePath });
}

export async function importBackup(
  filePath: string,
  mode: "merge" | "replace",
): Promise<BackupSummary> {
  return invoke<BackupSummary>("import_backup", { filePath, mode });
}

export async function openConfigDir(): Promise<void> {
  return invoke<void>("open_config_dir");
}

export async function openExternalUrl(url: string): Promise<void> {
  return invoke<void>("open_external_url", { url });
}

export async function checkForUpdates(): Promise<UpdateInfo | null> {
  if (!isTauriRuntime()) return null;
  return invoke<UpdateInfo | null>("check_for_updates");
}

export async function execMultiHost(request: MultiExecRequest): Promise<MultiExecHostResult[]> {
  return invoke<MultiExecHostResult[]>("exec_multi_host", { request });
}

export async function aiChatSend(request: AiChatRequest): Promise<void> {
  return invoke<void>("ai_chat_send", { request });
}

export async function aiChatCancel(
  sessionId: string,
  requestId?: string | null,
): Promise<boolean> {
  return invoke<boolean>("ai_chat_cancel", {
    sessionId,
    requestId: requestId ?? null,
  });
}

export async function aiResolveApproval(approvalId: string, approved: boolean): Promise<void> {
  return invoke<void>("ai_resolve_approval", { approvalId, approved });
}

export async function getDefaultAiSystemPrompt(): Promise<string> {
  return invoke<string>("get_default_ai_system_prompt");
}

export async function previewAiSystemPrompt(request: AiPromptPreviewRequest): Promise<string> {
  return invoke<string>("preview_ai_system_prompt", { request });
}

export async function fetchProviderModels(
  provider: "openrouter" | "gemini",
  forceRefresh = false,
  apiKey?: string | null,
): Promise<ProviderModelInfo[]> {
  return invoke<ProviderModelInfo[]>("fetch_provider_models", {
    provider,
    forceRefresh,
    apiKey: apiKey?.trim() ? apiKey.trim() : null,
  });
}

export async function onSshData(handler: (event: SshDataEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<SshDataEvent>("ssh-data", (ev) => handler(ev.payload));
}

export async function onSshStatus(handler: (event: SshStatusEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<SshStatusEvent>("ssh-status", (ev) => handler(ev.payload));
}

export async function onMultiExecProgress(
  handler: (event: MultiExecHostResult) => void,
): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<MultiExecHostResult>("multi-exec-progress", (ev) => handler(ev.payload));
}

export async function onAiChatEvent(handler: (event: AiChatEvent) => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return listen<AiChatEvent>("ai-chat-event", (ev) => handler(ev.payload));
}

export function decodeBase64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

export async function minimizeWindow(): Promise<void> {
  if (isTauriRuntime()) {
    await getCurrentWindow().minimize();
  }
}

export async function toggleMaximizeWindow(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  const win = getCurrentWindow();
  await win.toggleMaximize();
  return win.isMaximized();
}

export async function isWindowMaximized(): Promise<boolean> {
  if (!isTauriRuntime()) return false;
  return getCurrentWindow().isMaximized();
}

export async function startWindowDragging(): Promise<void> {
  if (isTauriRuntime()) {
    await getCurrentWindow().startDragging();
  }
}

export async function destroyWindow(): Promise<void> {
  if (isTauriRuntime()) {
    await getCurrentWindow().destroy();
  }
}

export async function onWindowResized(handler: () => void): Promise<UnlistenFn> {
  if (!isTauriRuntime()) {
    return () => {};
  }
  return getCurrentWindow().onResized(() => handler());
}
