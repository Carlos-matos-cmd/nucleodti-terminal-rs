import { getVersion } from "@tauri-apps/api/app";
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";

import type {
  AppInfo,
  AppSettings,
  Host,
  HostInput,
  SshConnectRequest,
  SshDataEvent,
  SshStatusEvent,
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
