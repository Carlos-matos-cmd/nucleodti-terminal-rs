import { icons } from "../icons";
import { MACRO_CATEGORIES, type MacroInput, type MacroItem } from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow } from "./modal";

export interface MacroModalOptions {
  macro?: MacroItem;
  existingCategories: string[];
  onSave: (input: MacroInput) => Promise<void>;
}

export function openMacroModal(options: MacroModalOptions): void {
  const { macro, existingCategories, onSave } = options;
  const isEdit = Boolean(macro);
  let saving = false;

  const categories = Array.from(
    new Set([...MACRO_CATEGORIES, ...existingCategories.filter(Boolean)]),
  );

  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  backdrop.innerHTML = `
    <form class="modal modal--md" id="macro-form" novalidate>
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.macros}</span>
          <h2 class="modal__title">${isEdit ? "Editar Macro" : "Nova Macro"}</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body">
        <div class="form-error" id="macro-form-error" hidden></div>

        <div class="form-grid">
          <div class="form-field">
            <label class="form-label" for="macro-title">Titulo <span class="req">*</span></label>
            <input
              id="macro-title"
              type="text"
              class="input"
              placeholder="ex: Verificar Disco, Logs Nginx"
              value="${escapeHtml(macro?.title || "")}"
              required
            />
          </div>

          <div class="form-field">
            <label class="form-label" for="macro-category">Categoria</label>
            <input
              id="macro-category"
              type="text"
              class="input"
              list="macro-categories-datalist"
              placeholder="ex: Linux, MikroTik, Fortinet, Diagnostico"
              value="${escapeHtml(macro?.category || "Linux")}"
            />
            <datalist id="macro-categories-datalist">
              ${categories.map((cat) => `<option value="${escapeHtml(cat)}"></option>`).join("")}
            </datalist>
          </div>

          <div class="form-field form-field--full">
            <label class="form-label" for="macro-command">Comando <span class="req">*</span></label>
            <textarea
              id="macro-command"
              class="input textarea textarea--mono"
              rows="4"
              placeholder="ex: df -hT"
              required
            >${escapeHtml(macro?.command || "")}</textarea>
          </div>

          <div class="form-field form-field--full">
            <label class="form-label" for="macro-description">Descricao</label>
            <input
              id="macro-description"
              type="text"
              class="input"
              placeholder="Resumo curto do que este comando faz"
              value="${escapeHtml(macro?.description || "")}"
            />
          </div>
        </div>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--ghost" data-action="close">Cancelar</button>
        <button type="submit" class="btn btn--primary" id="btn-save-macro">
          ${isEdit ? "Salvar Macro" : "Criar Macro"}
        </button>
      </div>
    </form>
  `;

  const form = backdrop.querySelector<HTMLFormElement>("#macro-form")!;
  const errorBox = backdrop.querySelector<HTMLElement>("#macro-form-error")!;
  const saveBtn = backdrop.querySelector<HTMLButtonElement>("#btn-save-macro")!;
  let modalWindow: ReturnType<typeof setupModalWindow> | null = null;

  const closeModal = () => {
    window.removeEventListener("keydown", onKeyDown, true);
    modalWindow?.cleanup();
    modalWindow = null;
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
    if (event.target === backdrop && !saving && !modalWindow?.isRecentlyInteracted()) {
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

    const title = form.querySelector<HTMLInputElement>("#macro-title")!.value.trim();
    const category = form.querySelector<HTMLInputElement>("#macro-category")!.value.trim() || "Geral";
    const command = form.querySelector<HTMLTextAreaElement>("#macro-command")!.value.trim();
    const description = form.querySelector<HTMLInputElement>("#macro-description")!.value.trim();

    if (!title) {
      errorBox.hidden = false;
      errorBox.textContent = "Informe o titulo da macro.";
      form.querySelector<HTMLInputElement>("#macro-title")!.focus();
      return;
    }
    if (!command) {
      errorBox.hidden = false;
      errorBox.textContent = "Informe o comando da macro.";
      form.querySelector<HTMLTextAreaElement>("#macro-command")!.focus();
      return;
    }

    errorBox.hidden = true;
    saving = true;
    saveBtn.disabled = true;
    saveBtn.textContent = "Salvando...";

    try {
      await onSave({
        id: macro?.id ?? null,
        title,
        category,
        command,
        description,
      });
      closeModal();
    } catch (err) {
      saving = false;
      saveBtn.disabled = false;
      saveBtn.textContent = isEdit ? "Salvar Macro" : "Criar Macro";
      errorBox.hidden = false;
      errorBox.textContent = typeof err === "string" ? err : String(err);
    }
  });

  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
  modalWindow = setupModalWindow(form, { draggable: true, resizable: false });

  form.querySelector<HTMLInputElement>("#macro-title")?.focus();
}
