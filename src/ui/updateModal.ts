import { openExternalUrl } from "../api";
import { icons } from "../icons";
import type { UpdateInfo } from "../types";
import { escapeHtml, notifyModalClosed, setupModalWindow, showToast } from "./modal";

export function openUpdateModal(update: UpdateInfo): void {
  const backdrop = document.createElement("div");
  backdrop.className = "modal-backdrop";
  backdrop.setAttribute("role", "dialog");
  backdrop.setAttribute("aria-modal", "true");

  const publishedLabel = update.publishedAt
    ? new Date(update.publishedAt).toLocaleDateString("pt-BR")
    : "";

  backdrop.innerHTML = `
    <div class="modal modal--md">
      <div class="modal__header">
        <div class="modal__title-row">
          <span class="modal__icon modal__icon--primary">${icons.update}</span>
          <h2 class="modal__title">Nova Versao Disponivel</h2>
        </div>
        <button type="button" class="icon-btn" data-action="close" title="Fechar">${icons.close}</button>
      </div>

      <div class="modal__body">
        <div class="update-version-banner">
          <div>
            <h3 class="update-release-title">${escapeHtml(update.releaseName)}</h3>
            ${publishedLabel ? `<p class="form-hint">Publicada em ${escapeHtml(publishedLabel)}</p>` : ""}
          </div>
          <div class="update-version-pills">
            <span class="badge badge--os">Atual: v${escapeHtml(update.currentVersion)}</span>
            <span class="badge badge--success">Nova: v${escapeHtml(update.latestVersion)}</span>
          </div>
        </div>

        <label class="form-label" style="display:block; margin-bottom: 6px;">Notas da Release</label>
        <pre class="update-notes-box">${escapeHtml(update.body.trim() || "Consulte a pagina de releases no GitHub para mais detalhes.")}</pre>
      </div>

      <div class="modal__footer">
        <button type="button" class="btn btn--ghost" data-action="close">Mais tarde</button>
        <button type="button" class="btn btn--primary" id="btn-open-release-url">
          <span class="btn__icon">${icons.externalLink}</span>
          <span>Abrir Pagina de Download</span>
        </button>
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
    if (event.key === "Escape") {
      event.preventDefault();
      closeModal();
    }
  };

  backdrop.querySelector<HTMLButtonElement>("#btn-open-release-url")!.addEventListener("click", async () => {
    try {
      await openExternalUrl(update.htmlUrl);
      closeModal();
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    }
  });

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
