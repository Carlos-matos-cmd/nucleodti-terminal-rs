import { icons } from "../icons";
import type { MacroInput, MacroItem } from "../types";
import { openMacroModal } from "./macroModal";
import { confirmDialog, escapeHtml } from "./modal";

const AUTO_ENTER_KEY = "nucleodti:macros:autoEnter";

export interface MacrosPanelCallbacks {
  onSendCommand: (command: string, sendEnter: boolean) => void;
  onSaveMacro: (input: MacroInput) => Promise<void>;
  onDeleteMacro: (macro: MacroItem) => Promise<void>;
  onClose: () => void;
}

export class MacrosPanel {
  private container: HTMLElement;
  private callbacks: MacrosPanelCallbacks;
  private macros: MacroItem[] = [];
  private searchQuery = "";
  private selectedCategory = "";
  private autoEnter = true;
  private visible = false;

  private searchInput!: HTMLInputElement;
  private categorySelect!: HTMLSelectElement;
  private autoEnterCheckbox!: HTMLInputElement;
  private listEl!: HTMLElement;

  constructor(container: HTMLElement, callbacks: MacrosPanelCallbacks) {
    this.container = container;
    this.callbacks = callbacks;
    try {
      const stored = localStorage.getItem(AUTO_ENTER_KEY);
      if (stored !== null) {
        this.autoEnter = stored === "true";
      }
    } catch {
      this.autoEnter = true;
    }
    this.mount();
  }

  private mount(): void {
    this.container.innerHTML = `
      <div class="side-panel__header">
        <div class="side-panel__title-group">
          <span class="side-panel__icon">${icons.macros}</span>
          <div class="side-panel__titles">
            <h3 class="side-panel__title">Macros</h3>
            <p class="side-panel__subtitle">Comandos rapidos</p>
          </div>
        </div>
        <div class="side-panel__header-actions">
          <button type="button" class="btn btn--xs btn--primary" id="btn-macro-new" title="Criar nova macro">
            <span class="btn__icon">${icons.plus}</span>
            <span>Nova</span>
          </button>
          <button type="button" class="icon-btn" id="btn-macro-close" title="Ocultar painel Macros">${icons.close}</button>
        </div>
      </div>

      <div class="macros-controls">
        <div class="search-field search-field--compact">
          <span class="search-field__icon">${icons.search}</span>
          <input
            type="text"
            id="macros-search"
            class="input input--xs search-field__input"
            placeholder="Buscar macro..."
          />
        </div>

        <select id="macros-category" class="input input--xs select" title="Filtrar por categoria">
          <option value="">Todas categorias</option>
        </select>

        <label class="checkbox-row checkbox-row--compact" for="macros-auto-enter">
          <input type="checkbox" id="macros-auto-enter" ${this.autoEnter ? "checked" : ""} />
          <span>Enviar com Enter automatico</span>
        </label>
      </div>

      <div class="macros-list" id="macros-list"></div>
    `;

    this.searchInput = this.container.querySelector<HTMLInputElement>("#macros-search")!;
    this.categorySelect = this.container.querySelector<HTMLSelectElement>("#macros-category")!;
    this.autoEnterCheckbox = this.container.querySelector<HTMLInputElement>("#macros-auto-enter")!;
    this.listEl = this.container.querySelector<HTMLElement>("#macros-list")!;

    this.container.querySelector<HTMLButtonElement>("#btn-macro-new")!.addEventListener("click", () => {
      openMacroModal({
        existingCategories: this.getCategories(),
        onSave: (input) => this.callbacks.onSaveMacro(input),
      });
    });

    this.container.querySelector<HTMLButtonElement>("#btn-macro-close")!.addEventListener("click", () => {
      this.callbacks.onClose();
    });

    this.searchInput.addEventListener("input", () => {
      this.searchQuery = this.searchInput.value;
      this.renderList();
    });

    this.categorySelect.addEventListener("change", () => {
      this.selectedCategory = this.categorySelect.value;
      this.renderList();
    });

    this.autoEnterCheckbox.addEventListener("change", () => {
      this.autoEnter = this.autoEnterCheckbox.checked;
      try {
        localStorage.setItem(AUTO_ENTER_KEY, String(this.autoEnter));
      } catch {
        // Ignore storage restrictions
      }
    });

    this.listEl.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;

      const actionBtn = target.closest<HTMLButtonElement>("[data-macro-action]");
      if (actionBtn) {
        event.stopPropagation();
        const card = actionBtn.closest<HTMLElement>("[data-macro-id]");
        const macro = this.macros.find((m) => m.id === card?.dataset.macroId);
        if (!macro) return;

        if (actionBtn.dataset.macroAction === "edit") {
          openMacroModal({
            macro,
            existingCategories: this.getCategories(),
            onSave: (input) => this.callbacks.onSaveMacro(input),
          });
        } else if (actionBtn.dataset.macroAction === "delete") {
          void this.confirmAndDelete(macro);
        }
        return;
      }

      const card = target.closest<HTMLElement>("[data-macro-id]");
      if (card) {
        const macro = this.macros.find((m) => m.id === card.dataset.macroId);
        if (macro) {
          this.callbacks.onSendCommand(macro.command, this.autoEnter);
        }
      }
    });

    this.listEl.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      const card = (event.target as HTMLElement).closest<HTMLElement>("[data-macro-id]");
      if (!card || (event.target as HTMLElement).closest("button")) return;
      event.preventDefault();
      const macro = this.macros.find((m) => m.id === card.dataset.macroId);
      if (macro) {
        this.callbacks.onSendCommand(macro.command, this.autoEnter);
      }
    });
  }

  private async confirmAndDelete(macro: MacroItem): Promise<void> {
    const confirmed = await confirmDialog({
      title: "Excluir macro?",
      message: `Deseja remover a macro "${macro.title}"?`,
      detail: macro.command,
      confirmLabel: "Excluir",
      cancelLabel: "Cancelar",
      variant: "danger",
    });
    if (!confirmed) return;
    await this.callbacks.onDeleteMacro(macro);
  }

  public setVisible(isVisible: boolean): void {
    this.visible = isVisible;
    this.container.hidden = !isVisible;
  }

  public isVisible(): boolean {
    return this.visible;
  }

  public setMacros(macros: MacroItem[]): void {
    this.macros = [...macros];
    this.syncCategories();
    this.renderList();
  }

  private getCategories(): string[] {
    const set = new Set<string>();
    for (const macro of this.macros) {
      if (macro.category.trim()) {
        set.add(macro.category.trim());
      }
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b, "pt-BR"));
  }

  private syncCategories(): void {
    const categories = this.getCategories();
    if (this.selectedCategory && !categories.includes(this.selectedCategory)) {
      this.selectedCategory = "";
    }
    this.categorySelect.innerHTML =
      `<option value="">Todas categorias</option>` +
      categories
        .map(
          (c) =>
            `<option value="${escapeHtml(c)}" ${c === this.selectedCategory ? "selected" : ""}>${escapeHtml(c)}</option>`,
        )
        .join("");
  }

  private renderList(): void {
    const q = this.searchQuery.trim().toLowerCase();
    const filtered = this.macros.filter((m) => {
      if (this.selectedCategory && m.category !== this.selectedCategory) return false;
      if (!q) return true;
      return `${m.title} ${m.category} ${m.command} ${m.description}`.toLowerCase().includes(q);
    });

    if (filtered.length === 0) {
      this.listEl.innerHTML = `
        <div class="panel-empty-inline">
          ${this.macros.length === 0 ? 'Nenhuma macro cadastrada. Clique em "+ Nova".' : "Nenhuma macro encontrada para este filtro."}
        </div>
      `;
      return;
    }

    this.listEl.innerHTML = filtered
      .map(
        (macro) => `
        <div class="macro-card" data-macro-id="${escapeHtml(macro.id)}" role="button" tabindex="0" title="Clique para enviar comando ao terminal ativo">
          <div class="macro-card__top">
            <span class="macro-card__title">${escapeHtml(macro.title)}</span>
            <div class="macro-card__actions">
              <button type="button" class="icon-btn icon-btn--xs" data-macro-action="edit" title="Editar macro">${icons.edit}</button>
              <button type="button" class="icon-btn icon-btn--xs icon-btn--danger" data-macro-action="delete" title="Excluir macro">${icons.trash}</button>
            </div>
          </div>
          <div class="macro-card__meta">
            <span class="badge badge--os badge--compact">${escapeHtml(macro.category)}</span>
          </div>
          <code class="macro-card__cmd">${escapeHtml(macro.command)}</code>
          ${macro.description ? `<p class="macro-card__desc">${escapeHtml(macro.description)}</p>` : ""}
        </div>
      `,
      )
      .join("");
  }
}
