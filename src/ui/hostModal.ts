import { icons } from "../icons";
import { ENV_COLOR_PRESETS, OS_OPTIONS, type Host, type HostInput } from "../types";
import { escapeHtml, notifyModalClosed } from "./modal";

export interface HostModalOptions {
  host?: Host;
  existingGroups: string[];
  onSave: (input: HostInput) => Promise<void>;
}

export function openHostModal(options: HostModalOptions): void {
  const { host, existingGroups, onSave } = options;
  const isEdit = Boolean(host);

  let addresses = host && host.addresses.length > 0 ? [...host.addresses] : [""];
  let tags = host ? [...host.tags] : [];
  let selectedColor = host?.color || "#3B82F6";
  let showPassword = false;
  let saving = false;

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

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !saving) {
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
  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);

  form.querySelector<HTMLInputElement>("#host-name")?.focus();
}
