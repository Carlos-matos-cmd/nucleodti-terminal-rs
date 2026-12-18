import type { UnlistenFn } from "@tauri-apps/api/event";

import { execMultiHost, onMultiExecProgress } from "../api";
import { icons } from "../icons";
import type { Host, HostProbeState, MultiExecHostResult } from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow, showToast } from "./modal";

export interface MultiExecModalOptions {
  hosts: Host[];
  statuses: Map<string, HostProbeState>;
}

function generateRunId(): string {
  if (typeof crypto !== "undefined" && typeof crypto.randomUUID === "function") {
    return crypto.randomUUID();
  }
  return `run-${Date.now()}-${Math.random().toString(16).slice(2, 8)}`;
}

export function openMultiExecModal(options: MultiExecModalOptions): void {
  const { hosts, statuses } = options;

  const selectedIds = new Set<string>();
  let searchQuery = "";
  let filterGroup = "";
  let filterTag = "";
  let running = false;
  let activeRunId: string | null = null;
  let unlistenProgress: UnlistenFn | null = null;
  const resultsMap = new Map<string, MultiExecHostResult>();
  let orderedResultIds: string[] = [];

  const groups = Array.from(new Set(hosts.map((h) => h.group).filter(Boolean))).sort((a, b) =>
    a.localeCompare(b, "pt-BR"),
  );
  const tags = Array.from(new Set(hosts.flatMap((h) => h.tags).filter(Boolean))).sort((a, b) =>
    a.localeCompare(b, "pt-BR"),
  );

  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  backdrop.innerHTML = `
    <div class="modal modal--xl">
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.layers}</span>
          <h2 class="modal__title">Execucao em Massa (Multi-Host)</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body multi-exec-body">
        <div class="form-error" id="multi-exec-error" hidden></div>

        <section class="multi-exec-section">
          <div class="multi-exec-section__header">
            <h3 class="multi-exec-section__title">1. Selecionar Hosts</h3>
            <div class="multi-exec-select-actions">
              <span class="badge badge--group" id="multi-selected-badge">0 selecionados</span>
              <button type="button" class="btn btn--xs btn--subtle" id="btn-multi-select-all">Selecionar todos</button>
              <button type="button" class="btn btn--xs btn--ghost" id="btn-multi-clear">Limpar</button>
            </div>
          </div>

          <div class="multi-exec-filters">
            <div class="search-field search-field--compact">
              <span class="search-field__icon">${icons.search}</span>
              <input type="text" id="multi-search" class="input input--sm search-field__input" placeholder="Filtrar hosts..." />
            </div>

            <select id="multi-group" class="input input--sm select">
              <option value="">Todos os grupos</option>
              ${groups.map((g) => `<option value="${escapeHtml(g)}">${escapeHtml(g)}</option>`).join("")}
            </select>

            <select id="multi-tag" class="input input--sm select">
              <option value="">Todas as tags</option>
              ${tags.map((t) => `<option value="${escapeHtml(t)}">#${escapeHtml(t)}</option>`).join("")}
            </select>
          </div>

          <div class="multi-host-grid" id="multi-host-grid"></div>
        </section>

        <section class="multi-exec-section">
          <div class="multi-exec-section__header">
            <h3 class="multi-exec-section__title">2. Comandos SSH</h3>
            <label class="multi-timeout-field">
              <span>Timeout/host (s)</span>
              <input type="number" id="multi-timeout" class="input input--xs" min="5" max="180" value="20" />
            </label>
          </div>
          <textarea
            id="multi-commands"
            class="input textarea textarea--mono"
            rows="4"
            placeholder="Informe um ou mais comandos (um por linha), ex:&#10;hostname&#10;uptime&#10;df -h /"
          ></textarea>
        </section>

        <section class="multi-exec-section" id="multi-results-section" hidden>
          <div class="multi-exec-section__header">
            <h3 class="multi-exec-section__title">3. Resultados</h3>
            <div class="multi-progress-summary" id="multi-progress-summary"></div>
          </div>
          <div class="progress-track">
            <div class="progress-track__fill" id="multi-progress-fill" style="width: 0%;"></div>
          </div>
          <div class="multi-results-list" id="multi-results-list"></div>
        </section>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--ghost" data-action="close" id="btn-multi-close">Fechar</button>
        <button type="button" class="btn btn--primary" id="btn-multi-run" disabled>
          <span class="btn__icon">${icons.play}</span>
          <span id="btn-multi-run-label">Executar</span>
        </button>
      </div>
    </div>
  `;

  const errorBox = backdrop.querySelector<HTMLElement>("#multi-exec-error")!;
  const selectedBadge = backdrop.querySelector<HTMLElement>("#multi-selected-badge")!;
  const searchInput = backdrop.querySelector<HTMLInputElement>("#multi-search")!;
  const groupSelect = backdrop.querySelector<HTMLSelectElement>("#multi-group")!;
  const tagSelect = backdrop.querySelector<HTMLSelectElement>("#multi-tag")!;
  const hostGridEl = backdrop.querySelector<HTMLElement>("#multi-host-grid")!;
  const commandsInput = backdrop.querySelector<HTMLTextAreaElement>("#multi-commands")!;
  const timeoutInput = backdrop.querySelector<HTMLInputElement>("#multi-timeout")!;
  const resultsSection = backdrop.querySelector<HTMLElement>("#multi-results-section")!;
  const progressSummary = backdrop.querySelector<HTMLElement>("#multi-progress-summary")!;
  const progressFill = backdrop.querySelector<HTMLElement>("#multi-progress-fill")!;
  const resultsListEl = backdrop.querySelector<HTMLElement>("#multi-results-list")!;
  const runBtn = backdrop.querySelector<HTMLButtonElement>("#btn-multi-run")!;
  const runBtnLabel = backdrop.querySelector<HTMLElement>("#btn-multi-run-label")!;

  const getFilteredHosts = (): Host[] => {
    const q = searchQuery.trim().toLowerCase();
    return hosts.filter((h) => {
      if (filterGroup && h.group !== filterGroup) return false;
      if (filterTag && !h.tags.includes(filterTag)) return false;
      if (!q) return true;
      return `${h.name} ${h.group} ${h.os} ${h.username} ${h.addresses.join(" ")} ${h.tags.join(" ")}`
        .toLowerCase()
        .includes(q);
    });
  };

  const syncSelectionState = () => {
    const count = selectedIds.size;
    selectedBadge.textContent = `${count} ${count === 1 ? "selecionado" : "selecionados"}`;
    runBtn.disabled = running || count === 0;
    runBtnLabel.textContent = running
      ? "Executando..."
      : count > 0
        ? `Executar em ${count} ${count === 1 ? "host" : "hosts"}`
        : "Executar";
  };

  const renderHostGrid = () => {
    const filtered = getFilteredHosts();
    if (filtered.length === 0) {
      hostGridEl.innerHTML = `<div class="panel-empty-inline">Nenhum host corresponde aos filtros.</div>`;
      return;
    }

    hostGridEl.innerHTML = filtered
      .map((host) => {
        const checked = selectedIds.has(host.id);
        const probe = statuses.get(host.id);
        const statusDotClass =
          probe?.state === "online"
            ? "online"
            : probe?.state === "offline"
              ? "offline"
              : "checking";

        return `
          <label class="multi-host-item ${checked ? "is-selected" : ""}" style="--env-color: ${escapeHtml(host.color || "#3B82F6")};">
            <input type="checkbox" data-multi-host="${escapeHtml(host.id)}" ${checked ? "checked" : ""} ${running ? "disabled" : ""} />
            <div class="multi-host-item__content">
              <div class="multi-host-item__top">
                <span class="multi-host-item__name" title="${escapeHtml(host.name)}">${escapeHtml(host.name)}</span>
                <span class="host-status__dot host-status__dot--${statusDotClass}"></span>
              </div>
              <span class="multi-host-item__sub">${escapeHtml(host.username)}@${escapeHtml(host.addresses[0] || "")}:${host.port}</span>
            </div>
          </label>
        `;
      })
      .join("");
  };

  const renderResults = () => {
    if (orderedResultIds.length === 0) {
      resultsSection.hidden = true;
      return;
    }

    resultsSection.hidden = false;
    const total = orderedResultIds.length;
    let done = 0;
    let okCount = 0;
    let errCount = 0;

    for (const id of orderedResultIds) {
      const r = resultsMap.get(id);
      if (!r || r.status === "running") continue;
      done += 1;
      if (r.status === "success") okCount += 1;
      else errCount += 1;
    }

    const pct = total > 0 ? Math.round((done / total) * 100) : 0;
    progressFill.style.width = `${pct}%`;
    progressSummary.innerHTML = `
      <span class="badge badge--os badge--compact">${done}/${total}</span>
      <span class="badge badge--success badge--compact">${okCount} sucesso</span>
      ${errCount > 0 ? `<span class="badge badge--error badge--compact">${errCount} erro</span>` : ""}
    `;

    resultsListEl.innerHTML = orderedResultIds
      .map((hostId) => {
        const res = resultsMap.get(hostId);
        if (!res) return "";
        const statusBadge =
          res.status === "running"
            ? `<span class="badge badge--ips badge--compact">Executando...</span>`
            : res.status === "success"
              ? `<span class="badge badge--success badge--compact">Sucesso${res.exitCode !== null ? ` (exit ${res.exitCode})` : ""}</span>`
              : `<span class="badge badge--error badge--compact">Erro${res.exitCode !== null ? ` (exit ${res.exitCode})` : ""}</span>`;

        const outputText =
          res.status === "running"
            ? "Conectando e executando comando..."
            : [res.output.trimEnd(), res.error ? `[Erro] ${res.error}` : ""]
                .filter(Boolean)
                .join("\n") || "(Sem saida)";

        return `
          <div class="multi-result-card">
            <div class="multi-result-card__header">
              <div class="multi-result-card__title">
                <strong>${escapeHtml(res.hostName)}</strong>
                <code class="multi-result-card__target">${escapeHtml(res.target)}</code>
              </div>
              <div class="multi-result-card__meta">
                ${res.durationMs > 0 ? `<span class="multi-result-card__time">${res.durationMs} ms</span>` : ""}
                ${statusBadge}
                ${
                  res.status !== "running"
                    ? `<button type="button" class="btn btn--xs btn--subtle" data-copy-host="${escapeHtml(res.hostId)}" title="Copiar saida">
                        <span class="btn__icon">${icons.copy}</span>
                        <span>Copiar</span>
                      </button>`
                    : ""
                }
              </div>
            </div>
            <pre class="multi-result-output"><code>${escapeHtml(outputText)}</code></pre>
          </div>
        `;
      })
      .join("");
  };

  const modalEl = backdrop.querySelector<HTMLElement>(".modal")!;
  let modalWindow: ReturnType<typeof setupModalWindow> | null = null;

  const closeModal = () => {
    window.removeEventListener("keydown", onKeyDown, true);
    if (unlistenProgress) {
      unlistenProgress();
      unlistenProgress = null;
    }
    modalWindow?.cleanup();
    modalWindow = null;
    backdrop.remove();
    notifyModalClosed();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" && !running) {
      event.preventDefault();
      closeModal();
    }
  };

  searchInput.addEventListener("input", () => {
    searchQuery = searchInput.value;
    renderHostGrid();
  });

  groupSelect.addEventListener("change", () => {
    filterGroup = groupSelect.value;
    renderHostGrid();
  });

  tagSelect.addEventListener("change", () => {
    filterTag = tagSelect.value;
    renderHostGrid();
  });

  backdrop.querySelector<HTMLButtonElement>("#btn-multi-select-all")!.addEventListener("click", () => {
    if (running) return;
    for (const h of getFilteredHosts()) {
      selectedIds.add(h.id);
    }
    renderHostGrid();
    syncSelectionState();
  });

  backdrop.querySelector<HTMLButtonElement>("#btn-multi-clear")!.addEventListener("click", () => {
    if (running) return;
    selectedIds.clear();
    renderHostGrid();
    syncSelectionState();
  });

  hostGridEl.addEventListener("change", (event) => {
    const input = (event.target as HTMLElement).closest<HTMLInputElement>("[data-multi-host]");
    if (!input?.dataset.multiHost || running) return;
    const id = input.dataset.multiHost;
    if (input.checked) selectedIds.add(id);
    else selectedIds.delete(id);
    input.closest(".multi-host-item")?.classList.toggle("is-selected", input.checked);
    syncSelectionState();
  });

  resultsListEl.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-copy-host]");
    if (!btn?.dataset.copyHost) return;
    const res = resultsMap.get(btn.dataset.copyHost);
    if (!res) return;
    const content = [res.output.trimEnd(), res.error ? `[Erro] ${res.error}` : ""]
      .filter(Boolean)
      .join("\n");
    void navigator.clipboard
      ?.writeText(content)
      .then(() => showToast(`Saida de "${res.hostName}" copiada.`, "success"))
      .catch(() => showToast("Nao foi possivel copiar para a area de transferencia.", "error"));
  });

  runBtn.addEventListener("click", async () => {
    if (running) return;
    const commands = commandsInput.value.trim();
    if (selectedIds.size === 0) {
      errorBox.hidden = false;
      errorBox.textContent = "Selecione ao menos um host.";
      return;
    }
    if (!commands) {
      errorBox.hidden = false;
      errorBox.textContent = "Informe ao menos um comando para executar.";
      commandsInput.focus();
      return;
    }

    errorBox.hidden = true;
    running = true;
    const runId = generateRunId();
    activeRunId = runId;
    orderedResultIds = hosts.filter((h) => selectedIds.has(h.id)).map((h) => h.id);
    resultsMap.clear();

    for (const hostId of orderedResultIds) {
      const host = hosts.find((h) => h.id === hostId);
      if (!host) continue;
      resultsMap.set(hostId, {
        runId,
        hostId,
        hostName: host.name,
        target: `${host.username}@${host.addresses[0] || ""}:${host.port}`,
        status: "running",
        exitCode: null,
        output: "",
        error: null,
        durationMs: 0,
      });
    }

    renderHostGrid();
    syncSelectionState();
    renderResults();

    const timeoutSecs = Math.min(180, Math.max(5, Number(timeoutInput.value) || 20));

    try {
      const finalResults = await execMultiHost({
        runId,
        hostIds: orderedResultIds,
        commands,
        timeoutSecs,
        maxConcurrency: 6,
      });
      for (const item of finalResults) {
        if (item.runId === activeRunId) {
          resultsMap.set(item.hostId, item);
        }
      }
      renderResults();
    } catch (err) {
      errorBox.hidden = false;
      errorBox.textContent = typeof err === "string" ? err : String(err);
    } finally {
      running = false;
      renderHostGrid();
      syncSelectionState();
    }
  });

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !running && !modalWindow?.isRecentlyInteracted()) {
      closeModal();
      return;
    }
    if ((event.target as HTMLElement).closest('[data-action="close"]') && !running) {
      closeModal();
    }
  });

  void onMultiExecProgress((event) => {
    if (!activeRunId || event.runId !== activeRunId) return;
    resultsMap.set(event.hostId, event);
    renderResults();
  }).then((unlisten) => {
    unlistenProgress = unlisten;
  });

  renderHostGrid();
  syncSelectionState();
  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
  modalWindow = setupModalWindow(modalEl, {
    draggable: true,
    resizable: {
      storageKey: "multiExec",
      minWidth: 560,
      minHeight: 460,
      maxWidthVw: 95,
      maxHeightVh: 92,
    },
  });
}
