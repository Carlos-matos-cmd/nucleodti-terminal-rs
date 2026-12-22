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
  tags: string[];
  color: string;
  portKnocking: PortKnockRule[];
  knockDelayMs: number;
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

export type AiProviderId = "openrouter" | "gemini";
export type AiChatPosition = "right" | "bottom";

export interface AiProviderConfig {
  apiKeys: string[];
  activeKeyIndex: number;
  model: string;
}

export interface AiSettings {
  provider: AiProviderId;
  openrouter: AiProviderConfig;
  gemini: AiProviderConfig;
  maxIterations: number;
  chatPosition: AiChatPosition;
  autoFallback: boolean;
  systemPrompt: string;
  requireDestructiveConfirmation: boolean;
  defaultReadOnlyMode: boolean;
  openrouterAutoFree: boolean;
  showAiCommandCards: boolean;
  autoContinueUntilDone: boolean;
}

export interface ProviderModelInfo {
  id: string;
  name: string;
  isFree: boolean;
  supportsTools: boolean;
  contextLength: number | null;
  supportsText: boolean;
}

export type CursorStyle = "block" | "bar" | "underline";

export interface AppSettings {
  fontSize: number;
  cursorStyle: CursorStyle;
  cursorBlink: boolean;
  scrollback: number;
  connectTimeoutSecs: number;
  ai: AiSettings;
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

export interface AiHistoryMessage {
  role: "user" | "assistant";
  content: string;
}

export interface PromptHostContext {
  hostName: string;
  osType: string;
  username: string;
  address: string;
  port: number;
  group: string;
  tags: string[];
}

export interface AiPromptPreviewRequest {
  systemPrompt: string;
  readOnly: boolean;
  requireDestructiveConfirmation: boolean;
  host?: PromptHostContext | null;
}

export interface AiChatRequest {
  requestId: string;
  sessionId: string;
  hostName: string;
  osType: string;
  username: string;
  address: string;
  port: number;
  group: string;
  tags: string[];
  readOnly: boolean;
  messages: AiHistoryMessage[];
}

export type AiChatEventKind =
  | "notice"
  | "progress"
  | "tool_start"
  | "tool_result"
  | "tool_blocked"
  | "approval_required"
  | "assistant_message"
  | "paused"
  | "cancelled"
  | "error"
  | "done";

export interface AiChatEvent {
  requestId: string;
  sessionId: string;
  kind: AiChatEventKind;
  message?: string | null;
  command?: string | null;
  reason?: string | null;
  output?: string | null;
  exitCode?: number | null;
  approvalId?: string | null;
  matchedPattern?: string | null;
  provider?: AiProviderId | null;
  model?: string | null;
  activeKeyIndex?: number | null;
  step?: number | null;
  maxSteps?: number | null;
  pauseReason?: string | null;
}

export interface BackupPreview {
  schemaVersion: number;
  appVersion: string;
  exportedAtEpochSecs: number;
  hostsCount: number;
  macrosCount: number;
  hasAiKeys: boolean;
}

export interface BackupSummary {
  path: string;
  hostsCount: number;
  macrosCount: number;
}

export interface UpdateInfo {
  currentVersion: string;
  latestVersion: string;
  tagName: string;
  releaseName: string;
  body: string;
  htmlUrl: string;
  publishedAt?: string | null;
}

export type ActiveView = "hosts" | "terminal";
export type SidePanelKey = "ai" | "files" | "macros";

export interface PanelTogglesState {
  ai: boolean;
  files: boolean;
  macros: boolean;
}
