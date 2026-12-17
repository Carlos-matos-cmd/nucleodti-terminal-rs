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

export const MACRO_CATEGORIES = [
  "Linux",
  "MikroTik",
  "Fortinet",
  "Diagnostico",
  "Geral",
] as const;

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

export type KnockProtocol = "tcp" | "udp";

export interface PortKnockRule {
  protocol: KnockProtocol;
  port: number;
}

export interface Host {
  id: string;
  name: string;
  addresses: string[];
  port: number;
  username: string;
  password: string;
  os: string;
  group: string;
  tags: VecString;
  color: string;
  portKnocking: PortKnockRule[];
  knockDelayMs: number;
}

type VecString = string[];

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
  portKnocking: PortKnockRule[];
  knockDelayMs: number;
}

export interface HostStatusResult {
  hostId: string;
  online: boolean;
  latencyMs: number | null;
  checkedAddress?: string | null;
  error?: string | null;
}

export interface HostProbeState {
  state: "checking" | "online" | "offline";
  latencyMs: number | null;
  error?: string | null;
}

export type HostSortBy = "name" | "group" | "status";

export interface MacroItem {
  id: string;
  title: string;
  category: string;
  command: string;
  description: string;
}

export interface MacroInput {
  id?: string | null;
  title: string;
  category: string;
  command: string;
  description: string;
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
  portKnocking?: PortKnockRule[];
  knockDelayMs?: number;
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

export interface SftpEntry {
  name: string;
  path: string;
  isDir: boolean;
  isSymlink: boolean;
  size: number;
  modified?: number | null;
  permissions: string;
}

export interface SftpDirListing {
  path: string;
  parent: string | null;
  entries: SftpEntry[];
}

export interface MultiExecRequest {
  runId: string;
  hostIds: string[];
  commands: string;
  timeoutSecs?: number;
  maxConcurrency?: number;
}

export interface MultiExecHostResult {
  runId: string;
  hostId: string;
  hostName: string;
  target: string;
  status: "running" | "success" | "error";
  exitCode: number | null;
  output: string;
  error: string | null;
  durationMs: number;
}

export type ActiveView = "hosts" | "terminal";
export type SidePanelKey = "ai" | "files" | "macros";

export interface PanelTogglesState {
  ai: boolean;
  files: boolean;
  macros: boolean;
}
