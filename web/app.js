// serialAI 前端客户端状态调度 (含 xterm.js 全功能交互终端引擎)
(function () {
  // 全局状态
  const state = {
    ws: null,
    connected: false,
    allPorts: [],            // 系统感知的所有端口元数据 (物理 + 虚拟 + 开启状态)
    subscribedPorts: new Set(), // 用户当前勾选订阅的端口集合
    activeTab: 'global',     // 'global' 或具体的 port_id
    openTabs: new Set(['global']), // 当前已打开的标签页集合
    showTimestamps: true,    // 是否在单串口终端行首显示毫秒时间戳前缀
    splitMode: '1',          // '1' (单屏) | '2-col' (左右双屏) | '2-row' (上下双屏) | '4' (四宫格分屏)
    splitPanes: [],          // 分屏所展示的端口序列
    focusedPort: null,       // 当前获得输入光标焦点的端口
    logs: [],                // 全局事件缓存池
    maxLogs: 10000,
    cmdHistory: [],
    historyIndex: -1,
    filterKeyword: '',
    autoScroll: true,
    terminalBacklogs: {},
    quickCommands: [],
    portModes: {},           // port_id -> 'text' | 'hex', 默认为普通终端文本模式
    sendIsHex: false,        // 输入框是否勾选十六进制发送
    theme: 'xiaohei',        // 'xiaohei' | 'obsidian' | 'mocha' | 'light'
    appearance: {
      accent: 'auto',
      wallpaperEnabled: true,
      wallpaperSource: 'xiaohei', // 'xiaohei' | 'custom' | 'none'
      wallpaperCustomDataUrl: null,
      wallpaperOpacity: 55,
      wallpaperBlur: 0,
      showMascot: true,
      termFont: "'Cascadia Mono', 'JetBrains Mono', 'Fira Code', Consolas, ui-monospace, monospace",
      termFontSize: 13,
      termLineHeight: 1.3,
      termCursorStyle: 'block',
      termCursorBlink: true,
    },
  };

  const DEFAULT_APPEARANCE = { ...state.appearance };
  const STORAGE_KEY = 'serialAI_ui_prefs';
  const UI_PREFS_VERSION = 2;

  // ================= 0a. SVG 图标集与转义工具 =================
  const ICONS = {
    globe: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><circle cx="12" cy="12" r="10"></circle><line x1="2" y1="12" x2="22" y2="12"></line><path d="M12 2a15.3 15.3 0 0 1 4 10 15.3 15.3 0 0 1-4 10 15.3 15.3 0 0 1-4-10 15.3 15.3 0 0 1 4-10z"></path></svg>',
    plug: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 22v-5"></path><path d="M9 8V2"></path><path d="M15 8V2"></path><path d="M18 8v5a4 4 0 0 1-4 4h-4a4 4 0 0 1-4-4V8Z"></path></svg>',
    trash: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><polyline points="3 6 5 6 21 6"></polyline><path d="M19 6l-1 14a2 2 0 0 1-2 2H8a2 2 0 0 1-2-2L5 6"></path><path d="M9 6V4a1 1 0 0 1 1-1h4a1 1 0 0 1 1 1v2"></path></svg>',
    download: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"></path><polyline points="7 10 12 15 17 10"></polyline><line x1="12" y1="15" x2="12" y2="3"></line></svg>',
    refresh: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M21 12a9 9 0 0 0-9-9 9.75 9.75 0 0 0-6.74 2.74L3 8"></path><path d="M3 3v5h5"></path><path d="M3 12a9 9 0 0 0 9 9 9.75 9.75 0 0 0 6.74-2.74L21 16"></path><path d="M16 16h5v5"></path></svg>',
    maximize: '<svg class="ui-icon ui-icon-sm" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><polyline points="15 3 21 3 21 9"></polyline><polyline points="9 21 3 21 3 15"></polyline><line x1="21" y1="3" x2="14" y2="10"></line><line x1="3" y1="21" x2="10" y2="14"></line></svg>',
    grid: '<svg class="ui-icon ui-icon-lg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><rect x="3" y="3" width="18" height="18" rx="2"></rect><line x1="12" y1="3" x2="12" y2="21"></line><line x1="3" y1="12" x2="21" y2="12"></line></svg>',
    terminal: '<svg class="ui-icon ui-icon-lg" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><polyline points="4 17 10 11 4 5"></polyline><line x1="12" y1="19" x2="20" y2="19"></line></svg>',
  };

  function escapeHtml(str) {
    return String(str ?? '')
      .replace(/&/g, '&amp;')
      .replace(/</g, '&lt;')
      .replace(/>/g, '&gt;')
      .replace(/"/g, '&quot;')
      .replace(/'/g, '&#39;');
  }

  // ================= 0b. 外观与主题引擎 (罗小黑 / 极夜 / Mocha / 浅色工程) =================
  const THEME_ORDER = ['xiaohei', 'obsidian', 'mocha', 'light'];
  const THEME_LABELS = { xiaohei: '罗小黑', obsidian: '极夜', mocha: 'Mocha', light: '浅色' };

  const TERMINAL_THEMES = {
    xiaohei: {
      background: '#0c0e11',
      foreground: '#e8edf2',
      cursor: '#9ae62e',
      cursorAccent: '#0c0e11',
      selectionBackground: 'rgba(154, 230, 46, 0.28)',
      black: '#1d2229',
      red: '#f87171',
      green: '#9ae62e',
      yellow: '#fbbf24',
      blue: '#60a5fa',
      magenta: '#c084fc',
      cyan: '#34d399',
      white: '#d4dce4',
      brightBlack: '#64707c',
      brightRed: '#fca5a5',
      brightGreen: '#bef264',
      brightYellow: '#fde047',
      brightBlue: '#93c5fd',
      brightMagenta: '#d8b4fe',
      brightCyan: '#6ee7b7',
      brightWhite: '#ffffff',
    },
    obsidian: {
      background: '#0c0d10',
      foreground: '#e2e6ee',
      cursor: '#38bdf8',
      cursorAccent: '#0c0d10',
      selectionBackground: 'rgba(56, 189, 248, 0.28)',
      black: '#1f232c',
      red: '#f87171',
      green: '#4ade80',
      yellow: '#fbbf24',
      blue: '#60a5fa',
      magenta: '#c084fc',
      cyan: '#38bdf8',
      white: '#d4d8e1',
      brightBlack: '#646e80',
      brightRed: '#fca5a5',
      brightGreen: '#86efac',
      brightYellow: '#fde047',
      brightBlue: '#93c5fd',
      brightMagenta: '#d8b4fe',
      brightCyan: '#7dd3fc',
      brightWhite: '#ffffff',
    },
    mocha: {
      background: '#11111b',
      foreground: '#cdd6f4',
      cursor: '#89b4fa',
      cursorAccent: '#11111b',
      selectionBackground: 'rgba(137, 180, 250, 0.28)',
      black: '#45475a',
      red: '#f38ba8',
      green: '#a6e3a1',
      yellow: '#f9e2af',
      blue: '#89b4fa',
      magenta: '#cba6f7',
      cyan: '#94e2d5',
      white: '#bac2de',
      brightBlack: '#585b70',
      brightRed: '#f38ba8',
      brightGreen: '#a6e3a1',
      brightYellow: '#f9e2af',
      brightBlue: '#89b4fa',
      brightMagenta: '#f5c2e7',
      brightCyan: '#89dceb',
      brightWhite: '#ffffff',
    },
    light: {
      background: '#ffffff',
      foreground: '#1e293b',
      cursor: '#0284c7',
      cursorAccent: '#ffffff',
      selectionBackground: 'rgba(2, 132, 199, 0.22)',
      black: '#1e293b',
      red: '#dc2626',
      green: '#16a34a',
      yellow: '#b45309',
      blue: '#2563eb',
      magenta: '#9333ea',
      cyan: '#0891b2',
      white: '#64748b',
      brightBlack: '#94a3b8',
      brightRed: '#ef4444',
      brightGreen: '#22c55e',
      brightYellow: '#d97706',
      brightBlue: '#3b82f6',
      brightMagenta: '#a855f7',
      brightCyan: '#06b6d4',
      brightWhite: '#0f172a',
    },
  };

  function hexToRgba(hex, alpha) {
    if (typeof hex !== 'string') return `rgba(154, 230, 46, ${alpha})`;
    const clean = hex.replace('#', '');
    if (clean.length !== 6) return `rgba(154, 230, 46, ${alpha})`;
    const r = parseInt(clean.slice(0, 2), 16);
    const g = parseInt(clean.slice(2, 4), 16);
    const b = parseInt(clean.slice(4, 6), 16);
    if (Number.isNaN(r) || Number.isNaN(g) || Number.isNaN(b)) {
      return `rgba(154, 230, 46, ${alpha})`;
    }
    return `rgba(${r}, ${g}, ${b}, ${alpha})`;
  }

  function hasActiveWallpaper() {
    const a = state.appearance;
    if (!a.wallpaperEnabled) return false;
    if (a.wallpaperSource === 'xiaohei') return true;
    if (a.wallpaperSource === 'custom' && a.wallpaperCustomDataUrl) return true;
    return false;
  }

  function getTerminalTheme() {
    const base = { ...(TERMINAL_THEMES[state.theme] || TERMINAL_THEMES.xiaohei) };
    if (hasActiveWallpaper()) {
      base.background = 'rgba(0, 0, 0, 0)';
    }
    if (state.appearance.accent && state.appearance.accent !== 'auto') {
      base.cursor = state.appearance.accent;
      base.selectionBackground = hexToRgba(state.appearance.accent, 0.28);
    }
    return base;
  }

  function syncThemeModalControls() {
    const a = state.appearance;
    if (el.themeCardsGrid) {
      el.themeCardsGrid.querySelectorAll('.theme-card').forEach(card => {
        card.classList.toggle('active', card.dataset.themeChoice === state.theme);
      });
    }
    if (el.accentSwatches) {
      el.accentSwatches.querySelectorAll('.accent-swatch').forEach(sw => {
        sw.classList.toggle('active', sw.dataset.accent.toLowerCase() === String(a.accent || 'auto').toLowerCase());
      });
    }
    if (el.accentColorPicker && /^#[0-9a-fA-F]{6}$/.test(a.accent)) {
      el.accentColorPicker.value = a.accent;
    }
    if (el.optWallpaperEnabled) el.optWallpaperEnabled.checked = !!a.wallpaperEnabled;
    if (el.optShowMascot) el.optShowMascot.checked = !!a.showMascot;
    if (el.optWallpaperOpacity) el.optWallpaperOpacity.value = String(a.wallpaperOpacity);
    if (el.valWallpaperOpacity) el.valWallpaperOpacity.textContent = `${a.wallpaperOpacity}%`;
    if (el.optWallpaperBlur) el.optWallpaperBlur.value = String(a.wallpaperBlur);
    if (el.valWallpaperBlur) el.valWallpaperBlur.textContent = `${a.wallpaperBlur}px`;
    if (el.optTermFont) el.optTermFont.value = a.termFont;
    if (el.optTermCursorStyle) el.optTermCursorStyle.value = a.termCursorStyle;
    if (el.optTermFontSize) el.optTermFontSize.value = String(a.termFontSize);
    if (el.valTermFontSize) el.valTermFontSize.textContent = `${a.termFontSize}px`;
    if (el.optTermLineHeight) el.optTermLineHeight.value = String(a.termLineHeight);
    if (el.valTermLineHeight) el.valTermLineHeight.textContent = Number(a.termLineHeight).toFixed(2);
    if (el.optTermCursorBlink) el.optTermCursorBlink.checked = !!a.termCursorBlink;
  }

  function applyAppearance(shouldPersist = true, shouldRefit = false) {
    const valid = THEME_ORDER.includes(state.theme) ? state.theme : 'xiaohei';
    state.theme = valid;
    const a = state.appearance;
    const rootStyle = document.documentElement.style;

    document.documentElement.dataset.theme = valid;
    document.body.dataset.theme = valid;

    // 强调色覆盖
    if (a.accent && a.accent !== 'auto' && /^#[0-9a-fA-F]{6}$/.test(a.accent)) {
      rootStyle.setProperty('--accent', a.accent);
      rootStyle.setProperty('--accent-hover', a.accent);
      rootStyle.setProperty('--accent-soft', hexToRgba(a.accent, 0.14));
      rootStyle.setProperty('--accent-border', hexToRgba(a.accent, 0.38));
    } else {
      rootStyle.removeProperty('--accent');
      rootStyle.removeProperty('--accent-hover');
      rootStyle.removeProperty('--accent-soft');
      rootStyle.removeProperty('--accent-border');
    }

    if (el.themeToggleLabel) {
      el.themeToggleLabel.textContent = THEME_LABELS[valid] || valid;
    }

    // 顶栏罗小黑头像徽标
    const showMascotImg = !!a.showMascot;
    if (el.brandIconMascot && el.brandIconDefault) {
      el.brandIconMascot.classList.toggle('hidden', !showMascotImg);
      el.brandIconDefault.classList.toggle('hidden', showMascotImg);
    }

    // 背景壁纸层
    const activeWp = hasActiveWallpaper();
    document.body.classList.toggle('has-wallpaper', activeWp);
    if (el.terminalWallpaperLayer) {
      if (activeWp) {
        const wpUrl = a.wallpaperSource === 'custom' && a.wallpaperCustomDataUrl
          ? a.wallpaperCustomDataUrl
          : 'assets/luoxiaohei_bg.jpg';
        el.terminalWallpaperLayer.style.backgroundImage = `url("${wpUrl}")`;
        el.terminalWallpaperLayer.style.opacity = String((a.wallpaperOpacity ?? 55) / 100);
        el.terminalWallpaperLayer.style.filter = a.wallpaperBlur > 0 ? `blur(${a.wallpaperBlur}px)` : 'none';
        el.terminalWallpaperLayer.classList.remove('hidden');
      } else {
        el.terminalWallpaperLayer.style.backgroundImage = 'none';
        el.terminalWallpaperLayer.classList.add('hidden');
      }
    }

    // 同步所有活跃 xterm 实例主题与排版
    const termTheme = getTerminalTheme();
    Object.keys(xtermInstances).forEach(id => {
      const inst = xtermInstances[id];
      if (inst && inst.term) {
        inst.term.options.allowTransparency = true;
        inst.term.options.theme = termTheme;
        inst.term.options.fontFamily = a.termFont;
        inst.term.options.fontSize = Number(a.termFontSize) || 13;
        inst.term.options.lineHeight = Number(a.termLineHeight) || 1.3;
        inst.term.options.cursorStyle = a.termCursorStyle || 'block';
        inst.term.options.cursorBlink = !!a.termCursorBlink;
        if (shouldRefit && inst.fitAddon) {
          try { inst.fitAddon.fit(); } catch (e) {}
        }
      }
    });

    syncThemeModalControls();
    if (shouldPersist) {
      persistState();
    }
  }

  function loadPersistedState() {
    try {
      const raw = localStorage.getItem(STORAGE_KEY);
      if (!raw) return;
      const data = JSON.parse(raw);
      if (data.splitMode) state.splitMode = data.splitMode;
      if (Array.isArray(data.splitPanes)) state.splitPanes = data.splitPanes;
      if (Array.isArray(data.openTabs)) {
        state.openTabs = new Set(data.openTabs);
        state.openTabs.add('global');
      }
      if (data.activeTab) state.activeTab = data.activeTab;
      if (Array.isArray(data.subscribedPorts) && data.subscribedPorts.length > 0) {
        state.subscribedPorts = new Set(data.subscribedPorts);
      }
      if (data.focusedPort) state.focusedPort = data.focusedPort;
      if (typeof data.showTimestamps === 'boolean') {
        state.showTimestamps = data.showTimestamps;
      }
      if (data.maxLogs) state.maxLogs = Number(data.maxLogs);
      if (data.portModes && typeof data.portModes === 'object') {
        state.portModes = data.portModes;
      }
      if (typeof data.sendIsHex === 'boolean') {
        state.sendIsHex = data.sendIsHex;
      }
      if (data.uiPrefsVersion === UI_PREFS_VERSION) {
        if (typeof data.theme === 'string' && THEME_ORDER.includes(data.theme)) {
          state.theme = data.theme;
        }
        if (data.appearance && typeof data.appearance === 'object') {
          state.appearance = { ...DEFAULT_APPEARANCE, ...data.appearance };
        }
      }
    } catch (e) {
      console.warn('Failed to load persisted state:', e);
    }
  }

  function persistState() {
    try {
      const data = {
        uiPrefsVersion: UI_PREFS_VERSION,
        splitMode: state.splitMode,
        splitPanes: state.splitPanes,
        openTabs: Array.from(state.openTabs),
        activeTab: state.activeTab,
        subscribedPorts: Array.from(state.subscribedPorts),
        focusedPort: state.focusedPort,
        showTimestamps: state.showTimestamps,
        maxLogs: state.maxLogs,
        portModes: state.portModes,
        sendIsHex: state.sendIsHex,
        theme: state.theme,
        appearance: state.appearance,
      };
      localStorage.setItem(STORAGE_KEY, JSON.stringify(data));
    } catch (e) {
      console.warn('Failed to persist state (wallpaper may exceed quota):', e);
    }
  }

  loadPersistedState();

  // ================= 0. 通用剪贴板工具 (兼容桌面 WebView2 与 HTTP 局域网) =================
  function fallbackCopyText(text) {
    return new Promise((resolve, reject) => {
      try {
        const textArea = document.createElement('textarea');
        textArea.value = text;
        textArea.style.position = 'fixed';
        textArea.style.top = '0';
        textArea.style.left = '0';
        textArea.style.width = '2em';
        textArea.style.height = '2em';
        textArea.style.padding = '0';
        textArea.style.border = 'none';
        textArea.style.outline = 'none';
        textArea.style.boxShadow = 'none';
        textArea.style.background = 'transparent';
        textArea.style.opacity = '0';
        document.body.appendChild(textArea);
        textArea.focus();
        textArea.select();
        textArea.setSelectionRange(0, textArea.value.length);
        const successful = document.execCommand('copy');
        document.body.removeChild(textArea);
        if (successful) {
          resolve();
        } else {
          reject(new Error('execCommand 复制失败'));
        }
      } catch (err) {
        reject(err);
      }
    });
  }

  function copyTextToClipboard(text) {
    if (!text) return Promise.reject(new Error('复制内容为空'));
    if (navigator.clipboard && window.isSecureContext) {
      return navigator.clipboard.writeText(text).catch(() => fallbackCopyText(text));
    }
    return fallbackCopyText(text);
  }

  function readTextFromClipboard() {
    if (navigator.clipboard && typeof navigator.clipboard.readText === 'function') {
      return navigator.clipboard.readText();
    }
    return Promise.reject(new Error('当前浏览器上下文不支持直接读取剪贴板，请使用桌面窗口或 Ctrl+V'));
  }

  function pasteFromClipboardToTerminal(portId, inst) {
    if (!inst || !inst.term) return;
    readTextFromClipboard()
      .then((text) => {
        if (!text) return;
        if (inst.isSuspended) {
          resumeTerminal(portId);
        }
        inst.term.paste(text);
        inst.term.focus();
      })
      .catch((err) => {
        const msg = (err && err.message) ? err.message : '读取剪贴板失败';
        showToast(`⚠️ 粘贴失败: ${msg}`, 'warning');
      });
  }

  // xterm 终端实例字典: port_id -> { term, fitAddon, dom, termDiv, isSuspended, atLineStart, isGlobal }
  const xtermInstances = {};

  // DOM 元素引用
  const el = {
    wsStatus: document.getElementById('wsStatus'),
    // 订阅下拉框
    btnSubDropdown: document.getElementById('btnSubDropdown'),
    subDropdownPanel: document.getElementById('subDropdownPanel'),
    subCountBadge: document.getElementById('subCountBadge'),
    subItemsList: document.getElementById('subItemsList'),
    btnSubAll: document.getElementById('btnSubAll'),
    btnSubNone: document.getElementById('btnSubNone'),
    // 标签页
    tabsContainer: document.getElementById('tabsContainer'),
    btnAddTab: document.getElementById('btnAddTab'),
    addTabDropdown: document.getElementById('addTabDropdown'),
    addTabDropdownItems: document.getElementById('addTabDropdownItems'),
    globalBadge: document.getElementById('globalBadge'),
    // 视图模式切换与终端容器 (全部归一由 xterm 驱动)
    splitModeToggle: document.getElementById('splitModeToggle'),
    btnDownloadLogs: document.getElementById('btnDownloadLogs'),
    btnToggleTimestamp: document.getElementById('btnToggleTimestamp'),
    btnToggleHexMode: document.getElementById('btnToggleHexMode'),
    searchBoxWrap: document.getElementById('searchBoxWrap'),
    logFilterInput: document.getElementById('logFilterInput'),
    btnClearSearch: document.getElementById('btnClearSearch'),
    autoScrollToggleWrap: document.getElementById('autoScrollToggleWrap'),
    xtermViewport: document.getElementById('xtermViewport'),
    xtermWrapper: document.getElementById('xtermWrapper'),
    xtermScrollPill: document.getElementById('xtermScrollPill'),
    xtermScrollCount: document.getElementById('xtermScrollCount'),
    xtermBottomBar: document.getElementById('xtermBottomBar'),
    btnToggleXtermBar: document.getElementById('btnToggleXtermBar'),
    btnToggleDock: document.getElementById('btnToggleDock'),
    btnXtermClear: document.getElementById('btnXtermClear'),
    btnXtermReset: document.getElementById('btnXtermReset'),
    btnReconnectPort: document.getElementById('btnReconnectPort'),
    bottomDock: document.getElementById('bottomDock'),
    btnThemeToggle: document.getElementById('btnThemeToggle'),
    themeToggleLabel: document.getElementById('themeToggleLabel'),
    brandIconDefault: document.getElementById('brandIconDefault'),
    brandIconMascot: document.getElementById('brandIconMascot'),
    terminalWallpaperLayer: document.getElementById('terminalWallpaperLayer'),
    themeSettingsModal: document.getElementById('themeSettingsModal'),
    btnCloseThemeModal: document.getElementById('btnCloseThemeModal'),
    btnDoneThemeModal: document.getElementById('btnDoneThemeModal'),
    btnResetThemeSettings: document.getElementById('btnResetThemeSettings'),
    themeCardsGrid: document.getElementById('themeCardsGrid'),
    accentSwatches: document.getElementById('accentSwatches'),
    accentColorPicker: document.getElementById('accentColorPicker'),
    optWallpaperEnabled: document.getElementById('optWallpaperEnabled'),
    optShowMascot: document.getElementById('optShowMascot'),
    btnWallpaperXiaohei: document.getElementById('btnWallpaperXiaohei'),
    btnUploadWallpaper: document.getElementById('btnUploadWallpaper'),
    btnClearWallpaper: document.getElementById('btnClearWallpaper'),
    wallpaperFileInput: document.getElementById('wallpaperFileInput'),
    optWallpaperOpacity: document.getElementById('optWallpaperOpacity'),
    valWallpaperOpacity: document.getElementById('valWallpaperOpacity'),
    optWallpaperBlur: document.getElementById('optWallpaperBlur'),
    valWallpaperBlur: document.getElementById('valWallpaperBlur'),
    optTermFont: document.getElementById('optTermFont'),
    optTermCursorStyle: document.getElementById('optTermCursorStyle'),
    optTermFontSize: document.getElementById('optTermFontSize'),
    valTermFontSize: document.getElementById('valTermFontSize'),
    optTermLineHeight: document.getElementById('optTermLineHeight'),
    valTermLineHeight: document.getElementById('valTermLineHeight'),
    optTermCursorBlink: document.getElementById('optTermCursorBlink'),
    appConfirmModal: document.getElementById('appConfirmModal'),
    confirmModalTitle: document.getElementById('confirmModalTitle'),
    confirmModalMessage: document.getElementById('confirmModalMessage'),
    btnConfirmCancel: document.getElementById('btnConfirmCancel'),
    btnConfirmOk: document.getElementById('btnConfirmOk'),
    // 工具栏
    selectMaxLogs: document.getElementById('selectMaxLogs'),
    autoScrollToggle: document.getElementById('autoScrollToggle'),
    btnClearLogs: document.getElementById('btnClearLogs'),
    // 底部控制
    targetPortSelect: document.getElementById('targetPortSelect'),
    activeScopeLabel: document.getElementById('activeScopeLabel'),
    cmdInput: document.getElementById('cmdInput'),
    sendHexToggle: document.getElementById('sendHexToggle'),
    btnSend: document.getElementById('btnSend'),
    // 串口设备管理器 Modal
    btnOpenPortManager: document.getElementById('btnOpenPortManager'),
    portManagerModal: document.getElementById('portManagerModal'),
    btnClosePortModal: document.getElementById('btnClosePortModal'),
    btnDoneModal: document.getElementById('btnDoneModal'),
    btnRefreshScan: document.getElementById('btnRefreshScan'),
    hardwarePortsList: document.getElementById('hardwarePortsList'),
    manualPortName: document.getElementById('manualPortName'),
    manualBaudRate: document.getElementById('manualBaudRate'),
    btnManualConnect: document.getElementById('btnManualConnect'),
    sshHost: document.getElementById('sshHost'),
    sshPort: document.getElementById('sshPort'),
    sshUser: document.getElementById('sshUser'),
    sshPassword: document.getElementById('sshPassword'),
    sshAlias: document.getElementById('sshAlias'),
    btnSshConnect: document.getElementById('btnSshConnect'),
    mockPortsList: document.getElementById('mockPortsList'),
    btnAddNewMock: document.getElementById('btnAddNewMock'),
    // API 接口手册 Modal
    btnOpenApiDoc: document.getElementById('btnOpenApiDoc'),
    apiDocModal: document.getElementById('apiDocModal'),
    btnCloseApiDocModal: document.getElementById('btnCloseApiDocModal'),
    btnDoneApiDocModal: document.getElementById('btnDoneApiDocModal'),
    // 自定义快捷指令与管理 Modal
    xtermQuickCmds: document.getElementById('xtermQuickCmds'),
    btnManageQuickCmds: document.getElementById('btnManageQuickCmds'),
    quickCmdModal: document.getElementById('quickCmdModal'),
    btnCloseQuickCmdModal: document.getElementById('btnCloseQuickCmdModal'),
    btnDoneQuickCmdModal: document.getElementById('btnDoneQuickCmdModal'),
    qcFormTitle: document.getElementById('qcFormTitle'),
    qcInputLabel: document.getElementById('qcInputLabel'),
    qcInputCmd: document.getElementById('qcInputCmd'),
    qcInputAutoEnter: document.getElementById('qcInputAutoEnter'),
    qcInputIsHex: document.getElementById('qcInputIsHex'),
    btnSaveQuickCmd: document.getElementById('btnSaveQuickCmd'),
    btnCancelEditQuickCmd: document.getElementById('btnCancelEditQuickCmd'),
    qcTemplateChips: document.getElementById('qcTemplateChips'),
    qcCountDisplay: document.getElementById('qcCountDisplay'),
    qcTableBody: document.getElementById('qcTableBody'),
    qcEmptyState: document.getElementById('qcEmptyState'),
    btnResetQuickCmds: document.getElementById('btnResetQuickCmds'),
  };

  // 自定义深色/浅色确认弹窗 (替代浏览器原生 confirm)
  function showConfirmDialog(title, message, okText = '确定') {
    if (!el.appConfirmModal) {
      return Promise.resolve(false);
    }
    if (el.confirmModalTitle) el.confirmModalTitle.textContent = title || '确认操作';
    if (el.confirmModalMessage) el.confirmModalMessage.textContent = message || '';
    if (el.btnConfirmOk) el.btnConfirmOk.textContent = okText;
    el.appConfirmModal.classList.remove('hidden');

    return new Promise((resolve) => {
      const cleanup = (result) => {
        el.appConfirmModal.classList.add('hidden');
        el.btnConfirmCancel?.removeEventListener('click', onCancel);
        el.btnConfirmOk?.removeEventListener('click', onOk);
        el.appConfirmModal?.removeEventListener('click', onBackdrop);
        resolve(result);
      };
      const onCancel = () => cleanup(false);
      const onOk = () => cleanup(true);
      const onBackdrop = (e) => {
        if (e.target === el.appConfirmModal) cleanup(false);
      };
      el.btnConfirmCancel?.addEventListener('click', onCancel);
      el.btnConfirmOk?.addEventListener('click', onOk);
      el.appConfirmModal?.addEventListener('click', onBackdrop);
    });
  }

  // 立即应用已保存的外观配置
  applyAppearance(false, false);

  function openThemeModal() {
    syncThemeModalControls();
    el.themeSettingsModal?.classList.remove('hidden');
  }

  function closeThemeModal() {
    el.themeSettingsModal?.classList.add('hidden');
  }

  el.btnThemeToggle?.addEventListener('click', openThemeModal);
  el.btnCloseThemeModal?.addEventListener('click', closeThemeModal);
  el.btnDoneThemeModal?.addEventListener('click', closeThemeModal);
  el.themeSettingsModal?.addEventListener('click', (e) => {
    if (e.target === el.themeSettingsModal) closeThemeModal();
  });

  // 主题卡片点击切换
  el.themeCardsGrid?.querySelectorAll('.theme-card').forEach(card => {
    card.addEventListener('click', () => {
      const choice = card.dataset.themeChoice;
      if (!THEME_ORDER.includes(choice)) return;
      state.theme = choice;
      state.appearance.accent = 'auto';
      if (choice === 'xiaohei') {
        state.appearance.wallpaperEnabled = true;
        state.appearance.wallpaperSource = 'xiaohei';
        state.appearance.showMascot = true;
      } else if (state.appearance.wallpaperSource === 'xiaohei') {
        state.appearance.wallpaperEnabled = false;
      }
      applyAppearance(true, false);
      showToast(`已切换主题：${THEME_LABELS[choice]}`, 'info');
    });
  });

  // 强调色色板
  el.accentSwatches?.querySelectorAll('.accent-swatch').forEach(sw => {
    sw.addEventListener('click', () => {
      state.appearance.accent = sw.dataset.accent || 'auto';
      applyAppearance(true, false);
    });
  });

  el.accentColorPicker?.addEventListener('input', (e) => {
    state.appearance.accent = e.target.value;
    applyAppearance(true, false);
  });

  // 壁纸与吉祥物控制
  el.optWallpaperEnabled?.addEventListener('change', (e) => {
    state.appearance.wallpaperEnabled = e.target.checked;
    if (e.target.checked && state.appearance.wallpaperSource === 'none') {
      state.appearance.wallpaperSource = 'xiaohei';
    }
    applyAppearance(true, false);
  });

  el.optShowMascot?.addEventListener('change', (e) => {
    state.appearance.showMascot = e.target.checked;
    applyAppearance(true, false);
  });

  el.btnWallpaperXiaohei?.addEventListener('click', () => {
    state.appearance.wallpaperSource = 'xiaohei';
    state.appearance.wallpaperEnabled = true;
    applyAppearance(true, false);
    showToast('已应用罗小黑默认壁纸', 'info');
  });

  el.btnClearWallpaper?.addEventListener('click', () => {
    state.appearance.wallpaperEnabled = false;
    state.appearance.wallpaperSource = 'none';
    state.appearance.wallpaperCustomDataUrl = null;
    applyAppearance(true, false);
    showToast('已清除背景壁纸', 'info');
  });

  el.btnUploadWallpaper?.addEventListener('click', () => {
    el.wallpaperFileInput?.click();
  });

  el.wallpaperFileInput?.addEventListener('change', (e) => {
    const file = e.target.files?.[0];
    if (!file) return;
    if (!file.type.startsWith('image/')) {
      showToast('请选择图片文件', 'warning');
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      const img = new Image();
      img.onload = () => {
        const maxW = 1920;
        const scale = img.width > maxW ? maxW / img.width : 1;
        const canvas = document.createElement('canvas');
        canvas.width = Math.max(1, Math.round(img.width * scale));
        canvas.height = Math.max(1, Math.round(img.height * scale));
        const ctx = canvas.getContext('2d');
        ctx.drawImage(img, 0, 0, canvas.width, canvas.height);
        state.appearance.wallpaperCustomDataUrl = canvas.toDataURL('image/jpeg', 0.85);
        state.appearance.wallpaperSource = 'custom';
        state.appearance.wallpaperEnabled = true;
        applyAppearance(true, false);
        showToast('已应用自定义壁纸', 'success');
      };
      img.onerror = () => showToast('图片解码失败', 'error');
      img.src = reader.result;
    };
    reader.readAsDataURL(file);
    e.target.value = '';
  });

  el.optWallpaperOpacity?.addEventListener('input', (e) => {
    state.appearance.wallpaperOpacity = Number(e.target.value) || 55;
    applyAppearance(true, false);
  });

  el.optWallpaperBlur?.addEventListener('input', (e) => {
    state.appearance.wallpaperBlur = Number(e.target.value) || 0;
    applyAppearance(true, false);
  });

  // 终端排版与光标
  el.optTermFont?.addEventListener('change', (e) => {
    state.appearance.termFont = e.target.value;
    applyAppearance(true, true);
  });

  el.optTermCursorStyle?.addEventListener('change', (e) => {
    state.appearance.termCursorStyle = e.target.value;
    applyAppearance(true, false);
  });

  el.optTermFontSize?.addEventListener('input', (e) => {
    state.appearance.termFontSize = Number(e.target.value) || 13;
    applyAppearance(true, true);
  });

  el.optTermLineHeight?.addEventListener('input', (e) => {
    state.appearance.termLineHeight = Number(e.target.value) || 1.3;
    applyAppearance(true, true);
  });

  el.optTermCursorBlink?.addEventListener('change', (e) => {
    state.appearance.termCursorBlink = e.target.checked;
    applyAppearance(true, false);
  });

  el.btnResetThemeSettings?.addEventListener('click', () => {
    state.theme = 'xiaohei';
    state.appearance = { ...DEFAULT_APPEARANCE };
    applyAppearance(true, true);
    showToast('已恢复默认外观（罗小黑主题）', 'info');
  });

  // 全局 Esc 关闭浮层弹窗 / 下拉菜单
  document.addEventListener('keydown', (e) => {
    if (e.key !== 'Escape') return;
    if (el.appConfirmModal && !el.appConfirmModal.classList.contains('hidden')) {
      el.btnConfirmCancel?.click();
      return;
    }
    if (el.themeSettingsModal && !el.themeSettingsModal.classList.contains('hidden')) {
      closeThemeModal();
      return;
    }
    if (el.quickCmdModal && !el.quickCmdModal.classList.contains('hidden')) {
      closeQuickCmdModal();
      return;
    }
    if (el.portManagerModal && !el.portManagerModal.classList.contains('hidden')) {
      closePortManagerModal();
      return;
    }
    if (el.apiDocModal && !el.apiDocModal.classList.contains('hidden')) {
      el.apiDocModal.classList.add('hidden');
      return;
    }
    el.subDropdownPanel?.classList.add('hidden');
    el.addTabDropdown?.classList.add('hidden');
  });

  // ================= 1. 初始化与 WebSocket 通信 =================
  function initWebSocket() {
    const protocol = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const wsUrl = `${protocol}//${window.location.host}/ws`;

    updateWsStatus(false, '连接中...');
    state.ws = new WebSocket(wsUrl);

    state.ws.onopen = () => {
      updateWsStatus(true, '在线');
      refreshPortsFromServer();
    };

    state.ws.onmessage = (event) => {
      try {
        const msg = JSON.parse(event.data);
        handleServerMessage(msg);
      } catch (e) {
        console.error('Failed to parse WS msg:', e);
      }
    };

    state.ws.onclose = () => {
      updateWsStatus(false, '重连中');
      setTimeout(initWebSocket, 2000);
    };

    state.ws.onerror = () => {
      state.ws.close();
    };
  }

  function updateWsStatus(connected, text) {
    state.connected = connected;
    el.wsStatus.className = `ws-status ${connected ? 'connected' : 'disconnected'}`;
    el.wsStatus.querySelector('.status-label').textContent = text;
  }

  function sendWs(data) {
    if (state.ws && state.ws.readyState === WebSocket.OPEN) {
      state.ws.send(JSON.stringify(data));
    }
  }

  function handleServerMessage(msg) {
    switch (msg.type) {
      case 'ports_update':
        onPortsUpdated(msg.ports);
        break;
      case 'history':
        state.logs = msg.events || [];
        if (el.globalBadge) el.globalBadge.textContent = state.logs.length;
        ensureXtermInstance('global');
        refreshGlobalTerminalFiltered();
        break;
      case 'event':
        onNewEvent(msg.event || msg);
        break;
      case 'batch':
        if (Array.isArray(msg.events)) {
          for (let i = 0; i < msg.events.length; i++) {
            onNewEvent(msg.events[i]);
          }
        }
        break;
      case 'system_notice':
        console.log('[System Notice]', msg.message);
        break;
      case 'terminal_replay':
        if (msg.port_id && typeof msg.data === 'string') {
          applyTerminalReplay(msg.port_id, msg.data);
        }
        break;
    }
  }

  function applyTerminalReplay(portId, data) {
    if (!state.terminalBacklogs) {
      state.terminalBacklogs = {};
    }
    state.terminalBacklogs[portId] = data;

    const inst = xtermInstances[portId];
    if (inst && inst.term) {
      inst.term.reset();
      inst.term.write('\x1b(B\x1b)B\x0f\x1b[0m');
      inst.term.writeln(`\x1b[1;36m⚡ [serialAI] 已激活 ${portId} 全功能交互终端 (已从后端恢复历史会话)\x1b[0m\r\n`);
      const safeData = (typeof data === 'string') ? data.replace(/\x0e/g, '') : data;
      inst.term.write(safeData, () => {
        // 回放完毕后，如果发现终端被锁在备用屏幕 (如 top/vi 异常中断后残留的状态)，自动退出并确保主屏幕滚动可用
        if (inst.term.buffer.active.type === 'alternate') {
          inst.term.write('\x1b[?1049l\x1b[?47l\x1b[?1000l\x1b[?1002l\x1b[?1006l\x1b[?1l\x1b>');
        }
        inst.term.scrollToBottom();
      });
    }
  }

  // 从服务器拉取最新的物理与虚拟端口列表
  async function refreshPortsFromServer() {
    try {
      const res = await fetch('/api/ports');
      if (res.ok) {
        const ports = await res.json();
        onPortsUpdated(ports);
      }
    } catch (e) {
      console.error('Failed to fetch /api/ports:', e);
    }
  }

  // ================= 2. 会话管理与设备池调度逻辑 =================
  function onPortsUpdated(ports) {
    state.allPorts = ports;

    // 活跃/已打开的端口集合
    const openPorts = ports.filter(p => p.is_open);

    // 自动同步已打开的端口
    openPorts.forEach(p => state.subscribedPorts.add(p.port_name));
    for (const p of state.subscribedPorts) {
      if (!openPorts.some(op => op.port_name === p)) {
        state.subscribedPorts.delete(p);
      }
    }

    renderSubscriptionDropdown();
    renderTargetPortOptions();
    renderAddTabDropdownItems();
    renderTabsBar();

    // 检查已恢复的 activeTab 是否仍然存在于已打开的 openTabs 或 candidate 列表中
    if (state.activeTab !== 'global') {
      const exists = state.openTabs.has(state.activeTab);
      if (exists) {
        setActiveTab(state.activeTab);
      } else if (openPorts.length > 0 && state.splitMode !== '1') {
        state.activeTab = openPorts[0].port_name;
        setActiveTab(state.activeTab);
      }
    }

    if (!el.portManagerModal.classList.contains('hidden')) {
      renderPortManagerModal();
    }

    // 恢复分屏按钮的 active 状态高亮
    document.querySelectorAll('.split-btn').forEach(btn => {
      btn.classList.toggle('active', btn.dataset.split === state.splitMode);
    });

    if (state.splitMode !== '1' || state.activeTab !== 'global') {
      applySplitLayout();
    }

    persistState();
  }

  // 渲染顶部「会话管理」下拉框
  function renderSubscriptionDropdown() {
    // 候选池设备：标为 candidate 或者当前处于已打开状态的端口
    const candidatePorts = state.allPorts.filter(p => p.is_candidate || p.is_open);
    const connectedCount = candidatePorts.filter(p => p.is_open).length;
    const totalCount = candidatePorts.length;

    el.subCountBadge.textContent = `${connectedCount}/${totalCount}`;
    el.subItemsList.innerHTML = '';

    if (candidatePorts.length === 0) {
      el.subItemsList.innerHTML = `
        <div style="font-size:11px;color:var(--text-dim);padding:8px 6px;text-align:center;">
          会话池暂无设备<br>
          <a href="javascript:void(0)" id="linkOpenPortMgr" style="color:var(--accent-cyan);text-decoration:none;margin-top:4px;display:inline-block;">+ 点击添加串口或 SSH</a>
        </div>
      `;
      const link = document.getElementById('linkOpenPortMgr');
      if (link) {
        link.addEventListener('click', () => {
          el.subDropdownPanel.classList.add('hidden');
          openPortManagerModal();
        });
      }
      return;
    }

    candidatePorts.forEach(p => {
      const isConnected = !!p.is_open;
      const row = document.createElement('div');
      row.className = `sub-item-row ${isConnected ? 'checked' : 'offline'}`;
      const safeName = escapeHtml(p.port_name);
      const safeDesc = escapeHtml(p.description || p.port_name);
      row.innerHTML = `
        <label class="sub-item-label" title="${safeDesc}">
          <input type="checkbox" value="${safeName}" ${isConnected ? 'checked' : ''} />
          <span class="sub-status-dot ${isConnected ? 'online' : 'offline'}"></span>
          <span>${safeName}</span>
        </label>
        <div class="sub-item-right">
          <span class="sub-item-tag">${p.is_mock ? '模拟' : escapeHtml(p.baud_rate || '')}</span>
          <button class="btn-remove-candidate" title="从会话池删除" data-name="${safeName}">${ICONS.trash}</button>
        </div>
      `;

      const chk = row.querySelector('input');
      chk.addEventListener('change', async (e) => {
        const wantConnect = e.target.checked;
        if (wantConnect) {
          // 勾选 -> 建立物理连接
          await connectCandidatePort(p);
        } else {
          // 取消勾选 -> 断开物理连接
          await closePortApi(p.port_name);
        }
      });

      // 单项右侧删除按钮 (彻底从配置池移除)
      const btnRemove = row.querySelector('.btn-remove-candidate');
      btnRemove.addEventListener('click', async (e) => {
        e.stopPropagation();
        const ok = await showConfirmDialog('移除设备', `确定将「${p.port_name}」从会话设备池中彻底移除吗？`, '移除');
        if (ok) {
          await removeCandidatePort(p.port_name);
        }
      });

      el.subItemsList.appendChild(row);
    });
  }

  // 连接单个候选端口
  async function connectCandidatePort(p) {
    const isSsh = Boolean(p.ssh_host) || p.port_name.startsWith('SSH:') || (p.description && p.description.includes('SSH'));
    if (isSsh) {
      // SSH 会话连接：直接调 /api/ssh/open，透传后端保存的主机/端口/用户名，密码由后端自动从 config.json 提取
      const res = await fetch('/api/ssh/open', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          name: p.port_name,
          host: p.ssh_host || p.port_name.replace(/^SSH:/, ''),
          port: p.ssh_port || p.baud_rate || 22,
          username: p.ssh_username || 'root'
        })
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok || !data.success) {
        showToast(`连接 SSH ${p.port_name} 失败: ${data.message || res.statusText}`, 'error');
        await refreshPortsFromServer();
        return false;
      }
      openDedicatedTab(p.port_name);
      const inst = xtermInstances[p.port_name];
      if (inst && inst.term) {
        inst.term.writeln('\r\n\x1b[1;32m--- [serialAI] 物理连接已重新建立，实时数据流已接入 ---\x1b[0m\r\n');
      }
      await refreshPortsFromServer();
      return true;
    } else {
      // 串口 / 模拟串口连接
      const ok = await openPortApi(p.port_name, p.baud_rate || 115200, !!p.is_mock);
      return ok;
    }
  }

  // 从会话池彻底删除
  async function removeCandidatePort(portName) {
    try {
      const res = await fetch('/api/ports/remove', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ port_name: portName })
      });
      if (res.ok) {
        if (state.openTabs.has(portName)) {
          closeTab(portName);
        }
        await refreshPortsFromServer();
      } else {
        const err = await res.text();
        showToast('移除失败: ' + err, 'error');
      }
    } catch (e) {
      showToast('请求异常: ' + e.message, 'error');
    }
  }

  // 添加到会话候选池 API
  async function addCandidatePort(payload) {
    try {
      const res = await fetch('/api/ports/add_candidate', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify(payload)
      });
      const data = await res.json().catch(() => ({}));
      if (!res.ok || !data.success) {
        showToast('添加失败: ' + (data.message || res.statusText), 'error');
        return false;
      }
      await refreshPortsFromServer();
      return true;
    } catch (e) {
      showToast('网络异常: ' + e.message, 'error');
      return false;
    }
  }

  // 全连
  el.btnSubAll.addEventListener('click', async () => {
    const candidatePorts = state.allPorts.filter(p => p.is_candidate || p.is_open);
    const offlinePorts = candidatePorts.filter(p => !p.is_open);
    for (const p of offlinePorts) {
      await connectCandidatePort(p);
    }
  });

  // 全断
  el.btnSubNone.addEventListener('click', async () => {
    const openPorts = state.allPorts.filter(p => p.is_open);
    for (const p of openPorts) {
      await closePortApi(p.port_name);
    }
  });

  el.btnSubDropdown.addEventListener('click', (e) => {
    e.stopPropagation();
    el.subDropdownPanel.classList.toggle('hidden');
    el.addTabDropdown.classList.add('hidden');
  });

  document.addEventListener('click', (e) => {
    if (!el.subDropdownPanel.contains(e.target) && e.target !== el.btnSubDropdown) {
      el.subDropdownPanel.classList.add('hidden');
    }
  });

  // ================= 3. 串口设备管理弹窗 =================
  function openPortManagerModal() {
    renderPortManagerModal();
    el.portManagerModal.classList.remove('hidden');
  }

  function closePortManagerModal() {
    el.portManagerModal.classList.add('hidden');
  }

  el.btnOpenPortManager.addEventListener('click', openPortManagerModal);
  el.btnClosePortModal.addEventListener('click', closePortManagerModal);
  el.btnDoneModal.addEventListener('click', closePortManagerModal);
  el.portManagerModal.addEventListener('click', (e) => {
    if (e.target === el.portManagerModal) closePortManagerModal();
  });

  el.btnRefreshScan.addEventListener('click', async () => {
    el.btnRefreshScan.textContent = '扫描中...';
    await refreshPortsFromServer();
    renderPortManagerModal();
    el.btnRefreshScan.textContent = '重新扫描';
  });

  function renderPortManagerModal() {
    el.hardwarePortsList.innerHTML = '';
    const hardwarePorts = state.allPorts.filter(p => !p.is_mock && !p.ssh_host && !p.port_name.startsWith('SSH:'));

    if (hardwarePorts.length === 0) {
      el.hardwarePortsList.innerHTML = `
        <div style="font-size:12px;color:var(--text-dim);padding:12px;text-align:center;background:var(--bg-tertiary);border-radius:6px;">
          暂未自动扫描到物理 USB/串口设备。你可以使用下方「手动添加串口」输入端口节点路径，或点击「重新扫描」。
        </div>
      `;
    } else {
      hardwarePorts.forEach(p => {
        const card = document.createElement('div');
        card.className = 'port-card';
        const safePort = escapeHtml(p.port_name);
        const safeDesc = escapeHtml(p.description || '');
        const domId = p.port_name.replace(/[^a-zA-Z0-9]/g, '_');
        card.innerHTML = `
          <div class="port-card-info">
            <div class="port-card-title">
              <span class="port-name-text">${safePort}</span>
              <span class="status-badge ${p.is_open ? 'open' : (p.is_candidate ? 'candidate' : 'closed')}">
                ${p.is_open ? '已连接' : (p.is_candidate ? '已添加' : '未添加')}
              </span>
            </div>
            <div class="port-card-desc">${safeDesc}</div>
          </div>
          <div class="port-card-actions">
            ${
              p.is_open
                ? `<button class="btn btn-danger btn-sm btn-action-port" data-action="close" data-name="${safePort}">断开</button>`
                : `
                  <select class="baud-selector" id="baud_${domId}">
                    <option value="115200" selected>115200</option>
                    <option value="9600">9600</option>
                    <option value="19200">19200</option>
                    <option value="38400">38400</option>
                    <option value="57600">57600</option>
                    <option value="230400">230400</option>
                    <option value="460800">460800</option>
                    <option value="921600">921600</option>
                    <option value="1500000">1500000</option>
                  </select>
                  <button class="btn btn-primary btn-sm btn-action-port" data-action="add" data-name="${safePort}">
                    ${p.is_candidate ? '更新配置' : '添加到会话'}
                  </button>
                `
            }
          </div>
        `;

        const baudSelect = card.querySelector('.baud-selector');
        if (baudSelect && p.baud_rate) {
          const targetBaud = String(p.baud_rate);
          if (Array.from(baudSelect.options).some(opt => opt.value === targetBaud)) {
            baudSelect.value = targetBaud;
          }
        }

        const actionBtn = card.querySelector('.btn-action-port');
        actionBtn.addEventListener('click', async () => {
          const action = actionBtn.dataset.action;
          const portName = actionBtn.dataset.name;
          if (action === 'add') {
            const baudSelect = card.querySelector('.baud-selector');
            const baud = parseInt(baudSelect.value, 10);
            const ok = await addCandidatePort({ port_name: portName, baud_rate: baud, is_mock: false });
            if (ok) {
              showToast(`已将 ${portName} 加入会话池，可在顶部「会话」勾选连接`, 'success');
            }
          } else {
            await closePortApi(portName);
          }
        });

        el.hardwarePortsList.appendChild(card);
      });
    }

    el.mockPortsList.innerHTML = '';
    const mockPorts = state.allPorts.filter(p => p.is_mock);

    if (mockPorts.length === 0) {
      el.mockPortsList.innerHTML = `
        <div style="font-size:12px;color:var(--text-dim);padding:8px;text-align:center;">当前无活跃的模拟串口。已全部清空，只使用物理硬件。</div>
      `;
    } else {
      mockPorts.forEach(p => {
        const item = document.createElement('div');
        item.className = 'mock-port-item';
        const safeMock = escapeHtml(p.port_name);
        item.innerHTML = `
          <div class="mock-item-left">
            <span class="mock-item-name">${safeMock}</span>
            <span class="mock-item-info">${p.is_open ? '模拟推流中 (1.5s)' : '已断开'}</span>
          </div>
          <div class="mock-item-actions" style="display:flex;gap:6px;">
            ${p.is_open ? `<button class="btn btn-secondary btn-sm btn-stop-mock" data-name="${safeMock}">断开</button>` : ''}
            <button class="btn btn-danger btn-sm btn-remove-mock" data-name="${safeMock}">移除</button>
          </div>
        `;

        if (p.is_open) {
          item.querySelector('.btn-stop-mock').addEventListener('click', async () => {
            await closePortApi(p.port_name);
          });
        }
        item.querySelector('.btn-remove-mock').addEventListener('click', async () => {
          await removeCandidatePort(p.port_name);
        });

        el.mockPortsList.appendChild(item);
      });
    }
  }

  el.btnManualConnect.addEventListener('click', async () => {
    const rawPath = el.manualPortName.value.trim();
    if (!rawPath) {
      showToast('请输入串口设备路径（如 COM3 或 /dev/ttyUSB0）', 'warning');
      return;
    }
    const baud = parseInt(el.manualBaudRate.value, 10);
    el.btnManualConnect.disabled = true;
    el.btnManualConnect.textContent = '添加中...';

    const success = await addCandidatePort({ port_name: rawPath, baud_rate: baud, is_mock: false });
    el.btnManualConnect.disabled = false;
    el.btnManualConnect.textContent = '添加到会话';

    if (success) {
      el.manualPortName.value = '';
      showToast(`已将 ${rawPath} 添加到会话池，请在顶部「会话」勾选连接`, 'success');
      el.portManagerModal.classList.add('hidden');
    }
  });

  el.btnSshConnect.addEventListener('click', async () => {
    const host = el.sshHost.value.trim();
    if (!host) {
      showToast('请输入 SSH 主机 IP 或域名', 'warning');
      return;
    }
    const port = parseInt(el.sshPort.value, 10) || 22;
    const username = el.sshUser.value.trim() || 'root';
    const password = el.sshPassword.value || null;
    const alias = el.sshAlias.value.trim() || null;

    el.btnSshConnect.disabled = true;
    const oldText = el.btnSshConnect.textContent;
    el.btnSshConnect.textContent = '保存中...';

    try {
      const ok = await addCandidatePort({
        is_ssh: true,
        host,
        port,
        username,
        password,
        port_name: alias || `SSH:${host}`,
      });

      if (ok) {
        el.sshPassword.value = '';
        showToast(`SSH (${host}) 已添加到会话池，请在顶部「会话」勾选连接`, 'success');
        el.portManagerModal.classList.add('hidden');
      }
    } finally {
      el.btnSshConnect.disabled = false;
      el.btnSshConnect.textContent = oldText;
    }
  });

  el.btnAddNewMock.addEventListener('click', async () => {
    const mockIndex = state.allPorts.filter(p => p.is_mock).length + 1;
    const mockName = `COM${mockIndex}_TEST`;
    const ok = await addCandidatePort({ port_name: mockName, baud_rate: 115200, is_mock: true });
    if (ok) {
      showToast(`模拟串口 ${mockName} 已添加到会话池`, 'success');
    }
  });

  async function openPortApi(portName, baudRate, isMock) {
    try {
      const res = await fetch('/api/ports/open', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          port_name: portName,
          baud_rate: baudRate,
          is_mock: isMock,
        }),
      });
      const data = await res.json();
      if (!res.ok) {
        showToast('打开端口失败: ' + (data.message || res.statusText), 'error');
        return false;
      }
      state.subscribedPorts.add(portName);
      const inst = xtermInstances[portName];
      if (inst && inst.term) {
        inst.term.writeln('\r\n\x1b[1;32m--- [serialAI] 连接已建立 ---\x1b[0m\r\n');
      }
      await refreshPortsFromServer();
      return true;
    } catch (e) {
      showToast('请求错误: ' + e, 'error');
      return false;
    }
  }

  async function closePortApi(portName) {
    try {
      const res = await fetch('/api/ports/close', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ port_name: portName }),
      });
      if (res.ok) {
        state.subscribedPorts.delete(portName);
        const inst = xtermInstances[portName];
        if (inst && inst.term) {
          inst.term.writeln('\r\n\x1b[1;33m--- [serialAI] 连接已断开 ---\x1b[0m\r\n');
        }
        await refreshPortsFromServer();
      } else {
        const data = await res.json();
        showToast('关闭失败: ' + (data.message || res.statusText), 'error');
      }
    } catch (e) {
      showToast('请求错误: ' + e, 'error');
    }
  }

  // ================= 4. xterm.js 交互式终端引擎 =================
  // MobaXterm / SecureCRT 工业级：进入悬停锁定 (暂存队列隔离，确保屏幕当前视口数据 100% 物理绝对静止)
  function suspendTerminal(portId) {
    const inst = xtermInstances[portId];
    if (!inst) return;
    if (!inst.isSuspended) {
      inst.isSuspended = true;
      if (!inst.suspendedQueue) {
        inst.suspendedQueue = [];
      }
      inst.suspendedLines = 0;

      // 记录进入悬停瞬间视口顶行数据与行号 (作为双重数据锚点)
      try {
        const buf = inst.term.buffer.active;
        const topRow = buf.getLine(buf.viewportY);
        inst.anchorLine = topRow ? topRow.translateToString(true) : '';
        inst.anchorViewportY = buf.viewportY;
        if (inst.term._core && inst.term._core._bufferService) {
          inst.term._core._bufferService.isUserScrolling = true;
        }
      } catch (e) {}
    }
    updateXtermScrollPill(portId);
  }

  // 解除悬停锁定：将暂存队列中的新日志批量灌入终端，并平滑跳回最底部
  function resumeTerminal(portId) {
    const inst = xtermInstances[portId];
    if (!inst) return;
    if (inst.isSuspended) {
      inst.isSuspended = false;
      if (inst.term._core && inst.term._core._bufferService) {
        inst.term._core._bufferService.isUserScrolling = false;
      }

      // 如果悬停期间有积攒的数据，一次性批量写入终端并触底
      if (inst.suspendedQueue && inst.suspendedQueue.length > 0) {
        const queuedText = inst.suspendedQueue.join('');
        inst.suspendedQueue = [];
        inst.suspendedLines = 0;
        inst.term.write(queuedText, () => {
          inst.term.scrollToBottom();
        });
      } else {
        inst.term.scrollToBottom();
      }
      try {
        inst.term.focus();
      } catch (e) {}
    }
    updateXtermScrollPill(portId);
  }

  function updateXtermScrollPill(triggerPortId) {
    // 1. 同步更新所有分屏卡片标题栏的悬停徽章 (用于多分屏独立提示)
    Object.keys(xtermInstances).forEach(id => {
      const it = xtermInstances[id];
      if (it && it.dom) {
        const badge = it.dom.querySelector('.pane-suspend-badge');
        const countEl = it.dom.querySelector('.pane-suspend-count');
        if (badge) {
          if (it.isSuspended) {
            badge.classList.remove('hidden');
            if (countEl) countEl.textContent = it.suspendedLines || 0;
          } else {
            badge.classList.add('hidden');
          }
        }
      }
    });

    if (!el.xtermScrollPill) return;

    // 2. 统计当前所有正在显示且处于悬停状态的实例
    const suspendedList = [];
    Object.keys(xtermInstances).forEach(id => {
      const it = xtermInstances[id];
      if (it && it.isSuspended && it.dom && it.dom.style.display !== 'none') {
        suspendedList.push({ portId: id, inst: it });
      }
    });

    if (suspendedList.length === 0) {
      el.xtermScrollPill.classList.add('hidden');
      return;
    }

    // 优先选中当前聚焦窗口，其次 trigger 触发窗口，其次第一个悬停窗口
    let current = suspendedList.find(s => s.portId === state.focusedPort) ||
                  suspendedList.find(s => s.portId === triggerPortId) ||
                  suspendedList[0];

    const targetPid = current.portId;
    const targetInst = current.inst;
    const unreadCount = targetInst.suspendedLines || 0;

    el.xtermScrollPill.dataset.targetPort = targetPid;
    el.xtermScrollPill.classList.remove('hidden');

    const safePid = escapeHtml(targetPid);
    if (state.splitMode !== '1') {
      el.xtermScrollPill.innerHTML = `
        <span><b>[${safePid}]</b> 已悬停 · <span id="xtermScrollCount">${unreadCount}</span> 行未读</span>
        <span class="pill-action">回到底部</span>
      `;
    } else {
      el.xtermScrollPill.innerHTML = `
        <span>已悬停 · <span id="xtermScrollCount">${unreadCount}</span> 行未读</span>
        <span class="pill-action">回到底部</span>
      `;
    }

    if (unreadCount >= 40000) {
      el.xtermScrollPill.classList.add('warn');
      el.xtermScrollPill.title = "已达到安全暂存上限 (50,000行)，点击立即回到底部释放";
    } else {
      el.xtermScrollPill.classList.remove('warn');
      el.xtermScrollPill.title = `点击立即回到底部并恢复 ${targetPid} 实时数据流`;
    }
  }


  // 将事件文本转换为 HEX 空格分隔串（兜底方案）
  function getEventHex(event) {
    if (event.hex) return event.hex;
    if (!event.text) return '';
    try {
      const encoder = new TextEncoder();
      const bytes = encoder.encode(event.text);
      const arr = [];
      for (let i = 0; i < bytes.length; i++) {
        arr.push(bytes[i].toString(16).padStart(2, '0').toUpperCase());
      }
      return arr.join(' ');
    } catch (e) {
      return '';
    }
  }

  // Wireshark 风格的双栏 HexDump 格式化引擎 (16 字节左侧十六进制 + 右侧 ASCII 字符解码)
  function formatHexDump(hexStr, timeStr, direction = 'RX') {
    if (!hexStr) return '';
    const bytes = [];
    const parts = hexStr.trim().split(/\s+/);
    for (const p of parts) {
      if (!p) continue;
      if (p.length === 2) {
        const val = parseInt(p, 16);
        if (!isNaN(val)) bytes.push(val);
      } else {
        for (let i = 0; i < p.length; i += 2) {
          const val = parseInt(p.slice(i, i + 2), 16);
          if (!isNaN(val)) bytes.push(val);
        }
      }
    }
    if (bytes.length === 0) return '';

    const ts = state.showTimestamps ? `\x1b[90m${timeStr || getCurrentTimeString()} \x1b[0m` : '';
    const dirBadge = direction === 'TX'
      ? '\x1b[1;33m[TX]\x1b[0m'
      : '\x1b[1;36m[RX]\x1b[0m';

    // 针对嵌入式常见短帧报文 (<= 16字节，如 Modbus, 传感器指令, 握手包)，采用紧凑美观单行排版
    if (bytes.length <= 16) {
      const hexBytes = bytes.map(b => b.toString(16).padStart(2, '0').toUpperCase());
      const asciiChars = bytes.map(b => (b >= 32 && b <= 126) ? String.fromCharCode(b) : '.').join('');
      return `${ts}${dirBadge} \x1b[1;32m${hexBytes.join(' ')}\x1b[0m  \x1b[90m| ${asciiChars} |\x1b[0m\r\n`;
    }

    // 针对长报文 (> 16字节，如固件包、内存Dump)，采用专业 Wireshark 16字节偏移双栏结构
    const lines = [];
    lines.push(`${ts}${dirBadge} \x1b[90m(${bytes.length} 字节)\x1b[0m\r\n`);
    for (let offset = 0; offset < bytes.length; offset += 16) {
      const chunk = bytes.slice(offset, offset + 16);
      const hexPart1 = [];
      const hexPart2 = [];
      const asciiPart = [];

      for (let i = 0; i < 16; i++) {
        if (i < chunk.length) {
          const b = chunk[i];
          const bHex = b.toString(16).padStart(2, '0').toUpperCase();
          if (i < 8) {
            hexPart1.push(bHex);
          } else {
            hexPart2.push(bHex);
          }
          if (b >= 32 && b <= 126) {
            asciiPart.push(`\x1b[37m${String.fromCharCode(b)}\x1b[0m`);
          } else {
            asciiPart.push('\x1b[90m.\x1b[0m');
          }
        } else {
          if (i < 8) {
            hexPart1.push('  ');
          } else {
            hexPart2.push('  ');
          }
          asciiPart.push(' ');
        }
      }

      const offsetStr = `\x1b[33m${offset.toString(16).padStart(4, '0').toUpperCase()}:\x1b[0m`;
      const hexCol = `\x1b[32m${hexPart1.join(' ')}\x1b[0m  \x1b[32m${hexPart2.join(' ')}\x1b[0m`;
      const asciiCol = asciiPart.join('');
      lines.push(`  ${offsetStr}  ${hexCol}  \x1b[90m|\x1b[0m${asciiCol}\x1b[90m|\x1b[0m\r\n`);
    }

    return lines.join('');
  }

  // 切换指定端口的文本 / HEX 模式
  function togglePortMode(portId) {
    if (!portId || portId === 'global') return;
    const currentMode = state.portModes[portId] || 'text';
    const newMode = (currentMode === 'hex') ? 'text' : 'hex';
    state.portModes[portId] = newMode;

    const inst = xtermInstances[portId];
    if (inst) {
      if (inst.dom) {
        const btnMode = inst.dom.querySelector('.btn-pane-mode');
        if (btnMode) {
          if (newMode === 'hex') {
            btnMode.textContent = 'HEX';
            btnMode.classList.add('active');
            btnMode.title = '当前为 HEX 模式，点击切回文本';
          } else {
            btnMode.textContent = '文本';
            btnMode.classList.remove('active');
            btnMode.title = '当前为文本模式，点击切换为 HEX';
          }
        }
      }

    }

    updateHexModeToolbarButton(portId);
    persistState();
    showToast(`已切换 [${portId}] 为 ${newMode === 'hex' ? '二进制/HEX 模式' : '普通文本模式'}`, 'info');
  }

  // 刷新顶部工具栏上的 HEX 模式按钮状态
  function updateHexModeToolbarButton(portId) {
    if (!el.btnToggleHexMode) return;
    const target = portId || state.focusedPort || state.activeTab;
    if (!target || target === 'global') {
      el.btnToggleHexMode.classList.remove('active');
      el.btnToggleHexMode.innerHTML = '<span>HEX</span>';
      el.btnToggleHexMode.title = '请先选中具体串口窗口再切换 HEX 模式';
      return;
    }
    const isHex = (state.portModes[target] === 'hex');
    el.btnToggleHexMode.classList.toggle('active', isHex);
    el.btnToggleHexMode.innerHTML = isHex ? '<span>HEX · 开</span>' : '<span>HEX</span>';
    el.btnToggleHexMode.title = isHex
      ? `[${target}] HEX 模式已开启，点击切回文本`
      : `[${target}] 切换为 HEX 双栏视图`;
  }

  function setFocusedPort(portId, shouldFocusTerm = true) {
    if (!portId) return;
    state.focusedPort = portId;
    Object.keys(xtermInstances).forEach(id => {
      const card = xtermInstances[id].dom;
      if (card) {
        card.classList.toggle('focused', id === portId);
      }
    });
    if (shouldFocusTerm && xtermInstances[portId] && xtermInstances[portId].term) {
      try {
        xtermInstances[portId].term.focus();
      } catch (e) {}
    }
    updateXtermScrollPill(portId);
    updateHexModeToolbarButton(portId);
    persistState();
  }

  function ensureXtermInstance(portId) {
    if (!xtermInstances[portId]) {
      const isGlobal = (portId === 'global');
      const paneCard = document.createElement('div');
      paneCard.className = `split-pane-card ${isGlobal ? 'global-pane-card' : ''}`;
      paneCard.dataset.portId = portId;

      const paneHeader = document.createElement('div');
      paneHeader.className = 'split-pane-header';
      if (isGlobal) {
        paneHeader.innerHTML = `
          <div class="pane-port-badge">
            ${ICONS.globe}
            <span class="global-pane-title">全局汇总</span>
            <span class="pane-suspend-badge hidden" title="点击立即回到底部">暂停 (<span class="pane-suspend-count">0</span>)</span>
          </div>
          <div class="pane-tools">
            <button class="pane-tool-btn btn-pane-clear" title="清屏">${ICONS.trash}</button>
            <button class="pane-tool-btn btn-pane-download" title="导出">${ICONS.download}</button>
          </div>
        `;
      } else {
        const isHex = (state.portModes[portId] === 'hex');
        paneHeader.innerHTML = `
          <div class="pane-port-badge">
            ${ICONS.plug}
            <select class="pane-port-select"></select>
            <span class="pane-suspend-badge hidden" title="点击立即回到底部">暂停 (<span class="pane-suspend-count">0</span>)</span>
          </div>
          <div class="pane-tools">
            <button class="pane-tool-btn btn-pane-mode ${isHex ? 'active' : ''}" title="切换文本 / HEX 模式">${isHex ? 'HEX' : '文本'}</button>
            <button class="pane-tool-btn btn-pane-clear" title="清屏">${ICONS.trash}</button>
            <button class="pane-tool-btn btn-pane-reset" title="复位终端">${ICONS.refresh}</button>
            <button class="pane-tool-btn btn-pane-download" title="导出">${ICONS.download}</button>
            <button class="pane-tool-btn btn-pane-max" title="单屏最大化">${ICONS.maximize}</button>
          </div>
        `;
      }

      const paneBody = document.createElement('div');
      paneBody.className = 'split-pane-body';

      const termDiv = document.createElement('div');
      termDiv.style.width = '100%';
      termDiv.style.height = '100%';
      paneBody.appendChild(termDiv);

      paneCard.appendChild(paneHeader);
      paneCard.appendChild(paneBody);
      el.xtermWrapper.appendChild(paneCard);

      const term = new Terminal({
        allowTransparency: true,
        cursorBlink: !!state.appearance.termCursorBlink,
        cursorStyle: state.appearance.termCursorStyle || 'block',
        fontSize: Number(state.appearance.termFontSize) || 13,
        lineHeight: Number(state.appearance.termLineHeight) || 1.3,
        fontFamily: state.appearance.termFont || "'Cascadia Mono', 'JetBrains Mono', 'Fira Code', Consolas, ui-monospace, monospace",
        theme: getTerminalTheme(),
        scrollback: state.maxLogs || 10000,
        scrollSensitivity: 1.5,
      });

      const fitAddon = new FitAddon.FitAddon();
      term.loadAddon(fitAddon);
      term.open(termDiv);

      const inst = {
        term,
        fitAddon,
        dom: paneCard,
        termDiv,
        isSuspended: false, // 是否处于 MobaXterm 滚轮上滑悬停状态
        atLineStart: true,
        isGlobal,
      };
      xtermInstances[portId] = inst;

      // 终端内置 textarea 获得焦点时同步聚焦状态（不重复调用 term.focus() 避免死循环）
      if (term.textarea) {
        term.textarea.addEventListener('focus', () => {
          setFocusedPort(portId, false);
        });
      }

      // 鼠标按下分屏卡片/终端区域时立即激活聚焦（点击标题栏下拉/按钮时不抢焦点）
      paneCard.addEventListener('mousedown', (e) => {
        const shouldFocusTerm = !e.target.closest('.split-pane-header');
        setFocusedPort(portId, shouldFocusTerm);
      });

      // MobaXterm 风格：左键框选/双击/三击释放后自动复制选中内容
      let isLeftSelecting = false;
      termDiv.addEventListener('mousedown', (e) => {
        if (e.button === 0) {
          isLeftSelecting = true;
        }
      });

      window.addEventListener('mouseup', (e) => {
        if (!isLeftSelecting || e.button !== 0) return;
        isLeftSelecting = false;
        setTimeout(() => {
          if (term.hasSelection()) {
            const sel = term.getSelection();
            if (sel && sel.length > 0) {
              copyTextToClipboard(sel)
                .then(() => showToast('📋 已复制选中内容', 'info'))
                .catch(() => {});
            }
          }
        }, 0);
      });

      // MobaXterm 风格：鼠标右键直接粘贴
      termDiv.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        e.stopPropagation();
        setFocusedPort(portId, true);
        pasteFromClipboardToTerminal(portId, inst);
      });

      // 智能键盘复制/粘贴拦截：有选区时 Ctrl+C 复制并清空选区，无选区时 Ctrl+C 仍发送 \x03 中断
      let swallowCopyKey = false;
      term.attachCustomKeyEventHandler((e) => {
        const key = (e.key || '').toLowerCase();
        const isCtrl = e.ctrlKey && !e.altKey && !e.metaKey;

        // Ctrl+Shift+C 或 Ctrl+Insert：强制复制
        if ((isCtrl && e.shiftKey && key === 'c') || (isCtrl && !e.shiftKey && e.key === 'Insert')) {
          e.preventDefault();
          if (e.type === 'keydown' && term.hasSelection()) {
            const sel = term.getSelection();
            if (sel && sel.length > 0) {
              copyTextToClipboard(sel)
                .then(() => {
                  term.clearSelection();
                  showToast('📋 已复制选中内容', 'info');
                })
                .catch(() => {});
            }
          }
          return false;
        }

        // 智能 Ctrl+C：有选区时复制并清空（再按一次 Ctrl+C 立即发送中断 \x03）
        if (isCtrl && !e.shiftKey && key === 'c') {
          if (e.type === 'keydown' && term.hasSelection()) {
            swallowCopyKey = true;
            e.preventDefault();
            const sel = term.getSelection();
            if (sel && sel.length > 0) {
              copyTextToClipboard(sel)
                .then(() => showToast('📋 已复制选中内容', 'info'))
                .catch(() => {});
            }
            term.clearSelection();
            return false;
          }
          if ((e.type === 'keypress' || e.type === 'keyup') && swallowCopyKey) {
            if (e.type === 'keyup') swallowCopyKey = false;
            e.preventDefault();
            return false;
          }
        }

        // Ctrl+V / Ctrl+Shift+V / Shift+Insert：粘贴剪贴板
        const isPasteCombo =
          (isCtrl && key === 'v') ||
          (!e.ctrlKey && e.shiftKey && !e.altKey && !e.metaKey && e.key === 'Insert');
        if (isPasteCombo) {
          if (navigator.clipboard && typeof navigator.clipboard.readText === 'function') {
            e.preventDefault();
            if (e.type === 'keydown') {
              pasteFromClipboardToTerminal(portId, inst);
            }
            return false;
          }
          // 非安全上下文兜底：不阻止默认行为，交由浏览器原生 paste 事件触发 xterm.js 粘贴
          return false;
        }

        return true;
      });

      // 分屏卡片标题栏中的悬停徽章点击回到底部
      const suspBadge = paneHeader.querySelector('.pane-suspend-badge');
      if (suspBadge) {
        suspBadge.addEventListener('click', (e) => {
          e.stopPropagation();
          resumeTerminal(portId);
        });
      }

      // 清屏按钮 (同时复位字符集并解除悬停)
      paneHeader.querySelector('.btn-pane-clear').addEventListener('click', (e) => {
        e.stopPropagation();
        term.clear();
        term.write('\x1b(B\x1b)B\x0f\x1b[0m');
        inst.suspendedQueue = [];
        inst.suspendedLines = 0;
        resumeTerminal(portId);
        if (isGlobal) {
          state.logs = [];
          if (el.globalBadge) el.globalBadge.textContent = '0';
        } else {
          if (state.terminalBacklogs) {
            state.terminalBacklogs[portId] = '';
          }
          fetch(`/api/ports/backlog/clear?port=${encodeURIComponent(portId)}`, { method: 'POST' }).catch(() => {});
        }
        term.focus();
      });

      // 下载该分屏按钮
      paneHeader.querySelector('.btn-pane-download').addEventListener('click', (e) => {
        e.stopPropagation();
        downloadTerminalBuffer(portId);
      });

      if (!isGlobal) {
        // 模式切换按钮 (文本 / HEX 模式)
        const btnMode = paneHeader.querySelector('.btn-pane-mode');
        if (btnMode) {
          btnMode.addEventListener('click', (e) => {
            e.stopPropagation();
            togglePortMode(portId);
          });
        }

        // 复位终端按钮 (强制重置字符集与 VT100 状态机，消除制表符乱码)
        const btnReset = paneHeader.querySelector('.btn-pane-reset');
        if (btnReset) {
          btnReset.addEventListener('click', (e) => {
            e.stopPropagation();
            term.reset();
            term.write('\x1b(B\x1b)B\x0f\x1b[0m');
            term.writeln(`\r\n\x1b[1;32m⚡ [serialAI] 已复位 ${portId} 终端状态机与字符集 (恢复标准英文字符)\x1b[0m\r\n`);
            term.focus();
          });
        }

        // 放大/单屏独占按钮
        paneHeader.querySelector('.btn-pane-max').addEventListener('click', (e) => {
          e.stopPropagation();
          setSplitMode('1');
          setActiveTab(portId);
        });

        // 切换当前分屏绑定的端口
        const selectEl = paneHeader.querySelector('.pane-port-select');
        selectEl.addEventListener('change', (e) => {
          const newPort = e.target.value;
          if (newPort && newPort !== portId) {
            switchPanePort(portId, newPort);
          }
        });
      }

      // 监听用户在终端容器上的鼠标滚轮操作 (捕获阶段拦截，防止 xterm 内部将滚轮误转换为上下箭头按键输入)
      termDiv.addEventListener('wheel', (e) => {
        // 如果终端停留在备用屏幕模式 (如历史残存的 top/vi 状态)，立即退出备用屏幕，恢复主屏幕正常滚动
        if (term.buffer.active.type === 'alternate') {
          term.write('\x1b[?1049l\x1b[?47l\x1b[?1000l\x1b[?1002l\x1b[?1006l\x1b[?1l\x1b>');
        }

        const lines = e.deltaY < 0 ? -3 : 3;
        if (e.deltaY < 0) {
          // 滚轮向上滑：立即锁定悬停，启动数据物理冻结！
          suspendTerminal(portId);
        }

        // 直接驱动终端视口平滑滚动
        term.scrollLines(lines);

        // 阻止事件渗透给 xterm 内部的 bindMouse，杜绝其偷发 \x1b[A / \x1b[B 箭头按键到串口
        e.stopPropagation();
        e.preventDefault();

        if (e.deltaY > 0) {
          // 滚轮向下滑：检查是否已经滑到最底部
          requestAnimationFrame(() => {
            const buf = term.buffer.active;
            if (buf.viewportY >= buf.baseY) {
              if (state.autoScroll) {
                resumeTerminal(portId);
              }
            } else {
              updateXtermScrollPill(portId);
            }
          });
        }
      }, { capture: true, passive: false });

      // 监听 xterm 内部滚动容器的滚动条拖拽事件
      setTimeout(() => {
        const vpEl = termDiv.querySelector('.xterm-viewport');
        if (vpEl) {
          vpEl.addEventListener('scroll', () => {
            const buf = term.buffer.active;
            const isAtBottom = buf.viewportY >= buf.baseY;
            if (isAtBottom) {
              if (inst.isSuspended) resumeTerminal(portId);
            } else {
              if (!inst.isSuspended) suspendTerminal(portId);
            }
            updateXtermScrollPill(portId);
          });
        }
      }, 100);

      // 动态同步终端行列数给后端（SSH 会话据此触发 PTY window_change，解决 vi/top 折行错位）
      if (!isGlobal) {
        term.onResize(({ cols, rows }) => {
          if (cols > 0 && rows > 0) {
            sendWs({ type: 'resize', port_id: portId, cols, rows });
          }
        });
      }

      // 用户键盘按键输入时：自动解除悬停，跳回最底部并恢复流式跟随
      term.onData((data) => {
        // 过滤鼠标事件转义报文（\x1b[<...M 或 \x1b[M...），杜绝鼠标被当成指令输入发往串口
        if (data.startsWith('\x1b[<') || data.startsWith('\x1b[M')) {
          return;
        }

        if (inst.isSuspended) {
          resumeTerminal(portId);
        }
        if (!isGlobal) {
          sendWs({
            type: 'send_raw',
            port_id: portId,
            data: data,
          });
        } else {
          const target = (state.focusedPort && state.focusedPort !== 'global')
            ? state.focusedPort
            : (state.allPorts.find(p => p.is_open)?.port_name);
          if (target) {
            sendWs({
              type: 'send_raw',
              port_id: target,
              data: data,
            });
          }
        }
      });

      if (isGlobal) {
        term.writeln('\x1b[1;36m⚡ [serialAI] 全局聚合终端已就绪 (各串口日志流自动附带时间戳与彩色端口标识)\x1b[0m\r\n');
        if (state.logs && state.logs.length > 0) {
          const filtered = state.logs.filter(shouldDisplayEvent);
          for (const ev of filtered) {
            writeEventToGlobalTerminal(ev);
          }
        }
      } else {
        term.writeln(`\x1b[1;36m⚡ [serialAI] 已激活 ${portId} 全功能交互终端\x1b[0m\r\n`);

        // 终端历史回放数据还原：如果已从 WS 补发，直接装载；否则请求 REST API 兜底
        if (state.terminalBacklogs && state.terminalBacklogs[portId]) {
          term.write(state.terminalBacklogs[portId]);
          term.scrollToBottom();
        } else {
          fetch(`/api/ports/backlog?port=${encodeURIComponent(portId)}`)
            .then(res => res.json())
            .then(res => {
              if (res && res.data) {
                if (!state.terminalBacklogs) state.terminalBacklogs = {};
                state.terminalBacklogs[portId] = res.data;
                inst.term.write(res.data);
                inst.term.scrollToBottom();
              }
            })
            .catch(() => {});
        }
      }
    }

    if (portId !== 'global') {
      updatePaneSelectOptions(portId);
    }
  }

  function updatePaneSelectOptions(currentPortId) {
    const inst = xtermInstances[currentPortId];
    if (!inst || !inst.dom) return;
    const select = inst.dom.querySelector('.pane-port-select');
    if (!select) return;

    const allCandidates = state.allPorts.filter(p => p.is_candidate || p.is_open);
    select.innerHTML = '';
    allCandidates.forEach(p => {
      const opt = document.createElement('option');
      opt.value = p.port_name;
      opt.textContent = `${p.port_name} [${p.is_open ? '已连' : '已断'}] (${p.is_mock ? '模拟' : (p.baud_rate || '22')})`;
      opt.selected = (p.port_name === currentPortId);
      select.appendChild(opt);
    });
  }

  function switchPanePort(oldPortId, newPortId) {
    ensureXtermInstance(newPortId);
    const idx = state.splitPanes.indexOf(oldPortId);
    if (idx !== -1) {
      state.splitPanes[idx] = newPortId;
    } else {
      state.splitPanes.push(newPortId);
    }
    if (state.focusedPort === oldPortId) {
      state.focusedPort = newPortId;
    }
    applySplitLayout();
    persistState();
  }

  function applySplitLayout() {
    const mode = state.splitMode || '1';
    el.xtermWrapper.className = `xterm-wrapper split-${mode}`;

    // 清理之前可能存在的占位卡片
    el.xtermWrapper.querySelectorAll('.split-pane-placeholder').forEach(p => p.remove());

    // 1. 如果当前处于全局汇总且为单屏模式，直接展示 global 聚合终端
    if (state.activeTab === 'global' && mode === '1') {
      ensureXtermInstance('global');
      Object.keys(xtermInstances).forEach(id => {
        const card = xtermInstances[id].dom;
        if (card) {
          card.style.display = (id === 'global') ? 'flex' : 'none';
          card.style.order = '0';
        }
      });
      setFocusedPort('global');
      setTimeout(() => {
        if (xtermInstances['global']) {
          try { xtermInstances['global'].fitAddon.fit(); } catch (e) {}
        }
      }, 50);
      return;
    }

    // 可展示的会话端口：优先当前已打开的 Tab (排除 global)，其次所有候选池端口
    const openedTabPorts = Array.from(state.openTabs).filter(t => t !== 'global');
    const allCandidatePorts = state.allPorts.filter(p => p.is_candidate || p.is_open).map(p => p.port_name);
    const availablePorts = openedTabPorts.length > 0 ? openedTabPorts : allCandidatePorts;

    // 如果一个打开的 Tab 或候选设备都没有
    if (availablePorts.length === 0) {
      Object.keys(xtermInstances).forEach(id => {
        if (xtermInstances[id].dom) xtermInstances[id].dom.style.display = 'none';
      });
      const ph = document.createElement('div');
      ph.className = 'split-pane-placeholder';
      ph.innerHTML = `
        <div class="ph-icon">${ICONS.terminal}</div>
        <div class="ph-title">暂无可用的终端</div>
        <div class="ph-desc">请先在上方「设备管理」中添加串口或 SSH</div>
        <button class="btn btn-sm btn-primary-outline btn-pane-open-pm" style="margin-top:6px;">添加设备</button>
      `;
      ph.querySelector('.btn-pane-open-pm').addEventListener('click', openPortManagerModal);
      el.xtermWrapper.appendChild(ph);
      return;
    }

    if (mode === '1') {
      const currentPort = (state.activeTab !== 'global' && availablePorts.includes(state.activeTab))
        ? state.activeTab
        : (availablePorts[0] || 'global');

      if (!currentPort) return;
      ensureXtermInstance(currentPort);
      Object.keys(xtermInstances).forEach(id => {
        const card = xtermInstances[id].dom;
        if (card) {
          card.style.display = (id === currentPort) ? 'flex' : 'none';
          card.style.order = '0';
        }
      });
      setFocusedPort(currentPort);
      setTimeout(() => {
        if (xtermInstances[currentPort]) {
          try {
            xtermInstances[currentPort].fitAddon.fit();
            if (currentPort !== 'global' && xtermInstances[currentPort].term.cols > 0) {
              sendWs({
                type: 'resize',
                port_id: currentPort,
                cols: xtermInstances[currentPort].term.cols,
                rows: xtermInstances[currentPort].term.rows,
              });
            }
          } catch (e) {}
        }
      }, 50);
      return;
    }

    // 多分屏模式：计算槽位数 (2 或 4)
    const count = (mode === '4') ? 4 : 2;
    const assigned = [];
    const firstPort = (state.activeTab !== 'global' && availablePorts.includes(state.activeTab))
      ? state.activeTab
      : (state.splitPanes[0] && availablePorts.includes(state.splitPanes[0]) ? state.splitPanes[0] : availablePorts[0]);
    if (firstPort) assigned.push(firstPort);

    for (let i = 1; i < count; i++) {
      let cand = state.splitPanes[i];
      if (cand && availablePorts.includes(cand) && !assigned.includes(cand)) {
        assigned.push(cand);
      } else {
        const nextAvail = availablePorts.find(p => !assigned.includes(p));
        if (nextAvail) {
          assigned.push(nextAvail);
        }
      }
    }
    state.splitPanes = assigned;

    assigned.forEach(pid => ensureXtermInstance(pid));

    Object.keys(xtermInstances).forEach(id => {
      const card = xtermInstances[id].dom;
      if (card) {
        const slotIdx = assigned.indexOf(id);
        if (slotIdx !== -1) {
          card.style.display = 'flex';
          card.style.order = String(slotIdx);
          updatePaneSelectOptions(id);
        } else {
          card.style.display = 'none';
        }
      }
    });

    // 如果当前开启端口少于槽位数，为剩余槽位展示精致待接入占位
    for (let i = assigned.length; i < count; i++) {
      const ph = document.createElement('div');
      ph.className = 'split-pane-placeholder';
      ph.style.order = String(i);
      ph.innerHTML = `
        <div class="ph-icon">${ICONS.grid}</div>
        <div class="ph-title">分屏槽位 ${i + 1}</div>
        <div class="ph-desc">打开更多会话标签页即可自动填充</div>
        <button class="btn btn-sm btn-primary-outline btn-pane-open-pm" style="margin-top:4px;">管理设备</button>
      `;
      ph.querySelector('.btn-pane-open-pm').addEventListener('click', openPortManagerModal);
      el.xtermWrapper.appendChild(ph);
    }

    const activeFocused = assigned.includes(state.focusedPort) ? state.focusedPort : (assigned[0] || null);
    if (activeFocused) {
      setFocusedPort(activeFocused);
    }

    setTimeout(() => {
      assigned.forEach(pid => {
        try {
          if (xtermInstances[pid]) {
            xtermInstances[pid].fitAddon.fit();
            if (pid !== 'global' && xtermInstances[pid].term.cols > 0) {
              sendWs({
                type: 'resize',
                port_id: pid,
                cols: xtermInstances[pid].term.cols,
                rows: xtermInstances[pid].term.rows,
              });
            }
          }
        } catch (e) {}
      });
      if (activeFocused && xtermInstances[activeFocused]) {
        try {
          xtermInstances[activeFocused].term.focus();
        } catch (e) {}
      }
    }, 60);
  }

  function setSplitMode(mode) {
    state.splitMode = mode;
    document.querySelectorAll('.split-btn').forEach(btn => {
      btn.classList.toggle('active', btn.dataset.split === mode);
    });

    if (mode !== '1') {
      if (state.activeTab === 'global') {
        const firstOpen = state.allPorts.find(p => p.is_open);
        if (firstOpen) {
          state.activeTab = firstOpen.port_name;
        }
      }
      setActiveTab(state.activeTab);
    }

    applySplitLayout();
    persistState();
  }

  // 分屏模式按钮切换点击事件监听
  document.querySelectorAll('.split-btn').forEach(btn => {
    btn.addEventListener('click', () => {
      const mode = btn.dataset.split;
      if (mode) setSplitMode(mode);
    });
  });

  function downloadTerminalBuffer(portId) {
    const inst = xtermInstances[portId];
    if (!inst || !inst.term) return;
    const buffer = inst.term.buffer.active;
    const lines = [];
    for (let i = 0; i < buffer.length; i++) {
      const line = buffer.getLine(i);
      if (line) lines.push(line.translateToString(true));
    }
    while (lines.length > 0 && lines[lines.length - 1].trim() === '') {
      lines.pop();
    }
    const content = lines.join('\n');
    if (!content.trim()) {
      showToast(`[${portId}] 终端暂无可导出的内容`, 'warning');
      return;
    }
    const pad = (n) => String(n).padStart(2, '0');
    const now = new Date();
    const dateStr = `${now.getFullYear()}${pad(now.getMonth() + 1)}${pad(now.getDate())}_${pad(now.getHours())}${pad(now.getMinutes())}${pad(now.getSeconds())}`;
    const filename = `serialAI_${portId}_term_${dateStr}.log`;

    const blob = new Blob([content], { type: 'text/plain;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    document.body.removeChild(a);
    URL.revokeObjectURL(url);
  }

  // 快捷键按钮点击交互
  document.querySelectorAll('.key-chip').forEach(btn => {
    btn.addEventListener('click', () => {
      const key = btn.dataset.key;
      if (!key) return;
      let rawVal = key;
      if (key === '^C') rawVal = '\x03'; // Ctrl+C
      else if (key === '\\t') rawVal = '\t';
      else if (key === '\\r') rawVal = '\r';
      else if (key === '\\x1b') rawVal = '\x1b';

      const targetPort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
      if (targetPort && targetPort !== 'global') {
        sendWs({
          type: 'send_raw',
          port_id: targetPort,
          data: rawVal,
        });
        if (xtermInstances[targetPort]) {
          xtermInstances[targetPort].term.focus();
        }
      }
    });
  });

  if (el.btnXtermClear) {
    el.btnXtermClear.addEventListener('click', () => {
      const targetPort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
      if (xtermInstances[targetPort]) {
        const inst = xtermInstances[targetPort];
        inst.term.write('\x1b[?1049l\x1b[?47l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1l\x1b>\x1b(B\x1b)B\x0f\x1b[0m');
        inst.term.clear();
        if (state.terminalBacklogs) {
          state.terminalBacklogs[targetPort] = '';
        }
        fetch(`/api/ports/backlog/clear?port=${encodeURIComponent(targetPort)}`, { method: 'POST' }).catch(() => {});
        resumeTerminal(targetPort);
        inst.term.focus();
      }
    });
  }

  if (el.btnXtermReset) {
    el.btnXtermReset.addEventListener('click', () => {
      const targetPort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
      if (xtermInstances[targetPort]) {
        const inst = xtermInstances[targetPort];
        inst.term.reset();
        inst.term.write('\x1b[?1049l\x1b[?47l\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?1l\x1b>\x1b(B\x1b)B\x0f\x1b[0m');
        resumeTerminal(targetPort);
        inst.term.writeln(`\r\n\x1b[1;32m⚡ [serialAI] 已复位 ${targetPort} 终端状态机：已退出全屏应用模式、关闭滚轮输入监听、恢复标准翻页与英文字符集\x1b[0m\r\n`);
        inst.term.focus();
      }
    });
  }

  if (el.btnReconnectPort) {
    el.btnReconnectPort.addEventListener('click', async () => {
      const targetPort = (state.splitMode !== '1' && state.focusedPort && state.focusedPort !== 'global')
        ? state.focusedPort
        : (state.activeTab !== 'global' ? state.activeTab : null);
      if (!targetPort) {
        showToast('请先打开并选中一个具体串口或 SSH 会话再重连', 'warning');
        return;
      }
      const origText = el.btnReconnectPort.textContent;
      el.btnReconnectPort.disabled = true;
      el.btnReconnectPort.textContent = '重连中';
      try {
        const res = await fetch('/api/ports/reopen', {
          method: 'POST',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify({ port_name: targetPort }),
        });
        const data = await res.json().catch(() => ({}));
        if (!res.ok || !data.success) {
          showToast(`重连 ${targetPort} 失败: ${data.message || res.statusText}`, 'error');
        } else {
          showToast(`已重连 ${targetPort}`, 'success');
          const inst = xtermInstances[targetPort];
          if (inst && inst.term) {
            resumeTerminal(targetPort);
            try { inst.fitAddon.fit(); } catch (e) {}
            if (inst.term.cols > 0) {
              sendWs({
                type: 'resize',
                port_id: targetPort,
                cols: inst.term.cols,
                rows: inst.term.rows,
              });
            }
            inst.term.focus();
          }
          await refreshPortsFromServer();
        }
      } catch (e) {
        showToast(`重连请求异常: ${e.message}`, 'error');
      } finally {
        el.btnReconnectPort.disabled = false;
        el.btnReconnectPort.textContent = origText;
      }
    });
  }

  // 终端时间戳切换按钮
  if (el.btnToggleTimestamp) {
    el.btnToggleTimestamp.classList.toggle('active', !!state.showTimestamps);
    el.btnToggleTimestamp.addEventListener('click', () => {
      state.showTimestamps = !state.showTimestamps;
      el.btnToggleTimestamp.classList.toggle('active', state.showTimestamps);
      persistState();
    });
  }

  // 终端二进制/HEX 模式切换按钮 (顶部工具栏，控制当前活跃窗口)
  if (el.btnToggleHexMode) {
    el.btnToggleHexMode.addEventListener('click', () => {
      const target = (state.splitMode !== '1' && state.focusedPort && state.focusedPort !== 'global')
        ? state.focusedPort
        : (state.activeTab !== 'global' ? state.activeTab : null);
      if (!target) {
        showToast('请先打开或选中一个具体串口窗口，再切换二进制 HEX 模式', 'warning');
        return;
      }
      togglePortMode(target);
    });
  }

  // 终端日志过滤与查找
  if (el.logFilterInput) {
    el.logFilterInput.addEventListener('input', (e) => {
      state.filterKeyword = e.target.value.trim();
      if (el.btnClearSearch) {
        el.btnClearSearch.classList.toggle('hidden', !state.filterKeyword);
      }
      if (state.activeTab === 'global' && xtermInstances['global']) {
        refreshGlobalTerminalFiltered();
      }
    });

    el.logFilterInput.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') {
        searchInActiveTerminal(state.filterKeyword);
      }
    });
  }

  if (el.btnClearSearch) {
    el.btnClearSearch.addEventListener('click', () => {
      el.logFilterInput.value = '';
      state.filterKeyword = '';
      el.btnClearSearch.classList.add('hidden');
      if (state.activeTab === 'global' && xtermInstances['global']) {
        refreshGlobalTerminalFiltered();
      }
    });
  }

  window.addEventListener('resize', () => {
    applySplitLayout();
  });

  // ================= 5. 浏览器风格 Tab 栏逻辑 =================
  function renderTabsBar() {
    const existingDynamicTabs = el.tabsContainer.querySelectorAll('.tab-item:not([data-tab-id="global"])');
    existingDynamicTabs.forEach(t => t.remove());

    state.openTabs.forEach(tabId => {
      if (tabId === 'global') return;

      const tabBtn = document.createElement('button');
      tabBtn.className = `tab-item ${state.activeTab === tabId ? 'active' : ''}`;
      tabBtn.dataset.tabId = tabId;
      const portMeta = state.allPorts.find(p => p.port_name === tabId);
      const isOpen = portMeta ? portMeta.is_open : false;
      const isSsh = Boolean(portMeta?.ssh_host) || tabId.startsWith('SSH');
      const safeTab = escapeHtml(tabId);
      tabBtn.innerHTML = `
        <span class="tab-status-dot ${isOpen ? 'online' : 'offline'}" title="${isOpen ? '已连接' : '已断开'}"></span>
        <span class="tab-icon">${isSsh ? ICONS.globe : ICONS.plug}</span>
        <span class="tab-title">${safeTab}${isOpen ? '' : '<span class="tab-offline-text">(离线)</span>'}</span>
        <span class="tab-close-btn" title="关闭标签页">×</span>
      `;

      tabBtn.addEventListener('click', (e) => {
        if (e.target.classList.contains('tab-close-btn')) {
          e.stopPropagation();
          closeTab(tabId);
        } else {
          setActiveTab(tabId);
        }
      });

      el.tabsContainer.appendChild(tabBtn);
    });

    const globalTab = el.tabsContainer.querySelector('[data-tab-id="global"]');
    if (globalTab) {
      globalTab.classList.toggle('active', state.activeTab === 'global');
    }
  }

  function setActiveTab(tabId) {
    state.activeTab = tabId;
    renderTabsBar();

    // 无论哪个 Tab，统一由 xtermViewport 提供
    if (el.xtermViewport) el.xtermViewport.classList.remove('hidden');

    if (tabId === 'global') {
      // 激活全局汇总终端
      ensureXtermInstance('global');
      Object.keys(xtermInstances).forEach(id => {
        const card = xtermInstances[id].dom;
        if (card) {
          card.style.display = (id === 'global') ? 'flex' : 'none';
          card.style.order = '0';
        }
      });
      setFocusedPort('global');
      setTimeout(() => {
        if (xtermInstances['global']) {
          try { xtermInstances['global'].fitAddon.fit(); } catch (e) {}
        }
      }, 50);
      updateXtermScrollPill('global');
    } else {
      // 激活独立单串口或分屏终端
      ensureXtermInstance(tabId);
      applySplitLayout();
      updateXtermScrollPill(tabId);
    }
    persistState();
  }

  function openDedicatedTab(portId) {
    state.openTabs.add(portId);
    setActiveTab(portId);
    el.addTabDropdown.classList.add('hidden');
    persistState();
  }

  function closeTab(tabId) {
    state.openTabs.delete(tabId);
    if (state.activeTab === tabId) {
      setActiveTab('global');
    } else {
      renderTabsBar();
    }
    renderAddTabDropdownItems();
    persistState();
  }

  function renderAddTabDropdownItems() {
    el.addTabDropdownItems.innerHTML = '';
    const candidatePorts = state.allPorts.filter(p => p.is_candidate || p.is_open);

    if (candidatePorts.length === 0) {
      el.addTabDropdownItems.innerHTML = '<div style="font-size:11px;color:var(--text-dim);padding:4px">无可用会话设备</div>';
      return;
    }

    candidatePorts.forEach(p => {
      const item = document.createElement('div');
      item.className = 'dropdown-item';
      const isOpenTab = state.openTabs.has(p.port_name);
      const safeName = escapeHtml(p.port_name);
      const isSsh = Boolean(p.ssh_host) || p.port_name.startsWith('SSH');
      item.innerHTML = `
        <span class="dropdown-item-left">${isSsh ? ICONS.globe : ICONS.plug}<span>${safeName}</span></span>
        <span style="font-size:10px;color:var(--text-dim)">${isOpenTab ? '已打开' : (p.is_open ? '在线' : '离线')}</span>
      `;

      item.addEventListener('click', () => {
        openDedicatedTab(p.port_name);
      });

      el.addTabDropdownItems.appendChild(item);
    });
  }

  el.btnAddTab.addEventListener('click', (e) => {
    e.stopPropagation();
    renderAddTabDropdownItems();
    el.addTabDropdown.classList.toggle('hidden');
    el.subDropdownPanel.classList.add('hidden');
  });

  document.addEventListener('click', (e) => {
    if (!el.addTabDropdown.contains(e.target) && e.target !== el.btnAddTab) {
      el.addTabDropdown.classList.add('hidden');
    }
  });

  function renderTargetPortOptions() {
    const currentVal = el.targetPortSelect.value;
    el.targetPortSelect.innerHTML = '<option value="ALL">🌐 全局已订阅广播</option>';

    const openPorts = state.allPorts.filter(p => p.is_open);
    openPorts.forEach(p => {
      const opt = document.createElement('option');
      opt.value = p.port_name;
      opt.textContent = `🔌 ${p.port_name} (${p.baud_rate})`;
      el.targetPortSelect.appendChild(opt);
    });

    if (state.activeTab !== 'global' && state.openTabs.has(state.activeTab)) {
      el.targetPortSelect.value = state.activeTab;
    } else if (currentVal) {
      el.targetPortSelect.value = currentVal;
    }
  }

  // ================= 6. 日志事件流与终端输出 (统一由 xterm.js 驱动) =================

  function getCurrentTimeString() {
    const d = new Date();
    const pad = (n, l = 2) => String(n).padStart(l, '0');
    return `${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  }

  function onNewEvent(event) {
    // 1. 如果是设备原始字节流 (device_raw)，送入对应串口的独立/分屏 xterm 终端
    if (event.source === 'device_raw') {
      const inst = xtermInstances[event.port_id];
      if (inst) {
        const isHexMode = (state.portModes[event.port_id] === 'hex');
        if (isHexMode) {
          const hexStr = event.hex || getEventHex(event);
          const hexDump = formatHexDump(hexStr, event.time_str || getCurrentTimeString(), 'RX');
          if (hexDump) {
            writeToXterm(inst, hexDump);
          }
        } else {
          const safeText = (typeof event.text === 'string') ? event.text.replace(/\x0e/g, '') : event.text;
          const outText = filterAndFormatRawChunk(inst, safeText, event.time_str || getCurrentTimeString());
          if (outText) {
            writeToXterm(inst, outText);
          }
        }
      }
      return;
    }

    // 2. 如果是当前串口的 HEX 发送回显 (human_tx 且携带 hex)，在 HEX 模式下写入双栏 HexDump [TX]
    if (event.source === 'human_tx' && event.hex) {
      const inst = xtermInstances[event.port_id];
      if (inst && state.portModes[event.port_id] === 'hex') {
        const hexDump = formatHexDump(event.hex, event.time_str || getCurrentTimeString(), 'TX');
        if (hexDump) {
          writeToXterm(inst, hexDump);
        }
      }
    }

    // 3. 结构化日志事件 (device_rx, human_tx, ai_tx, system, ai_insight 等)
    // 写入内存日志池 state.logs (用于 AI 诊断、日志导出、按关键词重播)
    state.logs.push(event);
    if (state.logs.length > state.maxLogs) {
      state.logs.shift();
    }
    if (el.globalBadge) el.globalBadge.textContent = state.logs.length;

    // 4. 实时输出至「全局汇总终端」
    writeEventToGlobalTerminal(event);

    // 5. 若底层串口或 SSH 异常/远端断开或自动重连，立即刷新端口列表并同步终端尺寸
    if (event.source === 'system' && typeof event.text === 'string') {
      if (
        event.text.includes('串口物理断开') ||
        event.text.includes('通信中断') ||
        event.text.includes('已自动重连') ||
        event.text.includes('SSH 会话已关闭')
      ) {
        refreshPortsFromServer();
      }
      if (event.text.includes('SSH 会话已建立')) {
        const inst = xtermInstances[event.port_id];
        if (inst && inst.term && inst.term.cols > 0) {
          setTimeout(() => {
            try { inst.fitAddon.fit(); } catch (e) {}
            sendWs({
              type: 'resize',
              port_id: event.port_id,
              cols: inst.term.cols,
              rows: inst.term.rows,
            });
          }, 80);
        }
      }
    }
  }

  // 写入指定的 xterm 实例 (带数据内容绝对物理锁定与暂存隔离)
  function writeToXterm(inst, text) {
    if (!inst || !inst.term || !text) return;
    if (!inst.isSuspended) {
      // 实时流跟随模式：直接写入终端并根据自动滚动触底
      inst.term.write(text);
      if (state.autoScroll) {
        inst.term.scrollToBottom();
      }
    } else {
      // 悬停隔离保护：绝对不向 xterm 写入任何新字节！
      // 保证屏幕上用户正在注视的字符数据绝对物理静止，彻底消除行漂移与回滚
      if (!inst.suspendedQueue) {
        inst.suspendedQueue = [];
        inst.suspendedLines = 0;
      }
      inst.suspendedQueue.push(text);
      const newLines = (text.match(/\n/g) || [1]).length;
      inst.suspendedLines = (inst.suspendedLines || 0) + newLines;

      // 暂存队列安全保护：上限 50,000 行，防长时间挂机内存暴增
      const MAX_SUSPEND_LINES = 50000;
      if (inst.suspendedLines > MAX_SUSPEND_LINES) {
        while (inst.suspendedLines > MAX_SUSPEND_LINES && inst.suspendedQueue.length > 1) {
          const dropped = inst.suspendedQueue.shift();
          const droppedLines = (dropped.match(/\n/g) || [1]).length;
          inst.suspendedLines -= droppedLines;
        }
      }

      updateXtermScrollPill(inst.dom?.dataset?.portId || state.activeTab);
    }
  }

  // 单串口原始流实时过滤与时间戳前缀
  function filterAndFormatRawChunk(inst, text, timeStr) {
    if (!text) return '';
    let out = text;

    // 实时过滤 (Live Grep)
    if (state.filterKeyword) {
      const kw = state.filterKeyword.toLowerCase();
      const lines = out.split('\n');
      const matched = [];
      for (let i = 0; i < lines.length; i++) {
        if (lines[i].toLowerCase().includes(kw)) {
          matched.push(lines[i]);
        }
      }
      if (matched.length === 0) return '';
      out = matched.join('\n') + (text.endsWith('\n') ? '\n' : '');
    }

    // 毫秒时间戳前缀 (仅在开启时间戳时添加)
    if (state.showTimestamps) {
      const ts = `\x1b[90m${timeStr} \x1b[0m`;
      let prefix = '';
      if (inst.atLineStart) {
        prefix = ts;
        inst.atLineStart = false;
      }
      let replaced = out.replace(/(\r?\n)(?!$)/g, `$1${ts}`);
      if (out.endsWith('\n')) {
        inst.atLineStart = true;
      }
      out = prefix + replaced;
    }

    return out;
  }

  // 向全局聚合终端写入格式化的单行日志 (附带 ANSI 淡灰时间戳与彩色端口徽标)
  function writeEventToGlobalTerminal(event) {
    ensureXtermInstance('global');
    const globalInst = xtermInstances['global'];
    if (!globalInst || !globalInst.term) return;

    if (!shouldDisplayEvent(event)) return;

    const ts = `\x1b[90m${event.time_str || getCurrentTimeString()}\x1b[0m`;
    let badge = `\x1b[1;36m[${event.port_id}]\x1b[0m`;
    if (event.source === 'ai_tx' || event.source === 'ai_insight') {
      badge = `\x1b[1;35m[AI指令]\x1b[0m`;
    } else if (event.source === 'human_tx') {
      badge = `\x1b[1;32m[人类指令]\x1b[0m`;
    } else if (event.source === 'system') {
      badge = `\x1b[1;33m[系统]\x1b[0m`;
    } else if (event.port_id && event.port_id.startsWith('SSH')) {
      badge = `\x1b[1;34m[${event.port_id}]\x1b[0m`;
    } else if (event.port_id && (event.port_id.includes('2') || event.port_id.includes('MCU'))) {
      badge = `\x1b[1;32m[${event.port_id}]\x1b[0m`;
    }

    let lineText = (event.text || '').replace(/\x0e/g, '');
    if (!lineText.endsWith('\r\n') && !lineText.endsWith('\n')) {
      lineText += '\r\n';
    } else if (lineText.endsWith('\n') && !lineText.endsWith('\r\n')) {
      lineText = lineText.slice(0, -1) + '\r\n';
    }

    writeToXterm(globalInst, `${ts} ${badge} ${lineText}`);
  }

  function shouldDisplayEvent(event) {
    if (!event.text || !event.text.trim()) return false;
    const trimmed = event.text.trim();
    if (trimmed.split('').every(c => c === '~' || c === ' ')) return false;

    if (state.filterKeyword) {
      const kw = state.filterKeyword.toLowerCase();
      const match = (event.text && event.text.toLowerCase().includes(kw)) ||
                    (event.port_id && event.port_id.toLowerCase().includes(kw));
      if (!match) return false;
    }

    if (event.source === 'system' || event.source === 'ai_insight') return true;
    return state.subscribedPorts.has(event.port_id);
  }

  // 根据当前过滤词刷新全局聚合终端
  function refreshGlobalTerminalFiltered() {
    const inst = xtermInstances['global'];
    if (!inst || !inst.term) return;
    inst.term.clear();
    inst.term.write('\x1b(B\x1b)B\x0f\x1b[0m');
    inst.term.writeln(`\x1b[1;36m⚡ [serialAI] 全局聚合终端 ${state.filterKeyword ? `(已过滤: "${state.filterKeyword}")` : ''}\x1b[0m\r\n`);
    const filtered = state.logs.filter(shouldDisplayEvent);
    for (let i = 0; i < filtered.length; i++) {
      writeEventToGlobalTerminal(filtered[i]);
    }
  }

  // 在当前聚焦的终端中按关键词查找并滚动定位
  function searchInActiveTerminal(keyword) {
    if (!keyword) return;
    const activePort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
    const inst = xtermInstances[activePort];
    if (!inst || !inst.term) return;
    const buffer = inst.term.buffer.active;
    const kw = keyword.toLowerCase();
    for (let i = buffer.length - 1; i >= 0; i--) {
      const line = buffer.getLine(i);
      if (line) {
        const str = line.translateToString(true).toLowerCase();
        if (str.includes(kw)) {
          inst.term.scrollToLine(i);
          suspendTerminal(activePort);
          updateXtermScrollPill(activePort);
          break;
        }
      }
    }
  }

  // ================= 7. 指令发送与控制交互 (日志流模式使用) =================
  function handleSendCommand() {
    const rawCmd = el.cmdInput.value.trim();
    if (!rawCmd) return;

    const isHex = !!(el.sendHexToggle && el.sendHexToggle.checked);
    if (isHex) {
      // 校验十六进制格式合法性 (允许 0x、空格、逗号、分号)
      const hexClean = rawCmd.replace(/0x/gi, '').replace(/[\s,;]/g, '');
      if (!/^[0-9a-fA-F]*$/.test(hexClean) || hexClean.length === 0) {
        showToast('输入的 HEX 格式无效，请输入 16 进制字符 (例如: 55 AA 01 02 或 0xA0 0x01)', 'warning');
        return;
      }
    }

    const targetPort = el.targetPortSelect.value;
    state.cmdHistory.push(rawCmd);
    state.historyIndex = state.cmdHistory.length;
    el.cmdInput.value = '';

    if (targetPort === 'ALL') {
      state.subscribedPorts.forEach(port => {
        sendWs({
          type: 'send_cmd',
          port_id: port,
          command: rawCmd,
          source: 'human_tx',
          is_hex: isHex,
        });
      });
    } else {
      sendWs({
        type: 'send_cmd',
        port_id: targetPort,
        command: rawCmd,
        source: 'human_tx',
        is_hex: isHex,
      });
    }
  }

  if (el.sendHexToggle) {
    el.sendHexToggle.checked = !!state.sendIsHex;
    el.sendHexToggle.addEventListener('change', () => {
      state.sendIsHex = el.sendHexToggle.checked;
      persistState();
    });
  }

  el.btnSend.addEventListener('click', handleSendCommand);

  el.cmdInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      handleSendCommand();
    } else if (e.key === 'ArrowUp') {
      if (state.historyIndex > 0) {
        state.historyIndex--;
        el.cmdInput.value = state.cmdHistory[state.historyIndex] || '';
      }
    } else if (e.key === 'ArrowDown') {
      if (state.historyIndex < state.cmdHistory.length - 1) {
        state.historyIndex++;
        el.cmdInput.value = state.cmdHistory[state.historyIndex] || '';
      } else {
        state.historyIndex = state.cmdHistory.length;
        el.cmdInput.value = '';
      }
    }
  });

  document.querySelectorAll('.preset-chip').forEach(chip => {
    chip.addEventListener('click', () => {
      el.cmdInput.value = chip.dataset.cmd;
      handleSendCommand();
    });
  });

  // xterm 终端悬停胶囊点击回到底部
  if (el.xtermScrollPill) {
    el.xtermScrollPill.addEventListener('click', () => {
      const target = el.xtermScrollPill.dataset.targetPort || 
        ((state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab);
      resumeTerminal(target);
    });
  }

  // 底部可选命令 / HEX 输入栏开关
  if (el.btnToggleDock && el.bottomDock) {
    el.btnToggleDock.addEventListener('click', () => {
      const hidden = el.bottomDock.classList.toggle('hidden');
      el.btnToggleDock.classList.toggle('active', !hidden);
      if (!hidden && el.cmdInput) {
        el.cmdInput.focus();
      }
      setTimeout(() => {
        applySplitLayout();
      }, 40);
    });
  }

  // xterm 底部快捷按键栏收起/展开切换
  if (el.btnToggleXtermBar && el.xtermBottomBar) {
    el.btnToggleXtermBar.addEventListener('click', () => {
      const isCollapsed = el.xtermBottomBar.classList.toggle('collapsed');
      el.btnToggleXtermBar.textContent = isCollapsed ? '展开' : '收起';
      setTimeout(() => {
        const target = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
        if (xtermInstances[target]) {
          try {
            xtermInstances[target].fitAddon.fit();
          } catch (e) {}
        }
      }, 60);
    });
  }

  if (el.autoScrollToggle) {
    el.autoScrollToggle.addEventListener('change', (e) => {
      state.autoScroll = e.target.checked;
      const activePort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
      if (state.autoScroll) {
        if (xtermInstances[activePort]) {
          resumeTerminal(activePort);
        }
      } else {
        if (xtermInstances[activePort]) {
          suspendTerminal(activePort);
        }
      }
    });
  }

  if (el.selectMaxLogs) {
    el.selectMaxLogs.value = String(state.maxLogs || 10000);
    el.selectMaxLogs.addEventListener('change', (e) => {
      const val = parseInt(e.target.value, 10) || 10000;
      state.maxLogs = val;
      // 同步更新所有活动 xterm 实例的滚动缓冲区深度
      Object.keys(xtermInstances).forEach(id => {
        if (xtermInstances[id] && xtermInstances[id].term) {
          xtermInstances[id].term.options.scrollback = val;
        }
      });
      // 裁剪当前内存日志缓存
      while (state.logs.length > state.maxLogs) {
        state.logs.shift();
      }
      persistState();
    });
  }

  if (el.btnClearLogs) {
    el.btnClearLogs.addEventListener('click', () => {
      const isGlobal = (state.activeTab === 'global');

      if (isGlobal) {
        // 1. 清空内存历史与 badge
        state.logs = [];
        if (el.globalBadge) el.globalBadge.textContent = '0';

        // 2. 清空全局 xterm 终端
        if (xtermInstances['global']) {
          xtermInstances['global'].term.clear();
          xtermInstances['global'].term.write('\x1b(B\x1b)B\x0f\x1b[0m');
          xtermInstances['global'].term.writeln('\x1b[1;36m⚡ [serialAI] 全局聚合终端已清空\x1b[0m\r\n');
        }

        // 3. 同步清空所有已开启端口的 xterm.js 终端屏幕与状态机并重置悬停暂存
        Object.keys(xtermInstances).forEach(id => {
          const inst = xtermInstances[id];
          if (inst && inst.term) {
            inst.term.clear();
            inst.term.write('\x1b(B\x1b)B\x0f\x1b[0m');
            inst.suspendedQueue = [];
            inst.suspendedLines = 0;
            resumeTerminal(id);
          }
        });

        // 4. 清空前端内存中的终端历史回放
        state.terminalBacklogs = {};

        // 5. 同步通知后端清空所有端口的终端回放缓存
        fetch('/api/ports/backlog/clear?port=ALL', { method: 'POST' }).catch(() => {});
      } else {
        const targetPort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;

        // 1. 从内存日志中清除该端口的日志记录
        state.logs = state.logs.filter(l => l.port_id !== targetPort);
        if (el.globalBadge) el.globalBadge.textContent = state.logs.length;

        // 2. 清空该端口对应的 xterm 终端屏幕、重置暂存并复位字符集
        const inst = xtermInstances[targetPort];
        if (inst && inst.term) {
          inst.term.clear();
          inst.term.write('\x1b(B\x1b)B\x0f\x1b[0m');
          inst.term.writeln(`\r\n\x1b[1;32m⚡ [serialAI] ${targetPort} 终端屏幕已清空\x1b[0m\r\n`);
          inst.suspendedQueue = [];
          inst.suspendedLines = 0;
          resumeTerminal(targetPort);
          inst.term.focus();
        }

        // 3. 清空该端口的前端历史回放
        if (state.terminalBacklogs) {
          state.terminalBacklogs[targetPort] = '';
        }

        // 4. 同步通知后端清空该端口的终端回放缓存
        fetch(`/api/ports/backlog/clear?port=${encodeURIComponent(targetPort)}`, { method: 'POST' }).catch(() => {});
      }
    });
  }

  const globalTabBtn = el.tabsContainer.querySelector('[data-tab-id="global"]');
  if (globalTabBtn) {
    globalTabBtn.addEventListener('click', () => setActiveTab('global'));
  }

  // ================= 6.5 当前窗口日志导出/下载 =================
  if (el.btnDownloadLogs) {
    el.btnDownloadLogs.addEventListener('click', handleDownloadLogs);
  }

  function handleDownloadLogs() {
    const activePort = (state.splitMode !== '1' && state.focusedPort) ? state.focusedPort : state.activeTab;
    downloadTerminalBuffer(activePort);
    showToast(`已导出 [${activePort}] 终端日志`, 'success');
  }

  // ================= 7. API 接口手册交互与在线测试 =================
  function initApiDocModal() {
    if (!el.btnOpenApiDoc || !el.apiDocModal) return;

    // 打开弹窗
    el.btnOpenApiDoc.addEventListener('click', () => {
      el.apiDocModal.classList.remove('hidden');
    });

    // 关闭弹窗
    if (el.btnCloseApiDocModal) {
      el.btnCloseApiDocModal.addEventListener('click', () => {
        el.apiDocModal.classList.add('hidden');
      });
    }
    if (el.btnDoneApiDocModal) {
      el.btnDoneApiDocModal.addEventListener('click', () => {
        el.apiDocModal.classList.add('hidden');
      });
    }
    el.apiDocModal.addEventListener('click', (e) => {
      if (e.target === el.apiDocModal) {
        el.apiDocModal.classList.add('hidden');
      }
    });

    // 选项卡切换
    const tabBtns = el.apiDocModal.querySelectorAll('.api-tab-btn');
    const tabContents = {
      rest: document.getElementById('tabContentRest'),
      ws: document.getElementById('tabContentWs'),
      dict: document.getElementById('tabContentDict'),
      agent: document.getElementById('tabContentAgent'),
    };

    tabBtns.forEach(btn => {
      btn.addEventListener('click', () => {
        tabBtns.forEach(b => b.classList.remove('active'));
        btn.classList.add('active');

        const tabKey = btn.dataset.tab;
        Object.keys(tabContents).forEach(k => {
          if (tabContents[k]) {
            tabContents[k].classList.toggle('active', k === tabKey);
          }
        });
      });
    });

    // cURL 复制按钮 (复用顶层 copyTextToClipboard)
    el.apiDocModal.querySelectorAll('.btn-copy-curl').forEach(btn => {
      btn.addEventListener('click', () => {
        let curlCmd = btn.dataset.curl;
        if (!curlCmd) return;
        // 动态将 127.0.0.1:8080 替换为用户当前实际访问的 host/origin，方便局域网直接复制调试
        const currentOrigin = window.location.origin || 'http://127.0.0.1:8080';
        curlCmd = curlCmd.replaceAll('http://127.0.0.1:8080', currentOrigin);

        copyTextToClipboard(curlCmd).then(() => {
          const originalText = btn.textContent;
          btn.textContent = '✅ 已复制';
          setTimeout(() => { btn.textContent = originalText; }, 1500);
        }).catch((err) => {
          console.warn('Copy failed:', err);
          prompt('请手动按 Ctrl+C 复制 cURL 命令:', curlCmd);
        });
      });
    });

    // 代码复制按钮 (Python 示例)
    const copyCode = (btnId, codeId) => {
      const btn = document.getElementById(btnId);
      const codeEl = document.getElementById(codeId);
      if (btn && codeEl) {
        btn.addEventListener('click', () => {
          copyTextToClipboard(codeEl.textContent).then(() => {
            const originalText = btn.textContent;
            btn.textContent = '✅ 已复制';
            setTimeout(() => { btn.textContent = originalText; }, 1500);
          }).catch((err) => {
            console.warn('Copy failed:', err);
            prompt('请手动按 Ctrl+C 复制代码:', codeEl.textContent);
          });
        });
      }
    };
    copyCode('btnCopyPyAgent', 'codePyAgent');
    copyCode('btnCopyPyRest', 'codePyRest');
    copyCode('btnCopyPyWs', 'codePyWs');

    // 一键拉取 AI 字典与 Schema 预览
    const btnFetchAiHelp = document.getElementById('btnFetchAiHelpSchema');
    const codeLiveSchema = document.getElementById('codeLiveSchema');
    const btnCopyAiHelpJson = document.getElementById('btnCopyAiHelpJson');

    if (btnFetchAiHelp && codeLiveSchema) {
      btnFetchAiHelp.addEventListener('click', async () => {
        const origText = btnFetchAiHelp.textContent;
        btnFetchAiHelp.textContent = '⏳ 获取中...';
        btnFetchAiHelp.disabled = true;
        try {
          const res = await fetch('/api/help');
          const data = await res.json();
          codeLiveSchema.textContent = JSON.stringify(data, null, 2);
          btnFetchAiHelp.textContent = '✅ 获取成功';
          setTimeout(() => { btnFetchAiHelp.textContent = origText; }, 1500);
        } catch (e) {
          codeLiveSchema.textContent = '// 获取失败: ' + e.message;
          btnFetchAiHelp.textContent = '❌ 获取失败';
          setTimeout(() => { btnFetchAiHelp.textContent = origText; }, 2000);
        } finally {
          btnFetchAiHelp.disabled = false;
        }
      });
    }

    if (btnCopyAiHelpJson && codeLiveSchema) {
      btnCopyAiHelpJson.addEventListener('click', () => {
        copyTextToClipboard(codeLiveSchema.textContent).then(() => {
          const origText = btnCopyAiHelpJson.textContent;
          btnCopyAiHelpJson.textContent = '✅ 已复制 JSON';
          setTimeout(() => { btnCopyAiHelpJson.textContent = origText; }, 1500);
        }).catch((err) => {
          console.warn('Copy failed:', err);
          prompt('请手动按 Ctrl+C 复制 JSON:', codeLiveSchema.textContent);
        });
      });
    }

    // 在线快速测试按钮
    el.apiDocModal.querySelectorAll('.btn-test-api').forEach(btn => {
      btn.addEventListener('click', async () => {
        const method = btn.dataset.method || 'GET';
        const endpoint = btn.dataset.endpoint;
        const payloadStr = btn.dataset.payload;
        const card = btn.closest('.api-card');
        if (!card) return;

        const outputWrap = card.querySelector('.api-test-output');
        const statusEl = card.querySelector('.test-status');
        const jsonViewEl = card.querySelector('.test-json-view code');

        if (!outputWrap || !jsonViewEl) return;

        const originalText = btn.textContent;
        btn.textContent = '⏳ 请求中...';
        btn.disabled = true;

        try {
          const options = { method };
          if (method === 'POST' && payloadStr) {
            options.headers = { 'Content-Type': 'application/json' };
            options.body = payloadStr;
          }

          const res = await fetch(endpoint, options);
          if (statusEl) statusEl.textContent = res.status;

          let data;
          try {
            data = await res.json();
          } catch (e) {
            data = await res.text();
          }

          jsonViewEl.textContent = typeof data === 'object' ? JSON.stringify(data, null, 2) : data;
          outputWrap.classList.remove('hidden');
        } catch (err) {
          if (statusEl) statusEl.textContent = 'Error';
          jsonViewEl.textContent = '请求异常: ' + err.message;
          outputWrap.classList.remove('hidden');
        } finally {
          btn.textContent = originalText;
          btn.disabled = false;
        }
      });
    });

    // 关闭测试结果框
    el.apiDocModal.querySelectorAll('.btn-close-test').forEach(btn => {
      btn.addEventListener('click', () => {
        const outputWrap = btn.closest('.api-test-output');
        if (outputWrap) outputWrap.classList.add('hidden');
      });
    });
  }

  // ================= 9. 自定义快捷指令模块 (右下角极速交互 & 管理弹窗) =================
  const QUICK_CMDS_STORAGE_KEY = 'serialAI_custom_quick_commands';

  const DEFAULT_QUICK_COMMANDS = [
    { id: 'qc_1', label: 'ps', cmd: 'ps', autoEnter: true, is_hex: false },
    { id: 'qc_2', label: 'top', cmd: 'top', autoEnter: true, is_hex: false },
    { id: 'qc_3', label: 'dmesg', cmd: 'dmesg | tail -n 25', autoEnter: true, is_hex: false },
    { id: 'qc_4', label: 'ifconfig', cmd: 'ifconfig', autoEnter: true, is_hex: false },
    { id: 'qc_5', label: 'free', cmd: 'free -m', autoEnter: true, is_hex: false },
    { id: 'qc_6', label: 'reboot', cmd: 'reboot', autoEnter: true, is_hex: false },
    { id: 'qc_7', label: 'HEX探测', cmd: '55 AA 01 00 00 A2', autoEnter: false, is_hex: true },
  ];

  const PRESET_TEMPLATES = [
    { label: 'ps', cmd: 'ps', autoEnter: true, is_hex: false },
    { label: 'top', cmd: 'top', autoEnter: true, is_hex: false },
    { label: 'dmesg', cmd: 'dmesg | tail -n 25', autoEnter: true, is_hex: false },
    { label: 'ifconfig', cmd: 'ifconfig', autoEnter: true, is_hex: false },
    { label: 'ip addr', cmd: 'ip addr', autoEnter: true, is_hex: false },
    { label: 'free -m', cmd: 'free -m', autoEnter: true, is_hex: false },
    { label: 'df -h', cmd: 'df -h', autoEnter: true, is_hex: false },
    { label: 'reboot', cmd: 'reboot', autoEnter: true, is_hex: false },
    { label: 'uname -a', cmd: 'uname -a', autoEnter: true, is_hex: false },
    { label: 'uptime', cmd: 'uptime', autoEnter: true, is_hex: false },
    { label: 'ls -la', cmd: 'ls -la', autoEnter: true, is_hex: false },
    { label: 'cpuinfo', cmd: 'cat /proc/cpuinfo', autoEnter: true, is_hex: false },
    { label: 'meminfo', cmd: 'cat /proc/meminfo', autoEnter: true, is_hex: false },
    { label: 'ping 127', cmd: 'ping 127.0.0.1 -c 3', autoEnter: true, is_hex: false },
    { label: 'help', cmd: 'help', autoEnter: true, is_hex: false },
    { label: 'version', cmd: 'version', autoEnter: true, is_hex: false },
    { label: 'HEX握手', cmd: '55 AA 01 00 00 A2', autoEnter: false, is_hex: true },
    { label: '继电器开', cmd: 'A0 01 01 A2', autoEnter: false, is_hex: true },
    { label: '继电器关', cmd: 'A0 01 00 A1', autoEnter: false, is_hex: true },
    { label: 'Modbus读', cmd: '01 03 00 00 00 02 C4 0B', autoEnter: false, is_hex: true },
  ];

  let editingQuickCmdId = null;

  function isAutoEnter(qc) {
    if (!qc) return true;
    if (qc.auto_enter !== undefined) return qc.auto_enter;
    if (qc.autoEnter !== undefined) return qc.autoEnter;
    return true;
  }

  function isHexCmd(qc) {
    if (!qc) return false;
    return !!(qc.is_hex || qc.isHex);
  }

  function loadQuickCommands() {
    try {
      const raw = localStorage.getItem(QUICK_CMDS_STORAGE_KEY);
      if (!raw) return [...DEFAULT_QUICK_COMMANDS];
      const parsed = JSON.parse(raw);
      if (Array.isArray(parsed) && parsed.length > 0) {
        return parsed;
      }
    } catch (e) {
      console.warn('Failed to load custom quick commands:', e);
    }
    return [...DEFAULT_QUICK_COMMANDS];
  }

  // 同步保存到浏览器 localStorage 与服务端本地 config.json 文件
  function saveQuickCommands() {
    try {
      localStorage.setItem(QUICK_CMDS_STORAGE_KEY, JSON.stringify(state.quickCommands));
    } catch (e) {
      console.warn('Failed to save custom quick commands to localStorage:', e);
    }

    // 实时持久化写入后端 config.json 文件
    fetch('/api/config/quick_commands', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(state.quickCommands),
    }).catch(err => {
      console.warn('Failed to sync quick commands to server config.json:', err);
    });
  }

  // 从服务端本地 config.json 读取并同步最新指令配置
  async function syncQuickCommandsFromServer() {
    try {
      const res = await fetch('/api/config/quick_commands');
      if (res.ok) {
        const serverCmds = await res.json();
        if (Array.isArray(serverCmds) && serverCmds.length > 0) {
          state.quickCommands = serverCmds;
          try {
            localStorage.setItem(QUICK_CMDS_STORAGE_KEY, JSON.stringify(state.quickCommands));
          } catch (e) {}
          renderQuickCommandsBar();
          if (el.quickCmdModal && !el.quickCmdModal.classList.contains('hidden')) {
            renderQuickCmdModal();
          }
        }
      }
    } catch (e) {
      console.warn('Failed to fetch quick commands from server config.json:', e);
    }
  }

  // 轻量级非阻塞 Toast 提示浮窗
  let toastTimer = null;
  function showToast(message, type = 'info') {
    let toast = document.getElementById('serialToast');
    if (!toast) {
      toast = document.createElement('div');
      toast.id = 'serialToast';
      toast.className = 'serial-toast';
      document.body.appendChild(toast);
    }
    toast.textContent = message;
    toast.className = `serial-toast show ${type}`;
    if (toastTimer) clearTimeout(toastTimer);
    const duration = (type === 'error' || type === 'warning') ? 4000 : 2200;
    toastTimer = setTimeout(() => {
      toast.classList.remove('show');
    }, duration);
  }

  // 获取当前活跃焦点串口
  function getActiveTargetPort() {
    if (state.splitMode !== '1' && state.focusedPort && state.focusedPort !== 'global') {
      return state.focusedPort;
    }
    if (state.activeTab && state.activeTab !== 'global') {
      return state.activeTab;
    }
    if (state.focusedPort && state.focusedPort !== 'global') {
      return state.focusedPort;
    }
    const sub = Array.from(state.subscribedPorts)[0];
    if (sub) return sub;
    const openPort = state.allPorts.find(p => p.is_open)?.port_name;
    return openPort || null;
  }

  // 触发快捷指令执行并直接发送到活跃终端
  function executeQuickCommand(cmdItem) {
    if (!cmdItem || !cmdItem.cmd) return;
    const targetPort = getActiveTargetPort();
    if (!targetPort) {
      showToast('⚠️ 未检测到已开启的串口连接，请先在顶部「会话管理」中勾选连接', 'warning');
      return;
    }

    const isHex = isHexCmd(cmdItem);
    if (isHex) {
      sendWs({
        type: 'send_cmd',
        port_id: targetPort,
        command: cmdItem.cmd,
        source: 'human_tx',
        is_hex: true,
      });
    } else {
      const textToSend = cmdItem.cmd + (isAutoEnter(cmdItem) ? '\r' : '');
      sendWs({
        type: 'send_raw',
        port_id: targetPort,
        data: textToSend,
      });
    }

    if (xtermInstances[targetPort]?.isSuspended) {
      resumeTerminal(targetPort);
    }

    if (xtermInstances[targetPort]) {
      xtermInstances[targetPort].term.focus();
    }

    showToast(`⚡ [${targetPort}] 已执行${isHex ? ' [HEX]' : ''}: ${cmdItem.label || cmdItem.cmd}`, 'success');
  }

  // 渲染底部快捷指令栏按钮
  function renderQuickCommandsBar() {
    const container = el.xtermQuickCmds;
    if (!container) return;

    container.innerHTML = '';
    if (!state.quickCommands || state.quickCommands.length === 0) {
      return;
    }

    state.quickCommands.forEach(qc => {
      const btn = document.createElement('button');
      const isHex = isHexCmd(qc);
      btn.className = `key-chip cmd-chip ${isHex ? 'key-chip-hex' : ''}`;
      btn.dataset.id = qc.id;
      btn.title = `快捷执行: ${qc.cmd} ${isHex ? '[HEX格式]' : (isAutoEnter(qc) ? '(含回车)' : '')}\n[右键点击] 可快速编辑或删除`;

      const dot = document.createElement('span');
      dot.className = 'cmd-dot';

      const label = document.createElement('span');
      label.className = 'cmd-label';
      label.textContent = qc.label || qc.cmd;

      btn.appendChild(dot);
      btn.appendChild(label);

      btn.addEventListener('click', (e) => {
        e.stopPropagation();
        executeQuickCommand(qc);
      });

      btn.addEventListener('contextmenu', (e) => {
        e.preventDefault();
        openQuickCmdModal(qc.id);
      });

      container.appendChild(btn);
    });
  }

  // 打开快捷指令管理弹窗
  function openQuickCmdModal(targetId = null) {
    if (!el.quickCmdModal) return;
    renderQuickCmdModal();
    if (targetId) {
      startEditQuickCmd(targetId);
    } else {
      cancelEditQuickCmd();
    }
    el.quickCmdModal.classList.remove('hidden');
  }

  function closeQuickCmdModal() {
    if (!el.quickCmdModal) return;
    el.quickCmdModal.classList.add('hidden');
    cancelEditQuickCmd();
  }

  function startEditQuickCmd(id) {
    const item = state.quickCommands.find(q => q.id === id);
    if (!item) return;

    editingQuickCmdId = id;
    if (el.qcInputLabel) el.qcInputLabel.value = item.label || '';
    if (el.qcInputCmd) el.qcInputCmd.value = item.cmd || '';
    if (el.qcInputAutoEnter) el.qcInputAutoEnter.checked = isAutoEnter(item);
    if (el.qcInputIsHex) el.qcInputIsHex.checked = isHexCmd(item);
    if (el.qcFormTitle) el.qcFormTitle.textContent = `编辑快捷指令 [${item.label || item.cmd}]`;
    if (el.btnSaveQuickCmd) el.btnSaveQuickCmd.textContent = '保存修改';
    if (el.btnCancelEditQuickCmd) el.btnCancelEditQuickCmd.classList.remove('hidden');
    if (el.qcInputLabel) el.qcInputLabel.focus();
  }

  function cancelEditQuickCmd() {
    editingQuickCmdId = null;
    if (el.qcInputLabel) el.qcInputLabel.value = '';
    if (el.qcInputCmd) el.qcInputCmd.value = '';
    if (el.qcInputAutoEnter) el.qcInputAutoEnter.checked = true;
    if (el.qcInputIsHex) el.qcInputIsHex.checked = false;
    if (el.qcFormTitle) el.qcFormTitle.textContent = '添加快捷指令';
    if (el.btnSaveQuickCmd) el.btnSaveQuickCmd.textContent = '添加指令';
    if (el.btnCancelEditQuickCmd) el.btnCancelEditQuickCmd.classList.add('hidden');
  }

  // 渲染管理弹窗内部内容
  function renderQuickCmdModal() {
    if (!el.quickCmdModal) return;

    // 渲染常用系统预设
    if (el.qcTemplateChips) {
      el.qcTemplateChips.innerHTML = '';
      PRESET_TEMPLATES.forEach(tmpl => {
        const chip = document.createElement('button');
        chip.className = `qc-template-btn ${tmpl.is_hex ? 'hex-tmpl' : ''}`;
        chip.title = `点击一键导入: ${tmpl.cmd} ${tmpl.is_hex ? '[HEX格式]' : ''}`;
        chip.textContent = `+ ${tmpl.label}${tmpl.is_hex ? ' (HEX)' : ''}`;
        chip.addEventListener('click', () => {
          const exists = state.quickCommands.some(q => q.cmd === tmpl.cmd && q.label === tmpl.label);
          if (exists) {
            showToast(`指令 ${tmpl.label} 已在列表中`, 'warning');
            return;
          }
          const newItem = {
            id: 'qc_' + Date.now() + '_' + Math.random().toString(36).substr(2, 4),
            label: tmpl.label,
            cmd: tmpl.cmd,
            autoEnter: tmpl.autoEnter,
            is_hex: !!tmpl.is_hex,
          };
          state.quickCommands.push(newItem);
          saveQuickCommands();
          renderQuickCommandsBar();
          renderQuickCmdModal();
          showToast(`已导入预设指令: ${tmpl.label}`, 'success');
        });
        el.qcTemplateChips.appendChild(chip);
      });
    }

    // 渲染指令列表表格
    if (el.qcCountDisplay) {
      el.qcCountDisplay.textContent = state.quickCommands.length;
    }

    if (el.qcTableBody) {
      el.qcTableBody.innerHTML = '';
      const list = state.quickCommands;

      if (!list || list.length === 0) {
        if (el.qcEmptyState) el.qcEmptyState.classList.remove('hidden');
      } else {
        if (el.qcEmptyState) el.qcEmptyState.classList.add('hidden');

        list.forEach((item, index) => {
          const tr = document.createElement('tr');
          const isHex = isHexCmd(item);

          // 按钮标签
          const tdLabel = document.createElement('td');
          const badge = document.createElement('span');
          badge.className = `qc-badge-tag ${isHex ? 'hex-badge' : ''}`;
          badge.textContent = item.label || item.cmd;
          tdLabel.appendChild(badge);

          // 执行命令
          const tdCmd = document.createElement('td');
          const code = document.createElement('code');
          code.className = 'qc-cmd-code';
          code.textContent = item.cmd;
          tdCmd.appendChild(code);

          // 类型 (文本 / HEX)
          const tdType = document.createElement('td');
          tdType.style.textAlign = 'center';
          const typePill = document.createElement('span');
          typePill.className = `qc-type-pill ${isHex ? 'hex' : 'text'}`;
          typePill.textContent = isHex ? 'HEX' : '文本';
          tdType.appendChild(typePill);

          // 自动回车
          const tdEnter = document.createElement('td');
          tdEnter.style.textAlign = 'center';
          const pill = document.createElement('span');
          pill.className = `qc-enter-pill ${isAutoEnter(item) ? 'active' : 'inactive'}`;
          pill.textContent = isAutoEnter(item) ? '↵ 回车' : '无回车';
          tdEnter.appendChild(pill);

          // 操作区
          const tdActions = document.createElement('td');
          tdActions.className = 'qc-actions-cell';

          // 试跑
          const btnRun = document.createElement('button');
          btnRun.className = 'qc-btn-op run';
          btnRun.title = '在当前活跃终端测试执行此指令';
          btnRun.textContent = '运行';
          btnRun.addEventListener('click', () => {
            executeQuickCommand(item);
          });

          // 编辑
          const btnEdit = document.createElement('button');
          btnEdit.className = 'qc-btn-op';
          btnEdit.title = '编辑此快捷指令';
          btnEdit.textContent = '编辑';
          btnEdit.addEventListener('click', () => {
            startEditQuickCmd(item.id);
          });

          // 上移
          const btnUp = document.createElement('button');
          btnUp.className = 'qc-btn-op';
          btnUp.title = '上移排序';
          btnUp.textContent = '↑';
          btnUp.disabled = index === 0;
          btnUp.addEventListener('click', () => {
            if (index > 0) {
              const tmp = state.quickCommands[index - 1];
              state.quickCommands[index - 1] = state.quickCommands[index];
              state.quickCommands[index] = tmp;
              saveQuickCommands();
              renderQuickCommandsBar();
              renderQuickCmdModal();
            }
          });

          // 下移
          const btnDown = document.createElement('button');
          btnDown.className = 'qc-btn-op';
          btnDown.title = '下移排序';
          btnDown.textContent = '↓';
          btnDown.disabled = index === list.length - 1;
          btnDown.addEventListener('click', () => {
            if (index < list.length - 1) {
              const tmp = state.quickCommands[index + 1];
              state.quickCommands[index + 1] = state.quickCommands[index];
              state.quickCommands[index] = tmp;
              saveQuickCommands();
              renderQuickCommandsBar();
              renderQuickCmdModal();
            }
          });

          // 删除
          const btnDel = document.createElement('button');
          btnDel.className = 'qc-btn-op del';
          btnDel.title = '删除此快捷指令';
          btnDel.textContent = '删除';
          btnDel.addEventListener('click', () => {
            state.quickCommands = state.quickCommands.filter(q => q.id !== item.id);
            if (editingQuickCmdId === item.id) {
              cancelEditQuickCmd();
            }
            saveQuickCommands();
            renderQuickCommandsBar();
            renderQuickCmdModal();
            showToast(`已删除快捷指令: ${item.label}`, 'info');
          });

          tdActions.appendChild(btnRun);
          tdActions.appendChild(btnEdit);
          tdActions.appendChild(btnUp);
          tdActions.appendChild(btnDown);
          tdActions.appendChild(btnDel);

          tr.appendChild(tdLabel);
          tr.appendChild(tdCmd);
          tr.appendChild(tdType);
          tr.appendChild(tdEnter);
          tr.appendChild(tdActions);

          el.qcTableBody.appendChild(tr);
        });
      }
    }
  }

  // 初始化快捷指令事件监听
  function initQuickCommands() {
    state.quickCommands = loadQuickCommands();
    renderQuickCommandsBar();
    syncQuickCommandsFromServer();

    if (el.btnManageQuickCmds) {
      el.btnManageQuickCmds.addEventListener('click', () => {
        openQuickCmdModal();
      });
    }

    if (el.btnCloseQuickCmdModal) {
      el.btnCloseQuickCmdModal.addEventListener('click', closeQuickCmdModal);
    }

    if (el.btnDoneQuickCmdModal) {
      el.btnDoneQuickCmdModal.addEventListener('click', closeQuickCmdModal);
    }

    if (el.quickCmdModal) {
      el.quickCmdModal.addEventListener('click', (e) => {
        if (e.target === el.quickCmdModal) closeQuickCmdModal();
      });
    }

    if (el.btnCancelEditQuickCmd) {
      el.btnCancelEditQuickCmd.addEventListener('click', cancelEditQuickCmd);
    }

    if (el.btnSaveQuickCmd) {
      el.btnSaveQuickCmd.addEventListener('click', () => {
        const cmdVal = (el.qcInputCmd?.value || '').trim();
        if (!cmdVal) {
          showToast('请输入要执行的命令内容', 'warning');
          if (el.qcInputCmd) el.qcInputCmd.focus();
          return;
        }

        const isHexVal = el.qcInputIsHex ? el.qcInputIsHex.checked : false;
        if (isHexVal) {
          const hexClean = cmdVal.replace(/0x/gi, '').replace(/[\s,;]/g, '');
          if (!/^[0-9a-fA-F]*$/.test(hexClean) || hexClean.length === 0) {
            showToast('HEX 格式无效，请输入 16 进制字符（如 55 AA 01 02）', 'warning');
            if (el.qcInputCmd) el.qcInputCmd.focus();
            return;
          }
        }

        const labelVal = (el.qcInputLabel?.value || '').trim() || cmdVal;
        const autoEnterVal = el.qcInputAutoEnter ? el.qcInputAutoEnter.checked : true;

        if (editingQuickCmdId) {
          const target = state.quickCommands.find(q => q.id === editingQuickCmdId);
          if (target) {
            target.label = labelVal;
            target.cmd = cmdVal;
            target.autoEnter = autoEnterVal;
            target.is_hex = isHexVal;
          }
          showToast(`已更新快捷指令: ${labelVal}`, 'success');
          cancelEditQuickCmd();
        } else {
          const newItem = {
            id: 'qc_' + Date.now() + '_' + Math.random().toString(36).substr(2, 4),
            label: labelVal,
            cmd: cmdVal,
            autoEnter: autoEnterVal,
            is_hex: isHexVal,
          };
          state.quickCommands.push(newItem);
          showToast(`已添加快捷指令: ${labelVal}`, 'success');
          if (el.qcInputCmd) el.qcInputCmd.value = '';
          if (el.qcInputLabel) el.qcInputLabel.value = '';
          if (el.qcInputIsHex) el.qcInputIsHex.checked = false;
          if (el.qcInputLabel) el.qcInputLabel.focus();
        }

        saveQuickCommands();
        renderQuickCommandsBar();
        renderQuickCmdModal();
      });
    }

    // 回车键快捷保存
    if (el.qcInputCmd) {
      el.qcInputCmd.addEventListener('keydown', (e) => {
        if (e.key === 'Enter') {
          el.btnSaveQuickCmd?.click();
        }
      });
    }

    if (el.btnResetQuickCmds) {
      el.btnResetQuickCmds.addEventListener('click', async () => {
        const ok = await showConfirmDialog('恢复默认预设', '确认恢复默认快捷指令吗？这将覆盖所有自定义指令。', '恢复默认');
        if (ok) {
          state.quickCommands = [...DEFAULT_QUICK_COMMANDS];
          saveQuickCommands();
          cancelEditQuickCmd();
          renderQuickCommandsBar();
          renderQuickCmdModal();
          showToast('已恢复默认预设快捷指令', 'info');
        }
      });
    }
  }

  initApiDocModal();
  initQuickCommands();
  initWebSocket();
})();
