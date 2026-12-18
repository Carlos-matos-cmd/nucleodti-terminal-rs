import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

import {
  decodeBase64ToBytes,
  sshConnect,
  sshDisconnect,
  sshDisconnectAll,
  sshResize,
  sshWriteText,
} from "../api";
import { icons } from "../icons";
import type {
  AiChatEvent,
  AppSettings,
  Host,
  MacroInput,
  MacroItem,
  PanelTogglesState,
  PromptHostContext,
  SidePanelKey,
  SshDataEvent,
  SshSessionStatus,
  SshStatusEvent,
} from "../types";
import { AiChatPanel } from "./aiChatPanel";
import { MacrosPanel } from "./macrosPanel";
import { confirmDialog, escapeHtml, showToast } from "./modal";
import { SftpPanel } from "./sftpPanel";

const PANEL_SIZES_STORAGE_KEY = "nucleodti:layout:panelSizes:v1";

interface PanelSizesState {
  filesWidth: number;
  macrosWidth: number;
  aiRightWidth: number;
  aiBottomHeight: number;
  rightStackRatio: number;
}

const DEFAULT_PANEL_SIZES: PanelSizesState = {
  filesWidth: 280,
  macrosWidth: 280,
  aiRightWidth: 380,
  aiBottomHeight: 280,
  rightStackRatio: 0.45,
};

function clampVal(val: number, min: number, max: number): number {
  if (max < min) return min;
  return Math.min(max, Math.max(min, val));
}

function loadPanelSizes(): PanelSizesState {
  try {
    const raw = localStorage.getItem(PANEL_SIZES_STORAGE_KEY);
    if (!raw) return { ...DEFAULT_PANEL_SIZES };
    const parsed = JSON.parse(raw) as Partial<PanelSizesState>;
    return {
      filesWidth:
        typeof parsed.filesWidth === "number" && Number.isFinite(parsed.filesWidth)
          ? parsed.filesWidth
          : DEFAULT_PANEL_SIZES.filesWidth,
      macrosWidth:
        typeof parsed.macrosWidth === "number" && Number.isFinite(parsed.macrosWidth)
          ? parsed.macrosWidth
          : DEFAULT_PANEL_SIZES.macrosWidth,
      aiRightWidth:
        typeof parsed.aiRightWidth === "number" && Number.isFinite(parsed.aiRightWidth)
          ? parsed.aiRightWidth
          : DEFAULT_PANEL_SIZES.aiRightWidth,
      aiBottomHeight:
        typeof parsed.aiBottomHeight === "number" && Number.isFinite(parsed.aiBottomHeight)
          ? parsed.aiBottomHeight
          : DEFAULT_PANEL_SIZES.aiBottomHeight,
      rightStackRatio:
        typeof parsed.rightStackRatio === "number" && Number.isFinite(parsed.rightStackRatio)
          ? clampVal(parsed.rightStackRatio, 0.2, 0.8)
          : DEFAULT_PANEL_SIZES.rightStackRatio,
    };
  } catch {
    return { ...DEFAULT_PANEL_SIZES };
  }
}

function savePanelSizes(sizes: PanelSizesState): void {
  try {
    localStorage.setItem(PANEL_SIZES_STORAGE_KEY, JSON.stringify(sizes));
  } catch {
    // Ignore storage quota errors
  }
}

const TOKYO_NIGHT_THEME = {
  background: "#0B1120",
  foreground: "#C0CAF5",
  cursor: "#38BDF8",
  cursorAccent: "#0B1120",
  selectionBackground: "rgba(56, 189, 248, 0.28)",
  selectionForeground: "#F8FAFC",
  black: "#15161E",
  red: "#F7768E",
  green: "#9ECE6A",
  yellow: "#E0AF68",
  blue: "#7AA2F7",
  magenta: "#BB9AF7",
  cyan: "#7DCFFF",
  white: "#A9B1D6",
  brightBlack: "#414868",
  brightRed: "#F7768E",
  brightGreen: "#9ECE6A",
  brightYellow: "#E0AF68",
  brightBlue: "#7AA2F7",
  brightMagenta: "#BB9AF7",
  brightCyan: "#7DCFFF",
  brightWhite: "#F8FAFC",
};

const TERMINAL_FONT_FAMILY =
  '"JetBrains Mono", "Cascadia Code", "Fira Code", "Consolas", "DejaVu Sans Mono", ui-monospace, SFMono-Regular, Menlo, monospace';

interface TerminalTab {
  id: string;
  host: Host;
  status: SshSessionStatus;
  statusMessage: string;
  connectedAddress: string | null;
  term: Terminal;
  fitAddon: FitAddon;
  paneEl: HTMLElement;
  xtermHostEl: HTMLElement;
  lastCols: number;
  lastRows: number;
}

export interface TerminalViewCallbacks {
  onStateChange: () => void;
  onGoToHosts: () => void;
  onRequestClosePanel: (panel: SidePanelKey) => void;
  onOpenAiConfig: () => void;
  onAiKeyRotated: () => void;
  onSaveMacro: (input: MacroInput) => Promise<void>;
  onDeleteMacro: (macro: MacroItem) => Promise<void>;
}

function generateSessionId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `ssh-${Date.now()}-${Math.random().toString(16).slice(2, 10)}`;
}

export class TerminalView {
  private container: HTMLElement;
  private callbacks: TerminalViewCallbacks;
  private settings: AppSettings;

  private tabs: TerminalTab[] = [];
  private activeTabId: string | null = null;
  private panelToggles: PanelTogglesState = { ai: false, files: false, macros: false };
  private panelSizes: PanelSizesState = loadPanelSizes();
  private visible = false;
  private suppressNextTabClick = false;

  private tabStripEl!: HTMLElement;
  private tabMetaEl!: HTMLElement;
  private workspaceEl!: HTMLElement;
  private centerColEl!: HTMLElement;
  private stageEl!: HTMLElement;
  private panesEl!: HTMLElement;
  private emptyEl!: HTMLElement;
  private filesPanelEl!: HTMLElement;
  private rightDockEl!: HTMLElement;
  private macrosPanelEl!: HTMLElement;
  private aiRightSlotEl!: HTMLElement;
  private aiBottomSlotEl!: HTMLElement;

  private splitterFilesEl!: HTMLElement;
  private splitterAiBottomEl!: HTMLElement;
  private splitterRightEl!: HTMLElement;
  private splitterRightStackEl!: HTMLElement;

  private sftpPanel!: SftpPanel;
  private macrosPanel!: MacrosPanel;
  private aiChatPanel!: AiChatPanel;

  private resizeObserver: ResizeObserver | null = null;
  private resizeRaf: number | null = null;

  constructor(container: HTMLElement, settings: AppSettings, callbacks: TerminalViewCallbacks) {
    this.container = container;
    this.settings = settings;
    this.callbacks = callbacks;
    this.mount();
  }

  private mount(): void {
    this.container.innerHTML = `
      <div class="terminal-view">
        <div class="terminal-tabs-bar" id="terminal-tabs-bar" hidden>
          <div class="terminal-tabs-strip" id="terminal-tabs-strip" role="tablist"></div>
          <div class="terminal-tabs-meta" id="terminal-tabs-meta"></div>
        </div>

        <div class="terminal-workspace" id="terminal-workspace">
          <aside class="side-panel side-panel--left" id="panel-sftp" hidden></aside>
          <div class="panel-splitter panel-splitter--vertical" id="splitter-files" role="separator" aria-orientation="vertical" title="Arraste para redimensionar Arquivos" hidden></div>

          <div class="terminal-center-col" id="terminal-center-col">
            <div class="terminal-stage" id="terminal-stage">
              <div class="terminal-empty" id="terminal-empty">
                <div class="empty-state">
                  <div class="empty-state__icon">${icons.terminal}</div>
                  <h2 class="empty-state__title">Nenhuma sessao SSH aberta</h2>
                  <p class="empty-state__text">
                    Selecione um host cadastrado na aba Hosts para iniciar um terminal SSH interativo em nova aba.
                  </p>
                  <button type="button" class="btn btn--primary" id="btn-go-hosts">
                    <span class="btn__icon">${icons.hosts}</span>
                    <span>Ir para Hosts</span>
                  </button>
                </div>
              </div>
              <div class="terminal-panes" id="terminal-panes" hidden></div>
            </div>

            <div class="panel-splitter panel-splitter--horizontal" id="splitter-ai-bottom" role="separator" aria-orientation="horizontal" title="Arraste para redimensionar Chat IA" hidden></div>
            <aside class="side-panel side-panel--bottom" id="panel-ai-bottom" hidden></aside>
          </div>

          <div class="panel-splitter panel-splitter--vertical" id="splitter-right" role="separator" aria-orientation="vertical" title="Arraste para redimensionar painel lateral" hidden></div>
          <div class="side-dock-right" id="side-dock-right" hidden>
            <aside class="side-panel side-panel--right" id="panel-macros" hidden></aside>
            <div class="panel-splitter panel-splitter--horizontal" id="splitter-right-stack" role="separator" aria-orientation="horizontal" title="Arraste para ajustar divisao entre Macros e Chat IA" hidden></div>
            <aside class="side-panel side-panel--right" id="panel-ai-right" hidden></aside>
          </div>
        </div>
      </div>
    `;

    this.tabStripEl = this.container.querySelector<HTMLElement>("#terminal-tabs-strip")!;
    this.tabMetaEl = this.container.querySelector<HTMLElement>("#terminal-tabs-meta")!;
    this.workspaceEl = this.container.querySelector<HTMLElement>("#terminal-workspace")!;
    this.centerColEl = this.container.querySelector<HTMLElement>("#terminal-center-col")!;
    this.stageEl = this.container.querySelector<HTMLElement>("#terminal-stage")!;
    this.panesEl = this.container.querySelector<HTMLElement>("#terminal-panes")!;
    this.emptyEl = this.container.querySelector<HTMLElement>("#terminal-empty")!;
    this.filesPanelEl = this.container.querySelector<HTMLElement>("#panel-sftp")!;
    this.rightDockEl = this.container.querySelector<HTMLElement>("#side-dock-right")!;
    this.macrosPanelEl = this.container.querySelector<HTMLElement>("#panel-macros")!;
    this.aiRightSlotEl = this.container.querySelector<HTMLElement>("#panel-ai-right")!;
    this.aiBottomSlotEl = this.container.querySelector<HTMLElement>("#panel-ai-bottom")!;

    this.splitterFilesEl = this.container.querySelector<HTMLElement>("#splitter-files")!;
    this.splitterAiBottomEl = this.container.querySelector<HTMLElement>("#splitter-ai-bottom")!;
    this.splitterRightEl = this.container.querySelector<HTMLElement>("#splitter-right")!;
    this.splitterRightStackEl = this.container.querySelector<HTMLElement>("#splitter-right-stack")!;

    this.sftpPanel = new SftpPanel(this.filesPanelEl, {
      onClose: () => this.callbacks.onRequestClosePanel("files"),
      onRestoreTerminalFocus: () => this.focusActiveTerminal(),
    });

    this.macrosPanel = new MacrosPanel(this.macrosPanelEl, {
      onSendCommand: (command, sendEnter) => {
        this.sendCommandToActiveTerminal(command, sendEnter);
      },
      onSaveMacro: (input) => this.callbacks.onSaveMacro(input),
      onDeleteMacro: (macro) => this.callbacks.onDeleteMacro(macro),
      onClose: () => this.callbacks.onRequestClosePanel("macros"),
    });

    this.aiChatPanel = new AiChatPanel(this.settings.ai, {
      onClose: () => this.callbacks.onRequestClosePanel("ai"),
      onOpenAiConfig: () => this.callbacks.onOpenAiConfig(),
      onKeyRotated: () => this.callbacks.onAiKeyRotated(),
      onRunInTerminal: (command) => {
        this.sendCommandToActiveTerminal(command, true);
      },
    });

    this.container.querySelector<HTMLButtonElement>("#btn-go-hosts")!.addEventListener("click", () => {
      this.callbacks.onGoToHosts();
    });

    this.tabStripEl.addEventListener("click", (event) => {
      if (this.suppressNextTabClick) {
        this.suppressNextTabClick = false;
        event.preventDefault();
        event.stopPropagation();
        return;
      }

      const target = event.target as HTMLElement;
      const closeBtn = target.closest<HTMLButtonElement>("[data-close-tab]");
      if (closeBtn?.dataset.closeTab) {
        event.stopPropagation();
        void this.requestCloseTab(closeBtn.dataset.closeTab);
        return;
      }

      const tabEl = target.closest<HTMLElement>("[data-tab-id]");
      if (tabEl?.dataset.tabId) {
        this.selectTab(tabEl.dataset.tabId);
      }
    });

    this.tabStripEl.addEventListener("auxclick", (event) => {
      if (event.button !== 1) return;
      const tabEl = (event.target as HTMLElement).closest<HTMLElement>("[data-tab-id]");
      if (tabEl?.dataset.tabId) {
        event.preventDefault();
        void this.requestCloseTab(tabEl.dataset.tabId);
      }
    });

    this.setupTabDragReordering();
    this.setupPanelSplitters();

    this.tabMetaEl.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;
      const reconnectBtn = target.closest<HTMLButtonElement>("[data-reconnect-tab]");
      if (reconnectBtn?.dataset.reconnectTab) {
        void this.reconnectTab(reconnectBtn.dataset.reconnectTab);
        return;
      }
      if (target.closest('[data-close-all-tabs="true"]')) {
        void this.requestCloseAllTabs();
      }
    });

    // Clicking anywhere on the terminal stage always returns keyboard focus to xterm.js.
    this.stageEl.addEventListener("pointerdown", () => {
      if (this.visible && this.activeTabId) {
        requestAnimationFrame(() => this.focusActiveTerminal());
      }
    });

    this.resizeObserver = new ResizeObserver(() => {
      this.scheduleFit();
    });
    this.resizeObserver.observe(this.stageEl);

    window.addEventListener("resize", () => {
      if (this.visible) {
        this.applyPanelSizes();
        this.scheduleFit(false);
      }
    });
  }

  public getTabCount(): number {
    return this.tabs.length;
  }

  public getActiveSessionCount(): number {
    return this.tabs.filter((t) => t.status === "connected" || t.status === "connecting").length;
  }

  public hasActiveSshSession(): boolean {
    const active = this.getActiveTab();
    return Boolean(active && active.status === "connected");
  }

  public getActiveHostContext(): PromptHostContext | null {
    const active = this.getActiveTab();
    if (!active || active.status !== "connected") return null;
    return {
      hostName: active.host.name,
      osType: active.host.os || "Auto / Generico",
      username: active.host.username,
      address: active.connectedAddress || active.host.addresses[0] || "",
      port: active.host.port,
      group: active.host.group || "Geral",
      tags: [...(active.host.tags || [])],
    };
  }

  public setVisible(isVisible: boolean): void {
    this.visible = isVisible;
    this.syncSidePanels();
    if (isVisible) {
      this.scheduleFit(true);
    }
  }

  public setPanelToggles(toggles: PanelTogglesState): void {
    this.panelToggles = { ...toggles };
    this.syncSidePanels();
    this.scheduleFit(false);
  }

  public setMacros(macros: MacroItem[]): void {
    this.macrosPanel.setMacros(macros);
  }

  public applySettings(settings: AppSettings): void {
    this.settings = { ...settings };
    this.aiChatPanel.setAiSettings(settings.ai);
    for (const tab of this.tabs) {
      tab.term.options.fontSize = settings.fontSize;
      tab.term.options.cursorStyle = settings.cursorStyle;
      tab.term.options.cursorBlink = settings.cursorBlink;
      tab.term.options.scrollback = settings.scrollback;
    }
    this.syncSidePanels();
    this.scheduleFit(false);
  }

  public handleAiChatEvent(event: AiChatEvent): void {
    this.aiChatPanel.handleAiEvent(event);
  }

  public syncUpdatedHost(updatedHost: Host): void {
    let changed = false;
    for (const tab of this.tabs) {
      if (tab.host.id === updatedHost.id) {
        tab.host = {
          ...updatedHost,
          addresses: [...updatedHost.addresses],
          tags: [...updatedHost.tags],
          portKnocking: [...(updatedHost.portKnocking || [])],
        };
        changed = true;
      }
    }
    if (changed) {
      this.renderTabsBar();
      this.syncSidePanels();
    }
  }

  public async openHost(host: Host): Promise<void> {
    const id = generateSessionId();

    const paneEl = document.createElement("div");
    paneEl.className = "terminal-pane";
    paneEl.dataset.paneId = id;

    const xtermHostEl = document.createElement("div");
    xtermHostEl.className = "xterm-host";
    paneEl.appendChild(xtermHostEl);

    const term = new Terminal({
      theme: TOKYO_NIGHT_THEME,
      fontFamily: TERMINAL_FONT_FAMILY,
      fontSize: this.settings.fontSize,
      lineHeight: 1.22,
      letterSpacing: 0,
      cursorStyle: this.settings.cursorStyle,
      cursorBlink: this.settings.cursorBlink,
      scrollback: this.settings.scrollback,
      convertEol: false,
      allowTransparency: false,
      scrollOnUserInput: true,
    });

    const fitAddon = new FitAddon();
    const webLinksAddon = new WebLinksAddon();
    term.loadAddon(fitAddon);
    term.loadAddon(webLinksAddon);

    const tab: TerminalTab = {
      id,
      host: {
        ...host,
        addresses: [...host.addresses],
        tags: [...host.tags],
        portKnocking: [...(host.portKnocking || [])],
      },
      status: "connecting",
      statusMessage: "Iniciando conexao SSH...",
      connectedAddress: host.addresses[0] ?? null,
      term,
      fitAddon,
      paneEl,
      xtermHostEl,
      lastCols: 100,
      lastRows: 30,
    };

    term.attachCustomKeyEventHandler((event: KeyboardEvent) => {
      if (event.type !== "keydown") return true;

      if (event.ctrlKey && event.shiftKey && event.code === "KeyC") {
        const selected = term.getSelection();
        if (selected) {
          void navigator.clipboard?.writeText(selected).catch(() => {});
        }
        return false;
      }

      if (event.ctrlKey && event.shiftKey && event.code === "KeyV") {
        void navigator.clipboard
          ?.readText()
          .then((text) => {
            if (text && tab.status === "connected") {
              void sshWriteText(tab.id, text);
            }
          })
          .catch(() => {});
        return false;
      }

      return true;
    });

    term.onData((data) => {
      if (tab.status === "connected") {
        void sshWriteText(tab.id, data).catch(() => {});
      }
    });

    term.onResize(({ cols, rows }) => {
      if (cols === tab.lastCols && rows === tab.lastRows) return;
      tab.lastCols = cols;
      tab.lastRows = rows;
      void sshResize(tab.id, cols, rows).catch(() => {});
    });

    paneEl.addEventListener("click", () => {
      term.focus();
    });

    this.panesEl.appendChild(paneEl);
    this.tabs.push(tab);
    this.activeTabId = id;

    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.syncSidePanels();

    term.open(xtermHostEl);
    this.fitTab(tab, false);
    this.focusActiveTerminal();
    this.callbacks.onStateChange();

    await this.startSshConnection(tab);
  }

  private async startSshConnection(tab: TerminalTab): Promise<void> {
    tab.status = "connecting";
    tab.statusMessage = "Conectando...";
    this.renderTabsBar();
    this.syncSidePanels();
    this.callbacks.onStateChange();

    try {
      await sshConnect({
        sessionId: tab.id,
        addresses: tab.host.addresses,
        port: tab.host.port,
        username: tab.host.username,
        password: tab.host.password,
        cols: tab.term.cols || tab.lastCols || 100,
        rows: tab.term.rows || tab.lastRows || 30,
        timeoutSecs: this.settings.connectTimeoutSecs,
        portKnocking: tab.host.portKnocking || [],
        knockDelayMs: tab.host.knockDelayMs || 150,
      });
    } catch (err) {
      const msg = typeof err === "string" ? err : String(err);
      tab.status = "error";
      tab.statusMessage = msg;
      tab.term.write(`\x1b[38;2;248;113;113m[NucleoDTI] ${msg}\x1b[0m\r\n`);
      this.renderTabsBar();
      this.syncSidePanels();
      this.callbacks.onStateChange();
    }
  }

  private sendCommandToActiveTerminal(command: string, sendEnter: boolean): void {
    const active = this.getActiveTab();
    if (!active || active.status !== "connected") {
      showToast("Nenhuma sessao SSH ativa para enviar o comando.", "info");
      return;
    }

    const normalized = command.replace(/\r\n/g, "\r").replace(/\n/g, "\r");
    const payload = sendEnter ? `${normalized}\r` : normalized;

    void sshWriteText(active.id, payload).catch((err) => {
      showToast(typeof err === "string" ? err : String(err), "error");
    });

    this.focusActiveTerminal();
  }

  public async reconnectTab(sessionId: string): Promise<void> {
    const tab = this.tabs.find((t) => t.id === sessionId);
    if (!tab || tab.status === "connecting" || tab.status === "connected") return;

    this.sftpPanel.removeSession(sessionId);
    tab.term.write("\r\n\x1b[38;2;56;189;248m--- Reconectando sessao SSH ---\x1b[0m\r\n");
    this.fitTab(tab, false);
    this.focusActiveTerminal();
    await this.startSshConnection(tab);
  }

  public selectTab(sessionId: string): void {
    const target = this.tabs.find((t) => t.id === sessionId);
    if (!target) return;

    this.activeTabId = sessionId;
    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.syncSidePanels();
    this.scheduleFit(true);
    this.callbacks.onStateChange();
  }

  public async requestCloseTab(sessionId: string): Promise<void> {
    const tab = this.tabs.find((t) => t.id === sessionId);
    if (!tab) return;

    if (tab.status === "connected" || tab.status === "connecting") {
      const confirmed = await confirmDialog({
        title: "Fechar sessao SSH ativa?",
        message: `A sessao com "${tab.host.name}" ainda esta ativa. Deseja desconectar e fechar esta aba?`,
        detail: `${tab.host.username}@${tab.connectedAddress || tab.host.addresses[0] || ""}:${tab.host.port}`,
        confirmLabel: "Desconectar e Fechar",
        cancelLabel: "Manter Aberta",
        variant: "danger",
      });
      if (!confirmed) {
        this.focusActiveTerminal();
        return;
      }
      await sshDisconnect(tab.id).catch(() => {});
    }

    this.removeTab(sessionId);
  }

  public async requestCloseAllTabs(): Promise<void> {
    const total = this.tabs.length;
    if (total === 0) return;

    const activeCount = this.getActiveSessionCount();
    const namesPreview = this.tabs
      .slice(0, 4)
      .map((t) => t.host.name)
      .join(", ");
    const extraSuffix = total > 4 ? ` (+${total - 4})` : "";

    const message =
      total === 1
        ? `1 conexao SSH sera encerrada e a aba sera fechada. Deseja continuar?`
        : `${total} conexoes SSH serao encerradas e todas as abas serao fechadas. Deseja continuar?`;

    const detail =
      activeCount > 0
        ? `${activeCount} sessao(oes) ativa(s) de ${total}: ${namesPreview}${extraSuffix}`
        : `${total} aba(s): ${namesPreview}${extraSuffix}`;

    const confirmed = await confirmDialog({
      title: "Fechar todas as conexoes?",
      message,
      detail,
      confirmLabel: "Fechar todas",
      cancelLabel: "Cancelar",
      variant: "danger",
    });

    if (!confirmed) {
      this.focusActiveTerminal();
      return;
    }

    await this.disconnectAllSessions();

    const tabsToRemove = [...this.tabs];
    this.tabs = [];
    this.activeTabId = null;

    for (const tab of tabsToRemove) {
      tab.term.dispose();
      tab.paneEl.remove();
      this.sftpPanel.removeSession(tab.id);
      this.aiChatPanel.removeSession(tab.id);
    }

    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.syncSidePanels();
    this.callbacks.onStateChange();
    showToast(
      total === 1
        ? "Conexao SSH encerrada."
        : `${total} conexoes SSH encerradas e abas limpas.`,
      "info",
    );
  }

  public async disconnectAllSessions(): Promise<void> {
    try {
      await sshDisconnectAll();
    } catch {
      await Promise.all(
        this.tabs
          .filter((t) => t.status === "connected" || t.status === "connecting")
          .map((t) => sshDisconnect(t.id).catch(() => {})),
      );
    }
  }

  private removeTab(sessionId: string): void {
    const idx = this.tabs.findIndex((t) => t.id === sessionId);
    if (idx === -1) return;

    const [removed] = this.tabs.splice(idx, 1);
    removed.term.dispose();
    removed.paneEl.remove();
    this.sftpPanel.removeSession(sessionId);
    this.aiChatPanel.removeSession(sessionId);

    if (this.activeTabId === sessionId) {
      const next = this.tabs[idx] || this.tabs[idx - 1] || null;
      this.activeTabId = next ? next.id : null;
    }

    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.syncSidePanels();
    this.scheduleFit(true);
    this.callbacks.onStateChange();
  }

  public handleDataEvent(event: SshDataEvent): void {
    const tab = this.tabs.find((t) => t.id === event.sessionId);
    if (!tab) return;
    const bytes = decodeBase64ToBytes(event.dataB64);
    tab.term.write(bytes);
  }

  public handleStatusEvent(event: SshStatusEvent): void {
    const tab = this.tabs.find((t) => t.id === event.sessionId);
    if (!tab) return;

    tab.status = event.status;
    tab.statusMessage = event.message;
    if (event.address) {
      tab.connectedAddress = event.address;
    }

    if (event.status === "error") {
      showToast(`${tab.host.name}: ${event.message}`, "error");
    }

    if (event.status === "disconnected" || event.status === "error") {
      this.sftpPanel.removeSession(tab.id);
    }

    this.renderTabsBar();
    this.syncSidePanels();
    this.callbacks.onStateChange();

    if (event.status === "connected" && tab.id === this.activeTabId && this.visible) {
      this.scheduleFit(true);
    }
  }

  public focusActiveTerminal(): void {
    if (!this.visible) return;
    if (document.querySelector(".modal-backdrop")) return;
    const tab = this.getActiveTab();
    if (!tab) return;

    requestAnimationFrame(() => {
      if (!this.visible || document.querySelector(".modal-backdrop")) return;
      tab.term.focus();
    });
  }

  public scheduleFit(shouldFocus = false): void {
    if (this.resizeRaf !== null) {
      cancelAnimationFrame(this.resizeRaf);
    }
    this.resizeRaf = requestAnimationFrame(() => {
      this.resizeRaf = null;
      const tab = this.getActiveTab();
      if (tab && this.visible) {
        this.fitTab(tab, true);
        if (shouldFocus) {
          this.focusActiveTerminal();
        }
      }
    });
  }

  private fitActiveTabNow(): void {
    const tab = this.getActiveTab();
    if (tab && this.visible) {
      this.fitTab(tab, true);
    }
  }

  private fitTab(tab: TerminalTab, sendResize: boolean): void {
    if (tab.paneEl.hidden || tab.xtermHostEl.clientWidth === 0 || tab.xtermHostEl.clientHeight === 0) {
      return;
    }
    try {
      tab.fitAddon.fit();
      const cols = tab.term.cols;
      const rows = tab.term.rows;
      if (sendResize && (cols !== tab.lastCols || rows !== tab.lastRows)) {
        tab.lastCols = cols;
        tab.lastRows = rows;
        void sshResize(tab.id, cols, rows).catch(() => {});
      } else {
        tab.lastCols = cols;
        tab.lastRows = rows;
      }
    } catch {
      // Ignore fit calls during layout transitions
    }
  }

  private getActiveTab(): TerminalTab | null {
    if (!this.activeTabId) return null;
    return this.tabs.find((t) => t.id === this.activeTabId) ?? null;
  }

  private updateVisibilityContainers(): void {
    const hasTabs = this.tabs.length > 0;
    const tabsBar = this.container.querySelector<HTMLElement>("#terminal-tabs-bar")!;
    tabsBar.hidden = !hasTabs;
    this.emptyEl.hidden = hasTabs;
    this.panesEl.hidden = !hasTabs;

    for (const tab of this.tabs) {
      tab.paneEl.hidden = tab.id !== this.activeTabId;
    }
  }

  private renderTabsBar(): void {
    this.tabStripEl.innerHTML = this.tabs
      .map((tab) => {
        const isActive = tab.id === this.activeTabId;
        const statusTitle =
          tab.status === "connected"
            ? `Conectado (${tab.connectedAddress || tab.host.addresses[0] || ""})`
            : tab.statusMessage;

        return `
          <div
            class="term-tab ${isActive ? "is-active" : ""}"
            role="tab"
            aria-selected="${isActive ? "true" : "false"}"
            data-tab-id="${escapeHtml(tab.id)}"
            style="--env-color: ${escapeHtml(tab.host.color || "#3B82F6")};"
            title="${escapeHtml(tab.host.name)} — ${escapeHtml(statusTitle)} (arraste para reordenar)"
          >
            <span class="term-tab__dot term-tab__dot--${tab.status}"></span>
            <span class="term-tab__label">${escapeHtml(tab.host.name)}</span>
            <button
              type="button"
              class="term-tab__close"
              data-close-tab="${escapeHtml(tab.id)}"
              title="Fechar aba"
              aria-label="Fechar aba ${escapeHtml(tab.host.name)}"
            >&times;</button>
          </div>
        `;
      })
      .join("");

    const active = this.getActiveTab();
    if (!active) {
      this.tabMetaEl.innerHTML = "";
      return;
    }

    const endpoint = `${active.host.username}@${active.connectedAddress || active.host.addresses[0] || ""}:${active.host.port}`;
    const showReconnect = active.status === "disconnected" || active.status === "error";

    this.tabMetaEl.innerHTML = `
      <span class="term-meta__endpoint" title="${escapeHtml(endpoint)}">${escapeHtml(endpoint)}</span>
      <span class="badge badge--os badge--compact">${escapeHtml(active.host.os)}</span>
      ${
        showReconnect
          ? `<button type="button" class="btn btn--xs btn--primary" data-reconnect-tab="${escapeHtml(active.id)}">
              <span class="btn__icon">${icons.refresh}</span>
              <span>Reconectar</span>
            </button>`
          : ""
      }
      <button
        type="button"
        class="term-close-all-btn"
        data-close-all-tabs="true"
        title="Encerrar e fechar todas as conexoes SSH abertas"
      >
        <span class="term-close-all-btn__icon">${icons.closeAll}</span>
        <span>Fechar todas</span>
      </button>
    `;
  }

  private setupTabDragReordering(): void {
    this.tabStripEl.addEventListener("pointerdown", (event: PointerEvent) => {
      if (event.button !== 0 || this.tabs.length <= 1) return;
      const target = event.target as HTMLElement;
      if (target.closest("[data-close-tab]")) return;

      const tabEl = target.closest<HTMLElement>("[data-tab-id]");
      const tabId = tabEl?.dataset.tabId;
      if (!tabEl || !tabId) return;

      const fromIndex = this.tabs.findIndex((t) => t.id === tabId);
      if (fromIndex === -1) return;

      const startX = event.clientX;
      const startY = event.clientY;
      const startScrollLeft = this.tabStripEl.scrollLeft;

      let dragging = false;
      let cancelled = false;
      let dropIndex = fromIndex;
      let indicatorEl: HTMLElement | null = null;

      const updateDropPosition = (clientX: number) => {
        const stripRect = this.tabStripEl.getBoundingClientRect();

        // Gentle horizontal auto-scroll when dragging near strip edges
        const edgeZone = 28;
        if (clientX < stripRect.left + edgeZone) {
          this.tabStripEl.scrollLeft -= 10;
        } else if (clientX > stripRect.right - edgeZone) {
          this.tabStripEl.scrollLeft += 10;
        }

        const scrollDelta = this.tabStripEl.scrollLeft - startScrollLeft;
        tabEl.style.transform = `translateX(${Math.round(clientX - startX + scrollDelta)}px)`;

        const pointerContentX = clientX - stripRect.left + this.tabStripEl.scrollLeft;
        const tabEls = Array.from(this.tabStripEl.querySelectorAll<HTMLElement>(".term-tab"));
        if (tabEls.length === 0) return;

        let nextDropIndex = tabEls.length;
        let indicatorX = tabEls[tabEls.length - 1].offsetLeft + tabEls[tabEls.length - 1].offsetWidth + 3;

        for (let i = 0; i < tabEls.length; i += 1) {
          const el = tabEls[i];
          const mid = el.offsetLeft + el.offsetWidth / 2;
          if (pointerContentX < mid) {
            nextDropIndex = i;
            if (i === 0) {
              indicatorX = Math.max(0, el.offsetLeft - 3);
            } else {
              const prev = tabEls[i - 1];
              indicatorX = (prev.offsetLeft + prev.offsetWidth + el.offsetLeft) / 2 - 1.5;
            }
            break;
          }
        }

        dropIndex = nextDropIndex;
        if (indicatorEl) {
          const isNoOp = dropIndex === fromIndex || dropIndex === fromIndex + 1;
          indicatorEl.hidden = isNoOp;
          indicatorEl.style.left = `${Math.round(indicatorX)}px`;
        }
      };

      const onPointerMove = (moveEv: PointerEvent) => {
        const dx = moveEv.clientX - startX;
        const dy = moveEv.clientY - startY;

        if (!dragging) {
          if (Math.abs(dx) < 6 && Math.hypot(dx, dy) < 8) {
            return;
          }
          dragging = true;
          this.suppressNextTabClick = true;
          tabEl.classList.add("is-dragging");
          this.tabStripEl.classList.add("is-reordering");
          document.body.classList.add("is-dragging-tab");

          indicatorEl = document.createElement("div");
          indicatorEl.className = "term-tab-drop-indicator";
          indicatorEl.hidden = true;
          this.tabStripEl.appendChild(indicatorEl);
        }

        moveEv.preventDefault();
        updateDropPosition(moveEv.clientX);
      };

      const onKeyDown = (keyEv: KeyboardEvent) => {
        if (keyEv.key === "Escape" && dragging) {
          keyEv.preventDefault();
          cancelled = true;
          finishDrag();
        }
      };

      let finished = false;
      const finishDrag = () => {
        if (finished) return;
        finished = true;

        window.removeEventListener("pointermove", onPointerMove);
        window.removeEventListener("pointerup", finishDrag);
        window.removeEventListener("pointercancel", onCancel);
        window.removeEventListener("keydown", onKeyDown, true);

        if (!dragging) {
          return;
        }

        tabEl.classList.remove("is-dragging");
        tabEl.style.transform = "";
        this.tabStripEl.classList.remove("is-reordering");
        document.body.classList.remove("is-dragging-tab");
        indicatorEl?.remove();
        indicatorEl = null;

        if (!cancelled && dropIndex !== fromIndex && dropIndex !== fromIndex + 1) {
          const targetIndex = dropIndex > fromIndex ? dropIndex - 1 : dropIndex;
          const [moved] = this.tabs.splice(fromIndex, 1);
          if (moved) {
            this.tabs.splice(targetIndex, 0, moved);
            this.renderTabsBar();
          }
        }

        window.setTimeout(() => {
          this.suppressNextTabClick = false;
        }, 0);
      };

      const onCancel = () => {
        cancelled = true;
        finishDrag();
      };

      window.addEventListener("pointermove", onPointerMove);
      window.addEventListener("pointerup", finishDrag);
      window.addEventListener("pointercancel", onCancel);
      window.addEventListener("keydown", onKeyDown, true);
    });
  }

  private setupPanelSplitters(): void {
    const bindSplitter = (
      splitterEl: HTMLElement,
      orientation: "col" | "row",
      onStart: (startEv: PointerEvent) => (ev: PointerEvent) => void,
    ) => {
      splitterEl.addEventListener("pointerdown", (event: PointerEvent) => {
        if (event.button !== 0) return;
        event.preventDefault();

        const moveHandler = onStart(event);
        splitterEl.classList.add("is-dragging");
        document.body.classList.add(orientation === "col" ? "is-resizing-col" : "is-resizing-row");

        try {
          splitterEl.setPointerCapture(event.pointerId);
        } catch {
          // Ignore unsupported pointer capture
        }

        const onMove = (moveEv: PointerEvent) => {
          moveEv.preventDefault();
          moveHandler(moveEv);
          this.scheduleFit(false);
        };

        let finished = false;
        const onEnd = () => {
          if (finished) return;
          finished = true;
          window.removeEventListener("pointermove", onMove);
          window.removeEventListener("pointerup", onEnd);
          window.removeEventListener("pointercancel", onEnd);
          splitterEl.removeEventListener("lostpointercapture", onEnd);

          splitterEl.classList.remove("is-dragging");
          document.body.classList.remove("is-resizing-col", "is-resizing-row");
          savePanelSizes(this.panelSizes);
          this.fitActiveTabNow();
        };

        window.addEventListener("pointermove", onMove);
        window.addEventListener("pointerup", onEnd);
        window.addEventListener("pointercancel", onEnd);
        splitterEl.addEventListener("lostpointercapture", onEnd);
      });
    };

    // 1. Left SFTP panel splitter (vertical)
    bindSplitter(this.splitterFilesEl, "col", (startEv) => {
      const startX = startEv.clientX;
      const startW = this.filesPanelEl.getBoundingClientRect().width;
      const workspaceW = this.workspaceEl.getBoundingClientRect().width || window.innerWidth;
      const rightW = this.rightDockEl.hidden ? 0 : this.rightDockEl.getBoundingClientRect().width;
      const maxW = Math.min(Math.floor(workspaceW * 0.45), Math.max(210, workspaceW - rightW - 240));

      return (ev: PointerEvent) => {
        const nextW = Math.round(clampVal(startW + (ev.clientX - startX), 210, maxW));
        this.panelSizes.filesWidth = nextW;
        this.filesPanelEl.style.width = `${nextW}px`;
      };
    });

    // 2. Bottom AI Chat splitter (horizontal)
    bindSplitter(this.splitterAiBottomEl, "row", (startEv) => {
      const startY = startEv.clientY;
      const startH = this.aiBottomSlotEl.getBoundingClientRect().height;
      const centerH = this.centerColEl.getBoundingClientRect().height || window.innerHeight - 90;
      const maxByScreen = Math.floor(window.innerHeight * 0.7);
      const maxH = Math.min(maxByScreen, Math.max(180, centerH - 120));

      return (ev: PointerEvent) => {
        const nextH = Math.round(clampVal(startH - (ev.clientY - startY), 180, maxH));
        this.panelSizes.aiBottomHeight = nextH;
        this.aiBottomSlotEl.style.height = `${nextH}px`;
      };
    });

    // 3. Right dock splitter (vertical — Chat IA right and/or Macros)
    bindSplitter(this.splitterRightEl, "col", (startEv) => {
      const startX = startEv.clientX;
      const startW = this.rightDockEl.getBoundingClientRect().width;
      const workspaceW = this.workspaceEl.getBoundingClientRect().width || window.innerWidth;
      const leftW = this.filesPanelEl.hidden ? 0 : this.filesPanelEl.getBoundingClientRect().width;
      const aiInRight = !this.aiRightSlotEl.hidden;

      const minW = aiInRight ? 280 : 220;
      const maxByScreen = Math.floor(window.innerWidth * (aiInRight ? 0.65 : 0.45));
      const maxW = Math.min(maxByScreen, Math.max(minW, workspaceW - leftW - 240));

      return (ev: PointerEvent) => {
        const nextW = Math.round(clampVal(startW - (ev.clientX - startX), minW, maxW));
        if (aiInRight) {
          this.panelSizes.aiRightWidth = nextW;
        } else {
          this.panelSizes.macrosWidth = nextW;
        }
        this.rightDockEl.style.width = `${nextW}px`;
      };
    });

    // 4. Right stacked splitter (horizontal — between Macros and Chat IA right)
    bindSplitter(this.splitterRightStackEl, "row", (startEv) => {
      const dockH = Math.max(280, this.rightDockEl.getBoundingClientRect().height - 6);
      const startY = startEv.clientY;
      const startMacrosH = this.macrosPanelEl.getBoundingClientRect().height;
      const minEach = Math.min(140, Math.floor(dockH * 0.3));

      return (ev: PointerEvent) => {
        const nextMacrosH = Math.round(
          clampVal(startMacrosH + (ev.clientY - startY), minEach, Math.max(minEach, dockH - minEach)),
        );
        this.panelSizes.rightStackRatio = clampVal(nextMacrosH / dockH, 0.2, 0.8);
        this.macrosPanelEl.style.flex = `0 0 ${nextMacrosH}px`;
        this.aiRightSlotEl.style.flex = "1 1 0%";
      };
    });
  }

  private applyPanelSizes(): void {
    const workspaceW = this.workspaceEl.getBoundingClientRect().width || window.innerWidth;
    const centerH = this.centerColEl.getBoundingClientRect().height || window.innerHeight - 90;

    const showFiles = !this.filesPanelEl.hidden;
    const showRightDock = !this.rightDockEl.hidden;
    const showAiRight = !this.aiRightSlotEl.hidden;
    const showMacros = !this.macrosPanelEl.hidden;
    const showAiBottom = !this.aiBottomSlotEl.hidden;

    let appliedLeftW = 0;
    if (showFiles) {
      const maxFilesW = Math.min(Math.floor(workspaceW * 0.45), Math.max(210, workspaceW - 260));
      appliedLeftW = Math.round(clampVal(this.panelSizes.filesWidth, 210, maxFilesW));
      this.filesPanelEl.style.width = `${appliedLeftW}px`;
    }

    if (showRightDock) {
      const minW = showAiRight ? 280 : 220;
      const targetW = showAiRight ? this.panelSizes.aiRightWidth : this.panelSizes.macrosWidth;
      const maxByScreen = Math.floor(window.innerWidth * (showAiRight ? 0.65 : 0.45));
      const maxRightW = Math.min(maxByScreen, Math.max(minW, workspaceW - appliedLeftW - 240));
      const appliedRightW = Math.round(clampVal(targetW, minW, maxRightW));
      this.rightDockEl.style.width = `${appliedRightW}px`;

      if (showMacros && showAiRight) {
        const pct = Math.round(clampVal(this.panelSizes.rightStackRatio, 0.2, 0.8) * 100);
        this.macrosPanelEl.style.flex = `0 0 ${pct}%`;
        this.aiRightSlotEl.style.flex = "1 1 0%";
      } else {
        this.macrosPanelEl.style.flex = "";
        this.aiRightSlotEl.style.flex = "";
      }
    }

    if (showAiBottom) {
      const maxByScreen = Math.floor(window.innerHeight * 0.7);
      const maxBottomH = Math.min(maxByScreen, Math.max(180, centerH - 120));
      const appliedBottomH = Math.round(clampVal(this.panelSizes.aiBottomHeight, 180, maxBottomH));
      this.aiBottomSlotEl.style.height = `${appliedBottomH}px`;
    }
  }

  private syncSidePanels(): void {
    const active = this.getActiveTab();
    const canShowPanels = Boolean(this.visible && active && active.status === "connected");
    const addr = active ? active.connectedAddress || active.host.addresses[0] || "" : "";

    const showFiles = canShowPanels && this.panelToggles.files;
    const showMacros = canShowPanels && this.panelToggles.macros;
    const showAi = canShowPanels && this.panelToggles.ai;
    const aiBottom = this.settings.ai.chatPosition === "bottom";

    this.sftpPanel.setSession(
      active ? active.id : null,
      active ? active.host : null,
      addr,
      showFiles,
    );

    this.macrosPanel.setVisible(showMacros);

    // Mount AiChatPanel dynamically into either the bottom or right dock without losing state
    const chatEl = this.aiChatPanel.getElement();
    const targetSlot = aiBottom ? this.aiBottomSlotEl : this.aiRightSlotEl;
    if (chatEl.parentElement !== targetSlot) {
      targetSlot.appendChild(chatEl);
    }

    const showAiBottom = showAi && aiBottom;
    const showAiRight = showAi && !aiBottom;
    const showRightDock = showMacros || showAiRight;
    const isRightStacked = showMacros && showAiRight;

    this.aiBottomSlotEl.hidden = !showAiBottom;
    this.aiRightSlotEl.hidden = !showAiRight;
    this.rightDockEl.hidden = !showRightDock;
    this.rightDockEl.classList.toggle("is-stacked", isRightStacked);

    this.splitterFilesEl.hidden = !showFiles;
    this.splitterAiBottomEl.hidden = !showAiBottom;
    this.splitterRightEl.hidden = !showRightDock;
    this.splitterRightStackEl.hidden = !isRightStacked;

    this.applyPanelSizes();

    this.aiChatPanel.setSession(
      active ? active.id : null,
      active ? active.host : null,
      addr,
      showAi,
    );
  }
}
