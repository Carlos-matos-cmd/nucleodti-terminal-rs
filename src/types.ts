export const OS_OPTIONS = [
  "Auto / Generico",
  "Linux",
  "MikroTik RouterOS",
  "FortiOS",
  "Palo Alto",
  "VMware ESXi",
  "Windows",
] as const;

export type HostOs = (typeof OS_OPTIONS)[number];

export const ENV_COLOR_PRESETS = [
  { label: "Azul", value: "#3B82F6" },
  { label: "Verde", value: "#10B981" },
  { label: "Ambar", value: "#F59E0B" },
  { label: "Vermelho", value: "#EF4444" },
  { label: "Roxo", value: "#8B5CF6" },
  { label: "Ciano", value: "#06B6D4" },
  { label: "Rosa", value: "#EC4899" },
  { label: "Slate", value: "#64748B" },
] as const;

export interface Host {
  id: string;
  name: string;
  addresses: string[];
  port: number;
  username: string;
  password: string;
  os: string;
  group: string;
  tags: string[];
  color: string;
}

export interface HostInput {
  id?: string | null;
  name: string;
  addresses: string[];
  port: number;
  username: string;
  password: string;
  os: string;
  group: string;
  tags: string[];
  color: string;
}

export type CursorStyle = "block" | "bar" | "underline";

export interface AppSettings {
  fontSize: number;
  cursorStyle: CursorStyle;
  cursorBlink: boolean;
  scrollback: number;
  connectTimeoutSecs: number;
}

export interface AppInfo {
  name: string;
  version: string;
  configDir: string;
  os: string;
  arch: string;
}

export interface SshConnectRequest {
  sessionId: string;
  addresses: string[];
  port: number;
  username: string;
  password: string;
  cols: number;
  rows: number;
  timeoutSecs?: number;
}

export interface SshDataEvent {
  sessionId: string;
  dataB64: string;
}

export type SshSessionStatus = "connecting" | "connected" | "disconnected" | "error";

export interface SshStatusEvent {
  sessionId: string;
  status: SshSessionStatus;
  message: string;
  address?: string | null;
}

export type ActiveView = "hosts" | "terminal";
export type SidePanelType = "ai" | "files" | "macros" | null;
