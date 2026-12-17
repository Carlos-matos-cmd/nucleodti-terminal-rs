import { icons } from "../icons";
import type { AppInfo, AppSettings, CursorStyle } from "../types";
import { escapeHtml, notifyModalClosed } from "./modal";

export interface ConfigModalOptions {
  settings: AppSettings;
  appInfo: AppInfo;
  onSave: (settings: AppSettings) => Promise<void>;
}

export function openConfigModal(options: ConfigModalOptions): void {
  const { settings, appInfo, onSave } = options;
  let saving = false;

  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  backdrop.innerHTML = `
    <form class="modal modal--md" id="config-form" novalidate>
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.config}</span>
          <h2 class="modal__title">Configuracoes</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body">
        <div class="form-error" id="config-form-error" hidden></div>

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

          <div class="form-field form-field--full">
            <label class="form-label">Pasta de Dados Locais (.nucleodti-terminal)</label>
            <div class="readonly-box" title="${escapeHtml(appInfo.configDir)}">${escapeHtml(appInfo.configDir)}</div>
            <p class="form-hint">Seus hosts e preferencias sao armazenados localmente neste diretorio.</p>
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

  const closeModal = () => {
    window.removeEventListener("keydown", onKeyDown, true);
    backdrop.remove();
    notifyModalClosed();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !saving) {
      event.preventDefault();
      closeModal();
    }
  };

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !saving) {
      closeModal();
      return;
    }
    if ((event.target as HTMLElement).closest('[data-action="close"]') && !saving) {
      closeModal();
    }
  });

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (saving) return;

    const fontSize = Math.min(28, Math.max(10, Number(form.querySelector<HTMLInputElement>("#cfg-font-size")!.value) || 14));
    const cursorStyle = (form.querySelector<HTMLSelectElement>("#cfg-cursor-style")!.value || "bar") as CursorStyle;
    const scrollback = Math.min(50000, Math.max(500, Number(form.querySelector<HTMLInputElement>("#cfg-scrollback")!.value) || 5000));
    const connectTimeoutSecs = Math.min(
      120,
      Math.max(5, Number(form.querySelector<HTMLInputElement>("#cfg-timeout")!.value) || 15),
    );
    const cursorBlink = form.querySelector<HTMLInputElement>("#cfg-cursor-blink")!.checked;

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

  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
}
