/* Диалог настроек MCP: HTTP-транспорт /mcp и конфиг локального stdio-сервера. */
(function () {
  'use strict';

  function byId(id) { return document.getElementById(id); }

  let returnFocus = null;
  let current = null;
  let busy = false;

  async function api(url, options) {
    const response = await fetch(url, Object.assign({
      headers: { 'Content-Type': 'application/json' },
    }, options || {}));
    const text = await response.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
    if (!response.ok) {
      throw new Error((data && data.error) || ('Ошибка запроса: ' + response.status));
    }
    return data;
  }

  function setError(message) {
    const node = byId('mcp-settings-error');
    if (!node) return;
    if (!message) {
      node.classList.add('hidden');
      node.textContent = '';
      return;
    }
    node.textContent = message;
    node.classList.remove('hidden');
  }

  function stdioConfig(settings) {
    const binary = settings.mcpBinary || 'station-scheme-mcp';
    const args = ['--db', settings.dbPath || 'schemes.db'];
    return JSON.stringify({
      mcpServers: {
        'station-scheme': { command: binary, args: args },
      },
    }, null, 2);
  }

  function httpConfig(settings) {
    return JSON.stringify({
      mcpServers: {
        'station-scheme-http': {
          type: 'http',
          url: settings.url,
          headers: { Authorization: 'Bearer ' + settings.token },
        },
      },
    }, null, 2);
  }

  function render(settings) {
    current = settings;
    const enabled = byId('mcp-enabled');
    if (enabled) enabled.checked = !!settings.enabled;
    const url = byId('mcp-url');
    if (url) url.value = settings.url || '';
    const token = byId('mcp-token');
    if (token) token.value = settings.token || '';
    const allowWrite = byId('mcp-allow-write');
    if (allowWrite) allowWrite.checked = !!settings.allowWrite;
    const mode = byId('mcp-mode');
    if (mode) {
      mode.textContent = settings.allowWrite ? 'чтение и запись' : 'только чтение';
      mode.classList.toggle('mcp-warn', !!settings.allowWrite);
    }
    const stdio = byId('mcp-stdio-config');
    if (stdio) stdio.textContent = stdioConfig(settings);
    const status = byId('mcp-status');
    if (status) {
      const accessMode = settings.allowWrite ? 'чтение и запись' : 'только чтение';
      if (settings.enabled) {
        status.textContent = 'HTTP-сервер включён: ' + settings.url + ' (' + accessMode + ').';
        status.classList.add('on');
      } else {
        status.textContent = 'HTTP-сервер выключен. Включите переключатель, чтобы '
          + 'внешний MCP-клиент мог подключаться по адресу ' + settings.url + '.';
        status.classList.remove('on');
      }
    }
    const hint = byId('mcp-port-hint');
    if (hint) {
      const preferred = settings.preferredPort;
      const portNote = preferred && preferred !== settings.port
        ? ' Текущий порт ' + settings.port + ' при следующем запуске будет заменён на '
          + preferred + ' (если он свободен).'
        : '';
      hint.textContent = 'Порт может меняться при перезапуске; при включённом HTTP-сервере '
        + 'приложение старается занять постоянный порт.' + portNote;
    }
    const note = byId('mcp-binary-note');
    if (note) {
      if (settings.mcpBinary) {
        note.textContent = 'Бинарник: ' + settings.mcpBinary;
        note.classList.remove('mcp-warn');
      } else {
        note.textContent = 'Бинарник station-scheme-mcp не найден рядом с сервером — '
          + 'укажите путь в конфиге вручную.';
        note.classList.add('mcp-warn');
      }
    }
  }

  async function loadSettings() {
    setError('');
    try {
      const settings = await api('/api/settings/mcp');
      render(settings);
      return settings;
    } catch (error) {
      setError('Не удалось загрузить настройки MCP: ' + error.message);
      return null;
    }
  }

  async function toggleEnabled(value) {
    if (busy) return;
    busy = true;
    setError('');
    try {
      const settings = await api('/api/settings/mcp', {
        method: 'PUT',
        body: JSON.stringify({ enabled: value }),
      });
      render(settings);
    } catch (error) {
      const checkbox = byId('mcp-enabled');
      if (checkbox) checkbox.checked = !value;
      setError('Не удалось сохранить настройку: ' + error.message);
    } finally {
      busy = false;
    }
  }

  async function setAllowWrite(value) {
    if (busy) return;
    if (value && !window.confirm('Разрешить ИИ изменять схемы?\n'
      + 'Инструменты записи смогут создавать новые схемы и перезаписывать '
      + 'существующие в базе приложения. По умолчанию они работают в режиме '
      + 'прогноза (dryRun=true).')) {
      const checkbox = byId('mcp-allow-write');
      if (checkbox) checkbox.checked = false;
      return;
    }
    busy = true;
    setError('');
    try {
      const settings = await api('/api/settings/mcp', {
        method: 'PUT',
        body: JSON.stringify({ allowWrite: value }),
      });
      render(settings);
    } catch (error) {
      const checkbox = byId('mcp-allow-write');
      if (checkbox) checkbox.checked = !value;
      setError('Не удалось сохранить настройку: ' + error.message);
    } finally {
      busy = false;
    }
  }

  async function rotateToken() {
    if (busy) return;
    if (!window.confirm('Сбросить токен? Подключённые по HTTP клиенты перестанут '
      + 'работать, пока в них не будет указан новый токен.')) return;
    busy = true;
    setError('');
    try {
      const settings = await api('/api/settings/mcp/rotate-token', { method: 'POST' });
      render(settings);
    } catch (error) {
      setError('Не удалось сбросить токен: ' + error.message);
    } finally {
      busy = false;
    }
  }

  function fallbackCopy(text) {
    const area = document.createElement('textarea');
    area.value = text;
    area.setAttribute('readonly', '');
    area.style.position = 'fixed';
    area.style.opacity = '0';
    document.body.appendChild(area);
    area.select();
    let ok = false;
    try { ok = document.execCommand('copy'); } catch (e) { ok = false; }
    document.body.removeChild(area);
    return ok;
  }

  async function copyText(text, button) {
    if (!text) return;
    let ok = false;
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
        ok = true;
      }
    } catch (e) { ok = false; }
    if (!ok) ok = fallbackCopy(text);
    if (ok && button) {
      const original = button.textContent;
      button.textContent = 'Скопировано';
      setTimeout(function () { button.textContent = original; }, 1500);
    } else if (!ok) {
      setError('Не удалось скопировать — выделите текст вручную.');
    }
  }

  const CHECK_PROMPT = 'Проверь путевую схему железнодорожной станции с помощью '
    + 'MCP-сервера StationScheme: сначала вызови list_schemes, затем check_scheme '
    + 'для выбранной схемы. Разбери ошибки, предупреждения и враждебные маршруты; '
    + 'для деталей используй get_route и get_sections. Данные не изменяй.';

  function trapKeydown(event) {
    if (event.key === 'Escape') {
      event.preventDefault();
      close();
      return;
    }
    if (event.key !== 'Tab') return;
    const dialog = byId('mcp-settings-dialog');
    if (!dialog) return;
    const focusable = Array.prototype.slice.call(dialog.querySelectorAll(
      'button:not([disabled]), input:not([disabled]), select:not([disabled]), '
      + 'textarea:not([disabled]), [tabindex="0"]'
    )).filter(function (node) { return node.offsetParent !== null; });
    if (!focusable.length) return;
    const first = focusable[0];
    const last = focusable[focusable.length - 1];
    if (event.shiftKey && document.activeElement === first) {
      event.preventDefault();
      last.focus();
    } else if (!event.shiftKey && document.activeElement === last) {
      event.preventDefault();
      first.focus();
    }
  }

  async function open() {
    const dialog = byId('mcp-settings-dialog');
    if (!dialog) return;
    returnFocus = document.activeElement;
    setError('');
    dialog.classList.remove('hidden');
    dialog.addEventListener('keydown', trapKeydown);
    await loadSettings();
    const focusTarget = dialog.querySelector('.modal-head button');
    if (focusTarget) focusTarget.focus();
  }

  function close() {
    const dialog = byId('mcp-settings-dialog');
    if (!dialog) return;
    dialog.classList.add('hidden');
    dialog.removeEventListener('keydown', trapKeydown);
    if (returnFocus && typeof returnFocus.focus === 'function') returnFocus.focus();
    returnFocus = null;
  }

  function init() {
    const dialog = byId('mcp-settings-dialog');
    if (!dialog) return;
    dialog.addEventListener('click', function (event) {
      if (event.target === dialog) close();
    });
    const closeBtn = byId('mcp-settings-close');
    if (closeBtn) closeBtn.addEventListener('click', close);
    const enabled = byId('mcp-enabled');
    if (enabled) enabled.addEventListener('change', function () { toggleEnabled(this.checked); });
    const allowWrite = byId('mcp-allow-write');
    if (allowWrite) allowWrite.addEventListener('change', function () { setAllowWrite(this.checked); });
    const rotate = byId('mcp-rotate-token');
    if (rotate) rotate.addEventListener('click', rotateToken);
    const copyHttp = byId('mcp-copy-http');
    if (copyHttp) copyHttp.addEventListener('click', function () {
      if (current) copyText(httpConfig(current), copyHttp);
    });
    const copyStdio = byId('mcp-copy-stdio');
    if (copyStdio) copyStdio.addEventListener('click', function () {
      if (current) copyText(stdioConfig(current), copyStdio);
    });
    const copyPrompt = byId('mcp-copy-prompt');
    if (copyPrompt) copyPrompt.addEventListener('click', function () {
      copyText(CHECK_PROMPT, copyPrompt);
    });
    Array.prototype.forEach.call(dialog.querySelectorAll('[data-copy-field]'), function (button) {
      button.addEventListener('click', function () {
        const field = byId(button.dataset.copyField);
        if (field && field.value) copyText(field.value, button);
      });
    });
    document.addEventListener('click', function (event) {
      const trigger = event.target && event.target.closest
        ? event.target.closest('[data-open-mcp-settings]') : null;
      if (trigger) {
        event.preventDefault();
        open();
      }
    });
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }

  window.McpSettings = { open: open, close: close, reload: loadSettings };
}());
