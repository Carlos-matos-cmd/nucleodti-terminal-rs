import {
  pickDownloadDestination,
  pickUploadFiles,
  sftpCreateDir,
  sftpDelete,
  sftpDownloadFile,
  sftpListDir,
  sftpRename,
  sftpUploadFile,
} from "../api";
import { icons } from "../icons";
import type { Host, SftpDirListing, SftpEntry } from "../types";
import { confirmDialog, escapeHtml, promptDialog, showToast } from "./modal";

interface SessionSftpState {
  path: string;
  listing: SftpDirListing | null;
  loading: boolean;
  busy: boolean;
  error: string | null;
}

export interface SftpPanelCallbacks {
  onClose: () => void;
  onRestoreTerminalFocus: () => void;
}

function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  const units = ["KB", "MB", "GB", "TB"];
  let value = bytes / 1024;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx += 1;
  }
  return `${value >= 10 ? value.toFixed(0) : value.toFixed(1)} ${units[idx]}`;
}

function joinRemotePath(base: string, name: string): string {
  const clean = name.replace(/^\/+/, "");
  if (!base || base === "/") return `/${clean}`;
  return base.endsWith("/") ? `${base}${clean}` : `${base}/${clean}`;
}

export class SftpPanel {
  private container: HTMLElement;
  private callbacks: SftpPanelCallbacks;
  private states = new Map<string, SessionSftpState>();
  private currentSessionId: string | null = null;
  private currentHost: Host | null = null;
  private currentAddr = "";
  private visible = false;

  constructor(container: HTMLElement, callbacks: SftpPanelCallbacks) {
    this.container = container;
    this.callbacks = callbacks;
    this.bindEvents();
  }

  public setSession(
    sessionId: string | null,
    host: Host | null,
    connectedAddr: string,
    isVisible: boolean,
  ): void {
    const changedSession = this.currentSessionId !== sessionId;
    const becameVisible = !this.visible && isVisible;
    this.currentSessionId = sessionId;
    this.currentHost = host;
    this.currentAddr = connectedAddr;
    this.visible = isVisible;

    if (!isVisible || !sessionId || !host) {
      this.container.hidden = true;
      return;
    }

    this.container.hidden = false;
    const state = this.ensureState(sessionId);
    this.render();

    if ((changedSession || becameVisible || !state.listing) && !state.loading) {
      void this.loadDirectory(sessionId, state.path || undefined);
    }
  }

  public removeSession(sessionId: string): void {
    this.states.delete(sessionId);
    if (this.currentSessionId === sessionId) {
      this.currentSessionId = null;
      this.currentHost = null;
      this.container.hidden = true;
    }
  }

  private ensureState(sessionId: string): SessionSftpState {
    let state = this.states.get(sessionId);
    if (!state) {
      state = {
        path: "",
        listing: null,
        loading: false,
        busy: false,
        error: null,
      };
      this.states.set(sessionId, state);
    }
    return state;
  }

  private async loadDirectory(sessionId: string, path?: string): Promise<void> {
    const state = this.ensureState(sessionId);
    state.loading = true;
    state.error = null;
    if (this.currentSessionId === sessionId) {
      this.render();
    }

    try {
      const listing = await sftpListDir(sessionId, path);
      state.listing = listing;
      state.path = listing.path;
      state.error = null;
    } catch (err) {
      state.error = typeof err === "string" ? err : String(err);
    } finally {
      state.loading = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private async handleUpload(sessionId: string): Promise<void> {
    const state = this.ensureState(sessionId);
    const remoteDir = state.path || ".";
    const localPaths = await pickUploadFiles().catch(() => []);
    if (localPaths.length === 0) return;

    state.busy = true;
    this.render();

    let uploaded = 0;
    try {
      for (const localPath of localPaths) {
        await sftpUploadFile(sessionId, localPath, remoteDir);
        uploaded += 1;
      }
      showToast(
        uploaded === 1 ? "Arquivo enviado com sucesso via SFTP." : `${uploaded} arquivos enviados via SFTP.`,
        "success",
      );
      await this.loadDirectory(sessionId, remoteDir);
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      state.busy = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private async handleDownload(sessionId: string, entry: SftpEntry): Promise<void> {
    const destination = await pickDownloadDestination(entry.name).catch(() => null);
    if (!destination) return;

    const state = this.ensureState(sessionId);
    state.busy = true;
    this.render();

    try {
      const bytes = await sftpDownloadFile(sessionId, entry.path, destination);
      showToast(`"${entry.name}" baixado (${formatBytes(bytes)}).`, "success");
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      state.busy = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private async handleCreateFolder(sessionId: string): Promise<void> {
    const state = this.ensureState(sessionId);
    const baseDir = state.path || "/";
    const folderName = await promptDialog({
      title: "Nova Pasta Remota",
      label: `Criar pasta dentro de ${baseDir}`,
      placeholder: "ex: backups, logs, scripts",
      confirmLabel: "Criar Pasta",
    });
    if (!folderName) return;

    const targetPath = joinRemotePath(baseDir, folderName);
    state.busy = true;
    this.render();

    try {
      await sftpCreateDir(sessionId, targetPath);
      showToast(`Pasta "${folderName}" criada.`, "success");
      await this.loadDirectory(sessionId, baseDir);
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      state.busy = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private async handleRename(sessionId: string, entry: SftpEntry): Promise<void> {
    const state = this.ensureState(sessionId);
    const baseDir = state.path || "/";
    const newName = await promptDialog({
      title: "Renomear Item",
      label: `Novo nome para "${entry.name}"`,
      initialValue: entry.name,
      confirmLabel: "Renomear",
    });
    if (!newName || newName === entry.name) return;

    const newPath = newName.startsWith("/") ? newName : joinRemotePath(baseDir, newName);
    state.busy = true;
    this.render();

    try {
      await sftpRename(sessionId, entry.path, newPath);
      showToast(`Item renomeado para "${newName}".`, "success");
      await this.loadDirectory(sessionId, baseDir);
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      state.busy = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private async handleDelete(sessionId: string, entry: SftpEntry): Promise<void> {
    const confirmed = await confirmDialog({
      title: entry.isDir ? "Excluir pasta remota?" : "Excluir arquivo remoto?",
      message: entry.isDir
        ? `Tem certeza que deseja excluir permanentemente a pasta "${entry.name}" e todo o seu conteudo?`
        : `Tem certeza que deseja excluir permanentemente o arquivo "${entry.name}"?`,
      detail: entry.path,
      confirmLabel: "Excluir",
      cancelLabel: "Cancelar",
      variant: "danger",
    });
    if (!confirmed) return;

    const state = this.ensureState(sessionId);
    const baseDir = state.path || "/";
    state.busy = true;
    this.render();

    try {
      await sftpDelete(sessionId, entry.path, entry.isDir);
      showToast(`"${entry.name}" excluido.`, "info");
      await this.loadDirectory(sessionId, baseDir);
    } catch (err) {
      showToast(typeof err === "string" ? err : String(err), "error");
    } finally {
      state.busy = false;
      if (this.currentSessionId === sessionId && this.visible) {
        this.render();
      }
    }
  }

  private bindEvents(): void {
    this.container.addEventListener("submit", (event) => {
      const form = (event.target as HTMLElement).closest<HTMLFormElement>("#sftp-path-form");
      if (!form || !this.currentSessionId) return;
      event.preventDefault();
      const input = form.querySelector<HTMLInputElement>("#sftp-path-input");
      const targetPath = input?.value.trim();
      if (targetPath) {
        void this.loadDirectory(this.currentSessionId, targetPath);
      }
    });

    this.container.addEventListener("click", (event) => {
      const target = event.target as HTMLElement;
      const sessionId = this.currentSessionId;

      if (target.closest('[data-sftp-action="close"]')) {
        this.callbacks.onClose();
        return;
      }

      if (!sessionId) return;
      const state = this.ensureState(sessionId);

      const toolbarAction = target.closest<HTMLButtonElement>("[data-sftp-action]");
      if (toolbarAction) {
        const action = toolbarAction.dataset.sftpAction;
        if (action === "up" && state.listing?.parent) {
          void this.loadDirectory(sessionId, state.listing.parent);
        } else if (action === "refresh" || action === "retry") {
          void this.loadDirectory(sessionId, state.path || undefined);
        } else if (action === "upload") {
          void this.handleUpload(sessionId);
        } else if (action === "mkdir") {
          void this.handleCreateFolder(sessionId);
        }
        return;
      }

      const itemBtn = target.closest<HTMLButtonElement>("[data-entry-action]");
      if (itemBtn) {
        event.stopPropagation();
        const entryPath = itemBtn.dataset.entryPath;
        const entry = state.listing?.entries.find((e) => e.path === entryPath);
        if (!entry) return;
        const action = itemBtn.dataset.entryAction;
        if (action === "download") {
          void this.handleDownload(sessionId, entry);
        } else if (action === "rename") {
          void this.handleRename(sessionId, entry);
        } else if (action === "delete") {
          void this.handleDelete(sessionId, entry);
        }
        return;
      }

      const parentRow = target.closest<HTMLElement>("[data-sftp-parent]");
      if (parentRow?.dataset.sftpParent) {
        void this.loadDirectory(sessionId, parentRow.dataset.sftpParent);
        return;
      }

      const dirRow = target.closest<HTMLElement>("[data-sftp-dir]");
      if (dirRow?.dataset.sftpDir) {
        void this.loadDirectory(sessionId, dirRow.dataset.sftpDir);
      }
    });
  }

  private render(): void {
    if (!this.visible || !this.currentSessionId || !this.currentHost) {
      this.container.hidden = true;
      return;
    }

    const state = this.ensureState(this.currentSessionId);
    const listing = state.listing;
    const isDisabled = state.loading || state.busy;

    let listHtml = "";
    if (state.loading && !listing) {
      listHtml = `
        <div class="panel-state">
          <span class="spinner"></span>
          <p>Conectando ao SFTP...</p>
        </div>
      `;
    } else if (state.error) {
      listHtml = `
        <div class="panel-state panel-state--error">
          <div class="panel-state__icon">${icons.alert}</div>
          <p>${escapeHtml(state.error)}</p>
          <button type="button" class="btn btn--xs btn--subtle" data-sftp-action="retry">
            <span class="btn__icon">${icons.refresh}</span>
            <span>Tentar novamente</span>
          </button>
        </div>
      `;
    } else if (listing) {
      const parentRowHtml = listing.parent
        ? `
          <div class="sftp-row sftp-row--parent" data-sftp-parent="${escapeHtml(listing.parent)}" title="Voltar para ${escapeHtml(listing.parent)}">
            <span class="sftp-row__icon sftp-row__icon--dir">${icons.arrowUp}</span>
            <span class="sftp-row__name">..</span>
            <span class="sftp-row__meta">Pasta pai</span>
          </div>
        `
        : "";

      const entriesHtml =
        listing.entries.length === 0
          ? `<div class="panel-empty-inline">Diretorio vazio.</div>`
          : listing.entries
              .map(
                (entry) => `
              <div
                class="sftp-row ${entry.isDir ? "sftp-row--dir" : ""}"
                ${entry.isDir ? `data-sftp-dir="${escapeHtml(entry.path)}"` : ""}
                title="${escapeHtml(entry.name)} (${escapeHtml(entry.permissions)})"
              >
                <span class="sftp-row__icon ${entry.isDir ? "sftp-row__icon--dir" : ""}">
                  ${entry.isDir ? icons.folder : icons.file}
                </span>
                <div class="sftp-row__info">
                  <span class="sftp-row__name">${escapeHtml(entry.name)}</span>
                  <span class="sftp-row__meta">${entry.isDir ? "Pasta" : formatBytes(entry.size)}</span>
                </div>
                <div class="sftp-row__actions">
                  ${
                    !entry.isDir
                      ? `<button type="button" class="icon-btn icon-btn--xs" data-entry-action="download" data-entry-path="${escapeHtml(entry.path)}" title="Baixar arquivo" ${isDisabled ? "disabled" : ""}>${icons.download}</button>`
                      : ""
                  }
                  <button type="button" class="icon-btn icon-btn--xs" data-entry-action="rename" data-entry-path="${escapeHtml(entry.path)}" title="Renomear" ${isDisabled ? "disabled" : ""}>${icons.edit}</button>
                  <button type="button" class="icon-btn icon-btn--xs icon-btn--danger" data-entry-action="delete" data-entry-path="${escapeHtml(entry.path)}" title="Excluir" ${isDisabled ? "disabled" : ""}>${icons.trash}</button>
                </div>
              </div>
            `,
              )
              .join("");

      listHtml = `${parentRowHtml}${entriesHtml}`;
    }

    this.container.innerHTML = `
      <div class="side-panel__header">
        <div class="side-panel__title-group">
          <span class="side-panel__icon">${icons.files}</span>
          <div class="side-panel__titles">
            <h3 class="side-panel__title">Arquivos (SFTP)</h3>
            <p class="side-panel__subtitle" title="${escapeHtml(this.currentHost.name)} — ${escapeHtml(this.currentAddr)}">${escapeHtml(this.currentHost.name)}</p>
          </div>
        </div>
        <button type="button" class="icon-btn" data-sftp-action="close" title="Ocultar painel Arquivos">${icons.close}</button>
      </div>

      <div class="sftp-toolbar">
        <form class="sftp-path-form" id="sftp-path-form">
          <button
            type="button"
            class="icon-btn icon-btn--xs"
            data-sftp-action="up"
            title="Pasta pai (..)"
            ${!listing?.parent || isDisabled ? "disabled" : ""}
          >${icons.arrowUp}</button>
          <input
            type="text"
            id="sftp-path-input"
            class="input input--xs sftp-path-input"
            value="${escapeHtml(state.path || "/")}"
            placeholder="/caminho/remoto"
            title="Caminho remoto (pressione Enter para navegar)"
          />
        </form>

        <div class="sftp-actions">
          <button type="button" class="btn btn--xs btn--subtle sftp-action-btn" data-sftp-action="upload" title="Enviar arquivo(s) para esta pasta" ${isDisabled ? "disabled" : ""}>
            <span class="btn__icon">${icons.upload}</span>
            <span>Upload</span>
          </button>
          <button type="button" class="icon-btn icon-btn--xs icon-btn--bordered" data-sftp-action="mkdir" title="Nova pasta" ${isDisabled ? "disabled" : ""}>
            ${icons.folderPlus}
          </button>
          <button type="button" class="icon-btn icon-btn--xs icon-btn--bordered ${state.loading ? "is-spinning" : ""}" data-sftp-action="refresh" title="Atualizar lista" ${isDisabled ? "disabled" : ""}>
            ${icons.refresh}
          </button>
        </div>
      </div>

      <div class="sftp-list">
        ${listHtml}
      </div>
    `;
  }
}
