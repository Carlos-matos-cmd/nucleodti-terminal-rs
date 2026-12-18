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

export interface ResizableModalOptions {
  storageKey?: string;
  minWidth?: number;
  minHeight?: number;
  maxWidthVw?: number;
  maxHeightVh?: number;
}

export interface ResizableModalController {
  cleanup: () => void;
  isRecentlyResized: () => boolean;
}

type ResizeDir = "n" | "s" | "e" | "w" | "nw" | "ne" | "sw" | "se";

const RESIZE_CURSORS: Record<ResizeDir, string> = {
  n: "ns-resize",
  s: "ns-resize",
  e: "ew-resize",
  w: "ew-resize",
  nw: "nwse-resize",
  se: "nwse-resize",
  ne: "nesw-resize",
  sw: "nesw-resize",
};

function clampNumber(value: number, min: number, max: number): number {
  if (max < min) return min;
  return Math.min(max, Math.max(min, value));
}

/**
 * Turns a `.modal` container into a desktop-style resizable window with edge handles
 * and a discreet bottom-right visual grip, keeping body scroll and sticky footer intact.
 */
export function makeModalResizable(
  modalEl: HTMLElement,
  options: ResizableModalOptions = {},
): ResizableModalController {
  const {
    storageKey,
    minWidth = 560,
    minHeight = 460,
    maxWidthVw = 95,
    maxHeightVh = 92,
  } = options;

  modalEl.classList.add("modal--resizable");

  const getBounds = () => {
    const maxW = Math.max(300, Math.floor((window.innerWidth * maxWidthVw) / 100));
    const maxH = Math.max(260, Math.floor((window.innerHeight * maxHeightVh) / 100));
    const minW = Math.min(minWidth, maxW);
    const minH = Math.min(minHeight, maxH);
    return { minW, minH, maxW, maxH };
  };

  const fullStorageKey = storageKey ? `nucleodti:modalSize:${storageKey}` : null;

  // Restore saved dimensions (clamped to current viewport) while staying centered initially
  if (fullStorageKey) {
    try {
      const raw = localStorage.getItem(fullStorageKey);
      if (raw) {
        const parsed = JSON.parse(raw) as { width?: unknown; height?: unknown };
        const { minW, minH, maxW, maxH } = getBounds();
        if (typeof parsed.width === "number" && Number.isFinite(parsed.width)) {
          modalEl.style.width = `${Math.round(clampNumber(parsed.width, minW, maxW))}px`;
        }
        if (typeof parsed.height === "number" && Number.isFinite(parsed.height)) {
          modalEl.style.height = `${Math.round(clampNumber(parsed.height, minH, maxH))}px`;
        }
      }
    } catch {
      // Ignore invalid stored layout values
    }
  }

  let lastResizeEndedAt = 0;
  let anchored = false;

  const directions: ResizeDir[] = ["n", "s", "e", "w", "nw", "ne", "sw", "se"];
  const createdHandles: HTMLElement[] = [];

  for (const dir of directions) {
    const handle = document.createElement("div");
    const isCorner = dir.length === 2;
    handle.className = isCorner
      ? `modal-resize-handle modal-resize-corner modal-resize-corner--${dir}`
      : `modal-resize-handle modal-resize-edge modal-resize-edge--${dir}`;
    handle.dataset.resizeDir = dir;
    if (dir === "se") {
      handle.title = "Arraste para redimensionar";
      handle.innerHTML = `<span class="modal-resize-grip" aria-hidden="true"></span>`;
    }

    handle.addEventListener("pointerdown", (event: PointerEvent) => {
      if (event.button !== 0) return;
      event.preventDefault();
      event.stopPropagation();

      const rect = modalEl.getBoundingClientRect();
      const startX = event.clientX;
      const startY = event.clientY;
      const startLeft = rect.left;
      const startTop = rect.top;
      const startW = rect.width;
      const startH = rect.height;

      // Anchor modal in viewport coordinates so the opposite edge never shifts unexpectedly
      anchored = true;
      modalEl.style.position = "fixed";
      modalEl.style.left = `${startLeft}px`;
      modalEl.style.top = `${startTop}px`;
      modalEl.style.width = `${startW}px`;
      modalEl.style.height = `${startH}px`;
      modalEl.style.margin = "0";
      modalEl.classList.add("is-resizing");

      const prevBodyCursor = document.body.style.cursor;
      document.body.style.cursor = RESIZE_CURSORS[dir];
      document.body.classList.add("is-modal-resizing");

      try {
        handle.setPointerCapture(event.pointerId);
      } catch {
        // Ignore if pointer capture is unsupported
      }

      let currentW = startW;
      let currentH = startH;

      const onPointerMove = (moveEv: PointerEvent) => {
        const dx = moveEv.clientX - startX;
        const dy = moveEv.clientY - startY;
        const { minW, minH, maxW, maxH } = getBounds();
        const pad = 8;

        let nextLeft = startLeft;
        let nextTop = startTop;
        let nextW = startW;
        let nextH = startH;

        if (dir.includes("e")) {
          nextW = clampNumber(startW + dx, minW, maxW);
          if (nextLeft + nextW > window.innerWidth - pad) {
            nextLeft = Math.max(pad, window.innerWidth - pad - nextW);
          }
        } else if (dir.includes("w")) {
          const rightEdge = startLeft + startW;
          nextW = clampNumber(startW - dx, minW, maxW);
          nextLeft = rightEdge - nextW;
          if (nextLeft < pad) {
            nextLeft = pad;
            nextW = clampNumber(rightEdge - pad, minW, maxW);
          }
        }

        if (dir.includes("s")) {
          nextH = clampNumber(startH + dy, minH, maxH);
          if (nextTop + nextH > window.innerHeight - pad) {
            nextTop = Math.max(pad, window.innerHeight - pad - nextH);
          }
        } else if (dir.includes("n")) {
          const bottomEdge = startTop + startH;
          nextH = clampNumber(startH - dy, minH, maxH);
          nextTop = bottomEdge - nextH;
          if (nextTop < pad) {
            nextTop = pad;
            nextH = clampNumber(bottomEdge - pad, minH, maxH);
          }
        }

        currentW = nextW;
        currentH = nextH;
        modalEl.style.left = `${Math.round(nextLeft)}px`;
        modalEl.style.top = `${Math.round(nextTop)}px`;
        modalEl.style.width = `${Math.round(nextW)}px`;
        modalEl.style.height = `${Math.round(nextH)}px`;
      };

      let finished = false;
      const finishDrag = () => {
        if (finished) return;
        finished = true;
        window.removeEventListener("pointermove", onPointerMove);
        window.removeEventListener("pointerup", finishDrag);
        window.removeEventListener("pointercancel", finishDrag);
        handle.removeEventListener("lostpointercapture", finishDrag);

        modalEl.classList.remove("is-resizing");
        document.body.style.cursor = prevBodyCursor;
        document.body.classList.remove("is-modal-resizing");
        lastResizeEndedAt = Date.now();

        if (fullStorageKey) {
          try {
            localStorage.setItem(
              fullStorageKey,
              JSON.stringify({
                width: Math.round(currentW),
                height: Math.round(currentH),
              }),
            );
          } catch {
            // Ignore storage quota errors
          }
        }
      };

      window.addEventListener("pointermove", onPointerMove);
      window.addEventListener("pointerup", finishDrag);
      window.addEventListener("pointercancel", finishDrag);
      handle.addEventListener("lostpointercapture", finishDrag);
    });

    modalEl.appendChild(handle);
    createdHandles.push(handle);
  }

  const onWindowResize = () => {
    const { minW, minH, maxW, maxH } = getBounds();
    const rect = modalEl.getBoundingClientRect();
    const clampedW = Math.round(clampNumber(rect.width, minW, maxW));
    const clampedH = Math.round(clampNumber(rect.height, minH, maxH));
    if (modalEl.style.width) {
      modalEl.style.width = `${clampedW}px`;
    }
    if (modalEl.style.height) {
      modalEl.style.height = `${clampedH}px`;
    }
    if (anchored) {
      const pad = 8;
      const clampedLeft = Math.round(
        clampNumber(rect.left, pad, Math.max(pad, window.innerWidth - clampedW - pad)),
      );
      const clampedTop = Math.round(
        clampNumber(rect.top, pad, Math.max(pad, window.innerHeight - clampedH - pad)),
      );
      modalEl.style.left = `${clampedLeft}px`;
      modalEl.style.top = `${clampedTop}px`;
    }
  };

  window.addEventListener("resize", onWindowResize);

  return {
    cleanup: () => {
      window.removeEventListener("resize", onWindowResize);
      for (const h of createdHandles) {
        h.remove();
      }
      document.body.classList.remove("is-modal-resizing");
    },
    isRecentlyResized: () => Date.now() - lastResizeEndedAt < 250,
  };
}
