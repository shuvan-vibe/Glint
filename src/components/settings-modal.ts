import { invoke } from '@tauri-apps/api/core';

export interface PluginInfo {
  id: string;
  name: string;
  version: string;
  pluginType: string;
  extensions: string[];
  entry: string;
  status: 'active' | 'error';
  error: string | null;
  dir: string;
}

export interface PluginsOverview {
  pluginsDir: string;
  plugins: PluginInfo[];
}

const CLOSE_ICON_SVG =
  '<svg class="ic" viewBox="0 0 16 16" aria-hidden="true"><path d="M4.25 4.25 11.75 11.75M11.75 4.25 4.25 11.75" /></svg>';

const RELOAD_ICON_SVG =
  '<svg class="ic ic-sm" viewBox="0 0 16 16" aria-hidden="true"><path d="M13 8a5 5 0 1 1-1.46-3.54L13 6m0-3v3h-3" /></svg>';

function formatVersion(version: string): string {
  const trimmed = version.trim();
  if (!trimmed) return '';
  return trimmed.startsWith('v') || trimmed.startsWith('V') ? trimmed : `v${trimmed}`;
}

function formatPluginType(pluginType: string): string {
  const normalized = pluginType.trim().toLowerCase();
  if (normalized === 'converter') return 'Converter';
  if (normalized === 'renderer') return 'Renderer';
  if (!normalized) return 'Plugin';
  return normalized.charAt(0).toUpperCase() + normalized.slice(1);
}

function formatExtension(ext: string): string {
  const trimmed = ext.trim().toLowerCase();
  if (!trimmed) return '';
  return trimmed.startsWith('.') ? trimmed : `.${trimmed}`;
}

function getFocusableElements(root: HTMLElement): HTMLElement[] {
  const nodes = root.querySelectorAll<HTMLElement>(
    'button:not(:disabled), [href], input:not(:disabled), select:not(:disabled), textarea:not(:disabled), [tabindex]:not([tabindex="-1"])'
  );
  return Array.from(nodes).filter((el) => !el.hidden && el.offsetParent !== null);
}

export class SettingsModal {
  private backdrop: HTMLDivElement | null = null;
  private dialog: HTMLDivElement | null = null;
  private contentEl: HTMLDivElement | null = null;
  private footerPathEl: HTMLElement | null = null;
  private reloadBtn: HTMLButtonElement | null = null;
  private closeBtn: HTMLButtonElement | null = null;
  private previousFocus: HTMLElement | null = null;
  private requestSeq = 0;
  private loading = false;

  private readonly handleKeyDown = (e: KeyboardEvent): void => {
    if (!this.isOpen() || !this.dialog) return;

    if (e.key === 'Escape') {
      e.preventDefault();
      e.stopPropagation();
      this.close();
      return;
    }

    if (e.key === 'Tab') {
      const focusable = getFocusableElements(this.dialog);
      if (focusable.length === 0) {
        e.preventDefault();
        return;
      }
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      const active = document.activeElement as HTMLElement | null;

      if (e.shiftKey) {
        if (!active || active === first || !this.dialog.contains(active)) {
          e.preventDefault();
          last.focus();
        }
      } else if (!active || active === last || !this.dialog.contains(active)) {
        e.preventDefault();
        first.focus();
      }
    }
  };

  isOpen(): boolean {
    return this.backdrop !== null && this.backdrop.isConnected;
  }

  open(): void {
    if (this.isOpen()) {
      void this.loadPlugins('list_plugins');
      this.closeBtn?.focus();
      return;
    }

    this.previousFocus =
      document.activeElement instanceof HTMLElement ? document.activeElement : null;

    const backdrop = document.createElement('div');
    backdrop.className = 'settings-backdrop';
    backdrop.addEventListener('mousedown', (e) => {
      if (e.target === backdrop) {
        this.close();
      }
    });

    const dialog = document.createElement('div');
    dialog.className = 'settings-dialog';
    dialog.setAttribute('role', 'dialog');
    dialog.setAttribute('aria-modal', 'true');
    dialog.setAttribute('aria-labelledby', 'settings-title');
    dialog.tabIndex = -1;

    // Header
    const header = document.createElement('div');
    header.className = 'settings-header';

    const titleGroup = document.createElement('div');
    titleGroup.className = 'settings-title-group';

    const title = document.createElement('h2');
    title.id = 'settings-title';
    title.className = 'settings-title';
    title.textContent = 'Settings';

    const subtitle = document.createElement('p');
    subtitle.className = 'settings-subtitle';
    subtitle.textContent = 'Plugins';

    titleGroup.appendChild(title);
    titleGroup.appendChild(subtitle);

    const headerActions = document.createElement('div');
    headerActions.className = 'settings-header-actions';

    const reloadBtn = document.createElement('button');
    reloadBtn.type = 'button';
    reloadBtn.className = 'tb-btn';
    reloadBtn.setAttribute('aria-label', 'Reload Plugins');
    reloadBtn.title = 'Reload Plugins';
    reloadBtn.innerHTML = `${RELOAD_ICON_SVG}<span>Reload</span>`;
    reloadBtn.addEventListener('click', () => {
      void this.loadPlugins('reload_plugins');
    });

    const closeBtn = document.createElement('button');
    closeBtn.type = 'button';
    closeBtn.className = 'tb-btn icon-btn';
    closeBtn.setAttribute('aria-label', 'Close Settings');
    closeBtn.title = 'Close (Esc)';
    closeBtn.innerHTML = CLOSE_ICON_SVG;
    closeBtn.addEventListener('click', () => this.close());

    headerActions.appendChild(reloadBtn);
    headerActions.appendChild(closeBtn);

    header.appendChild(titleGroup);
    header.appendChild(headerActions);

    // Body
    const body = document.createElement('div');
    body.className = 'settings-body';

    const content = document.createElement('div');
    content.className = 'settings-content';
    body.appendChild(content);

    // Footer
    const footer = document.createElement('div');
    footer.className = 'settings-footer';

    const footerLabel = document.createElement('span');
    footerLabel.className = 'settings-footer-label';
    footerLabel.textContent = 'Plugins folder';

    const footerPath = document.createElement('code');
    footerPath.className = 'settings-footer-path';
    footerPath.textContent = '—';

    footer.appendChild(footerLabel);
    footer.appendChild(footerPath);

    dialog.appendChild(header);
    dialog.appendChild(body);
    dialog.appendChild(footer);
    backdrop.appendChild(dialog);
    document.body.appendChild(backdrop);

    this.backdrop = backdrop;
    this.dialog = dialog;
    this.contentEl = content;
    this.footerPathEl = footerPath;
    this.reloadBtn = reloadBtn;
    this.closeBtn = closeBtn;

    document.addEventListener('keydown', this.handleKeyDown, true);
    closeBtn.focus();

    void this.loadPlugins('list_plugins');
  }

  close(): void {
    if (!this.backdrop) return;

    this.requestSeq++;
    document.removeEventListener('keydown', this.handleKeyDown, true);

    this.backdrop.remove();
    this.backdrop = null;
    this.dialog = null;
    this.contentEl = null;
    this.footerPathEl = null;
    this.reloadBtn = null;
    this.closeBtn = null;
    this.loading = false;

    if (this.previousFocus && this.previousFocus.isConnected) {
      this.previousFocus.focus();
    }
    this.previousFocus = null;
  }

  private setLoading(isLoading: boolean): void {
    this.loading = isLoading;
    if (this.reloadBtn) {
      this.reloadBtn.disabled = isLoading;
    }
  }

  private async loadPlugins(command: 'list_plugins' | 'reload_plugins'): Promise<void> {
    if (!this.contentEl || this.loading) return;

    const seq = ++this.requestSeq;
    this.setLoading(true);
    this.renderLoadingState(command === 'reload_plugins' ? 'Reloading plugins…' : 'Loading plugins…');

    try {
      const overview = await invoke<PluginsOverview>(command);
      if (seq !== this.requestSeq || !this.isOpen()) return;
      this.renderOverview(overview);
    } catch (err) {
      if (seq !== this.requestSeq || !this.isOpen()) return;
      const message = err instanceof Error ? err.message : String(err);
      this.renderLoadError(message || 'Failed to load plugins.');
    } finally {
      if (seq === this.requestSeq) {
        this.setLoading(false);
      }
    }
  }

  private renderLoadingState(message: string): void {
    if (!this.contentEl) return;
    this.contentEl.innerHTML = '';

    const state = document.createElement('div');
    state.className = 'plugin-empty';
    state.setAttribute('role', 'status');
    state.textContent = message;
    this.contentEl.appendChild(state);
  }

  private renderLoadError(message: string): void {
    if (!this.contentEl) return;
    this.contentEl.innerHTML = '';

    const errBox = document.createElement('div');
    errBox.className = 'plugin-empty';
    errBox.setAttribute('role', 'alert');

    const heading = document.createElement('p');
    heading.className = 'plugin-empty-title';
    heading.textContent = 'Could not read plugins';

    const detail = document.createElement('p');
    detail.className = 'plugin-error-msg';
    detail.textContent = message;

    errBox.appendChild(heading);
    errBox.appendChild(detail);
    this.contentEl.appendChild(errBox);
  }

  private renderOverview(overview: PluginsOverview): void {
    if (!this.contentEl || !this.footerPathEl) return;

    const pluginsDir = overview.pluginsDir || 'plugins/';
    this.footerPathEl.textContent = pluginsDir;
    this.footerPathEl.title = pluginsDir;

    this.contentEl.innerHTML = '';

    if (!overview.plugins || overview.plugins.length === 0) {
      const empty = document.createElement('div');
      empty.className = 'plugin-empty';

      const title = document.createElement('p');
      title.className = 'plugin-empty-title';
      title.textContent = 'No plugins installed';

      const desc = document.createElement('p');
      desc.className = 'plugin-empty-desc';
      desc.textContent =
        'Place plugin folders containing a plugin.json manifest inside the plugins directory, then click Reload.';

      const pathBlock = document.createElement('code');
      pathBlock.className = 'plugin-empty-path';
      pathBlock.textContent = pluginsDir;

      empty.appendChild(title);
      empty.appendChild(desc);
      empty.appendChild(pathBlock);
      this.contentEl.appendChild(empty);
      return;
    }

    const list = document.createElement('div');
    list.className = 'list plugin-list';
    list.setAttribute('role', 'list');

    for (const plugin of overview.plugins) {
      list.appendChild(this.createPluginRow(plugin));
    }

    this.contentEl.appendChild(list);
  }

  private createPluginRow(plugin: PluginInfo): HTMLDivElement {
    const row = document.createElement('div');
    row.className = 'list-row plugin-row';
    row.setAttribute('role', 'listitem');

    // Top line: Name + Version + Type pill on left, Status badge on right
    const head = document.createElement('div');
    head.className = 'plugin-row-head';

    const meta = document.createElement('div');
    meta.className = 'plugin-row-meta';

    const nameEl = document.createElement('span');
    nameEl.className = 'plugin-name';
    nameEl.textContent = plugin.name || plugin.id;
    meta.appendChild(nameEl);

    const versionText = formatVersion(plugin.version);
    if (versionText) {
      const versionEl = document.createElement('span');
      versionEl.className = 'plugin-version';
      versionEl.textContent = versionText;
      meta.appendChild(versionEl);
    }

    const typePill = document.createElement('span');
    typePill.className = 'badge plugin-type-pill';
    typePill.textContent = formatPluginType(plugin.pluginType);
    meta.appendChild(typePill);

    const statusBadge = document.createElement('span');
    if (plugin.status === 'active') {
      statusBadge.className = 'plugin-status-ok';
      statusBadge.textContent = 'Active';
    } else {
      statusBadge.className = 'plugin-status-err';
      statusBadge.textContent = 'Error';
    }

    head.appendChild(meta);
    head.appendChild(statusBadge);
    row.appendChild(head);

    // Extensions chips
    const extensions = (plugin.extensions ?? []).map(formatExtension).filter(Boolean);
    if (extensions.length > 0) {
      const extWrap = document.createElement('div');
      extWrap.className = 'plugin-extensions';
      for (const ext of extensions) {
        const chip = document.createElement('span');
        chip.className = 'chip';
        chip.textContent = ext;
        extWrap.appendChild(chip);
      }
      row.appendChild(extWrap);
    }

    // Error details if broken
    if (plugin.status === 'error' && plugin.error) {
      const errMsg = document.createElement('p');
      errMsg.className = 'plugin-error-msg';
      errMsg.textContent = plugin.error;
      row.appendChild(errMsg);
    }

    return row;
  }
}

const defaultSettingsModal = new SettingsModal();

export function openSettingsModal(): void {
  defaultSettingsModal.open();
}

export function closeSettingsModal(): void {
  defaultSettingsModal.close();
}

export function isSettingsModalOpen(): boolean {
  return defaultSettingsModal.isOpen();
}
