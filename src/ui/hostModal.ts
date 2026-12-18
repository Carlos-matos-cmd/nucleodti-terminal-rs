import { icons } from "../icons";
import {
  ENV_COLOR_PRESETS,
  OS_OPTIONS,
  type Host,
  type HostInput,
  type KnockProtocol,
  type PortKnockRule,
} from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow } from "./modal";

export interface HostModalOptions {
  host?: Host;
  existingGroups: string[];
  onSave: (input: HostInput) => Promise<void>;
}

interface KnockDraft {
  protocol: KnockProtocol;
  port: string;
}

export function openHostModal(options: HostModalOptions): void {
  const { host, existingGroups, onSave } = options;
  const isEdit = Boolean(host);

  let addresses = host && host.addresses.length > 0 ? [...host.addresses] : [""];
  let tags = host ? [...host.tags] : [];
  let selectedColor = host?.color || "#3B82F6";
  let showPassword = false;
  let saving = false;

  let knockDrafts: KnockDraft[] = (host?.portKnocking || []).map((r) => ({
    protocol: r.protocol === "udp" ? "udp" : "tcp",
    port: String(r.port),
  }));
  let knockExpanded = knockDrafts.length > 0;
  const initialKnockDelay = host?.knockDelayMs || 150;

  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  const osOptionsHtml = OS_OPTIONS.map((osName) => {
    const selected = (host?.os || "Auto / Generico") === osName ? "selected" : "";
    return `<option value="${escapeHtml(osName)}" ${selected}>${escapeHtml(osName)}</option>`;
  }).join("");

  const groupsDatalistHtml = existingGroups
    .map((g) => `<option value="${escapeHtml(g)}"></option>`)
    .join("");

  const swatchesHtml = ENV_COLOR_PRESETS.map(
    (preset) => `
      <button
        type="button"
        class="color-swatch ${preset.value.toLowerCase() === selectedColor.toLowerCase() ? "is-selected" : ""}"
        data-color="${preset.value}"
        title="${preset.label} (${preset.value})"
        style="--swatch: ${preset.value};"
      ></button>
    `,
  ).join("");

  backdrop.innerHTML = `
    <form class="modal modal--lg" id="host-form" novalidate>
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.hosts}</span>
          <h2 class="modal__title">${isEdit ? "Editar Host" : "Adicionar Host"}</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body">
        <div class="form-error" id="host-form-error" hidden></div>

        <div class="form-grid">
          <div class="form-field form-field--full">
            <label class="form-label" for="host-name">Nome do Host <span class="req">*</span></label>
            <input
              id="host-name"
              name="name"
              type="text"
              class="input"
              placeholder="ex: Firewall Matriz, SRV-App-01, Core-MikroTik"
              value="${escapeHtml(host?.name || "")}"
              required
            />
          </div>

          <div class="form-field form-field--full">
            <div class="form-label-row">
              <label class="form-label">IPs / Hostnames <span class="req">*</span></label>
              <button type="button" class="btn btn--xs btn--subtle" id="btn-add-address" title="Adicionar outro IP ou hostname">
                <span class="btn__icon">${icons.plus}</span>
                <span>Adicionar IP</span>
              </button>
            </div>
            <div class="address-list" id="address-list"></div>
            <p class="form-hint">Adicione IPs alternativos ou hostnames (ex: IP principal e IP de contingencia).</p>
          </div>

          <div class="form-field">
            <label class="form-label" for="host-username">Usuario <span class="req">*</span></label>
            <input
              id="host-username"
              name="username"
              type="text"
              class="input"
              placeholder="ex: root, admin, ubuntu"
              value="${escapeHtml(host?.username || "")}"
              autocomplete="off"
              required
            />
          </div>

          <div class="form-field">
            <label class="form-label" for="host-port">Porta SSH</label>
            <input
              id="host-port"
              name="port"
              type="number"
              class="input"
              min="1"
              max="65535"
              value="${host?.port ?? 22}"
            />
          </div>

          <div class="form-field form-field--full">
            <label class="form-label" for="host-password">Senha</label>
            <div class="input-group">
              <input
                id="host-password"
                name="password"
                type="password"
                class="input"
                placeholder="Senha do usuario SSH"
                value="${escapeHtml(host?.password || "")}"
                autocomplete="new-password"
              />
              <button type="button" class="input-group__btn" id="btn-toggle-password" title="Mostrar ou ocultar senha">
                ${icons.eye}
              </button>
            </div>
          </div>

          <div class="form-field">
            <label class="form-label" for="host-os">Sistema / OS</label>
            <select id="host-os" name="os" class="input select">
              ${osOptionsHtml}
            </select>
          </div>

          <div class="form-field">
            <label class="form-label" for="host-group">Pasta / Grupo</label>
            <input
              id="host-group"
              name="group"
              type="text"
              class="input"
              list="host-groups-datalist"
              placeholder="ex: Producao, Rede, Datacenter"
              value="${escapeHtml(host?.group || "")}"
            />
            <datalist id="host-groups-datalist">${groupsDatalistHtml}</datalist>
          </div>

          <div class="form-field form-field--full">
            <label class="form-label" for="host-tag-input">Tags</label>
            <div class="tags-editor" id="tags-editor">
              <div class="tags-editor__chips" id="tags-chips"></div>
              <div class="tags-editor__input-row">
                <input
                  id="host-tag-input"
                  type="text"
                  class="input input--sm"
                  placeholder="Digite uma tag e pressione Enter ou virgula (ex: prod, bgp, firewall)"
                />
                <button type="button" class="btn btn--xs btn--subtle" id="btn-add-tag">
                  <span class="btn__icon">${icons.plus}</span>
                  <span>Tag</span>
                </button>
              </div>
            </div>
          </div>

          <div class="form-field form-field--full">
            <label class="form-label">Cor do Ambiente</label>
            <div class="color-picker-row">
              <div class="color-swatches" id="color-swatches">${swatchesHtml}</div>
              <label class="color-custom" title="Escolher cor personalizada">
                <input type="color" id="host-color-input" value="${escapeHtml(selectedColor)}" />
                <span class="color-custom__hex" id="host-color-hex">${escapeHtml(selectedColor.toUpperCase())}</span>
              </label>
            </div>
          </div>

          <div class="form-field form-field--full">
            <div class="collapsible ${knockExpanded ? "is-open" : ""}" id="knock-section">
              <button type="button" class="collapsible__header" id="btn-toggle-knock" aria-expanded="${knockExpanded ? "true" : "false"}">
                <span class="collapsible__title">
                  <span class="collapsible__chevron">${icons.chevron}</span>
                  <span class="collapsible__icon">${icons.shield}</span>
                  <span>Port Knocking</span>
                </span>
                <span class="badge badge--os badge--compact" id="knock-count-badge">
                  ${knockDrafts.length > 0 ? `${knockDrafts.length} ${knockDrafts.length === 1 ? "porta" : "portas"}` : "Opcional"}
                </span>
              </button>

              <div class="collapsible__body" id="knock-body" ${knockExpanded ? "" : "hidden"}>
                <div class="knock-toolbar">
                  <div class="knock-delay-wrap">
                    <label class="form-label" for="host-knock-delay">Intervalo (ms)</label>
                    <input
                      id="host-knock-delay"
                      type="number"
                      class="input input--sm knock-delay-input"
                      min="20"
                      max="2000"
                      step="10"
                      value="${initialKnockDelay}"
                    />
                  </div>
                  <button type="button" class="btn btn--xs btn--subtle" id="btn-add-knock">
                    <span class="btn__icon">${icons.plus}</span>
                    <span>Adicionar Porta</span>
                  </button>
                </div>

                <div class="knock-list" id="knock-list"></div>
                <p class="form-hint">Sequencia de batidas TCP/UDP enviada automaticamente antes de iniciar a sessao SSH.</p>
              </div>
            </div>
          </div>
        </div>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--ghost" data-action="close">Cancelar</button>
        <button type="submit" class="btn btn--primary" id="btn-save-host">
          ${isEdit ? "Salvar Alteracoes" : "Salvar Host"}
        </button>
      </div>
    </form>
  `;

  const form = backdrop.querySelector<HTMLFormElement>("#host-form")!;
  const errorBox = backdrop.querySelector<HTMLElement>("#host-form-error")!;
  const addressListEl = backdrop.querySelector<HTMLElement>("#address-list")!;
  const addAddressBtn = backdrop.querySelector<HTMLButtonElement>("#btn-add-address")!;
  const passwordInput = backdrop.querySelector<HTMLInputElement>("#host-password")!;
  const togglePwdBtn = backdrop.querySelector<HTMLButtonElement>("#btn-toggle-password")!;
  const tagsChipsEl = backdrop.querySelector<HTMLElement>("#tags-chips")!;
  const tagInput = backdrop.querySelector<HTMLInputElement>("#host-tag-input")!;
  const addTagBtn = backdrop.querySelector<HTMLButtonElement>("#btn-add-tag")!;
  const swatchesEl = backdrop.querySelector<HTMLElement>("#color-swatches")!;
  const colorInput = backdrop.querySelector<HTMLInputElement>("#host-color-input")!;
  const colorHexEl = backdrop.querySelector<HTMLElement>("#host-color-hex")!;
  const saveBtn = backdrop.querySelector<HTMLButtonElement>("#btn-save-host")!;

  const knockSectionEl = backdrop.querySelector<HTMLElement>("#knock-section")!;
  const knockToggleBtn = backdrop.querySelector<HTMLButtonElement>("#btn-toggle-knock")!;
  const knockBodyEl = backdrop.querySelector<HTMLElement>("#knock-body")!;
  const knockListEl = backdrop.querySelector<HTMLElement>("#knock-list")!;
  const knockAddBtn = backdrop.querySelector<HTMLButtonElement>("#btn-add-knock")!;
  const knockCountBadge = backdrop.querySelector<HTMLElement>("#knock-count-badge")!;
  const knockDelayInput = backdrop.querySelector<HTMLInputElement>("#host-knock-delay")!;

  const showError = (msg: string | null) => {
    if (!msg) {
      errorBox.hidden = true;
      errorBox.textContent = "";
      return;
    }
    errorBox.hidden = false;
    errorBox.textContent = msg;
    errorBox.scrollIntoView({ block: "nearest", behavior: "smooth" });
  };

  const renderAddresses = (focusIndex?: number) => {
    addressListEl.innerHTML = addresses
      .map(
        (addr, idx) => `
        <div class="address-row" data-idx="${idx}">
          <input
            type="text"
            class="input address-input"
            data-idx="${idx}"
            placeholder="${idx === 0 ? "ex: 192.168.1.10 ou srv01.empresa.local" : "IP ou hostname alternativo"}"
            value="${escapeHtml(addr)}"
          />
          <button
            type="button"
            class="icon-btn icon-btn--square"
            data-addr-action="add"
            title="Adicionar outro IP/Hostname"
          >${icons.plus}</button>
          <button
            type="button"
            class="icon-btn icon-btn--square icon-btn--danger"
            data-addr-action="remove"
            data-idx="${idx}"
            title="Remover este IP/Hostname"
            ${addresses.length <= 1 ? "disabled" : ""}
          >${icons.minus}</button>
        </div>
      `,
      )
      .join("");

    if (typeof focusIndex === "number") {
      const target = addressListEl.querySelector<HTMLInputElement>(`input[data-idx="${focusIndex}"]`);
      target?.focus();
    }
  };

  const renderKnockRules = (focusIndex?: number) => {
    knockCountBadge.textContent =
      knockDrafts.length > 0
        ? `${knockDrafts.length} ${knockDrafts.length === 1 ? "porta" : "portas"}`
        : "Opcional";

    if (knockDrafts.length === 0) {
      knockListEl.innerHTML = `<div class="knock-empty">Nenhuma porta configurada. Clique em "+ Adicionar Porta" para definir a sequencia.</div>`;
      return;
    }

    knockListEl.innerHTML = knockDrafts
      .map(
        (rule, idx) => `
        <div class="knock-row" data-knock-idx="${idx}">
          <span class="knock-row__step">#${idx + 1}</span>
          <select class="input input--sm select knock-proto-select" data-knock-idx="${idx}" aria-label="Protocolo">
            <option value="tcp" ${rule.protocol === "tcp" ? "selected" : ""}>TCP</option>
            <option value="udp" ${rule.protocol === "udp" ? "selected" : ""}>UDP</option>
          </select>
          <input
            type="number"
            class="input input--sm knock-port-input"
            data-knock-idx="${idx}"
            min="1"
            max="65535"
            placeholder="Porta (ex: 7000)"
            value="${escapeHtml(rule.port)}"
          />
          <button
            type="button"
            class="btn-knock-remove"
            data-knock-remove="${idx}"
            title="Remover porta"
            aria-label="Remover porta ${idx + 1}"
          >${icons.minus}</button>
        </div>
      `,
      )
      .join("");

    if (typeof focusIndex === "number") {
      knockListEl
        .querySelector<HTMLInputElement>(`.knock-port-input[data-knock-idx="${focusIndex}"]`)
        ?.focus();
    }
  };

  const addAddressRow = () => {
    addresses.push("");
    renderAddresses(addresses.length - 1);
  };

  const removeAddressRow = (idx: number) => {
    if (addresses.length <= 1) return;
    addresses.splice(idx, 1);
    renderAddresses(Math.min(idx, addresses.length - 1));
  };

  const renderTags = () => {
    if (tags.length === 0) {
      tagsChipsEl.innerHTML = `<span class="tags-editor__empty">Nenhuma tag adicionada</span>`;
      return;
    }
    tagsChipsEl.innerHTML = tags
      .map(
        (tag, idx) => `
        <span class="tag-chip tag-chip--removable">
          <span>${escapeHtml(tag)}</span>
          <button type="button" class="tag-chip__remove" data-tag-idx="${idx}" title="Remover tag">&times;</button>
        </span>
      `,
      )
      .join("");
  };

  const commitPendingTagInput = () => {
    const raw = tagInput.value.trim();
    if (!raw) return;
    const parts = raw
      .split(",")
      .map((s) => s.trim())
      .filter(Boolean);
    for (const part of parts) {
      if (!tags.some((t) => t.toLowerCase() === part.toLowerCase())) {
        tags.push(part);
      }
    }
    tagInput.value = "";
    renderTags();
  };

  const updateColor = (hex: string) => {
    selectedColor = hex;
    colorInput.value = hex;
    colorHexEl.textContent = hex.toUpperCase();
    swatchesEl.querySelectorAll<HTMLButtonElement>(".color-swatch").forEach((btn) => {
      btn.classList.toggle("is-selected", (btn.dataset.color || "").toLowerCase() === hex.toLowerCase());
    });
  };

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

  addressListEl.addEventListener("input", (event) => {
    const input = (event.target as HTMLElement).closest<HTMLInputElement>(".address-input");
    if (!input) return;
    const idx = Number(input.dataset.idx);
    if (!Number.isNaN(idx) && idx >= 0 && idx < addresses.length) {
      addresses[idx] = input.value;
    }
  });

  addressListEl.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-addr-action]");
    if (!btn) return;
    if (btn.dataset.addrAction === "add") {
      addAddressRow();
    } else if (btn.dataset.addrAction === "remove") {
      removeAddressRow(Number(btn.dataset.idx));
    }
  });

  addAddressBtn.addEventListener("click", () => addAddressRow());

  togglePwdBtn.addEventListener("click", () => {
    showPassword = !showPassword;
    passwordInput.type = showPassword ? "text" : "password";
    togglePwdBtn.innerHTML = showPassword ? icons.eyeOff : icons.eye;
  });

  addTagBtn.addEventListener("click", () => {
    commitPendingTagInput();
    tagInput.focus();
  });

  tagInput.addEventListener("keydown", (event) => {
    if (event.key === "Enter" || event.key === ",") {
      event.preventDefault();
      commitPendingTagInput();
    }
  });

  tagsChipsEl.addEventListener("click", (event) => {
    const removeBtn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-tag-idx]");
    if (!removeBtn) return;
    const idx = Number(removeBtn.dataset.tagIdx);
    if (!Number.isNaN(idx)) {
      tags.splice(idx, 1);
      renderTags();
    }
  });

  swatchesEl.addEventListener("click", (event) => {
    const swatch = (event.target as HTMLElement).closest<HTMLButtonElement>(".color-swatch");
    if (!swatch?.dataset.color) return;
    updateColor(swatch.dataset.color);
  });

  colorInput.addEventListener("input", () => updateColor(colorInput.value));

  knockToggleBtn.addEventListener("click", () => {
    knockExpanded = !knockExpanded;
    knockSectionEl.classList.toggle("is-open", knockExpanded);
    knockToggleBtn.setAttribute("aria-expanded", knockExpanded ? "true" : "false");
    knockBodyEl.hidden = !knockExpanded;
  });

  knockAddBtn.addEventListener("click", () => {
    knockDrafts.push({ protocol: "tcp", port: "" });
    renderKnockRules(knockDrafts.length - 1);
  });

  knockListEl.addEventListener("change", (event) => {
    const select = (event.target as HTMLElement).closest<HTMLSelectElement>(".knock-proto-select");
    if (!select) return;
    const idx = Number(select.dataset.knockIdx);
    if (!Number.isNaN(idx) && knockDrafts[idx]) {
      knockDrafts[idx].protocol = select.value === "udp" ? "udp" : "tcp";
    }
  });

  knockListEl.addEventListener("input", (event) => {
    const input = (event.target as HTMLElement).closest<HTMLInputElement>(".knock-port-input");
    if (!input) return;
    const idx = Number(input.dataset.knockIdx);
    if (!Number.isNaN(idx) && knockDrafts[idx]) {
      knockDrafts[idx].port = input.value;
    }
  });

  knockListEl.addEventListener("click", (event) => {
    const btn = (event.target as HTMLElement).closest<HTMLButtonElement>("[data-knock-remove]");
    if (!btn) return;
    const idx = Number(btn.dataset.knockRemove);
    if (!Number.isNaN(idx)) {
      knockDrafts.splice(idx, 1);
      renderKnockRules();
    }
  });

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !saving && !modalWindow?.isRecentlyInteracted()) {
      closeModal();
      return;
    }
    const closeBtn = (event.target as HTMLElement).closest<HTMLElement>('[data-action="close"]');
    if (closeBtn && !saving) {
      closeModal();
    }
  });

  form.addEventListener("submit", async (event) => {
    event.preventDefault();
    if (saving) return;

    commitPendingTagInput();

    const name = form.querySelector<HTMLInputElement>("#host-name")!.value.trim();
    const cleanedAddresses = addresses.map((a) => a.trim()).filter(Boolean);
    const username = form.querySelector<HTMLInputElement>("#host-username")!.value.trim();
    const rawPort = Number(form.querySelector<HTMLInputElement>("#host-port")!.value);
    const port = Number.isFinite(rawPort) && rawPort >= 1 && rawPort <= 65535 ? Math.trunc(rawPort) : 22;
    const password = passwordInput.value;
    const os = form.querySelector<HTMLSelectElement>("#host-os")!.value;
    const group = form.querySelector<HTMLInputElement>("#host-group")!.value.trim() || "Geral";

    if (!name) {
      showError("Informe o nome do host.");
      form.querySelector<HTMLInputElement>("#host-name")!.focus();
      return;
    }
    if (cleanedAddresses.length === 0) {
      showError("Informe ao menos um IP ou hostname.");
      addressListEl.querySelector<HTMLInputElement>("input")?.focus();
      return;
    }
    if (!username) {
      showError("Informe o usuario SSH.");
      form.querySelector<HTMLInputElement>("#host-username")!.focus();
      return;
    }

    const portKnocking: PortKnockRule[] = [];
    for (let i = 0; i < knockDrafts.length; i += 1) {
      const draft = knockDrafts[i];
      if (!draft.port.trim()) continue;
      const knockPort = Number(draft.port);
      if (!Number.isFinite(knockPort) || knockPort < 1 || knockPort > 65535) {
        if (!knockExpanded) {
          knockExpanded = true;
          knockSectionEl.classList.add("is-open");
          knockBodyEl.hidden = false;
        }
        showError(`Porta invalida na regra #${i + 1} de Port Knocking (use 1 a 65535).`);
        knockListEl.querySelector<HTMLInputElement>(`.knock-port-input[data-knock-idx="${i}"]`)?.focus();
        return;
      }
      portKnocking.push({
        protocol: draft.protocol === "udp" ? "udp" : "tcp",
        port: Math.trunc(knockPort),
      });
    }

    const rawDelay = Number(knockDelayInput.value);
    const knockDelayMs =
      Number.isFinite(rawDelay) && rawDelay >= 20 && rawDelay <= 2000 ? Math.trunc(rawDelay) : 150;

    showError(null);
    saving = true;
    saveBtn.disabled = true;
    saveBtn.textContent = "Salvando...";

    try {
      await onSave({
        id: host?.id ?? null,
        name,
        addresses: cleanedAddresses,
        port,
        username,
        password,
        os,
        group,
        tags: [...tags],
        color: selectedColor,
        portKnocking,
        knockDelayMs,
      });
      closeModal();
    } catch (err) {
      saving = false;
      saveBtn.disabled = false;
      saveBtn.textContent = isEdit ? "Salvar Alteracoes" : "Salvar Host";
      showError(typeof err === "string" ? err : String(err));
    }
  });

  renderAddresses();
  renderTags();
  renderKnockRules();
  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
  modalWindow = setupModalWindow(form, {
    draggable: true,
    resizable: {
      storageKey: "host",
      minWidth: 560,
      minHeight: 460,
      maxWidthVw: 95,
      maxHeightVh: 92,
    },
  });

  form.querySelector<HTMLInputElement>("#host-name")?.focus();
}
