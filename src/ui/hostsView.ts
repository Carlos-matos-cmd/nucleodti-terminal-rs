import { icons } from "../icons";
import type { Host } from "../types";
import { escapeHtml } from "./modal";

export interface HostsViewCallbacks {
  onAddHost: () => void;
  onEditHost: (host: Host) => void;
  onDeleteHost: (host: Host) => void;
  onConnectHost: (host: Host) => void;
}

export class HostsView {
  private container: HTMLElement;
  private callbacks: HostsViewCallbacks;
  private hosts: Host[] = [];
  private searchQuery = "";
  private selectedGroup = "";
  private selectedTag = "";

  private searchInput!: HTMLInputElement;
  private clearSearchBtn!: HTMLButtonElement;
  private groupSelect!: HTMLSelectElement;
  private tagSelect!: HTMLSelectElement;
  private countBadge!: HTMLElement;
  private gridEl!: HTMLElement;

  constructor(container: HTMLElement, callbacks: HostsViewCallbacks) {
    this.container = container;
    this.callbacks = callbacks;
    this.mount();
  }

  private mount(): void {
    this.container.innerHTML = `
      <div class="hosts-view">
        <div class="hosts-toolbar">
          <div class="hosts-toolbar__filters">
            <div class="search-field">
              <span class="search-field__icon">${icons.search}</span>
              <input
                type="text"
                id="hosts-search"
                class="input search-field__input"
                placeholder="Buscar por nome, IP, usuario, grupo, OS ou tag..."
              />
              <button type="button" id="hosts-search-clear" class="search-field__clear" title="Limpar busca" hidden>
                ${icons.close}
              </button>
            </div>

            <div class="filter-select-wrap">
              <span class="filter-select-wrap__icon">${icons.folder}</span>
              <select id="hosts-filter-group" class="input select filter-select" title="Filtrar por grupo">
                <option value="">Todos os grupos</option>
              </select>
            </div>

            <div class="filter-select-wrap">
              <span class="filter-select-wrap__icon">${icons.tag}</span>
              <select id="hosts-filter-tag" class="input select filter-select" title="Filtrar por tag">
                <option value="">Todas as tags</option>
              </select>
            </div>
          </div>

          <div class="hosts-toolbar__actions">
            <span class="hosts-count" id="hosts-count">0 hosts</span>
            <button type="button" class="btn btn--primary" id="btn-new-host">
              <span class="btn__icon">${icons.plus}</span>
              <span>Adicionar Host</span>
            </button>
          </div>
        </div>

        <div class="hosts-content">
          <div class="hosts-grid" id="hosts-grid"></div>
        </div>
      </div>
    `;

    this.searchInput = this.container.querySelector<HTMLInputElement>("#hosts-search")!;
    this.clearSearchBtn = this.container.querySelector<HTMLButtonElement>("#hosts-search-clear")!;
    this.groupSelect = this.container.querySelector<HTMLSelectElement>("#hosts-filter-group")!;
    this.tagSelect = this.container.querySelector<HTMLSelectElement>("#hosts-filter-tag")!;
    this.countBadge = this.container.querySelector<HTMLElement>("#hosts-count")!;
    this.gridEl = this.container.querySelector<HTMLElement>("#hosts-grid")!;

    this.container.querySelector<HTMLButtonElement>("#btn-new-host")!.addEventListener("click", () => {
      this.callbacks.onAddHost();
    });

    this.searchInput.addEventListener("input", () => {
      this.searchQuery = this.searchInput.value;
      this.clearSearchBtn.hidden = this.searchQuery.length === 0;
      this.renderGrid();
    });

    this.clearSearchBtn.addEventListener("click", () => {
      this.searchQuery = "";
      this.searchInput.value = "";
      this.clearSearchBtn.hidden = true;
      this.renderGrid();
      this.searchInput.focus();
    });

    this.groupSelect.addEventListener("change", () => {
      this.selectedGroup = this.groupSelect.value;
      this.renderGrid();
    });

    this.tagSelect.addEventListener("change", () => {
      this.selectedTag = this.tagSelect.value;
      this.renderGrid();
    });

    this.gridEl.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;

      const emptyAddBtn = target.closest<HTMLButtonElement>('[data-empty-action="add"]');
      if (emptyAddBtn) {
        this.callbacks.onAddHost();
        return;
      }

      const resetFiltersBtn = target.closest<HTMLButtonElement>('[data-empty-action="reset"]');
      if (resetFiltersBtn) {
        this.resetFilters();
        return;
      }

      const tagFilterBtn = target.closest<HTMLElement>("[data-filter-tag]");
      if (tagFilterBtn) {
        event.stopPropagation();
        const tag = tagFilterBtn.dataset.filterTag || "";
        this.selectedTag = this.selectedTag === tag ? "" : tag;
        this.tagSelect.value = this.selectedTag;
        this.renderGrid();
        return;
      }

      const actionBtn = target.closest<HTMLButtonElement>("[data-card-action]");
      if (actionBtn) {
        event.stopPropagation();
        const card = actionBtn.closest<HTMLElement>("[data-host-id]");
        const host = this.hosts.find((h) => h.id === card?.dataset.hostId);
        if (!host) return;
        if (actionBtn.dataset.cardAction === "edit") {
          this.callbacks.onEditHost(host);
        } else if (actionBtn.dataset.cardAction === "delete") {
          this.callbacks.onDeleteHost(host);
        }
        return;
      }

      const card = target.closest<HTMLElement>("[data-host-id]");
      if (card) {
        const host = this.hosts.find((h) => h.id === card.dataset.hostId);
        if (host) {
          this.callbacks.onConnectHost(host);
        }
      }
    });

    this.gridEl.addEventListener("keydown", (event) => {
      if (event.key !== "Enter" && event.key !== " ") return;
      const card = (event.target as HTMLElement).closest<HTMLElement>("[data-host-id]");
      if (!card || (event.target as HTMLElement).closest("button")) return;
      event.preventDefault();
      const host = this.hosts.find((h) => h.id === card.dataset.hostId);
      if (host) {
        this.callbacks.onConnectHost(host);
      }
    });
  }

  public setHosts(hosts: Host[]): void {
    this.hosts = [...hosts];
    this.syncFilterOptions();
    this.renderGrid();
  }

  public getExistingGroups(): string[] {
    const set = new Set<string>();
    for (const host of this.hosts) {
      if (host.group.trim()) {
        set.add(host.group.trim());
      }
    }
    return Array.from(set).sort((a, b) => a.localeCompare(b, "pt-BR"));
  }

  private resetFilters(): void {
    this.searchQuery = "";
    this.selectedGroup = "";
    this.selectedTag = "";
    this.searchInput.value = "";
    this.clearSearchBtn.hidden = true;
    this.groupSelect.value = "";
    this.tagSelect.value = "";
    this.renderGrid();
  }

  private syncFilterOptions(): void {
    const groups = this.getExistingGroups();
    const tagSet = new Set<string>();
    for (const host of this.hosts) {
      for (const tag of host.tags) {
        if (tag.trim()) tagSet.add(tag.trim());
      }
    }
    const tags = Array.from(tagSet).sort((a, b) => a.localeCompare(b, "pt-BR"));

    if (this.selectedGroup && !groups.includes(this.selectedGroup)) {
      this.selectedGroup = "";
    }
    if (this.selectedTag && !tags.includes(this.selectedTag)) {
      this.selectedTag = "";
    }

    this.groupSelect.innerHTML =
      `<option value="">Todos os grupos</option>` +
      groups
        .map(
          (g) =>
            `<option value="${escapeHtml(g)}" ${g === this.selectedGroup ? "selected" : ""}>${escapeHtml(g)}</option>`,
        )
        .join("");

    this.tagSelect.innerHTML =
      `<option value="">Todas as tags</option>` +
      tags
        .map(
          (t) =>
            `<option value="${escapeHtml(t)}" ${t === this.selectedTag ? "selected" : ""}>#${escapeHtml(t)}</option>`,
        )
        .join("");
  }

  private getFilteredHosts(): Host[] {
    const q = this.searchQuery.trim().toLowerCase();
    return this.hosts.filter((host) => {
      if (this.selectedGroup && host.group !== this.selectedGroup) {
        return false;
      }
      if (this.selectedTag && !host.tags.includes(this.selectedTag)) {
        return false;
      }
      if (!q) return true;
      const haystack = [
        host.name,
        host.username,
        host.group,
        host.os,
        String(host.port),
        ...host.addresses,
        ...host.tags,
      ]
        .join(" ")
        .toLowerCase();
      return haystack.includes(q);
    });
  }

  private renderGrid(): void {
    const filtered = this.getFilteredHosts();
    const total = this.hosts.length;

    this.countBadge.textContent =
      filtered.length === total
        ? `${total} ${total === 1 ? "host" : "hosts"}`
        : `${filtered.length} de ${total} hosts`;

    if (total === 0) {
      this.gridEl.innerHTML = `
        <div class="empty-state">
          <div class="empty-state__icon">${icons.hosts}</div>
          <h2 class="empty-state__title">Nenhum host cadastrado</h2>
          <p class="empty-state__text">
            Cadastre seus servidores Linux, switches, firewalls ou equipamentos de rede para conectar via SSH em um clique.
          </p>
          <button type="button" class="btn btn--primary" data-empty-action="add">
            <span class="btn__icon">${icons.plus}</span>
            <span>Adicionar Primeiro Host</span>
          </button>
        </div>
      `;
      return;
    }

    if (filtered.length === 0) {
      this.gridEl.innerHTML = `
        <div class="empty-state">
          <div class="empty-state__icon">${icons.search}</div>
          <h2 class="empty-state__title">Nenhum host encontrado</h2>
          <p class="empty-state__text">
            Nenhum host corresponde aos filtros de busca, grupo ou tag selecionados.
          </p>
          <button type="button" class="btn btn--subtle" data-empty-action="reset">
            Limpar filtros
          </button>
        </div>
      `;
      return;
    }

    this.gridEl.innerHTML = filtered
      .map((host) => {
        const primaryAddr = host.addresses[0] || "sem-ip";
        const extraCount = Math.max(0, host.addresses.length - 1);
        const allAddrsTitle = host.addresses.join(", ");

        const tagsHtml =
          host.tags.length > 0
            ? `<div class="host-card__tags">
                ${host.tags
                  .map(
                    (tag) =>
                      `<button type="button" class="tag-chip ${
                        this.selectedTag === tag ? "is-active" : ""
                      }" data-filter-tag="${escapeHtml(tag)}" title="Filtrar por tag ${escapeHtml(tag)}">#${escapeHtml(tag)}</button>`,
                  )
                  .join("")}
              </div>`
            : "";

        return `
          <article
            class="host-card"
            data-host-id="${escapeHtml(host.id)}"
            style="--env-color: ${escapeHtml(host.color || "#3B82F6")};"
            tabindex="0"
            role="button"
            aria-label="Conectar em ${escapeHtml(host.name)}"
          >
            <div class="host-card__top">
              <div class="host-card__identity">
                <h3 class="host-card__name" title="${escapeHtml(host.name)}">${escapeHtml(host.name)}</h3>
                <div class="host-card__badges">
                  <span class="badge badge--group" title="Grupo">${icons.folder}<span>${escapeHtml(host.group || "Geral")}</span></span>
                  <span class="badge badge--os" title="Sistema / OS">${escapeHtml(host.os || "Auto / Generico")}</span>
                </div>
              </div>
              <div class="host-card__actions">
                <button type="button" class="icon-btn" data-card-action="edit" title="Editar host">
                  ${icons.edit}
                </button>
                <button type="button" class="icon-btn icon-btn--danger" data-card-action="delete" title="Excluir host">
                  ${icons.trash}
                </button>
              </div>
            </div>

            <div class="host-card__endpoint" title="${escapeHtml(allAddrsTitle)}">
              <code class="endpoint-code">${escapeHtml(host.username)}@${escapeHtml(primaryAddr)}:${host.port}</code>
              ${
                extraCount > 0
                  ? `<span class="badge badge--ips" title="${escapeHtml(allAddrsTitle)}">+${extraCount} IP${
                      extraCount > 1 ? "s" : ""
                    }</span>`
                  : ""
              }
            </div>

            ${tagsHtml}

            <div class="host-card__footer">
              <span class="host-card__connect-hint">
                <span>Abrir terminal SSH</span>
                ${icons.connect}
              </span>
            </div>
          </article>
        `;
      })
      .join("");
  }
}
