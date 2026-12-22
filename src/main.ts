import "./styles/main.css";

import {
  checkForUpdates,
  checkHostsStatus,
  deleteHost,
  deleteMacro,
  destroyWindow,
  getAppInfo,
  getSettings,
  isWindowMaximized,
  listHosts,
  listMacros,
  minimizeWindow,
  onAiChatEvent,
  onSshData,
  onSshStatus,
  onWindowResized,
  saveHost,
  saveMacro,
  saveSettings,
  startWindowDragging,
  toggleMaximizeWindow,
} from "./api";
import { icons } from "./icons";
import type {
  ActiveView,
  AppInfo,
  AppSettings,
  Host,
  HostProbeState,
  MacroInput,
  MacroItem,
  PanelTogglesState,
  SidePanelKey,
  UpdateInfo,
} from "./types";
import { openAboutModal } from "./ui/aboutModal";
import { openConfigModal, type ConfigTab } from "./ui/configModal";
import { openHostModal } from "./ui/hostModal";
import { HostsView } from "./ui/hostsView";
import { confirmDialog, escapeHtml, setModalClosedCallback, showToast } from "./ui/modal";
import { openMultiExecModal } from "./ui/multiExecModal";
import { TerminalView } from "./ui/terminalView";
import { openUpdateModal } from "./ui/updateModal";

const DEFAULT_SETTINGS: AppSettings = {
  fontSize: 14,
  cursorStyle: "bar",
  cursorBlink: true,
  scrollback: 5000,
  connectTimeoutSecs: 15,
  ai: {
    provider: "openrouter",
    openrouter: {
      apiKeys: [],
      activeKeyIndex: 0,
      model: "openai/gpt-4o-mini",
    },
    gemini: {
      apiKeys: [],
      activeKeyIndex: 0,
      model: "gemini-2.5-flash",
    },
    maxIterations: 6,
    chatPosition: "right",
    autoFallback: true,
    systemPrompt: "",
    requireDestructiveConfirmation: true,
    defaultReadOnlyMode: false,
    openrouterAutoFree: false,
    showAiCommandCards: false,
    autoContinueUntilDone: true,
  },
};

class AppController {
  private root: HTMLElement;
  private appInfo: AppInfo = {
    name: "NucleoDTI Terminal",
    version: "0.1.0",
    configDir: "",
    os: "",
    arch: "",
  };
  private settings: AppSettings = structuredClone(DEFAULT_SETTINGS);
  private hosts: Host[] = [];
  private macros: MacroItem[] = [];
  private availableUpdate: UpdateInfo | null = null;
  private activeView: ActiveView = "hosts";
  private panelToggles: PanelTogglesState = {
    ai: false,
    files: false,
    macros: false,
  };
  private maximized = false;
  private statusProbeCounter = 0;

  private hostsView!: HostsView;
  private terminalView!: TerminalView;

  private hostsPane!: HTMLElement;
  private terminalPane!: HTMLElement;
  private navHostsBtn!: HTMLButtonElement;
  private navTerminalBtn!: HTMLButtonElement;
  private navTerminalBadge!: HTMLElement;
  private panelButtons!: Record<SidePanelKey, HTMLButtonElement>;
  private updateBtn!: HTMLButtonElement;
  private updateBtnLabel!: HTMLElement;
  private aboutVersionBadge!: HTMLElement;
  private maxBtn!: HTMLButtonElement;

  constructor(root: HTMLElement) {
    this.root = root;
  }

  public async init(): Promise<void> {
    this.renderShell();

    this.hostsView = new HostsView(this.hostsPane, {
      onAddHost: () => this.openCreateHostModal(),
      onEditHost: (host) => this.openEditHostModal(host),
      onDeleteHost: (host) => void this.handleDeleteHost(host),
      onConnectHost: (host) => void this.handleConnectHost(host),
      onRefreshStatus: () => void this.refreshHostsStatus(),
      onOpenMultiExec: () => this.openMultiExec(),
    });

    this.terminalView = new TerminalView(this.terminalPane, this.settings, {
      onStateChange: () => this.syncTopBarState(),
      onGoToHosts: () => this.switchView("hosts"),
      onRequestClosePanel: (panel) => this.togglePanel(panel, false),
      onOpenAiConfig: () => this.openSettingsModal("ai"),
      onAiKeyRotated: () => void this.reloadSettingsSilently(),
      onSaveMacro: (input) => this.handleSaveMacro(input),
      onDeleteMacro: (macro) => this.handleDeleteMacro(macro),
    });

    setModalClosedCallback(() => {
      if (this.activeView === "terminal") {
        this.terminalView.focusActiveTerminal();
      }
    });

    this.wireTopBarEvents();

    const [info, settings, hosts, macros, maximized] = await Promise.all([
      getAppInfo().catch(() => this.appInfo),
      getSettings().catch(() => structuredClone(DEFAULT_SETTINGS)),
      listHosts().catch(() => [] as Host[]),
      listMacros().catch(() => [] as MacroItem[]),
      isWindowMaximized().catch(() => false),
    ]);

    this.appInfo = info;
    this.settings = settings;
    this.hosts = hosts;
    this.macros = macros;
    this.maximized = maximized;

    this.aboutVersionBadge.textContent = `v${this.appInfo.version}`;
    this.updateMaximizeButton();
    this.hostsView.setHosts(this.hosts);
    this.terminalView.setMacros(this.macros);
    this.terminalView.applySettings(this.settings);
    this.syncTopBarState();

    // Non-blocking background tasks: TCP host status probe + GitHub Release update check
    if (this.hosts.length > 0) {
      void this.refreshHostsStatus();
    }
    void this.runBackgroundUpdateCheck();

    await Promise.all([
      onSshData((ev) => this.terminalView.handleDataEvent(ev)),
      onSshStatus((ev) => this.terminalView.handleStatusEvent(ev)),
      onAiChatEvent((ev) => this.terminalView.handleAiChatEvent(ev)),
      onWindowResized(() => {
        void isWindowMaximized()
          .then((isMax) => {
            this.maximized = isMax;
            this.updateMaximizeButton();
          })
          .catch(() => {});
        this.terminalView.scheduleFit(false);
      }),
    ]);

    window.addEventListener("resize", () => {
      this.terminalView.scheduleFit(false);
    });
  }

  private renderShell(): void {
    this.root.innerHTML = `
      <div class="app-shell">
        <header class="topbar" id="topbar">
          <div class="topbar__left">
            <div class="brand">
              <span class="brand__icon">${icons.brand}</span>
              <span class="brand__title">NucleoDTI</span>
            </div>

            <nav class="pill-group" aria-label="Navegacao principal">
              <button type="button" class="nav-pill is-active" id="nav-hosts" data-view="hosts">
                <span class="nav-pill__icon">${icons.hosts}</span>
                <span>Hosts</span>
              </button>
              <button type="button" class="nav-pill" id="nav-terminal" data-view="terminal">
                <span class="nav-pill__icon">${icons.terminal}</span>
                <span>Terminal</span>
                <span class="nav-pill__badge" id="nav-terminal-badge" hidden>0</span>
              </button>
            </nav>

            <span class="topbar__divider" aria-hidden="true"></span>

            <div class="pill-group pill-group--tools" role="group" aria-label="Paineis de sessao SSH">
              <button
                type="button"
                class="nav-pill nav-pill--toggle"
                id="toggle-ai"
                data-panel="ai"
                aria-pressed="false"
                title="Alternar painel Chat IA (exibido no Terminal com sessao SSH ativa)"
              >
                <span class="nav-pill__icon">${icons.ai}</span>
                <span>Chat IA</span>
              </button>
              <button
                type="button"
                class="nav-pill nav-pill--toggle"
                id="toggle-files"
                data-panel="files"
                aria-pressed="false"
                title="Alternar painel Arquivos SFTP (exibido no Terminal com sessao SSH ativa)"
              >
                <span class="nav-pill__icon">${icons.files}</span>
                <span>Arquivos</span>
              </button>
              <button
                type="button"
                class="nav-pill nav-pill--toggle"
                id="toggle-macros"
                data-panel="macros"
                aria-pressed="false"
                title="Alternar painel Macros (exibido no Terminal com sessao SSH ativa)"
              >
                <span class="nav-pill__icon">${icons.macros}</span>
                <span>Macros</span>
              </button>
            </div>
          </div>

          <div class="topbar__drag-spacer"></div>

          <div class="topbar__right">
            <button
              type="button"
              class="nav-pill nav-pill--update"
              id="btn-update-available"
              title="Nova versao disponivel"
              hidden
            >
              <span class="nav-pill__icon">${icons.update}</span>
              <span id="btn-update-label">v0.0.0</span>
            </button>

            <div class="pill-group">
              <button type="button" class="nav-pill" id="btn-config" title="Configuracoes">
                <span class="nav-pill__icon">${icons.config}</span>
                <span>Config</span>
              </button>
              <button type="button" class="nav-pill" id="btn-about" title="Sobre o aplicativo">
                <span class="nav-pill__icon">${icons.about}</span>
                <span>Sobre</span>
                <span class="version-chip" id="about-version-badge">v${escapeHtml(this.appInfo.version)}</span>
              </button>
            </div>

            <div class="window-controls" aria-label="Controles da janela">
              <button type="button" class="win-btn" id="win-minimize" title="Minimizar">
                ${icons.minimize}
              </button>
              <button type="button" class="win-btn" id="win-maximize" title="Maximizar">
                ${icons.maximize}
              </button>
              <button type="button" class="win-btn win-btn--close" id="win-close" title="Fechar">
                ${icons.close}
              </button>
            </div>
          </div>
        </header>

        <main class="app-main">
          <section class="view-pane" id="view-hosts"></section>
          <section class="view-pane" id="view-terminal" hidden></section>
        </main>
      </div>
    `;

    this.hostsPane = this.root.querySelector<HTMLElement>("#view-hosts")!;
    this.terminalPane = this.root.querySelector<HTMLElement>("#view-terminal")!;
    this.navHostsBtn = this.root.querySelector<HTMLButtonElement>("#nav-hosts")!;
    this.navTerminalBtn = this.root.querySelector<HTMLButtonElement>("#nav-terminal")!;
    this.navTerminalBadge = this.root.querySelector<HTMLElement>("#nav-terminal-badge")!;
    this.updateBtn = this.root.querySelector<HTMLButtonElement>("#btn-update-available")!;
    this.updateBtnLabel = this.root.querySelector<HTMLElement>("#btn-update-label")!;
    this.aboutVersionBadge = this.root.querySelector<HTMLElement>("#about-version-badge")!;
    this.maxBtn = this.root.querySelector<HTMLButtonElement>("#win-maximize")!;

    this.panelButtons = {
      ai: this.root.querySelector<HTMLButtonElement>("#toggle-ai")!,
      files: this.root.querySelector<HTMLButtonElement>("#toggle-files")!,
      macros: this.root.querySelector<HTMLButtonElement>("#toggle-macros")!,
    };
  }

  private wireTopBarEvents(): void {
    const topbar = this.root.querySelector<HTMLElement>("#topbar")!;

    topbar.addEventListener("mousedown", (event) => {
      if (event.button !== 0) return;
      const target = event.target as HTMLElement;
      if (target.closest("button, input, select, a")) return;
      if (event.detail === 2) {
        void toggleMaximizeWindow().then((isMax) => {
          this.maximized = isMax;
          this.updateMaximizeButton();
        });
      } else {
        void startWindowDragging();
      }
    });

    this.navHostsBtn.addEventListener("click", () => this.switchView("hosts"));
    this.navTerminalBtn.addEventListener("click", () => this.switchView("terminal"));

    (Object.keys(this.panelButtons) as SidePanelKey[]).forEach((panelKey) => {
      this.panelButtons[panelKey].addEventListener("click", () => {
        this.togglePanel(panelKey);
      });
    });

    this.updateBtn.addEventListener("click", () => {
      if (this.availableUpdate) {
        openUpdateModal(this.availableUpdate);
      }
    });

    this.root.querySelector<HTMLButtonElement>("#btn-config")!.addEventListener("click", () => {
      this.openSettingsModal("terminal");
    });

    this.root.querySelector<HTMLButtonElement>("#btn-about")!.addEventListener("click", () => {
      openAboutModal(this.appInfo);
    });

    this.root.querySelector<HTMLButtonElement>("#win-minimize")!.addEventListener("click", () => {
      void minimizeWindow();
    });

    this.maxBtn.addEventListener("click", () => {
      void toggleMaximizeWindow().then((isMax) => {
        this.maximized = isMax;
        this.updateMaximizeButton();
      });
    });

    this.root.querySelector<HTMLButtonElement>("#win-close")!.addEventListener("click", () => {
      void this.handleWindowClose();
    });
  }

  private openSettingsModal(initialTab: ConfigTab): void {
    openConfigModal({
      settings: this.settings,
      appInfo: this.appInfo,
      activeHostContext: this.terminalView.getActiveHostContext(),
      initialTab,
      onSave: async (updated) => {
        const saved = await saveSettings(updated);
        this.settings = saved;
        this.terminalView.applySettings(saved);
        showToast("Configuracoes salvas com sucesso.", "success");
      },
      onDataImported: async () => {
        await this.reloadAllDataAfterImport();
      },
    });
  }

  private async reloadSettingsSilently(): Promise<void> {
    try {
      const latest = await getSettings();
      this.settings = latest;
      this.terminalView.applySettings(latest);
    } catch {
      // Ignore silent refresh error
    }
  }

  private async reloadAllDataAfterImport(): Promise<void> {
    const [hosts, macros, settings] = await Promise.all([
      listHosts().catch(() => this.hosts),
      listMacros().catch(() => this.macros),
      getSettings().catch(() => this.settings),
    ]);
    this.hosts = hosts;
    this.macros = macros;
    this.settings = settings;
    this.hostsView.setHosts(this.hosts);
    this.terminalView.setMacros(this.macros);
    this.terminalView.applySettings(this.settings);
    if (this.hosts.length > 0) {
      void this.refreshHostsStatus();
    }
  }

  private async runBackgroundUpdateCheck(): Promise<void> {
    try {
      const update = await checkForUpdates();
      if (!update) return;
      this.availableUpdate = update;
      this.updateBtnLabel.textContent = `v${update.latestVersion}`;
      this.updateBtn.title = `Nova versao disponivel: v${update.latestVersion} (atual v${update.currentVersion})`;
      this.updateBtn.hidden = false;
    } catch {
      // Fail silently when offline or GitHub API is unreachable
    }
  }

  private updateMaximizeButton(): void {
    this.maxBtn.innerHTML = this.maximized ? icons.restore : icons.maximize;
    this.maxBtn.title = this.maximized ? "Restaurar" : "Maximizar";
  }

  private switchView(view: ActiveView): void {
    this.activeView = view;
    this.hostsPane.hidden = view !== "hosts";
    this.terminalPane.hidden = view !== "terminal";

    this.navHostsBtn.classList.toggle("is-active", view === "hosts");
    this.navTerminalBtn.classList.toggle("is-active", view === "terminal");

    this.terminalView.setVisible(view === "terminal");
    this.syncTopBarState();
  }

  private togglePanel(panel: SidePanelKey, forceValue?: boolean): void {
    const next = typeof forceValue === "boolean" ? forceValue : !this.panelToggles[panel];
    this.panelToggles = {
      ...this.panelToggles,
      [panel]: next,
    };
    this.terminalView.setPanelToggles(this.panelToggles);
    this.syncTopBarState();

    if (this.activeView === "terminal" && this.terminalView.hasActiveSshSession()) {
      this.terminalView.focusActiveTerminal();
    }
  }

  private syncTopBarState(): void {
    const tabCount = this.terminalView.getTabCount();
    this.navTerminalBadge.hidden = tabCount === 0;
    this.navTerminalBadge.textContent = String(tabCount);

    const hasActiveSsh = this.terminalView.hasActiveSshSession();

    const panelLabels: Record<SidePanelKey, string> = {
      ai: "Chat IA",
      files: "Arquivos",
      macros: "Macros",
    };

    (Object.keys(this.panelButtons) as SidePanelKey[]).forEach((key) => {
      const btn = this.panelButtons[key];
      const toggledOn = this.panelToggles[key];
      btn.disabled = false;
      btn.classList.toggle("is-active", toggledOn);
      btn.setAttribute("aria-pressed", toggledOn ? "true" : "false");
      btn.title =
        this.activeView === "terminal" && hasActiveSsh
          ? toggledOn
            ? `Ocultar painel ${panelLabels[key]}`
            : `Exibir painel ${panelLabels[key]}`
          : toggledOn
            ? `${panelLabels[key]} ativado (sera exibido no Terminal com sessao SSH ativa)`
            : `Ativar ${panelLabels[key]} (exibido no Terminal com sessao SSH ativa)`;
    });
  }

  private async refreshHostsStatus(hostIds?: string[]): Promise<void> {
    if (this.hosts.length === 0) return;

    const probeId = ++this.statusProbeCounter;
    this.hostsView.setCheckingStatus(true, hostIds);

    try {
      const results = await checkHostsStatus(hostIds, 1500);
      if (probeId !== this.statusProbeCounter && !hostIds) {
        return;
      }
      const next = new Map<string, HostProbeState>();
      for (const item of results) {
        next.set(item.hostId, {
          state: item.online ? "online" : "offline",
          latencyMs: item.latencyMs,
          error: item.error,
        });
      }
      this.hostsView.setHostStatuses(next);
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      if (probeId === this.statusProbeCounter) {
        this.hostsView.setCheckingStatus(false);
      }
    }
  }

  private openMultiExec(): void {
    if (this.hosts.length === 0) {
      showToast("Cadastre ao menos um host para usar Execucao em Massa.", "info");
      return;
    }
    openMultiExecModal({
      hosts: this.hosts,
      statuses: this.hostsView.getStatusSnapshot(),
    });
  }

  private openCreateHostModal(): void {
    openHostModal({
      existingGroups: this.hostsView.getExistingGroups(),
      onSave: async (input) => {
        const saved = await saveHost(input);
        this.hosts.push(saved);
        this.hostsView.setHosts(this.hosts);
        showToast(`Host "${saved.name}" adicionado.`, "success");
        void this.refreshHostsStatus([saved.id]);
      },
    });
  }

  private openEditHostModal(host: Host): void {
    openHostModal({
      host,
      existingGroups: this.hostsView.getExistingGroups(),
      onSave: async (input) => {
        const saved = await saveHost(input);
        const idx = this.hosts.findIndex((h) => h.id === saved.id);
        if (idx >= 0) {
          this.hosts[idx] = saved;
        } else {
          this.hosts.push(saved);
        }
        this.hostsView.setHosts(this.hosts);
        this.terminalView.syncUpdatedHost(saved);
        showToast(`Host "${saved.name}" atualizado.`, "success");
        void this.refreshHostsStatus([saved.id]);
      },
    });
  }

  private async handleDeleteHost(host: Host): Promise<void> {
    const confirmed = await confirmDialog({
      title: "Excluir host?",
      message: `Tem certeza que deseja remover "${host.name}" da sua lista de hosts?`,
      detail: `${host.username}@${host.addresses[0] || ""}:${host.port}`,
      confirmLabel: "Excluir Host",
      cancelLabel: "Cancelar",
      variant: "danger",
    });

    if (!confirmed) return;

    try {
      await deleteHost(host.id);
      this.hosts = this.hosts.filter((h) => h.id !== host.id);
      this.hostsView.setHosts(this.hosts);
      showToast(`Host "${host.name}" removido.`, "info");
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    }
  }

  private async handleSaveMacro(input: MacroInput): Promise<void> {
    const saved = await saveMacro(input);
    const idx = this.macros.findIndex((m) => m.id === saved.id);
    if (idx >= 0) {
      this.macros[idx] = saved;
    } else {
      this.macros.push(saved);
    }
    this.terminalView.setMacros(this.macros);
    showToast(`Macro "${saved.title}" salva.`, "success");
  }

  private async handleDeleteMacro(macro: MacroItem): Promise<void> {
    try {
      await deleteMacro(macro.id);
      this.macros = this.macros.filter((m) => m.id !== macro.id);
      this.terminalView.setMacros(this.macros);
      showToast(`Macro "${macro.title}" excluida.`, "info");
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    }
  }

  private async handleConnectHost(host: Host): Promise<void> {
    this.switchView("terminal");
    await this.terminalView.openHost(host);
  }

  private async handleWindowClose(): Promise<void> {
    const activeCount = this.terminalView.getActiveSessionCount();
    if (activeCount > 0) {
      const confirmed = await confirmDialog({
        title: "Encerrar NucleoDTI Terminal?",
        message:
          activeCount === 1
            ? "Existe 1 sessao SSH ativa. Deseja desconectar e fechar o aplicativo?"
            : `Existem ${activeCount} sessoes SSH ativas. Deseja desconectar todas e fechar o aplicativo?`,
        confirmLabel: "Desconectar e Sair",
        cancelLabel: "Cancelar",
        variant: "danger",
      });
      if (!confirmed) return;
      await this.terminalView.disconnectAllSessions();
    }
    await destroyWindow();
  }
}

const appRoot = document.querySelector<HTMLElement>("#app");
if (appRoot) {
  const controller = new AppController(appRoot);
  void controller.init();
}
