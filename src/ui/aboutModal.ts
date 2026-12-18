import { icons } from "../icons";
import type { AppInfo } from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow } from "./modal";

export function openAboutModal(appInfo: AppInfo): void {
  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  backdrop.innerHTML = `
    <div class="modal modal--sm">
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.about}</span>
          <h2 class="modal__title">Sobre o NucleoDTI Terminal</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body">
        <div class="about-hero">
          <div class="about-hero__logo">${icons.brand}</div>
          <div>
            <h3 class="about-hero__name">NucleoDTI Terminal</h3>
            <span class="badge badge--version">v${escapeHtml(appInfo.version)}</span>
          </div>
        </div>

        <p class="about-desc">
          Cliente SSH desktop leve, responsivo e portatil desenvolvido em Rust com Tauri v2, cliente SSH nativo
          <code>russh</code> e emulacao de terminal <code>xterm.js</code>.
        </p>

        <dl class="about-meta">
          <div class="about-meta__row">
            <dt>Versao</dt>
            <dd>v${escapeHtml(appInfo.version)}</dd>
          </div>
          <div class="about-meta__row">
            <dt>Plataforma</dt>
            <dd>${escapeHtml(appInfo.os)} / ${escapeHtml(appInfo.arch)}</dd>
          </div>
          <div class="about-meta__row">
            <dt>Stack</dt>
            <dd>Rust + Tauri v2 + russh + xterm.js</dd>
          </div>
          <div class="about-meta__row">
            <dt>Dados locais</dt>
            <dd class="about-meta__path" title="${escapeHtml(appInfo.configDir)}">${escapeHtml(appInfo.configDir)}</dd>
          </div>
        </dl>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--primary" data-action="close">Fechar</button>
      </div>
    </div>
  `;

  const modalEl = backdrop.querySelector<HTMLElement>(".modal")!;
  let modalWindow: ReturnType<typeof setupModalWindow> | null = null;

  const closeModal = () => {
    window.removeEventListener("keydown", onKeyDown, true);
    modalWindow?.cleanup();
    modalWindow = null;
    backdrop.remove();
    notifyModalClosed();
  };

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === "Escape" || event.key === "Enter") {
      event.preventDefault();
      closeModal();
    }
  };

  backdrop.addEventListener("click", (event) => {
    if (event.target === backdrop && !modalWindow?.isRecentlyInteracted()) {
      closeModal();
      return;
    }
    if ((event.target as HTMLElement).closest('[data-action="close"]')) {
      closeModal();
    }
  });

  window.addEventListener("keydown", onKeyDown, true);
  document.body.appendChild(backdrop);
  modalWindow = setupModalWindow(modalEl, { draggable: true, resizable: false });
}
