import {
  exportBackup,
  fetchProviderModels,
  getDefaultAiSystemPrompt,
  importBackup,
  openConfigDir,
  pickBackupExportPath,
  pickBackupImportPath,
  previewAiSystemPrompt,
  previewBackup,
} from "../api";
import { icons } from "../icons";
import type {
  AiChatPosition,
  AiProviderConfig,
  AiProviderId,
  AppInfo,
  AppSettings,
  BackupPreview,
  CursorStyle,
  PromptHostContext,
  ProviderModelInfo,
} from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow, showToast } from "./modal";

export type ConfigTab = "terminal" | "ai" | "prompt" | "backup";

export interface ConfigModalOptions {
  settings: AppSettings;
  appInfo: AppInfo;
  activeHostContext?: PromptHostContext | null;
  initialTab?: ConfigTab;
  onSave: (settings: AppSettings) => Promise<void>;
  onDataImported: () => Promise<void>;
}

function maskApiKey(key: string): string {
  const clean = key.trim();
  if (clean.length <= 10) {
    return `${clean.slice(0, 2)}${"•".repeat(Math.max(4, clean.length - 2))}`;
  }
  return `${clean.slice(0, 6)}••••••••${clean.slice(-4)}`;
}

function formatContextLength(ctx: number | null): string {
  if (!ctx || ctx <= 0) return "";
  if (ctx >= 1_000_000) {
    const m = ctx / 1_000_000;
    return `${Number.isInteger(m) ? m : m.toFixed(1)}M`;
  }
  if (ctx >= 1_000) {
    return `${Math.round(ctx / 1_000)}k`;
  }
  return String(ctx);
}

function chooseImportModeDialog(
  preview: BackupPreview,
  filePath: string,
): Promise<"merge" | "replace" | null> {
  return new Promise((resolve) => {
    const backdrop = document.createElement("div");
    backdrop.className = "modal-backdrop";
    backdrop.style.zIndex = "1100";
    backdrop.setAttribute("role", "dialog");
    backdrop.setAttribute("aria-modal", "true");

    const exportedDate =
      preview.exportedAtEpochSecs > 0
        ? new Date(preview.exportedAtEpochSecs * 1000).toLocaleString("pt-BR")
        : "Desconhecida";

    backdrop.innerHTML = `
      <div class="modal modal--md">
        <div class="modal__header">
          <div class="modal__title-row">
            <span class="modal__icon modal__icon--primary">${icons.backup}</span>
            <h2 class="modal__title">Importar Backup de Dados</h2>
          </div>
          <button type="button" class="icon-btn" data-import-action="cancel" title="Fechar">${icons.close}</button>
        </div>

        <div class="modal__body">
          <p class="confirm-message">
            Arquivo validado com sucesso (schema v${preview.schemaVersion} • app v${escapeHtml(preview.appVersion)}).
          </p>
          <div class="backup-preview-box">
            <div class="backup-preview-row"><span>Arquivo</span><code title="${escapeHtml(filePath)}">${escapeHtml(filePath.split(/[\\/]/).pop() || filePath)}</code></div>
            <div class="backup-preview-row"><span>Exportado em</span><span>${escapeHtml(exportedDate)}</span></div>
            <div class="backup-preview-row"><span>Hosts no arquivo</span><strong>${preview.hostsCount}</strong></div>
            <div class="backup-preview-row"><span>Macros no arquivo</span><strong>${preview.macrosCount}</strong></div>
            <div class="backup-preview-row"><span>Chaves de IA</span><span>${preview.hasAiKeys ? "Incluidas" : "Nenhuma"}</span></div>
          </div>
          <p class="form-hint" style="margin-top: 12px;">
            Escolha <strong>Mesclar</strong> para adicionar/atualizar itens preservando os atuais, ou
            <strong>Substituir Tudo</strong> para sobrescrever todos os hosts, macros e configuracoes locais.
          </p>
        </div>

        <div class="modal__footer">
          <button type="button" class="btn btn--ghost" data-import-action="cancel">Cancelar</button>
          <button type="button" class="btn btn--danger" data-import-action="replace">Substituir Tudo</button>
          <button type="button" class="btn btn--primary" data-import-action="merge">Mesclar Dados</button>
        </div>
      </div>
    `;

    let settled = false;
    const finish = (choice: "merge" | "replace" | null) => {
      if (settled) return;
      settled = true;
      window.removeEventListener("keydown", onKeyDown, true);
      backdrop.remove();
      resolve(choice);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish(null);
      }
    };

    backdrop.addEventListener("click", (event) => {
      if (event.target === backdrop) {
        finish(null);
        return;
      }
      const btn = (event.target as HTMLElement).closest<HTMLElement>("[data-import-action]");
      const action = btn?.dataset.importAction;
      if (action === "cancel") finish(null);
      if (action === "merge") finish("merge");
      if (action === "replace") finish("replace");
    });

    window.addEventListener("keydown", onKeyDown, true);
    document.body.appendChild(backdrop);
  });
}

export function openConfigModal(options: ConfigModalOptions): void {
  const {
    settings,
    appInfo,
    activeHostContext = null,
    initialTab = "terminal",
    onSave,
    onDataImported,
  } = options;

  let activeTab: ConfigTab = initialTab;
  let saving = false;
  let backupBusy = false;
  let previewDebounce: number | null = null;
  let previewRequestSeq = 0;

  let activeProvider: AiProviderId = settings.ai.provider === "gemini" ? "gemini" : "openrouter";
  let openrouterAutoFree = Boolean(settings.ai.openrouterAutoFree);
  let onlyFreeFilter = false;
  let modelSearchQuery = "";
  let modelsFetchSeq = 0;

  const modelsByProvider: Record<AiProviderId, ProviderModelInfo[]> = {
    openrouter: [],
    gemini: [],
  };
  const modelsLoading: Record<AiProviderId, boolean> = {
    openrouter: false,
    gemini: false,
  };
  const modelsError: Record<AiProviderId, string | null> = {
    openrouter: null,
    gemini: null,
  };
  const modelsAttempted: Record<AiProviderId, boolean> = {
    openrouter: false,
    gemini: false,
  };

  const providerDrafts: Record<AiProviderId, AiProviderConfig> = {
    openrouter: {
      apiKeys: [...(settings.ai.openrouter?.apiKeys || [])],
      activeKeyIndex: settings.ai.openrouter?.activeKeyIndex ?? 0,
      model: settings.ai.openrouter?.model || "openai/gpt-4o-mini",
    },
    gemini: {
      apiKeys: [...(settings.ai.gemini?.apiKeys || [])],
      activeKeyIndex: settings.ai.gemini?.activeKeyIndex ?? 0,
      model: settings.ai.gemini?.model || "gemini-2.5-flash",
    },
  };
  const revealedKeys = new Set<string>();

  const previewSourceLabel = activeHostContext
    ? `Host ativo: ${activeHostContext.hostName} (${activeHostContext.osType})`
    : "Host de exemplo (nenhuma sessao SSH ativa)";

  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  backdrop.innerHTML = `
    <form class="modal modal--lg" id="config-form" novalidate>
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.config}</span>
          <h2 class="modal__title">Configuracoes</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal-tabs" role="tablist">
        <button type="button" class="modal-tab ${activeTab === "terminal" ? "is-active" : ""}" data-config-tab="terminal">
          <span class="modal-tab__icon">${icons.terminal}</span>
          <span>Terminal</span>
        </button>
        <button type="button" class="modal-tab ${activeTab === "ai" ? "is-active" : ""}" data-config-tab="ai">
          <span class="modal-tab__icon">${icons.ai}</span>
          <span>IA</span>
        </button>
        <button type="button" class="modal-tab ${activeTab === "prompt" ? "is-active" : ""}" data-config-tab="prompt">
          <span class="modal-tab__icon">${icons.shield}</span>
          <span>Prompt e Seguranca</span>
        </button>
        <button type="button" class="modal-tab ${activeTab === "backup" ? "is-active" : ""}" data-config-tab="backup">
          <span class="modal-tab__icon">${icons.backup}</span>
          <span>Backup</span>
        </button>
      </div>

      <div class="modal__body">
        <div class="form-error" id="config-form-error" hidden></div>

        <!-- TAB 1: TERMINAL -->
        <div class="config-pane" data-pane="terminal" ${activeTab === "terminal" ? "" : "hidden"}>
          <div class="form-grid">
            <div class="form-field">
              <label class="form-label" for="cfg-font-size">Tamanho da Fonte (px)</label>
              <input
                id="cfg-font-size"
                type="number"
                class="input"
                min="10"
                max="28"
                value="${settings.fontSize}"
              />
            </div>

            <div class="form-field">
              <label class="form-label" for="cfg-cursor-style">Estilo do Cursor</label>
              <select id="cfg-cursor-style" class="input select">
                <option value="bar" ${settings.cursorStyle === "bar" ? "selected" : ""}>Barra vertical ( | )</option>
                <option value="block" ${settings.cursorStyle === "block" ? "selected" : ""}>Bloco solido</option>
                <option value="underline" ${settings.cursorStyle === "underline" ? "selected" : ""}>Sublinhado ( _ )</option>
              </select>
            </div>

            <div class="form-field">
              <label class="form-label" for="cfg-scrollback">Linhas de Scrollback</label>
              <input
                id="cfg-scrollback"
                type="number"
                class="input"
                min="500"
                max="50000"
                step="500"
                value="${settings.scrollback}"
              />
            </div>

            <div class="form-field">
              <label class="form-label" for="cfg-timeout">Timeout de Conexao SSH (s)</label>
              <input
                id="cfg-timeout"
                type="number"
                class="input"
                min="5"
                max="120"
                value="${settings.connectTimeoutSecs}"
              />
            </div>

            <div class="form-field form-field--full">
              <label class="checkbox-row" for="cfg-cursor-blink">
                <input id="cfg-cursor-blink" type="checkbox" ${settings.cursorBlink ? "checked" : ""} />
                <span>Ativar piscar do cursor no terminal</span>
              </label>
            </div>
          </div>
        </div>

        <!-- TAB 2: IA (PROVEDORES, CHAVES E MODELOS) -->
        <div class="config-pane" data-pane="ai" ${activeTab === "ai" ? "" : "hidden"}>
          <div class="form-grid">
            <div class="form-field form-field--full">
              <label class="form-label" for="cfg-ai-provider">Provedor de IA Ativo</label>
              <select id="cfg-ai-provider" class="input select">
                <option value="openrouter" ${activeProvider === "openrouter" ? "selected" : ""}>OpenRouter (openrouter.ai)</option>
                <option value="gemini" ${activeProvider === "gemini" ? "selected" : ""}>Google Gemini (Endpoint oficial OpenAI)</option>
              </select>
            </div>

            <div class="form-field form-field--full">
              <div class="form-label-row">
                <label class="form-label" id="ai-keys-label">Chaves de API</label>
                <span class="ai-keys-summary" id="ai-keys-summary"></span>
              </div>

              <div class="ai-key-add-row">
                <input
                  id="cfg-ai-new-key"
                  type="password"
                  class="input input--sm"
                  placeholder="Cole uma nova API Key e clique em Adicionar"
                  autocomplete="off"
                />
                <button type="button" class="btn btn--xs btn--primary" id="btn-ai-add-key">
                  <span class="btn__icon">${icons.plus}</span>
                  <span>Adicionar</span>
                </button>
              </div>

              <div class="ai-keys-list" id="ai-keys-list"></div>
              <p class="form-hint">Dica: clique em "Ativar" ou de duplo clique em uma chave para torna-la ativa. Em caso de limite (429/402/401/403), a proxima chave sera usada automaticamente.</p>
            </div>

            <div class="form-field form-field--full" id="ai-autofree-wrap" ${activeProvider === "openrouter" ? "" : "hidden"}>
              <div class="autofree-card ${openrouterAutoFree ? "is-enabled" : ""}" id="ai-autofree-card">
                <div class="autofree-card__top">
                  <label class="checkbox-row checkbox-row--strong" for="cfg-ai-autofree">
                    <input id="cfg-ai-autofree" type="checkbox" ${openrouterAutoFree ? "checked" : ""} />
                    <span>Modo Auto-Free (escolher e alternar automaticamente entre modelos gratuitos)</span>
                  </label>
                  <button
                    type="button"
                    class="btn btn--xs btn--subtle"
                    id="btn-autofree-refresh"
                    title="Atualizar lista de modelos gratuitos da OpenRouter"
                    ${openrouterAutoFree ? "" : "hidden"}
                  >
                    <span class="btn__icon">${icons.refresh}</span>
                    <span>Atualizar modelos</span>
                  </button>
                </div>
                <p class="form-hint autofree-card__summary" id="ai-autofree-summary"></p>
              </div>
            </div>

            <div class="form-field form-field--full" id="ai-model-picker-wrap">
              <div class="model-picker__header">
                <label class="form-label" for="cfg-ai-model" id="ai-model-label">Modelo</label>
                <div class="model-picker__controls">
                  <label class="model-free-filter" id="ai-only-free-wrap" title="Filtrar apenas modelos gratuitos da OpenRouter">
                    <input type="checkbox" id="cfg-ai-only-free" />
                    <span>Apenas Free</span>
                  </label>
                  <button type="button" class="btn btn--xs btn--subtle" id="btn-refresh-models" title="Atualizar lista de modelos via API">
                    <span class="btn__icon">${icons.refresh}</span>
                    <span>Atualizar modelos</span>
                  </button>
                </div>
              </div>

              <div class="model-picker">
                <div class="model-picker__manual-row">
                  <input
                    id="cfg-ai-model"
                    type="text"
                    class="input input--sm model-picker__id-input"
                    placeholder="ex: gemini-2.5-flash ou openai/gpt-4o-mini (ou digite manualmente)"
                    autocomplete="off"
                    spellcheck="false"
                  />
                </div>

                <div class="model-picker__search-row">
                  <span class="model-picker__search-icon">${icons.search}</span>
                  <input
                    id="cfg-ai-model-search"
                    type="text"
                    class="input input--xs model-picker__search-input"
                    placeholder="Pesquisar modelo por nome ou ID..."
                    autocomplete="off"
                    spellcheck="false"
                  />
                  <button type="button" id="btn-clear-model-search" class="model-picker__clear" title="Limpar busca" hidden>
                    ${icons.close}
                  </button>
                </div>

                <div class="model-picker__list" id="ai-models-list" role="listbox" aria-label="Lista de modelos disponiveis"></div>
                <div class="model-picker__footer" id="ai-models-status"></div>
              </div>
            </div>

            <div class="form-field form-field--full">
              <label class="checkbox-row" for="cfg-ai-auto-continue">
                <input
                  id="cfg-ai-auto-continue"
                  type="checkbox"
                  ${settings.ai.autoContinueUntilDone !== false ? "checked" : ""}
                />
                <span>Continuar automaticamente ate concluir (parar apenas ao finalizar, cancelar ou erro de API)</span>
              </label>
              <p class="form-hint" id="ai-auto-continue-hint">
                Protecao anti-loop ativa: pausa com resumo obrigatorio se atingir o teto interno de 30 passos ou se o mesmo comando falhar 3 vezes seguidas.
              </p>
            </div>

            <div class="form-field ${settings.ai.autoContinueUntilDone !== false ? "is-disabled" : ""}" id="ai-iterations-field">
              <label class="form-label" for="cfg-ai-iterations">Iteracoes Maximas da IA</label>
              <input
                id="cfg-ai-iterations"
                type="number"
                class="input"
                min="1"
                max="20"
                value="${settings.ai.maxIterations ?? 6}"
                ${settings.ai.autoContinueUntilDone !== false ? "disabled" : ""}
              />
            </div>

            <div class="form-field">
              <label class="form-label" for="cfg-ai-position">Posicao do Chat IA</label>
              <select id="cfg-ai-position" class="input select">
                <option value="right" ${settings.ai.chatPosition !== "bottom" ? "selected" : ""}>A direita do terminal</option>
                <option value="bottom" ${settings.ai.chatPosition === "bottom" ? "selected" : ""}>Abaixo do terminal</option>
              </select>
            </div>

            <div class="form-field form-field--full">
              <label class="checkbox-row" for="cfg-ai-fallback">
                <input id="cfg-ai-fallback" type="checkbox" ${settings.ai.autoFallback !== false ? "checked" : ""} />
                <span>Ativar fallback automatico entre provedores</span>
              </label>
              <p class="form-hint" id="ai-fallback-hint"></p>
            </div>

            <div class="form-field form-field--full">
              <label class="checkbox-row" for="cfg-ai-show-command-cards">
                <input
                  id="cfg-ai-show-command-cards"
                  type="checkbox"
                  ${settings.ai.showAiCommandCards ? "checked" : ""}
                />
                <span>Mostrar cards de comandos executados no Chat IA</span>
              </label>
              <p class="form-hint">
                Por padrao, o Chat IA exibe apenas o resumo final e os comandos rodam ao vivo no terminal SSH. Ative para mostrar tambem os cards detalhados na conversa.
              </p>
            </div>
          </div>
        </div>

        <!-- TAB 3: PROMPT E SEGURANCA -->
        <div class="config-pane" data-pane="prompt" ${activeTab === "prompt" ? "" : "hidden"}>
          <div class="prompt-settings-stack">
            <div class="settings-block">
              <div class="form-label-row">
                <label class="form-label" for="cfg-ai-system-prompt">System Prompt</label>
                <button type="button" class="btn btn--xs btn--subtle" id="btn-restore-default-prompt">
                  <span class="btn__icon">${icons.refresh}</span>
                  <span>Restaurar Padrao</span>
                </button>
              </div>
              <textarea
                id="cfg-ai-system-prompt"
                class="input textarea prompt-textarea"
                rows="7"
                placeholder="Instrucoes base enviadas para a IA..."
              >${escapeHtml(settings.ai.systemPrompt || "")}</textarea>
              <p class="form-hint">
                Os dados do host conectado (Nome, IP/Porta, Sistema/OS, Pasta/Grupo e Tags) e a politica de execucao sao injetados automaticamente a cada conversa.
              </p>
            </div>

            <div class="settings-block">
              <div class="prompt-preview-header">
                <label class="checkbox-row checkbox-row--strong" for="cfg-toggle-prompt-preview">
                  <input id="cfg-toggle-prompt-preview" type="checkbox" />
                  <span>Preview do Prompt Completo</span>
                </label>
                <span class="badge badge--os badge--compact" title="${escapeHtml(previewSourceLabel)}">${escapeHtml(previewSourceLabel)}</span>
              </div>

              <div class="prompt-preview-collapse" id="prompt-preview-wrap" hidden>
                <pre class="prompt-preview-box" id="prompt-preview-content">Carregando preview...</pre>
              </div>
            </div>

            <div class="settings-block">
              <h3 class="settings-block__title">Seguranca de Comandos</h3>
              <div class="security-checks">
                <label class="checkbox-row" for="cfg-require-destructive">
                  <input
                    id="cfg-require-destructive"
                    type="checkbox"
                    ${settings.ai.requireDestructiveConfirmation !== false ? "checked" : ""}
                  />
                  <span>Exigir confirmacao explicita para comandos criticos/destrutivos</span>
                </label>
                <p class="form-hint security-check-hint">
                  Pausa a execucao e abre o alerta vermelho para padroes como <code>rm -rf</code>, <code>mkfs</code>, <code>dd if=</code>, <code>reboot</code>, <code>iptables -F</code>, <code>reset-configuration</code> e <code>execute factoryreset</code>.
                </p>

                <label class="checkbox-row" for="cfg-default-readonly" style="margin-top: 6px;">
                  <input
                    id="cfg-default-readonly"
                    type="checkbox"
                    ${settings.ai.defaultReadOnlyMode ? "checked" : ""}
                  />
                  <span>Iniciar Chat IA em Modo Somente Leitura por padrao</span>
                </label>
                <p class="form-hint security-check-hint">
                  Aplicado ao iniciar o aplicativo e ao abrir novas conversas no Chat IA (pode ser alternado livremente na barra do chat).
                </p>
              </div>
            </div>
          </div>
        </div>

        <!-- TAB 4: BACKUP -->
        <div class="config-pane" data-pane="backup" ${activeTab === "backup" ? "" : "hidden"}>
          <div class="backup-stack">
            <div class="backup-card">
              <div class="backup-card__info">
                <h3 class="backup-card__title">Exportar Dados (.json)</h3>
                <p class="backup-card__desc">
                  Salva todos os hosts, macros e configuracoes (incluindo provedores de IA e System Prompt) em um arquivo JSON limpo e versionado.
                </p>
              </div>
              <button type="button" class="btn btn--primary" id="btn-backup-export">
                <span class="btn__icon">${icons.download}</span>
                <span>Exportar Dados (.json)</span>
              </button>
            </div>

            <div class="backup-card">
              <div class="backup-card__info">
                <h3 class="backup-card__title">Importar Dados (.json)</h3>
                <p class="backup-card__desc">
                  Valida o arquivo de backup antes de aplicar e permite escolher entre <strong>Mesclar</strong> ou <strong>Substituir</strong> os dados atuais.
                </p>
              </div>
              <button type="button" class="btn btn--subtle" id="btn-backup-import">
                <span class="btn__icon">${icons.upload}</span>
                <span>Importar Dados (.json)</span>
              </button>
            </div>

            <div class="backup-card">
              <div class="backup-card__info">
                <h3 class="backup-card__title">Pasta de Dados Locais (.nucleodti-terminal)</h3>
                <div class="readonly-box" title="${escapeHtml(appInfo.configDir)}">${escapeHtml(appInfo.configDir)}</div>
              </div>
              <button type="button" class="btn btn--subtle" id="btn-open-data-dir">
                <span class="btn__icon">${icons.folder}</span>
                <span>Abrir Pasta de Dados</span>
              </button>
            </div>
          </div>
        </div>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--ghost" data-action="close">Cancelar</button>
        <button type="submit" class="btn btn--primary" id="btn-save-config">Salvar Configuracoes</button>
      </div>
    </form>
  `;

  const form = backdrop.querySelector<HTMLFormElement>("#config-form")!;
  const errorBox = backdrop.querySelector<HTMLElement>("#config-form-error")!;
  const saveBtn = backdrop.querySelector<HTMLButtonElement>("#btn-save-config")!;

  const providerSelect = backdrop.querySelector<HTMLSelectElement>("#cfg-ai-provider")!;
  const keysLabelEl = backdrop.querySelector<HTMLElement>("#ai-keys-label")!;
  const keysSummaryEl = backdrop.querySelector<HTMLElement>("#ai-keys-summary")!;
  const newKeyInput = backdrop.querySelector<HTMLInputElement>("#cfg-ai-new-key")!;
  const addKeyBtn = backdrop.querySelector<HTMLButtonElement>("#btn-ai-add-key")!;
  const keysListEl = backdrop.querySelector<HTMLElement>("#ai-keys-list")!;
  const autoFreeWrap = backdrop.querySelector<HTMLElement>("#ai-autofree-wrap")!;
  const autoFreeCard = backdrop.querySelector<HTMLElement>("#ai-autofree-card")!;
  const autoFreeCheckbox = backdrop.querySelector<HTMLInputElement>("#cfg-ai-autofree")!;
  const autoFreeRefreshBtn = backdrop.querySelector<HTMLButtonElement>("#btn-autofree-refresh")!;
  const autoFreeSummaryEl = backdrop.querySelector<HTMLElement>("#ai-autofree-summary")!;
  const modelPickerWrap = backdrop.querySelector<HTMLElement>("#ai-model-picker-wrap")!;
  const modelLabelEl = backdrop.querySelector<HTMLElement>("#ai-model-label")!;
  const onlyFreeWrap = backdrop.querySelector<HTMLElement>("#ai-only-free-wrap")!;
  const onlyFreeCheckbox = backdrop.querySelector<HTMLInputElement>("#cfg-ai-only-free")!;
  const refreshModelsBtn = backdrop.querySelector<HTMLButtonElement>("#btn-refresh-models")!;
  const modelInput = backdrop.querySelector<HTMLInputElement>("#cfg-ai-model")!;
  const modelSearchInput = backdrop.querySelector<HTMLInputElement>("#cfg-ai-model-search")!;
  const clearModelSearchBtn = backdrop.querySelector<HTMLButtonElement>("#btn-clear-model-search")!;
  const modelsListEl = backdrop.querySelector<HTMLElement>("#ai-models-list")!;
  const modelsStatusEl = backdrop.querySelector<HTMLElement>("#ai-models-status")!;
  const fallbackHintEl = backdrop.querySelector<HTMLElement>("#ai-fallback-hint")!;
  const autoContinueCheckbox = backdrop.querySelector<HTMLInputElement>("#cfg-ai-auto-continue")!;
  const autoContinueHintEl = backdrop.querySelector<HTMLElement>("#ai-auto-continue-hint")!;
  const iterationsFieldEl = backdrop.querySelector<HTMLElement>("#ai-iterations-field")!;
  const iterationsInputEl = backdrop.querySelector<HTMLInputElement>("#cfg-ai-iterations")!;

  const syncAutoContinueControls = () => {
    const enabled = autoContinueCheckbox.checked;
    iterationsInputEl.disabled = enabled;
    iterationsFieldEl.classList.toggle("is-disabled", enabled);
    autoContinueHintEl.textContent = enabled
      ? "Protecao anti-loop ativa: pausa com resumo obrigatorio se atingir o teto interno de 30 passos ou se o mesmo comando falhar 3 vezes seguidas."
      : "Modo de limite fixo: a IA pausara com resumo obrigatorio ao atingir o numero de iteracoes abaixo (protecao anti-loop de 3 falhas seguidas continua ativa).";
  };
  autoContinueCheckbox.addEventListener("change", syncAutoContinueControls);
  syncAutoContinueControls();

  const promptTextarea = backdrop.querySelector<HTMLTextAreaElement>("#cfg-ai-system-prompt")!;
  const restorePromptBtn = backdrop.querySelector<HTMLButtonElement>("#btn-restore-default-prompt")!;
  const previewToggle = backdrop.querySelector<HTMLInputElement>("#cfg-toggle-prompt-preview")!;
  const previewWrap = backdrop.querySelector<HTMLElement>("#prompt-preview-wrap")!;
  const previewContent = backdrop.querySelector<HTMLElement>("#prompt-preview-content")!;
  const requireDestructiveCheckbox = backdrop.querySelector<HTMLInputElement>("#cfg-require-destructive")!;
  const defaultReadOnlyCheckbox = backdrop.querySelector<HTMLInputElement>("#cfg-default-readonly")!;

  const exportBtn = backdrop.querySelector<HTMLButtonElement>("#btn-backup-export")!;
  const importBtn = backdrop.querySelector<HTMLButtonElement>("#btn-backup-import")!;
  const openDirBtn = backdrop.querySelector<HTMLButtonElement>("#btn-open-data-dir")!;

  const getActiveDraftKey = (provider: AiProviderId): string | null => {
    const draft = providerDrafts[provider];
    if (!draft.apiKeys.length) return null;
    const idx = draft.activeKeyIndex % draft.apiKeys.length;
    return draft.apiKeys[idx] ?? null;
  };

  const renderModelPicker = (preserveScroll = false) => {
    const isOpenRouter = activeProvider === "openrouter";
    const loading = modelsLoading[activeProvider];
    const errorMsg = modelsError[activeProvider];
    const allModels = modelsByProvider[activeProvider];
    const selectedId = providerDrafts[activeProvider].model.trim();
    const prevScroll = preserveScroll ? modelsListEl.scrollTop : 0;

    autoFreeWrap.hidden = !isOpenRouter;
    autoFreeCheckbox.checked = openrouterAutoFree;
    autoFreeCard.classList.toggle("is-enabled", openrouterAutoFree);
    autoFreeRefreshBtn.hidden = !openrouterAutoFree;
    autoFreeRefreshBtn.disabled = loading;
    autoFreeRefreshBtn.classList.toggle("is-loading", loading);

    const freeTextModels = modelsByProvider.openrouter.filter((m) => m.isFree && m.supportsText);
    const freeToolModels = freeTextModels.filter(
      (m) => m.supportsTools || m.id.toLowerCase() === "openrouter/free",
    );

    if (isOpenRouter) {
      if (openrouterAutoFree) {
        if (modelsLoading.openrouter) {
          autoFreeSummaryEl.textContent = "Consultando modelos gratuitos disponiveis na OpenRouter...";
        } else if (freeTextModels.length > 0) {
          autoFreeSummaryEl.textContent = `${freeTextModels.length} modelos gratuitos disponiveis para rotacao automatica (${freeToolModels.length} com suporte a Tools).`;
        } else if (modelsError.openrouter) {
          autoFreeSummaryEl.textContent =
            "Modo Auto-Free ativo (offline ou falha ao atualizar catalogo; usara openrouter/free automaticamente).";
        } else {
          autoFreeSummaryEl.textContent =
            "Rotacao automatica entre modelos gratuitos pronta (prioriza modelos com Tools quando fora do Modo Somente Leitura).";
        }
      } else {
        autoFreeSummaryEl.textContent =
          "Ative para deixar o NucleoDTI escolher e rotacionar automaticamente entre modelos gratuitos em caso de limite (429) ou indisponibilidade.";
      }
    }

    modelPickerWrap.hidden = isOpenRouter && openrouterAutoFree;
    onlyFreeWrap.hidden = !isOpenRouter;
    onlyFreeCheckbox.checked = isOpenRouter && onlyFreeFilter;

    refreshModelsBtn.disabled = loading;
    refreshModelsBtn.classList.toggle("is-loading", loading);

    clearModelSearchBtn.hidden = modelSearchQuery.length === 0;

    if (loading && allModels.length === 0) {
      modelsListEl.innerHTML = `
        <div class="model-picker__state">
          <span class="spinner spinner--sm"></span>
          <span>Carregando modelos de ${activeProvider === "gemini" ? "Google Gemini" : "OpenRouter"}...</span>
        </div>
      `;
      modelsStatusEl.textContent = "Consultando API do provedor...";
      return;
    }

    if (errorMsg && allModels.length === 0) {
      modelsListEl.innerHTML = `
        <div class="model-picker__state model-picker__state--warn">
          <span>${escapeHtml(errorMsg)}</span>
        </div>
      `;
      modelsStatusEl.textContent =
        "Voce pode digitar manualmente qualquer ID de modelo no campo acima (funciona offline).";
      return;
    }

    if (allModels.length === 0) {
      modelsListEl.innerHTML = `
        <div class="model-picker__state">
          <span>Nenhum modelo carregado ainda. Clique em "Atualizar modelos" ou digite um ID acima.</span>
        </div>
      `;
      modelsStatusEl.textContent = "Lista vazia • entrada manual habilitada.";
      return;
    }

    const q = modelSearchQuery.trim().toLowerCase();
    const filtered = allModels.filter((m) => {
      if (isOpenRouter && onlyFreeFilter && !m.isFree) {
        return false;
      }
      if (!q) return true;
      return m.id.toLowerCase().includes(q) || m.name.toLowerCase().includes(q);
    });

    if (filtered.length === 0) {
      modelsListEl.innerHTML = `
        <div class="model-picker__state">
          <span>Nenhum modelo encontrado para os filtros aplicados.</span>
        </div>
      `;
    } else {
      modelsListEl.innerHTML = filtered
        .map((m) => {
          const isSelected = m.id === selectedId;
          const ctxLabel = formatContextLength(m.contextLength);
          return `
            <button
              type="button"
              class="model-option ${isSelected ? "is-selected" : ""}"
              data-model-id="${escapeHtml(m.id)}"
              role="option"
              aria-selected="${isSelected ? "true" : "false"}"
              title="${escapeHtml(m.name)} (${escapeHtml(m.id)})"
            >
              <div class="model-option__info">
                <span class="model-option__name">${escapeHtml(m.name)}</span>
                <code class="model-option__id">${escapeHtml(m.id)}</code>
              </div>
              <div class="model-option__badges">
                ${m.isFree ? `<span class="badge badge--free badge--compact">FREE</span>` : ""}
                ${m.supportsTools ? `<span class="badge badge--tools badge--compact" title="Suporta execucao de comandos (Tools)">Tools</span>` : ""}
                ${ctxLabel ? `<span class="model-option__ctx" title="Janela de contexto">${escapeHtml(ctxLabel)}</span>` : ""}
              </div>
            </button>
          `;
        })
        .join("");
    }

    if (preserveScroll) {
      modelsListEl.scrollTop = prevScroll;
    }

    const freeCount = allModels.filter((m) => m.isFree).length;
    modelsStatusEl.textContent = isOpenRouter
      ? `Exibindo ${filtered.length} de ${allModels.length} modelos (${freeCount} gratuitos)${loading ? " • Atualizando..." : ""}`
      : `Exibindo ${filtered.length} de ${allModels.length} modelos Gemini${loading ? " • Atualizando..." : ""}`;
  };

  const loadProviderModels = async (provider: AiProviderId, forceRefresh: boolean) => {
    const activeKey = getActiveDraftKey(provider);

    if (provider === "gemini" && !activeKey) {
      modelsLoading.gemini = false;
      modelsAttempted.gemini = true;
      modelsError.gemini =
        "Cadastre ao menos uma chave de API do Google Gemini acima para carregar a lista de modelos.";
      if (activeProvider === "gemini") {
        renderModelPicker();
      }
      return;
    }

    const seq = ++modelsFetchSeq;
    modelsLoading[provider] = true;
    modelsError[provider] = null;
    modelsAttempted[provider] = true;
    if (activeProvider === provider) {
      renderModelPicker();
    }

    try {
      const list = await fetchProviderModels(provider, forceRefresh, activeKey);
      modelsByProvider[provider] = list;
      modelsError[provider] = null;
      if (forceRefresh && seq === modelsFetchSeq) {
        const provTitle = provider === "gemini" ? "Google Gemini" : "OpenRouter";
        showToast(`${list.length} modelos carregados (${provTitle}).`, "success");
      }
    } catch (err) {
      const msg = typeof err === "string" ? err : String(err);
      modelsError[provider] = msg;
      if (forceRefresh && seq === modelsFetchSeq) {
        showToast(msg, "error");
      }
    } finally {
      modelsLoading[provider] = false;
      if (activeProvider === provider) {
        renderModelPicker();
      }
    }
  };

  const ensureModelsLoaded = (provider: AiProviderId) => {
    if (modelsLoading[provider]) return;
    if (modelsByProvider[provider].length > 0) {
      renderModelPicker();
      return;
    }
    if (!modelsAttempted[provider] || (provider === "gemini" && getActiveDraftKey("gemini"))) {
      void loadProviderModels(provider, false);
    } else {
      renderModelPicker();
    }
  };

  const setActiveTab = (tab: ConfigTab) => {
    activeTab = tab;
    backdrop.querySelectorAll<HTMLButtonElement>("[data-config-tab]").forEach((btn) => {
      btn.classList.toggle("is-active", btn.dataset.configTab === tab);
    });
    backdrop.querySelectorAll<HTMLElement>("[data-pane]").forEach((pane) => {
      pane.hidden = pane.dataset.pane !== tab;
    });
    if (tab === "ai") {
      ensureModelsLoaded(activeProvider);
    }
  };

  const refreshPromptPreview = async () => {
    if (!previewToggle.checked) return;
    const seq = ++previewRequestSeq;
    try {
      const composed = await previewAiSystemPrompt({
        systemPrompt: promptTextarea.value,
        readOnly: defaultReadOnlyCheckbox.checked,
        requireDestructiveConfirmation: requireDestructiveCheckbox.checked,
        host: activeHostContext,
      });
      if (seq === previewRequestSeq) {
        previewContent.textContent = composed;
      }
    } catch (err) {
      if (seq === previewRequestSeq) {
        previewContent.textContent = `Falha ao gerar preview: ${String(err)}`;
      }
    }
  };

  const schedulePreviewRefresh = () => {
    if (!previewToggle.checked) return;
    if (previewDebounce !== null) {
      window.clearTimeout(previewDebounce);
    }
    previewDebounce = window.setTimeout(() => {
      previewDebounce = null;
      void refreshPromptPreview();
    }, 140);
  };

  const renderAiProviderSection = () => {
    const draft = providerDrafts[activeProvider];
    const providerTitle = activeProvider === "gemini" ? "Google Gemini" : "OpenRouter";

    if (draft.apiKeys.length === 0) {
      draft.activeKeyIndex = 0;
    } else if (draft.activeKeyIndex >= draft.apiKeys.length) {
      draft.activeKeyIndex = 0;
    }

    keysLabelEl.textContent = `Chaves de API — ${providerTitle}`;
    modelLabelEl.textContent = `Modelo (${providerTitle})`;
    modelInput.value = draft.model;
    modelInput.placeholder =
      activeProvider === "gemini"
        ? "ex: gemini-2.5-flash (ou digite manualmente)"
        : "ex: openai/gpt-4o-mini (ou digite manualmente)";

    const count = draft.apiKeys.length;
    keysSummaryEl.textContent =
      count > 0
        ? `${count} ${count === 1 ? "chave cadastrada" : "chaves cadastradas"} • Ativa: Chave #${draft.activeKeyIndex + 1}`
        : "Nenhuma chave cadastrada";

    const orCount = providerDrafts.openrouter.apiKeys.length;
    const gmCount = providerDrafts.gemini.apiKeys.length;
    fallbackHintEl.textContent =
      orCount > 0 && gmCount > 0
        ? `Pronto: OpenRouter (${orCount}) e Google Gemini (${gmCount}) possuem chaves cadastradas.`
        : "Cadastre ao menos 1 chave em OpenRouter e 1 chave em Google Gemini para habilitar a troca automatica entre provedores.";

    if (count === 0) {
      keysListEl.innerHTML = `<div class="knock-empty">Nenhuma chave cadastrada para ${providerTitle}.</div>`;
    } else {
      keysListEl.innerHTML = draft.apiKeys
        .map((key, idx) => {
          const isActive = idx === draft.activeKeyIndex;
          const revealToken = `${activeProvider}:${idx}`;
          const isRevealed = revealedKeys.has(revealToken);

          return `
            <div class="ai-key-row ${isActive ? "is-active" : ""}" data-key-idx="${idx}" title="Duplo clique para ativar esta chave">
              <div class="ai-key-row__left">
                <span class="ai-key-row__num">Chave #${idx + 1}</span>
                ${isActive ? `<span class="badge badge--success badge--compact">Ativa</span>` : ""}
                <code class="ai-key-row__value">${escapeHtml(isRevealed ? key : maskApiKey(key))}</code>
              </div>
              <div class="ai-key-row__actions">
                <button
                  type="button"
                  class="icon-btn icon-btn--xs"
                  data-key-action="toggle-eye"
                  data-key-idx="${idx}"
                  title="${isRevealed ? "Esconder chave" : "Mostrar chave"}"
                >${isRevealed ? icons.eyeOff : icons.eye}</button>
                ${
                  !isActive
                    ? `<button type="button" class="btn btn--xs btn--subtle" data-key-action="activate" data-key-idx="${idx}">Ativar</button>`
                    : ""
                }
                <button
                  type="button"
                  class="icon-btn icon-btn--xs icon-btn--danger"
                  data-key-action="remove"
                  data-key-idx="${idx}"
                  title="Remover chave"
                >${icons.trash}</button>
              </div>
            </div>
          `;
        })
        .join("");
    }

    renderModelPicker();
  };

  const addKeyFromInput = () => {
    const raw = newKeyInput.value.trim();
    if (!raw) {
      newKeyInput.focus();
      return;
    }
    const draft = providerDrafts[activeProvider];
    if (draft.apiKeys.includes(raw)) {
      showToast("Esta chave ja esta cadastrada neste provedor.", "info");
      newKeyInput.value = "";
      return;
    }
    const wasFirstKey = draft.apiKeys.length === 0;
    draft.apiKeys.push(raw);
    if (wasFirstKey) {
      draft.activeKeyIndex = 0;
    }
    newKeyInput.value = "";
    renderAiProviderSection();

    if (wasFirstKey) {
      void loadProviderModels(activeProvider, true);
    }
  };

  let modalWindow: ReturnType<typeof setupModalWindow> | null = null;

  const closeModal = () => {
    if (previewDebounce !== null) {
      window.clearTimeout(previewDebounce);
    }
    window.removeEventListener("keydown", onKeyDown, true);
    modalWindow?.cleanup();
    modalWindow = null;
    backdrop.remove();
    notifyModalClosed();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !saving && !backupBusy) {
      event.preventDefault();
      closeModal();
    }
  };

  backdrop.querySelectorAll<HTMLButtonElement>("[data-config-tab]").forEach((btn) => {
    btn.addEventListener("click", () => {
      setActiveTab((btn.dataset.configTab as ConfigTab) || "terminal");
    });
  });

  providerSelect.addEventListener("change", () => {
    providerDrafts[activeProvider].model =
      modelInput.value.trim() || providerDrafts[activeProvider].model;
    activeProvider = providerSelect.value === "gemini" ? "gemini" : "openrouter";
    modelSearchQuery = "";
    modelSearchInput.value = "";
    renderAiProviderSection();
    ensureModelsLoaded(activeProvider);
  });

  autoFreeCheckbox.addEventListener("change", () => {
    openrouterAutoFree = autoFreeCheckbox.checked;
    renderModelPicker();
    if (openrouterAutoFree) {
      ensureModelsLoaded("openrouter");
    }
  });

  autoFreeRefreshBtn.addEventListener("click", () => {
    void loadProviderModels("openrouter", true);
  });

  onlyFreeCheckbox.addEventListener("change", () => {
    onlyFreeFilter = onlyFreeCheckbox.checked;
    renderModelPicker();
  });

  refreshModelsBtn.addEventListener("click", () => {
    void loadProviderModels(activeProvider, true);
  });

  modelInput.addEventListener("input", () => {
    providerDrafts[activeProvider].model = modelInput.value;
    renderModelPicker(true);
  });

  modelSearchInput.addEventListener("input", () => {
    modelSearchQuery = modelSearchInput.value;
    renderModelPicker();
  });

  clearModelSearchBtn.addEventListener("click", () => {
    modelSearchQuery = "";
    modelSearchInput.value = "";
    renderModelPicker();
    modelSearchInput.focus();
  });

  modelsListEl.addEventListener("click", (event) => {
    const option = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-model-id]");
    if (!option?.dataset.modelId) return;
    const chosenId = option.dataset.modelId;
    providerDrafts[activeProvider].model = chosenId;
    modelInput.value = chosenId;
    renderModelPicker(true);
  });

  addKeyBtn.addEventListener("click", () => addKeyFromInput());

  newKeyInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter") {
      event.preventDefault();
      addKeyFromInput();
    }
  });

  keysListEl.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-key-action]");
    if (!btn) return;
    const idx = Number(btn.dataset.keyIdx);
    const draft = providerDrafts[activeProvider];
    if (Number.isNaN(idx) || idx < 0 || idx >= draft.apiKeys.length) return;

    const action = btn.dataset.keyAction;
    if (action === "toggle-eye") {
      const token = `${activeProvider}:${idx}`;
      if (revealedKeys.has(token)) revealedKeys.delete(token);
      else revealedKeys.add(token);
      renderAiProviderSection();
    } else if (action === "activate") {
      draft.activeKeyIndex = idx;
      renderAiProviderSection();
      if (modelsError[activeProvider]) {
        void loadProviderModels(activeProvider, true);
      }
    } else if (action === "remove") {
      draft.apiKeys.splice(idx, 1);
      revealedKeys.clear();
      if (draft.apiKeys.length === 0) {
        draft.activeKeyIndex = 0;
      } else if (draft.activeKeyIndex === idx) {
        draft.activeKeyIndex = 0;
      } else if (draft.activeKeyIndex > idx) {
        draft.activeKeyIndex -= 1;
      }
      renderAiProviderSection();
    }
  });

  keysListEl.addEventListener("dblclick", (event) => {
    const target = event.target as HTMLElement;
    if (target.closest("button")) return;
    const row = target.closest<HTMLElement>("[data-key-idx]");
    if (!row) return;
    const idx = Number(row.dataset.keyIdx);
    const draft = providerDrafts[activeProvider];
    if (!Number.isNaN(idx) && idx >= 0 && idx < draft.apiKeys.length) {
      draft.activeKeyIndex = idx;
      renderAiProviderSection();
      showToast(`Chave #${idx + 1} ativada.`, "info");
      if (modelsError[activeProvider]) {
        void loadProviderModels(activeProvider, true);
      }
    }
  });

  restorePromptBtn.addEventListener("click", async () => {
    try {
      const def = await getDefaultAiSystemPrompt();
      promptTextarea.value = def;
      showToast("System Prompt padrao restaurado.", "info");
      if (previewToggle.checked) {
        void refreshPromptPreview();
      }
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    }
  });

  previewToggle.addEventListener("change", () => {
    previewWrap.hidden = !previewToggle.checked;
    if (previewToggle.checked) {
      void refreshPromptPreview();
    }
  });

  promptTextarea.addEventListener("input", () => schedulePreviewRefresh());
  requireDestructiveCheckbox.addEventListener("change", () => void refreshPromptPreview());
  defaultReadOnlyCheckbox.addEventListener("change", () => void refreshPromptPreview());

  exportBtn.addEventListener("click", async () => {
    if (backupBusy) return;
    const targetPath = await pickBackupExportPath().catch(() => null);
    if (!targetPath) return;

    backupBusy = true;
    exportBtn.disabled = true;
    try {
      const summary = await exportBackup(targetPath);
      showToast(
        `Backup exportado (${summary.hostsCount} hosts, ${summary.macrosCount} macros).`,
        "success",
      );
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      backupBusy = false;
      exportBtn.disabled = false;
    }
  });

  importBtn.addEventListener("click", async () => {
    if (backupBusy) return;
    const filePath = await pickBackupImportPath().catch(() => null);
    if (!filePath) return;

    backupBusy = true;
    importBtn.disabled = true;
    try {
      const preview = await previewBackup(filePath);
      const mode = await chooseImportModeDialog(preview, filePath);
      if (!mode) return;

      const summary = await importBackup(filePath, mode);
      await onDataImported();
      showToast(
        `Backup importado (${mode === "merge" ? "mesclado" : "substituido"}: ${summary.hostsCount} hosts, ${summary.macrosCount} macros).`,
        "success",
      );
      closeModal();
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      backupBusy = false;
      importBtn.disabled = false;
    }
  });

  openDirBtn.addEventListener("click", async () => {
    try {
      await openConfigDir();
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    }
  });

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !saving && !backupBusy && !modalWindow?.isRecentlyInteracted()) {
      closeModal();
      return;
    }
    if ((event.target as HTMLElement).closest('[data-action="close"]') && !saving && !backupBusy) {
      closeModal();
    }
  });

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (saving) return;

    if (newKeyInput.value.trim()) {
      addKeyFromInput();
    }
    providerDrafts[activeProvider].model =
      modelInput.value.trim() ||
      (activeProvider === "gemini" ? "gemini-2.5-flash" : "openai/gpt-4o-mini");

    const fontSize = Math.min(
      28,
      Math.max(10, Number(form.querySelector<HTMLInputElement>("#cfg-font-size")!.value) || 14),
    );
    const cursorStyle = (form.querySelector<HTMLSelectElement>("#cfg-cursor-style")!.value ||
      "bar") as CursorStyle;
    const scrollback = Math.min(
      50000,
      Math.max(500, Number(form.querySelector<HTMLInputElement>("#cfg-scrollback")!.value) || 5000),
    );
    const connectTimeoutSecs = Math.min(
      120,
      Math.max(5, Number(form.querySelector<HTMLInputElement>("#cfg-timeout")!.value) || 15),
    );
    const cursorBlink = form.querySelector<HTMLInputElement>("#cfg-cursor-blink")!.checked;

    const maxIterations = Math.min(
      20,
      Math.max(1, Number(form.querySelector<HTMLInputElement>("#cfg-ai-iterations")!.value) || 6),
    );
    const chatPosition = (form.querySelector<HTMLSelectElement>("#cfg-ai-position")!.value ===
    "bottom"
      ? "bottom"
      : "right") as AiChatPosition;
    const autoFallback = form.querySelector<HTMLInputElement>("#cfg-ai-fallback")!.checked;
    const showAiCommandCards =
      form.querySelector<HTMLInputElement>("#cfg-ai-show-command-cards")!.checked;
    const autoContinueUntilDone = autoContinueCheckbox.checked;
    const systemPrompt = promptTextarea.value;
    const requireDestructiveConfirmation = requireDestructiveCheckbox.checked;
    const defaultReadOnlyMode = defaultReadOnlyCheckbox.checked;

    saving = true;
    saveBtn.disabled = true;
    saveBtn.textContent = "Salvando...";
    errorBox.hidden = true;

    try {
      await onSave({
        fontSize,
        cursorStyle,
        cursorBlink,
        scrollback,
        connectTimeoutSecs,
        ai: {
          provider: activeProvider,
          openrouter: {
            apiKeys: [...providerDrafts.openrouter.apiKeys],
            activeKeyIndex: providerDrafts.openrouter.activeKeyIndex,
            model: providerDrafts.openrouter.model.trim() || "openai/gpt-4o-mini",
          },
          gemini: {
            apiKeys: [...providerDrafts.gemini.apiKeys],
            activeKeyIndex: providerDrafts.gemini.activeKeyIndex,
            model: providerDrafts.gemini.model.trim() || "gemini-2.5-flash",
          },
          maxIterations,
          chatPosition,
          autoFallback,
          systemPrompt,
          requireDestructiveConfirmation,
          defaultReadOnlyMode,
          openrouterAutoFree,
          showAiCommandCards,
          autoContinueUntilDone,
        },
      });
      closeModal();
    } catch (err) {
      saving = false;
      saveBtn.disabled = false;
      saveBtn.textContent = "Salvar Configuracoes";
      errorBox.hidden = false;
      errorBox.textContent = typeof err === "string" ? err : String(err);
    }
  });

  renderAiProviderSection();
  if (activeTab === "ai") {
    ensureModelsLoaded(activeProvider);
  }
  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
  modalWindow = setupModalWindow(form, {
    draggable: true,
    resizable: {
      storageKey: "config",
      minWidth: 560,
      minHeight: 460,
      maxWidthVw: 95,
      maxHeightVh: 92,
    },
  });
}
