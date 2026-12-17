import { icons } from "../icons";

export interface ConfirmOptions {
  title: string;
  message: string;
  detail?: string;
  confirmLabel?: string;
  cancelLabel?: string;
  variant?: "danger" | "primary";
}

export interface PromptOptions {
  title: string;
  label: string;
  initialValue?: string;
  placeholder?: string;
  confirmLabel?: string;
  cancelLabel?: string;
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

/**
 * Custom Dark Navy text input dialog (used for SFTP mkdir/rename without native prompt).
 */
export function promptDialog(options: PromptOptions): Promise<string | null> {
  return new Promise((resolve) => {
    const {
      title,
      label,
      initialValue = "",
      placeholder = "",
      confirmLabel = "Confirmar",
      cancelLabel = "Cancelar",
    } = options;

    const backdrop = document.createElement("div");
    backdrop.className = "modal-backdrop";
    backdrop.setAttribute("role", "dialog");
    backdrop.setAttribute("aria-modal", "true");

    backdrop.innerHTML = `
      <form class="modal modal--sm" id="prompt-dialog-form" novalidate>
        <div class="modal__header">
          <div class="modal__title-row">
            <span class="modal__icon modal__icon--primary">${icons.files}</span>
            <h2 class="modal__title">${escapeHtml(title)}</h2>
          </div>
          <button type="button" class="icon-btn" data-action="cancel" title="Fechar">${icons.close}</button>
        </div>
        <div class="modal__body">
          <div class="form-field">
            <label class="form-label" for="prompt-dialog-input">${escapeHtml(label)}</label>
            <input
              id="prompt-dialog-input"
              type="text"
              class="input"
              placeholder="${escapeHtml(placeholder)}"
              value="${escapeHtml(initialValue)}"
              autocomplete="off"
            />
          </div>
        </div>
        <div class="modal__footer">
          <button type="button" class="btn btn--ghost" data-action="cancel">${escapeHtml(cancelLabel)}</button>
          <button type="submit" class="btn btn--primary">${escapeHtml(confirmLabel)}</button>
        </div>
      </form>
    `;

    const form = backdrop.querySelector<HTMLFormElement>("#prompt-dialog-form")!;
    const input = backdrop.querySelector<HTMLInputElement>("#prompt-dialog-input")!;

    let settled = false;
    const finish = (value: string | null) => {
      if (settled) return;
      settled = true;
      window.removeEventListener("keydown", onKeyDown, true);
      backdrop.remove();
      notifyModalClosed();
      resolve(value);
    };

    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === "Escape") {
        event.preventDefault();
        event.stopPropagation();
        finish(null);
      }
    };

    backdrop.addEventListener("click", (event) => {
      if (event.target === backdrop) {
        finish(null);
        return;
      }
      if ((event.target as HTMLElement).closest('[data-action="cancel"]')) {
        finish(null);
      }
    });

    form.addEventListener("submit", (event) => {
      event.preventDefault();
      const value = input.value.trim();
      if (!value) {
        input.focus();
        return;
      }
      finish(value);
    });

    window.addEventListener("keydown", onKeyDown, true);
    document.body.appendChild(backdrop);

    input.focus();
    input.select();
  });
}
