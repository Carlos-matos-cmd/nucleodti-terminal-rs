import { icons } from "../icons";

export interface ConfirmOptions {
  title: string;
  message: string;
  detail?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  variant?: "danger" | "primary";
}

let toastContainer: HTMLElement | null = null;
let onModalClosedCallback: (() => void) | null = null;

export function setModalClosedCallback(cb: () => void): void {
  onModalClosedCallback = cb;
}

export function escapeHtml(value: string): string {
  return value
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;")
    .replace(/'/g, "&#39;");
}

export function notifyModalClosed(): void {
  if (onModalClosedCallback) {
    onModalClosedCallback();
  }
}

export function showToast(
  message: string,
  variant: "info" | "success" | "error" = "info",
): void {
  if (!toastContainer) {
    toastContainer = document.createElement("div");
    toastContainer.className = "toast-stack";
    document.body.appendChild(toastContainer);
  }

  const toast = document.createElement("div");
  toast.className = `toast toast--${variant}`;
  toast.textContent = message;
  toastContainer.appendChild(toast);

  requestAnimationFrame(() => {
    toast.classList.add("is-visible");
  });

  window.setTimeout(() => {
    toast.classList.remove("is-visible");
    window.setTimeout(() => toast.remove(), 220);
  }, 3200);
}

/**
 * Custom Dark Navy confirmation dialog. Replaces native alert/confirm completely.
 */
export function confirmDialog(options: ConfirmOptions): Promise<boolean> {
  return new Promise((resolve) => {
    const {
      title,
      message,
      detail,
      confirmLabel = "Confirmar",
      cancelLabel = "Cancelar",
      variant = "danger",
    } = options;

    const backdrop = document.createElement("div");
    backdrop.className = "modal-backdrop";
    backdrop.setAttribute("role", "dialog");
    backdrop.setAttribute("aria-modal", "true");

    backdrop.innerHTML = `
      <div class="modal modal--sm">
        <div class="modal__header">
          <div class="modal__title-row">
            <span class="modal__icon modal__icon--${variant}">${icons.alert}</span>
            <h2 class="modal__title">${escapeHtml(title)}</h2>
          </div>
          <button type="button" class="icon-btn" data-action="cancel" title="Fechar">${icons.close}</button>
        </div>
        <div class="modal__body">
          <p class="confirm-message">${escapeHtml(message)}</p>
          ${detail ? `<p class="confirm-detail">${escapeHtml(detail)}</p>` : ""}
        </div>
        <div class="modal__footer">
          <button type="button" class="btn btn--ghost" data-action="cancel">${escapeHtml(cancelLabel)}</button>
          <button type="button" class="btn btn--${variant === "danger" ? "danger" : "primary"}" data-action="confirm">${escapeHtml(confirmLabel)}</button>
        </div>
      </div>
    `;

    let settled = false;
    const finish = (accepted: boolean) => {
      if (settled) return;
      settled = true;
      window.removeEventListener("keydown", onKeyDown, true);
      backdrop.remove();
      notifyModalClosed();
      resolve(accepted);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish(false);
      } else if (event.key === "Enter") {
        const active = document.activeElement as HTMLElement | null;
        if (active?.dataset.action === "cancel") {
          event.preventDefault();
          finish(false);
        } else {
          event.preventDefault();
          finish(true);
        }
      }
    };

    backdrop.addEventListener("click", (event) => {
      if (event.target === backdrop) {
        finish(false);
        return;
      }
      const btn = (event.target as HTMLElement).closest<HTMLElement>("[data-action]");
      if (btn?.dataset.action === "cancel") finish(false);
      if (btn?.dataset.action === "confirm") finish(true);
    });

    window.addEventListener("keydown", onKeyDown, true);
    document.body.appendChild(backdrop);

    const confirmBtn = backdrop.querySelector<HTMLButtonElement>('[data-action="confirm"]');
    confirmBtn?.focus();
  });
}
