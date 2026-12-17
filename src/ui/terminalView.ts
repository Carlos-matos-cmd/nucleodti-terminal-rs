import { FitAddon } from "@xterm/addon-fit";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { Terminal } from "@xterm/xterm";
import "@xterm/xterm/css/xterm.css";

import {
  decodeBase64ToBytes,
  sshConnect,
  sshDisconnect,
  sshResize,
  sshWriteText,
} from "../api";
import { icons } from "../icons";
import type {
  AppSettings,
  Host,
  SidePanelType,
  SshDataEvent,
  SshSessionStatus,
  SshStatusEvent,
} from "../types";
import { confirmDialog, escapeHtml, showToast } from "./modal";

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
  onRequestClosePanel: () => void;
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
  private activePanel: SidePanelType = null;
  private visible = false;

  private tabStripEl!: HTMLElement;
  private tabMetaEl!: HTMLElement;
  private stageEl!: HTMLElement;
  private panesEl!: HTMLElement;
  private emptyEl!: HTMLElement;
  private sidePanelEl!: HTMLElement;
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

        <div class="terminal-workspace">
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

          <aside class="side-panel" id="terminal-side-panel" hidden></aside>
        </div>
      </div>
    `;

    this.tabStripEl = this.container.querySelector<HTMLElement>("#terminal-tabs-strip")!;
    this.tabMetaEl = this.container.querySelector<HTMLElement>("#terminal-tabs-meta")!;
    this.stageEl = this.container.querySelector<HTMLElement>("#terminal-stage")!;
    this.panesEl = this.container.querySelector<HTMLElement>("#terminal-panes")!;
    this.emptyEl = this.container.querySelector<HTMLElement>("#terminal-empty")!;
    this.sidePanelEl = this.container.querySelector<HTMLElement>("#terminal-side-panel")!;

    this.container.querySelector<HTMLButtonElement>("#btn-go-hosts")!.addEventListener("click", () => {
      this.callbacks.onGoToHosts();
    });

    this.tabStripEl.addEventListener("click", (event) => {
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

    // Middle click closes tab
    this.tabStripEl.addEventListener("auxclick", (event) => {
      if (event.button !== 1) return;
      const tabEl = (event.target as HTMLElement).closest<HTMLElement>("[data-tab-id]");
      if (tabEl?.dataset.tabId) {
        event.preventDefault();
        void this.requestCloseTab(tabEl.dataset.tabId);
      }
    });

    this.tabMetaEl.addEventListener("click", (event) => {
      const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-reconnect-tab]");
      if (btn?.dataset.reconnectTab) {
        void this.reconnectTab(btn.dataset.reconnectTab);
      }
    });

    this.sidePanelEl.addEventListener("click", (event) => {
      const closeBtn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-close-panel]");
      if (closeBtn) {
        this.callbacks.onRequestClosePanel();
      }
    });

    // Clicking anywhere on the terminal stage always restores focus to the active xterm.
    this.stageEl.addEventListener("pointerdown", () => {
      if (this.visible && this.activeTabId) {
        requestAnimationFrame(() => this.focusActiveTerminal());
      }
    });

    this.resizeObserver = new ResizeObserver(() => {
      this.scheduleFit();
    });
    this.resizeObserver.observe(this.stageEl);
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

  public hasAnyConnectedSession(): boolean {
    return this.tabs.some((t) => t.status === "connected");
  }

  public setVisible(isVisible: boolean): void {
    this.visible = isVisible;
    if (isVisible) {
      this.scheduleFit(true);
    }
  }

  public setSidePanel(panel: SidePanelType): void {
    if (panel && !this.hasActiveSshSession()) {
      this.activePanel = null;
    } else {
      this.activePanel = panel;
    }
    this.renderSidePanel();
    this.scheduleFit(false);
  }

  public getSidePanel(): SidePanelType {
    return this.activePanel;
  }

  public applySettings(settings: AppSettings): void {
    this.settings = { ...settings };
    for (const tab of this.tabs) {
      tab.term.options.fontSize = settings.fontSize;
      tab.term.options.cursorStyle = settings.cursorStyle;
      tab.term.options.cursorBlink = settings.cursorBlink;
      tab.term.options.scrollback = settings.scrollback;
    }
    this.scheduleFit(false);
  }

  public syncUpdatedHost(updatedHost: Host): void {
    let changed = false;
    for (const tab of this.tabs) {
      if (tab.host.id === updatedHost.id) {
        tab.host = { ...updatedHost, addresses: [...updatedHost.addresses], tags: [...updatedHost.tags] };
        changed = true;
      }
    }
    if (changed) {
      this.renderTabsBar();
      this.renderSidePanel();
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
      host: { ...host, addresses: [...host.addresses], tags: [...host.tags] },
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

      // Ctrl+Shift+C: Copy selection without interrupting the remote process
      if (event.ctrlKey && event.shiftKey && event.code === "KeyC") {
        const selected = term.getSelection();
        if (selected) {
          void navigator.clipboard?.writeText(selected).catch(() => {});
        }
        return false;
      }

      // Ctrl+Shift+V: Paste clipboard text into remote PTY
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
    this.renderSidePanel();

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
      });
    } catch (err) {
      const msg = typeof err === "string" ? err : String(err);
      tab.status = "error";
      tab.statusMessage = msg;
      tab.term.write(`\x1b[38;2;248;113;113m[NucleoDTI] ${msg}\x1b[0m\r\n`);
      this.renderTabsBar();
      this.renderSidePanel();
      this.callbacks.onStateChange();
    }
  }

  public async reconnectTab(sessionId: string): Promise<void> {
    const tab = this.tabs.find((t) => t.id === sessionId);
    if (!tab || tab.status === "connecting" || tab.status === "connected") return;

    tab.term.write("\r\n\x1b[38;2;56;189;248m--- Reconectando sessao SSH ---\x1b[0m\r\n");
    this.fitTab(tab, false);
    this.focusActiveTerminal();
    await this.startSshConnection(tab);
  }

  public selectTab(sessionId: string): void {
    const target = this.tabs.find((t) => t.id === sessionId);
    if (!target) return;

    this.activeTabId = sessionId;
    if (!this.hasActiveSshSession()) {
      this.activePanel = null;
    }
    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.renderSidePanel();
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

  public async disconnectAllSessions(): Promise<void> {
    await Promise.all(
      this.tabs
        .filter((t) => t.status === "connected" || t.status === "connecting")
        .map((t) => sshDisconnect(t.id).catch(() => {})),
    );
  }

  private removeTab(sessionId: string): void {
    const idx = this.tabs.findIndex((t) => t.id === sessionId);
    if (idx === -1) return;

    const [removed] = this.tabs.splice(idx, 1);
    removed.term.dispose();
    removed.paneEl.remove();

    if (this.activeTabId === sessionId) {
      const next = this.tabs[idx] || this.tabs[idx - 1] || null;
      this.activeTabId = next ? next.id : null;
    }

    if (!this.hasActiveSshSession()) {
      this.activePanel = null;
    }

    this.updateVisibilityContainers();
    this.renderTabsBar();
    this.renderSidePanel();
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

    if (!this.hasActiveSshSession()) {
      this.activePanel = null;
    }

    this.renderTabsBar();
    this.renderSidePanel();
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
            title="${escapeHtml(tab.host.name)} — ${escapeHtml(statusTitle)}"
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
    `;
  }

  private renderSidePanel(): void {
    const active = this.getActiveTab();
    if (!this.activePanel || !active || active.status !== "connected") {
      this.sidePanelEl.hidden = true;
      this.sidePanelEl.innerHTML = "";
      return;
    }

    const panelConfig: Record<
      Exclude<SidePanelType, null>,
      { title: string; icon: string; subtitle: string; body: string }
    > = {
      ai: {
        title: "Chat IA",
        icon: icons.ai,
        subtitle: "Assistente contextual da sessao SSH",
        body: "Painel preparado para a Fase 2. Quando ativado, o agente de IA tera contexto do host conectado e do sistema operacional para auxiliar em diagnosticos e comandos.",
      },
      files: {
        title: "Arquivos",
        icon: icons.files,
        subtitle: "Explorador SFTP da sessao ativa",
        body: "Painel preparado para a Fase 2. Permitira navegar diretorios remotos, enviar e baixar arquivos diretamente sobre o canal SSH autenticado.",
      },
      macros: {
        title: "Macros",
        icon: icons.macros,
        subtitle: "Snippets e comandos rapidos por OS",
        body: "Painel preparado para a Fase 2. Permitira organizar e disparar sequencias de comandos recorrentes com um clique no terminal ativo.",
      },
    };

    const meta = panelConfig[this.activePanel];
    const addr = active.connectedAddress || active.host.addresses[0] || "";

    this.sidePanelEl.hidden = false;
    this.sidePanelEl.innerHTML = `
      <div class="side-panel__header">
        <div class="side-panel__title-group">
          <span class="side-panel__icon">${meta.icon}</span>
          <div>
            <h3 class="side-panel__title">${escapeHtml(meta.title)}</h3>
            <p class="side-panel__subtitle">${escapeHtml(meta.subtitle)}</p>
          </div>
        </div>
        <button type="button" class="icon-btn" data-close-panel="true" title="Fechar painel">${icons.close}</button>
      </div>

      <div class="side-panel__context">
        <div class="side-panel__context-row">
          <span class="term-tab__dot term-tab__dot--connected"></span>
          <strong>${escapeHtml(active.host.name)}</strong>
        </div>
        <code class="side-panel__endpoint">${escapeHtml(active.host.username)}@${escapeHtml(addr)}:${active.host.port}</code>
        <span class="badge badge--os badge--compact">${escapeHtml(active.host.os)}</span>
      </div>

      <div class="side-panel__body">
        <div class="side-panel__placeholder">
          <div class="side-panel__placeholder-icon">${meta.icon}</div>
          <h4>Pronto para integracao</h4>
          <p>${escapeHtml(meta.body)}</p>
        </div>
      </div>
    `;
  }
}
