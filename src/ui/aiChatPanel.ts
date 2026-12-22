import { aiChatCancel, aiChatSend, aiResolveApproval } from "../api";
import { icons } from "../icons";
import type { AiChatEvent, AiHistoryMessage, AiProviderId, AiSettings, Host } from "../types";
import { escapeHtml, notifyModalClosed, showToast } from "./modal";

type ChatFeedItem =
  | { kind: "user"; content: string }
  | { kind: "assistant"; content: string; meta?: string }
  | { kind: "notice"; content: string; muted?: boolean }
  | { kind: "error"; content: string }
  | {
      kind: "paused";
      id: string;
      content: string;
      pauseReason?: string | null;
      command?: string | null;
      resumed?: boolean;
    }
  | {
      kind: "tool";
      id: string;
      command: string;
      reason: string;
      status: "running" | "done" | "blocked";
      output?: string;
      exitCode?: number | null;
      expanded?: boolean;
    };

interface SessionChatState {
  items: ChatFeedItem[];
  history: AiHistoryMessage[];
  busy: boolean;
  cancelling: boolean;
  activeRequestId: string | null;
  activeCommandCount: number;
  runningCommand: boolean;
  awaitingApproval: boolean;
  startedAtMs: number | null;
  currentStep: number;
  maxSteps: number | null;
  currentAction: string;
  readOnly: boolean;
  userToggledReadOnly: boolean;
  lastUsedProvider: AiProviderId | null;
  lastUsedModel: string | null;
}

function formatElapsedTime(startedAtMs: number | null): string {
  if (!startedAtMs) return "0s";
  const totalSecs = Math.max(0, Math.floor((Date.now() - startedAtMs) / 1000));
  if (totalSecs < 60) {
    return `${totalSecs}s`;
  }
  const mins = Math.floor(totalSecs / 60);
  const secs = totalSecs % 60;
  return `${mins}m ${secs < 10 ? `0${secs}` : secs}s`;
}

export interface AiChatPanelCallbacks {
  onClose: () => void;
  onOpenAiConfig: () => void;
  onKeyRotated: () => void;
  onRunInTerminal: (command: string) => void;
}

function generateId(prefix: string): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return `${prefix}-${crypto.randomUUID()}`;
  }
  return `${prefix}-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`;
}

/**
 * Lightweight, XSS-safe markdown formatter supporting fenced code blocks with Copy & Run buttons,
 * inline code, bold text, and line breaks.
 */
function renderSafeMarkdown(raw: string): string {
  const parts: string[] = [];
  const fenceRegex = /```([a-zA-Z0-9_+-]*)\n?([\s\S]*?)```/g;
  let lastIndex = 0;
  let match: RegExpExecArray | null;

  const formatInline = (segment: string): string => {
    let safe = escapeHtml(segment);
    safe = safe.replace(/`([^`\n]+)`/g, '<code class="chat-inline-code">$1</code>');
    safe = safe.replace(/\*\*([^*\n]+)\*\*/g, "<strong>$1</strong>");
    return safe.replace(/\n/g, "<br>");
  };

  while ((match = fenceRegex.exec(raw)) !== null) {
    if (match.index > lastIndex) {
      parts.push(`<div class="chat-text-block">${formatInline(raw.slice(lastIndex, match.index))}</div>`);
    }
    const lang = (match[1] || "shell").trim();
    const code = match[2].replace(/\n$/, "");
    parts.push(`
      <div class="chat-code-block">
        <div class="chat-code-block__bar">
          <span class="chat-code-block__lang">${escapeHtml(lang)}</span>
          <div class="chat-code-block__actions">
            <button type="button" class="chat-tool-btn chat-tool-btn--run" data-run-terminal="${escapeHtml(code)}" title="Enviar comando direto para o terminal SSH">
              <span class="chat-tool-btn__icon">${icons.terminal}</span>
              <span>Rodar</span>
            </button>
            <button type="button" class="chat-tool-btn" data-copy-code="${escapeHtml(code)}" title="Copiar comando">
              <span class="chat-tool-btn__icon">${icons.copy}</span>
              <span>Copiar</span>
            </button>
          </div>
        </div>
        <pre><code>${escapeHtml(code)}</code></pre>
      </div>
    `);
    lastIndex = fenceRegex.lastIndex;
  }

  if (lastIndex < raw.length) {
    parts.push(`<div class="chat-text-block">${formatInline(raw.slice(lastIndex))}</div>`);
  }

  return parts.join("");
}

function openCriticalCommandApprovalModal(params: {
  command: string;
  reason: string;
  matchedPattern: string;
  hostName: string;
}): Promise<boolean> {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "modal-backdrop";
    backdrop.style.zIndex = "1150";
    backdrop.setAttribute("role", "dialog");
    backdrop.setAttribute("aria-modal", "true");

    backdrop.innerHTML = `
      <div class="modal modal--md modal--danger-border">
        <div class="modal__header modal__header--danger">
          <div class="modal__title-row">
            <span class="modal__icon modal__icon--danger">${icons.shield}</span>
            <h2 class="modal__title">Trava de Seguranca — Comando Critico</h2>
          </div>
          <button type="button" class="icon-btn" data-approval-action="block" title="Bloquear">${icons.close}</button>
        </div>

        <div class="modal__body">
          <p class="confirm-message">
            O agente de IA solicitou a execucao de um comando potencialmente destrutivo em
            <strong>${escapeHtml(params.hostName)}</strong>.
          </p>

          <div class="critical-pattern-row">
            <span class="badge badge--error">Padrao detectado: ${escapeHtml(params.matchedPattern)}</span>
          </div>

          <pre class="critical-cmd-box"><code>${escapeHtml(params.command)}</code></pre>

          ${
            params.reason
              ? `<p class="form-hint" style="margin-top: 10px;"><strong>Motivo informado pela IA:</strong> ${escapeHtml(params.reason)}</p>`
              : ""
          }
          <p class="form-hint" style="margin-top: 8px;">
            Revise cuidadosamente o comando acima. Clique em <strong>Autorizar Execucao</strong> apenas se tiver certeza absoluta.
          </p>
        </div>

        <div class="modal__footer">
          <button type="button" class="btn btn--subtle" data-approval-action="block">Bloquear</button>
          <button type="button" class="btn btn--danger" data-approval-action="approve">Autorizar Execucao</button>
        </div>
      </div>
    `;

    let settled = false;
    const finish = (approved: boolean) => {
      if (settled) return;
      settled = true;
      window.removeEventListener("keydown", onKeyDown, true);
      backdrop.remove();
      notifyModalClosed();
      resolve(approved);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish(false);
      }
    };

    backdrop.addEventListener("click", (event) => {
      if (event.target === backdrop) {
        finish(false);
        return;
      }
      const btn = (event.target as HTMLElement).closest<HTMLElement>("[data-approval-action]");
      if (btn?.dataset.approvalAction === "block") finish(false);
      if (btn?.dataset.approvalAction === "approve") finish(true);
    });

    window.addEventListener("keydown", onKeyDown, true);
    document.body.appendChild(backdrop);

    // Focus the safe default button ("Bloquear") so accidental Enter never executes a destructive command
    backdrop.querySelector<HTMLButtonElement>('[data-approval-action="block"]')?.focus();
  });
}

export class AiChatPanel {
  private rootEl: HTMLElement;
  private callbacks: AiChatPanelCallbacks;
  private aiSettings: AiSettings;
  private states = new Map<string, SessionChatState>();

  private currentSessionId: string | null = null;
  private currentHost: Host | null = null;
  private currentAddr = "";
  private visible = false;
  private progressTimer: number | null = null;

  private headerSubtitleEl!: HTMLElement;
  private osBadgeEl!: HTMLElement;
  private providerMetaEl!: HTMLElement;
  private readOnlyInput!: HTMLInputElement;
  private messagesEl!: HTMLElement;
  private composerFormEl!: HTMLFormElement;
  private composerInput!: HTMLTextAreaElement;
  private sendBtn!: HTMLButtonElement;
  private footerDotEl!: HTMLElement;
  private footerModelTextEl!: HTMLElement;

  constructor(aiSettings: AiSettings, callbacks: AiChatPanelCallbacks) {
    this.aiSettings = aiSettings;
    this.callbacks = callbacks;

    this.rootEl = document.createElement("div");
    this.rootEl.className = "ai-chat-root";
    this.mount();
  }

  public getElement(): HTMLElement {
    return this.rootEl;
  }

  private getCurrentReadOnly(): boolean {
    if (this.currentSessionId) {
      const state = this.states.get(this.currentSessionId);
      if (state) return state.readOnly;
    }
    return Boolean(this.aiSettings.defaultReadOnlyMode);
  }

  private syncProgressTimer(): void {
    let anyBusy = false;
    for (const s of this.states.values()) {
      if (s.busy) {
        anyBusy = true;
        break;
      }
    }

    if (anyBusy && this.progressTimer === null) {
      this.progressTimer = window.setInterval(() => {
        this.updateLiveProgressText();
      }, 1000);
    } else if (!anyBusy && this.progressTimer !== null) {
      window.clearInterval(this.progressTimer);
      this.progressTimer = null;
    }
  }

  private updateLiveProgressText(): void {
    if (!this.visible || !this.currentSessionId) return;
    const state = this.states.get(this.currentSessionId);
    if (!state?.busy) return;
    const labelEl = this.messagesEl.querySelector<HTMLElement>(".chat-typing__text");
    if (labelEl) {
      labelEl.textContent = this.getProgressLabel(state);
    }
  }

  private autoResizeComposer(): void {
    const ta = this.composerInput;
    if (!ta) return;

    const style = window.getComputedStyle(ta);
    const lineHeight = Number.parseFloat(style.lineHeight) || 18;
    const paddingY =
      (Number.parseFloat(style.paddingTop) || 0) + (Number.parseFloat(style.paddingBottom) || 0);
    const borderY =
      (Number.parseFloat(style.borderTopWidth) || 0) +
      (Number.parseFloat(style.borderBottomWidth) || 0);

    const minHeight = Math.max(36, Math.ceil(lineHeight + paddingY + borderY));
    const maxHeight = Math.ceil(lineHeight * 4 + paddingY + borderY);

    ta.style.height = "auto";
    const measured = ta.scrollHeight + borderY;
    const clamped = Math.min(maxHeight, Math.max(minHeight, measured));
    ta.style.height = `${clamped}px`;
    ta.style.overflowY = measured > maxHeight + 1 ? "auto" : "hidden";
  }

  private mount(): void {
    this.rootEl.innerHTML = `
      <div class="side-panel__header">
        <div class="side-panel__title-group">
          <span class="side-panel__icon">${icons.ai}</span>
          <div class="side-panel__titles">
            <h3 class="side-panel__title">Chat IA</h3>
            <p class="side-panel__subtitle" id="ai-chat-subtitle">Sessao SSH</p>
          </div>
        </div>
        <div class="side-panel__header-actions">
          <button type="button" class="icon-btn icon-btn--xs" id="btn-ai-config" title="Configurar provedor, modelos, prompt e chaves de IA">${icons.key}</button>
          <button type="button" class="icon-btn icon-btn--xs" id="btn-ai-clear" title="Limpar conversa desta aba">${icons.trash}</button>
          <button type="button" class="icon-btn" id="btn-ai-close" title="Ocultar Chat IA">${icons.close}</button>
        </div>
      </div>

      <div class="ai-chat-bar">
        <div class="ai-chat-bar__meta">
          <span class="badge badge--os badge--compact" id="ai-chat-os">Auto</span>
          <button type="button" class="ai-provider-pill" id="ai-chat-provider" title="Clique para configurar modelos e chaves de IA"></button>
        </div>
        <label class="ai-readonly-toggle" title="Quando ativo, bloqueia qualquer execucao automatica na sessao SSH; apenas sugere comandos com botao de copiar">
          <input type="checkbox" id="ai-readonly-checkbox" ${this.aiSettings.defaultReadOnlyMode ? "checked" : ""} />
          <span class="ai-readonly-toggle__icon">${icons.lock}</span>
          <span>Modo Somente Leitura</span>
        </label>
      </div>

      <div class="ai-chat-messages" id="ai-chat-messages"></div>

      <form class="ai-chat-composer" id="ai-chat-form">
        <textarea
          id="ai-chat-input"
          class="input ai-chat-textarea"
          rows="1"
          placeholder="Pergunte a IA... (Enter envia)"
        ></textarea>
        <button type="submit" class="btn btn--primary ai-send-btn" id="btn-ai-send" title="Enviar mensagem">
          <span class="btn__icon">${icons.send}</span>
        </button>
      </form>

      <div class="ai-chat-footer" id="ai-chat-footer">
        <span class="ai-chat-footer__dot" id="ai-footer-dot"></span>
        <span class="ai-chat-footer__text" id="ai-footer-model-text"></span>
      </div>
    `;

    this.headerSubtitleEl = this.rootEl.querySelector<HTMLElement>("#ai-chat-subtitle")!;
    this.osBadgeEl = this.rootEl.querySelector<HTMLElement>("#ai-chat-os")!;
    this.providerMetaEl = this.rootEl.querySelector<HTMLElement>("#ai-chat-provider")!;
    this.readOnlyInput = this.rootEl.querySelector<HTMLInputElement>("#ai-readonly-checkbox")!;
    this.messagesEl = this.rootEl.querySelector<HTMLElement>("#ai-chat-messages")!;
    this.composerFormEl = this.rootEl.querySelector<HTMLFormElement>("#ai-chat-form")!;
    this.composerInput = this.rootEl.querySelector<HTMLTextAreaElement>("#ai-chat-input")!;
    this.sendBtn = this.rootEl.querySelector<HTMLButtonElement>("#btn-ai-send")!;
    this.footerDotEl = this.rootEl.querySelector<HTMLElement>("#ai-footer-dot")!;
    this.footerModelTextEl = this.rootEl.querySelector<HTMLElement>("#ai-footer-model-text")!;

    this.rootEl.querySelector<HTMLButtonElement>("#btn-ai-close")!.addEventListener("click", () => {
      this.callbacks.onClose();
    });

    this.rootEl.querySelector<HTMLButtonElement>("#btn-ai-config")!.addEventListener("click", () => {
      this.callbacks.onOpenAiConfig();
    });

    this.providerMetaEl.addEventListener("click", () => {
      this.callbacks.onOpenAiConfig();
    });

    this.rootEl.querySelector<HTMLButtonElement>("#btn-ai-clear")!.addEventListener("click", () => {
      if (!this.currentSessionId) return;
      const state = this.ensureState(this.currentSessionId);
      if (state.busy) return;
      state.items = [];
      state.history = [];
      state.activeCommandCount = 0;
      state.runningCommand = false;
      state.awaitingApproval = false;
      state.startedAtMs = null;
      state.currentStep = 1;
      state.maxSteps = null;
      state.currentAction = "";
      state.cancelling = false;
      state.readOnly = Boolean(this.aiSettings.defaultReadOnlyMode);
      state.userToggledReadOnly = false;
      state.lastUsedProvider = null;
      state.lastUsedModel = null;
      this.syncHeader();
      this.renderMessages();
    });

    this.readOnlyInput.addEventListener("change", () => {
      if (this.currentSessionId) {
        const state = this.ensureState(this.currentSessionId);
        state.readOnly = this.readOnlyInput.checked;
        state.userToggledReadOnly = true;
      }
      this.syncHeader();
      this.renderMessages();
    });

    this.composerInput.addEventListener("input", () => {
      this.autoResizeComposer();
    });

    this.composerInput.addEventListener("keydown", (event) => {
      if (event.key === "Enter" && !event.shiftKey) {
        event.preventDefault();
        void this.submitMessage();
      }
    });

    this.sendBtn.addEventListener("click", (event) => {
      const state = this.currentSessionId ? this.states.get(this.currentSessionId) : null;
      if (state?.busy) {
        event.preventDefault();
        void this.cancelActiveRequest();
      }
    });

    this.composerFormEl.addEventListener("submit", (event) => {
      event.preventDefault();
      void this.submitMessage();
    });

    if (typeof ResizeObserver !== "undefined") {
      const composerObserver = new ResizeObserver(() => {
        if (this.visible) {
          this.autoResizeComposer();
        }
      });
      composerObserver.observe(this.composerFormEl);
    }

    this.messagesEl.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;

      const copyBtn = target.closest<HTMLButtonElement>("[data-copy-code]");
      if (copyBtn && copyBtn.dataset.copyCode !== undefined) {
        void navigator.clipboard
          ?.writeText(copyBtn.dataset.copyCode)
          .then(() => showToast("Comando copiado para a area de transferencia.", "success"))
          .catch(() => showToast("Nao foi possivel copiar.", "error"));
        return;
      }

      const runBtn = target.closest<HTMLButtonElement>("[data-run-terminal]");
      if (runBtn && runBtn.dataset.runTerminal !== undefined) {
        this.callbacks.onRunInTerminal(runBtn.dataset.runTerminal);
        return;
      }

      const continueBtn = target.closest<HTMLButtonElement>("[data-continue-diagnosis]");
      if (continueBtn?.dataset.continueDiagnosis && this.currentSessionId) {
        const state = this.states.get(this.currentSessionId);
        const pauseId = continueBtn.dataset.continueDiagnosis;
        const pauseItem = state?.items.find((it) => it.kind === "paused" && it.id === pauseId);
        if (pauseItem && pauseItem.kind === "paused" && !pauseItem.resumed && !state?.busy) {
          pauseItem.resumed = true;
          void this.continueDiagnosis(pauseItem.pauseReason ?? null, pauseItem.command ?? null);
        }
        return;
      }

      const toggleOutputBtn = target.closest<HTMLButtonElement>("[data-toggle-tool-output]");
      if (toggleOutputBtn?.dataset.toggleToolOutput && this.currentSessionId) {
        const state = this.states.get(this.currentSessionId);
        const toolId = toggleOutputBtn.dataset.toggleToolOutput;
        const item = state?.items.find((it) => it.kind === "tool" && it.id === toolId);
        if (item && item.kind === "tool") {
          item.expanded = !item.expanded;
          const prevScrollTop = this.messagesEl.scrollTop;
          this.renderMessages(false);
          this.messagesEl.scrollTop = prevScrollTop;
        }
        return;
      }

      if (target.closest('[data-open-ai-config="true"]')) {
        this.callbacks.onOpenAiConfig();
      }
    });
  }

  public setAiSettings(aiSettings: AiSettings): void {
    this.aiSettings = aiSettings;
    const defaultRo = Boolean(aiSettings.defaultReadOnlyMode);
    for (const state of this.states.values()) {
      if (!state.userToggledReadOnly && state.items.length === 0) {
        state.readOnly = defaultRo;
      }
    }
    this.syncHeader();
    if (this.visible) {
      this.renderMessages();
      requestAnimationFrame(() => this.autoResizeComposer());
    }
  }

  public setSession(
    sessionId: string | null,
    host: Host | null,
    connectedAddr: string,
    isVisible: boolean,
  ): void {
    this.currentSessionId = sessionId;
    this.currentHost = host;
    this.currentAddr = connectedAddr;
    this.visible = isVisible;

    if (!isVisible || !sessionId || !host) {
      return;
    }

    this.ensureState(sessionId);
    this.syncHeader();
    this.renderMessages();
    this.syncProgressTimer();
    requestAnimationFrame(() => this.autoResizeComposer());
  }

  public removeSession(sessionId: string): void {
    const state = this.states.get(sessionId);
    if (state?.busy) {
      void aiChatCancel(sessionId, state.activeRequestId).catch(() => {});
    }
    this.states.delete(sessionId);
    this.syncProgressTimer();
  }

  private ensureState(sessionId: string): SessionChatState {
    let state = this.states.get(sessionId);
    if (!state) {
      state = {
        items: [],
        history: [],
        busy: false,
        cancelling: false,
        activeRequestId: null,
        activeCommandCount: 0,
        runningCommand: false,
        awaitingApproval: false,
        startedAtMs: null,
        currentStep: 1,
        maxSteps: null,
        currentAction: "",
        readOnly: Boolean(this.aiSettings.defaultReadOnlyMode),
        userToggledReadOnly: false,
        lastUsedProvider: null,
        lastUsedModel: null,
      };
      this.states.set(sessionId, state);
    }
    return state;
  }

  private hasAnyConfiguredKey(): boolean {
    return (
      (this.aiSettings.openrouter?.apiKeys?.length || 0) > 0 ||
      (this.aiSettings.gemini?.apiKeys?.length || 0) > 0
    );
  }

  private syncHeader(): void {
    if (this.currentHost) {
      this.headerSubtitleEl.textContent = `${this.currentHost.name} • ${this.currentAddr || this.currentHost.addresses[0] || ""}`;
      this.osBadgeEl.textContent = this.currentHost.os || "Auto / Generico";
    }

    const isGemini = this.aiSettings.provider === "gemini";
    const isAutoFree = !isGemini && Boolean(this.aiSettings.openrouterAutoFree);
    const provCfg = isGemini ? this.aiSettings.gemini : this.aiSettings.openrouter;
    const provName = isGemini ? "Gemini" : "OpenRouter";
    const keyCount = provCfg?.apiKeys?.length || 0;
    const modelSummary = isAutoFree ? "Auto-Free" : provCfg.model;

    if (!this.hasAnyConfiguredKey()) {
      this.providerMetaEl.textContent = "Configurar API Key";
      this.providerMetaEl.classList.add("is-warning");
      this.providerMetaEl.classList.remove("is-autofree");
    } else {
      this.providerMetaEl.textContent =
        keyCount > 0
          ? `${provName} • ${modelSummary} (#${(provCfg.activeKeyIndex ?? 0) + 1}/${keyCount})`
          : `${provName} (fallback ativo)`;
      this.providerMetaEl.classList.remove("is-warning");
      this.providerMetaEl.classList.toggle("is-autofree", isAutoFree);
    }

    const state = this.currentSessionId ? this.states.get(this.currentSessionId) : null;

    if (state?.lastUsedModel) {
      const usedProvName = state.lastUsedProvider === "gemini" ? "Gemini" : "OpenRouter";
      const label = `Ultimo modelo: ${usedProvName} • ${state.lastUsedModel}`;
      this.footerModelTextEl.textContent = label;
      this.footerModelTextEl.title = label;
      this.footerDotEl.classList.add("is-active");
    } else if (isAutoFree) {
      const label = "OpenRouter • Modo Auto-Free ativo (aguardando resposta)";
      this.footerModelTextEl.textContent = label;
      this.footerModelTextEl.title = label;
      this.footerDotEl.classList.remove("is-active");
    } else {
      const label = `Modelo ativo: ${provName} • ${provCfg.model}`;
      this.footerModelTextEl.textContent = label;
      this.footerModelTextEl.title = label;
      this.footerDotEl.classList.remove("is-active");
    }

    this.readOnlyInput.checked = this.getCurrentReadOnly();

    const isBusy = Boolean(state?.busy);
    const isCancelling = Boolean(state?.cancelling);
    this.composerInput.disabled = isBusy;

    if (isBusy) {
      this.sendBtn.type = "button";
      this.sendBtn.className = "btn btn--danger ai-stop-btn";
      this.sendBtn.disabled = isCancelling;
      this.sendBtn.title = "Interromper execucao da IA";
      this.sendBtn.innerHTML = `<span class="btn__icon">${icons.stop}</span><span>${isCancelling ? "Parando..." : "Parar"}</span>`;
    } else {
      this.sendBtn.type = "submit";
      this.sendBtn.className = "btn btn--primary ai-send-btn";
      this.sendBtn.disabled = false;
      this.sendBtn.title = "Enviar mensagem";
      this.sendBtn.innerHTML = `<span class="btn__icon">${icons.send}</span>`;
    }
  }

  private async cancelActiveRequest(): Promise<void> {
    if (!this.currentSessionId) return;
    const state = this.states.get(this.currentSessionId);
    if (!state || !state.busy || state.cancelling) return;

    const sessionId = this.currentSessionId;
    const reqId = state.activeRequestId;
    state.cancelling = true;
    state.currentAction = "Interrompendo execucao...";
    this.syncHeader();
    this.updateLiveProgressText();

    try {
      const cancelled = await aiChatCancel(sessionId, reqId);
      if (!cancelled && state.activeRequestId === reqId && state.busy) {
        this.finishSessionBusy(state);
        state.items.push({
          kind: "notice",
          content: "Execucao interrompida pelo usuario",
          muted: true,
        });
        this.syncHeader();
        this.renderMessages(true);
        this.syncProgressTimer();
      }
    } catch {
      if (state.activeRequestId === reqId && state.busy) {
        state.cancelling = false;
        this.syncHeader();
      }
    }
  }

  private finishSessionBusy(state: SessionChatState): void {
    state.busy = false;
    state.cancelling = false;
    state.activeRequestId = null;
    state.activeCommandCount = 0;
    state.runningCommand = false;
    state.awaitingApproval = false;
    state.startedAtMs = null;
    state.currentAction = "";
  }

  private async startChatRequest(
    sessionId: string,
    host: Host,
    address: string,
    state: SessionChatState,
  ): Promise<void> {
    state.busy = true;
    state.cancelling = false;
    state.activeCommandCount = 0;
    state.runningCommand = false;
    state.awaitingApproval = false;
    state.startedAtMs = Date.now();
    state.currentStep = 1;
    state.maxSteps = null;
    state.currentAction = state.readOnly ? "Elaborando resposta..." : "Analisando solicitacao...";
    const requestId = generateId("ai");
    state.activeRequestId = requestId;

    this.syncHeader();
    this.renderMessages(true);
    this.syncProgressTimer();

    try {
      await aiChatSend({
        requestId,
        sessionId,
        hostName: host.name,
        osType: host.os || "Auto / Generico",
        username: host.username,
        address,
        port: host.port,
        group: host.group || "Geral",
        tags: [...(host.tags || [])],
        readOnly: state.readOnly,
        messages: [...state.history],
      });
    } catch {
      if (state.activeRequestId === requestId) {
        this.finishSessionBusy(state);
        this.syncHeader();
        this.renderMessages(true);
        this.syncProgressTimer();
      }
    }
  }

  private async submitMessage(): Promise<void> {
    if (!this.currentSessionId || !this.currentHost) return;
    const state = this.ensureState(this.currentSessionId);
    if (state.busy) return;

    const text = this.composerInput.value.trim();
    if (!text) return;

    if (!this.hasAnyConfiguredKey()) {
      showToast("Cadastre ao menos uma chave de API em Configuracoes > IA.", "info");
      this.callbacks.onOpenAiConfig();
      return;
    }

    this.composerInput.value = "";
    this.autoResizeComposer();
    state.items.push({ kind: "user", content: text });
    state.history.push({ role: "user", content: text });

    const sessionId = this.currentSessionId;
    const host = this.currentHost;
    const address = this.currentAddr || host.addresses[0] || "";
    await this.startChatRequest(sessionId, host, address, state);
  }

  private async continueDiagnosis(
    pauseReason: string | null,
    repeatedCommand: string | null,
  ): Promise<void> {
    if (!this.currentSessionId || !this.currentHost) return;
    const state = this.ensureState(this.currentSessionId);
    if (state.busy) return;

    if (!this.hasAnyConfiguredKey()) {
      showToast("Cadastre ao menos uma chave de API em Configuracoes > IA.", "info");
      this.callbacks.onOpenAiConfig();
      return;
    }

    const continuationPrompt =
      pauseReason === "repeat_loop" && repeatedCommand
        ? `Continue o diagnostico a partir do resumo anterior. Evite repetir o comando \`${repeatedCommand}\` que falhou consecutivamente e utilize uma abordagem alternativa para concluir.`
        : "Continue o diagnostico exatamente de onde parou, com base no resumo anterior, sem repetir verificacoes ja concluidas.";

    state.items.push({
      kind: "notice",
      content: "Continuando diagnostico de onde parou...",
      muted: true,
    });
    state.history.push({ role: "user", content: continuationPrompt });

    const sessionId = this.currentSessionId;
    const host = this.currentHost;
    const address = this.currentAddr || host.addresses[0] || "";
    await this.startChatRequest(sessionId, host, address, state);
  }

  public handleAiEvent(event: AiChatEvent): void {
    const state = this.states.get(event.sessionId);
    if (!state) return;

    if (event.kind === "progress") {
      if (typeof event.step === "number" && event.step > 0) {
        state.currentStep = event.step;
      }
      if (typeof event.maxSteps === "number" && event.maxSteps > 0) {
        state.maxSteps = event.maxSteps;
      }
      if (event.message) {
        state.currentAction = event.message;
      }
      if (this.currentSessionId === event.sessionId) {
        const labelEl = this.messagesEl.querySelector<HTMLElement>(".chat-typing__text");
        if (labelEl) {
          labelEl.textContent = this.getProgressLabel(state);
        } else {
          this.renderMessages(true);
        }
      }
      return;
    }

    if (event.kind === "notice" && event.message) {
      state.items.push({ kind: "notice", content: event.message });
      this.callbacks.onKeyRotated();
    } else if (event.kind === "tool_start" && event.command) {
      state.activeCommandCount += 1;
      state.runningCommand = true;
      state.awaitingApproval = false;
      if (typeof event.step === "number" && event.step > 0) {
        state.currentStep = event.step;
      }
      state.currentAction = "Executando comando no servidor...";
      state.items.push({
        kind: "tool",
        id: generateId("tool"),
        command: event.command,
        reason: event.reason || "",
        status: "running",
        expanded: false,
      });
    } else if (event.kind === "tool_result" && event.command) {
      state.runningCommand = false;
      state.currentAction = "Analisando saida do comando...";
      const runningTool = [...state.items]
        .reverse()
        .find((it) => it.kind === "tool" && it.command === event.command && it.status === "running");
      if (runningTool && runningTool.kind === "tool") {
        runningTool.status = "done";
        runningTool.output = event.output || "(Sem saida)";
        runningTool.exitCode = event.exitCode ?? null;
      } else {
        state.items.push({
          kind: "tool",
          id: generateId("tool"),
          command: event.command,
          reason: event.reason || "",
          status: "done",
          output: event.output || "(Sem saida)",
          exitCode: event.exitCode ?? null,
          expanded: false,
        });
      }
    } else if (event.kind === "tool_blocked" && event.command) {
      state.runningCommand = false;
      state.awaitingApproval = false;
      state.items.push({
        kind: "tool",
        id: generateId("tool"),
        command: event.command,
        reason: event.reason || "",
        status: "blocked",
        output: event.message || "Bloqueado pelo usuario pela trava de seguranca.",
        expanded: false,
      });
    } else if (event.kind === "approval_required" && event.approvalId && event.command) {
      const approvalId = event.approvalId;
      const targetSessionId = event.sessionId;
      state.awaitingApproval = true;
      state.currentAction = "Aguardando autorizacao de comando critico...";
      const hostName =
        this.currentSessionId === event.sessionId && this.currentHost
          ? this.currentHost.name
          : "Host SSH";

      void openCriticalCommandApprovalModal({
        command: event.command,
        reason: event.reason || "",
        matchedPattern: event.matchedPattern || "comando critico",
        hostName,
      }).then((approved) => {
        const s = this.states.get(targetSessionId);
        if (s) {
          s.awaitingApproval = false;
          if (this.currentSessionId === targetSessionId) {
            this.renderMessages(true);
          }
        }
        void aiResolveApproval(approvalId, approved).catch(() => {});
      });
    } else if (event.kind === "assistant_message" && event.message) {
      const provName =
        event.provider === "gemini"
          ? "Google Gemini"
          : event.provider === "openrouter"
            ? "OpenRouter"
            : "";
      const meta = provName && event.model ? `${provName} • ${event.model}` : undefined;
      if (event.model) {
        state.lastUsedModel = event.model;
        state.lastUsedProvider = event.provider ?? state.lastUsedProvider ?? this.aiSettings.provider;
      }
      state.items.push({ kind: "assistant", content: event.message, meta });
      state.history.push({ role: "assistant", content: event.message });
    } else if (event.kind === "paused") {
      state.items.push({
        kind: "paused",
        id: generateId("pause"),
        content: event.message || "Diagnostico pausado antes da conclusao.",
        pauseReason: event.pauseReason ?? null,
        command: event.command ?? null,
        resumed: false,
      });
    } else if (event.kind === "cancelled") {
      this.finishSessionBusy(state);
      state.items.push({
        kind: "notice",
        content: event.message || "Execucao interrompida pelo usuario",
        muted: true,
      });
      this.syncProgressTimer();
    } else if (event.kind === "error" && event.message) {
      state.items.push({ kind: "error", content: event.message });
      this.finishSessionBusy(state);
      this.syncProgressTimer();
    } else if (event.kind === "done") {
      this.finishSessionBusy(state);
      this.syncProgressTimer();
    }

    if (this.currentSessionId === event.sessionId) {
      this.syncHeader();
      this.renderMessages(true);
    }
  }

  private getProgressLabel(state: SessionChatState): string {
    const step = Math.max(1, state.currentStep || 1);
    const elapsed = formatElapsedTime(state.startedAtMs);

    if (state.cancelling) {
      return `Passo ${step} • Interrompendo execucao... (${elapsed})`;
    }
    if (state.awaitingApproval) {
      return `Passo ${step} • Aguardando autorizacao de comando critico... (${elapsed})`;
    }
    if (state.currentAction) {
      return `Passo ${step} • ${state.currentAction} (${elapsed})`;
    }
    if (state.runningCommand) {
      return `Passo ${step} • Executando comando no servidor... (${elapsed})`;
    }
    const fallbackAction = state.readOnly ? "Elaborando resposta..." : "Analisando servidor...";
    return `Passo ${step} • ${fallbackAction} (${elapsed})`;
  }

  private renderMessages(scrollToBottom = false): void {
    if (!this.currentSessionId) return;
    const state = this.ensureState(this.currentSessionId);
    const showCommandCards = Boolean(this.aiSettings.showAiCommandCards);

    if (state.items.length === 0) {
      const hasKeys = this.hasAnyConfiguredKey();
      const osName = this.currentHost?.os || "Auto / Generico";
      this.messagesEl.innerHTML = `
        <div class="ai-welcome">
          <div class="ai-welcome__icon">${icons.ai}</div>
          <h4>Assistente pronto para ${escapeHtml(osName)}</h4>
          <p>
            ${
              state.readOnly
                ? "Modo Somente Leitura ativo: a IA sugerira comandos com botao de copiar sem executar nada automaticamente."
                : "Peca diagnosticos ou comandos. Os comandos executam ao vivo no terminal SSH e o resumo final aparece aqui."
            }
          </p>
          ${
            !hasKeys
              ? `<button type="button" class="btn btn--xs btn--primary" data-open-ai-config="true">
                  <span class="btn__icon">${icons.key}</span>
                  <span>Configurar Chaves de IA</span>
                </button>`
              : ""
          }
        </div>
      `;
      return;
    }

    const itemsHtml = state.items
      .map((item) => {
        if (item.kind === "user") {
          return `
            <div class="chat-msg chat-msg--user">
              <div class="chat-bubble chat-bubble--user">${escapeHtml(item.content).replace(/\n/g, "<br>")}</div>
            </div>
          `;
        }
        if (item.kind === "assistant") {
          return `
            <div class="chat-msg chat-msg--assistant">
              <div class="chat-bubble chat-bubble--assistant">
                ${renderSafeMarkdown(item.content)}
                ${item.meta ? `<div class="chat-bubble__meta">${escapeHtml(item.meta)}</div>` : ""}
              </div>
            </div>
          `;
        }
        if (item.kind === "notice") {
          return `<div class="chat-notice ${item.muted ? "chat-notice--muted" : ""}">${escapeHtml(item.content)}</div>`;
        }
        if (item.kind === "error") {
          return `<div class="chat-error">${escapeHtml(item.content)}</div>`;
        }
        if (item.kind === "paused") {
          const disabledAttr = item.resumed || state.busy ? "disabled" : "";
          const btnLabel = item.resumed ? "Diagnostico retomado" : "Continuar diagnostico";
          return `
            <div class="chat-pause-banner ${item.resumed ? "is-resumed" : ""}">
              <span class="chat-pause-banner__text">${escapeHtml(item.content)}</span>
              <button
                type="button"
                class="btn btn--xs btn--primary chat-pause-banner__btn"
                data-continue-diagnosis="${escapeHtml(item.id)}"
                ${disabledAttr}
              >
                <span class="btn__icon">${icons.play}</span>
                <span>${btnLabel}</span>
              </button>
            </div>
          `;
        }

        // Command execution cards are hidden by default (live output runs in xterm.js);
        // rendered only when `showAiCommandCards` is enabled in Settings > IA.
        if (!showCommandCards) {
          return "";
        }

        const statusBadge =
          item.status === "running"
            ? `<span class="badge badge--ips badge--compact">Executando...</span>`
            : item.status === "blocked"
              ? `<span class="badge badge--error badge--compact">Bloqueado</span>`
              : item.exitCode === 0 || item.exitCode === null
                ? `<span class="badge badge--success badge--compact">Concluido</span>`
                : `<span class="badge badge--error badge--compact">Exit ${item.exitCode}</span>`;

        const hasOutput = Boolean(item.output);
        const isExpanded = Boolean(item.expanded);

        return `
          <div class="chat-tool-card chat-tool-card--${item.status}">
            <div class="chat-tool-card__header">
              <code class="chat-tool-card__cmd">$ ${escapeHtml(item.command)}</code>
              <div class="chat-tool-card__status">
                ${statusBadge}
              </div>
            </div>
            ${item.reason ? `<div class="chat-tool-card__reason">${escapeHtml(item.reason)}</div>` : ""}
            ${
              hasOutput
                ? `<pre class="chat-tool-card__output ${isExpanded ? "is-expanded" : ""}"><code>${escapeHtml(item.output || "")}</code></pre>`
                : ""
            }
            <div class="chat-tool-card__footer">
              <div class="chat-tool-card__footer-left">
                ${
                  hasOutput
                    ? `<button
                        type="button"
                        class="chat-tool-btn"
                        data-toggle-tool-output="${escapeHtml(item.id)}"
                        aria-expanded="${isExpanded ? "true" : "false"}"
                        title="${isExpanded ? "Recolher saida" : "Expandir para ver toda a saida"}"
                      >
                        <span class="chat-tool-btn__icon">${isExpanded ? icons.chevronUp : icons.chevronDown}</span>
                        <span>${isExpanded ? "Recolher" : "Expandir saida"}</span>
                      </button>`
                    : ""
                }
              </div>
              <div class="chat-tool-card__footer-right">
                <button
                  type="button"
                  class="chat-tool-btn chat-tool-btn--run"
                  data-run-terminal="${escapeHtml(item.command)}"
                  title="Enviar este comando direto para o terminal SSH interativo"
                >
                  <span class="chat-tool-btn__icon">${icons.terminal}</span>
                  <span>Rodar no terminal</span>
                </button>
                <button
                  type="button"
                  class="chat-tool-btn"
                  data-copy-code="${escapeHtml(item.command)}"
                  title="Copiar comando"
                >
                  <span class="chat-tool-btn__icon">${icons.copy}</span>
                  <span>Copiar</span>
                </button>
              </div>
            </div>
          </div>
        `;
      })
      .join("");

    const typingHtml = state.busy
      ? `<div class="chat-typing" role="status" aria-live="polite"><span class="spinner spinner--sm"></span><span class="chat-typing__text">${escapeHtml(this.getProgressLabel(state))}</span></div>`
      : "";

    this.messagesEl.innerHTML = `${itemsHtml}${typingHtml}`;

    if (scrollToBottom) {
      this.messagesEl.scrollTop = this.messagesEl.scrollHeight;
    }
  }
}
