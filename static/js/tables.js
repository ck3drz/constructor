/* Страница таблиц: основные маршруты, участки пути, привязка светофоров.
   Данные читаются и сохраняются через REST API, правки идут в схему. */
(function () {
  'use strict';

  const $ = function (sel) { return document.querySelector(sel); };

  const ASPECT_LABELS = {
    green: 'Один зелёный',
    yellow_blink: 'Жёлтый мигающий',
    yellow: 'Один жёлтый',
    two_yellow_blink: 'Два жёлтых, верхний мигающий',
    two_yellow: 'Два жёлтых',
    red: 'Один красный',
    lunar: 'Один лунно-белый',
    lunar_blink: 'Лунно-белый мигающий (пригласительный)',
    blue: 'Один синий',
    green_blink: 'Зелёный мигающий',
    green_yellow: 'Зелёный и жёлтый',
    off: 'Погашен',
  };
  const PURPOSE_LABELS = {
    'входной': 'Входной', 'выходной': 'Выходной', 'маршрутный': 'Маршрутный',
    'проходной': 'Проходной', 'прикрытия': 'Прикрытия',
    'заградительный': 'Заградительный', 'предупредительный': 'Предупредительный',
    'повторительный': 'Повторительный', 'локомотивный': 'Локомотивный',
    'маневровый': 'Маневровый', 'горочный': 'Горочный',
    'въездной': 'Въездной (выездной)', 'технологический': 'Технологический',
  };

  const state = {
    schemeId: window.SCHEME_ID,
    scheme: window.SCHEME_RECORD,
    report: window.REPORT,
    dirty: false,
  };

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

  function toast(message, options) {
    options = options || {};
    const node = $('#toast');
    if (!node) return;
    node.textContent = message;
    node.classList.remove('show', 'error', 'ok', 'warn');
    if (options.type) node.classList.add(options.type);
    node.classList.add('show');
    clearTimeout(toast._t);
    toast._t = setTimeout(function () { node.classList.remove('show'); },
      options.type === 'error' ? 5000 : 2600);
  }

  function markDirty(flag) {
    state.dirty = flag;
    const node = $('#tables-state');
    node.textContent = flag ? 'есть несохранённые изменения' : 'сохранено';
    node.classList.toggle('dirty', flag);
    if (flag) scheduleAutosave();
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function select(options, value, onChange) {
    const node = document.createElement('select');
    Object.keys(options).forEach(function (key) {
      const option = document.createElement('option');
      option.value = key;
      option.textContent = options[key];
      node.appendChild(option);
    });
    node.value = value;
    node.addEventListener('change', function () { onChange(node.value); });
    return node;
  }

  function input(value, onChange, size, focusKey) {
    const node = document.createElement('input');
    node.type = 'text';
    node.value = value === undefined || value === null ? '' : value;
    if (size) node.size = size;
    if (focusKey) node.dataset.fk = focusKey;
    node.addEventListener('input', function () { onChange(node.value); });
    return node;
  }

  function signals() {
    return (state.scheme.elements || []).filter(function (item) {
      return item.type === 'signal';
    });
  }

  // ------------------------------------------------------------------ секции

  function section(title, hint) {
    const wrap = el('section', 'tables-section');
    const head = el('div', 'tables-head');
    head.appendChild(el('h2', null, title));
    if (hint) head.appendChild(el('p', 'muted', hint));
    wrap.appendChild(head);
    return wrap;
  }

  function table(headers) {
    const node = el('table', 'grid-table');
    const thead = el('thead');
    const row = el('tr');
    headers.forEach(function (item) {
      row.appendChild(el('th', null, item));
    });
    thead.appendChild(row);
    node.appendChild(thead);
    const tbody = el('tbody');
    node.appendChild(tbody);
    return { node: node, body: tbody };
  }

  function textCell(value, className) {
    return el('td', className || null,
      value === undefined || value === null ? '' : value);
  }

  function cellInput(value, onChange, size) {
    const td = el('td');
    td.appendChild(input(value, onChange, size));
    return td;
  }

  function cellSelect(options, value, onChange) {
    const td = el('td');
    td.appendChild(select(options, value, onChange));
    return td;
  }

  // ------------------------------------------------------------- маршруты

  function renderRoutes(host) {
    const wrap = section('Таблица основных маршрутов',
      'Для каждого маршрута показано состояние всех стрелок («+» — плюсовое, '
      + '«−» — минусовое, пусто — стрелка в маршрут не входит) и всех участков '
      + 'пути (в клетке — номер участка по порядку движения). '
      + 'Номер, наименование и положения стрелок правятся прямо в таблице.');
    window.Rail.renderDependencyTable(wrap, state.report.dependencyTable, {
      scheme: state.scheme,
      editable: true,
      onChange: function (value, options) {
        markDirty(true);
        if (options && options.immediate) scheduleStructure();
      },
    });
    host.appendChild(wrap);
  }

  function addRoute() {
    const first = signals()[0];
    state.scheme.routes = state.scheme.routes || [];
    state.scheme.routes.push({
      id: Math.random().toString(36).slice(2, 12),
      number: String(state.scheme.routes.length + 1),
      name: 'Новый маршрут',
      kind: 'train',
      type: 'receive',
      signal: first ? first.id : '',
      signalLabel: first ? String(first.label || '') : '',
      aspect: 'green',
      direction: 'odd',
      fromTrack: '', toTrack: '', toSignal: '',
      switches: [], sections: [], hostile: [], note: '', auto: false,
      path: [], length: 0,
    });
    markDirty(true);
    syncStructure();
  }

  // ------------------------------------------------------ участки пути

  function renderSections(host) {
    const wrap = section('Ведомость участков пути (рельсовых цепей)',
      'Путь разбит на участки изолирующими стыками, стрелками и светофорами. '
      + 'Имя участка можно изменить — оно сохранится в схеме.');
    const rows = state.report.sections || [];
    if (!rows.length) {
      wrap.appendChild(el('p', 'muted', 'Участки не найдены.'));
      host.appendChild(wrap);
      return;
    }
    const grid = table(['Участок', 'Путь', 'Границы (клетки)', 'Длина, кл.',
      'Стрелки', 'Светофоры', 'Маршруты']);
    rows.forEach(function (row) {
      const tr = el('tr');
      const nameCell = el('td');
      const nameInput = input(row.name, function (value) {
        state.scheme.sectionNames = state.scheme.sectionNames || {};
        const trimmed = value.trim();
        if (trimmed) state.scheme.sectionNames[row.id] = trimmed;
        else delete state.scheme.sectionNames[row.id];
        markDirty(true);
      }, 8, 'section:' + row.id + ':name');
      nameInput.addEventListener('change', function () { scheduleStructure(); });
      nameCell.appendChild(nameInput);
      if (row.manual) nameCell.title = 'Имя задано вручную';
      tr.appendChild(nameCell);

      tr.appendChild(textCell(row.track));
      tr.appendChild(textCell(row.bounds, 'muted'));
      tr.appendChild(textCell(String(row.length)));
      tr.appendChild(textCell(row.switches, 'muted'));
      tr.appendChild(textCell(row.signals, 'muted'));
      tr.appendChild(textCell((row.routes || []).join(', ') || '—', 'muted'));
      grid.body.appendChild(tr);
    });
    wrap.appendChild(grid.node);
    host.appendChild(wrap);
  }

  // ------------------------------------------------------ привязка светофоров

  function renderBindings(host) {
    const wrap = section('Привязка светофоров к путям',
      'Путь определяется по геометрии (светофор стоит на пути). Если заполнить '
      + 'поле «Путь» вручную, оно имеет приоритет.');
    const grid = table(['Литер', 'Назначение', 'Тип', 'Путь', 'Как определён',
      'Разрешает', 'Показание', 'Маршрутов', 'Координаты']);
    (state.report.bindings || []).forEach(function (row) {
      const signal = signals().find(function (item) { return item.id === row.id; });
      if (!signal) return;
      const tr = el('tr');
      tr.appendChild(textCell(row.label, 'strong'));
      tr.appendChild(cellSelect(PURPOSE_LABELS, signal.purpose || 'выходной',
        function (value) { signal.purpose = value; markDirty(true); scheduleStructure(); }));
      tr.appendChild(textCell(row.kind));
      const trackCell = el('td');
      trackCell.appendChild(input(signal.track || '', function (value) {
        signal.track = value; markDirty(true); scheduleStructure();
      }, 6));
      if (!signal.track) trackCell.title = 'Определяется по геометрии';
      tr.appendChild(trackCell);
      tr.appendChild(textCell(signal.track ? 'вручную' : 'по геометрии', 'muted'));
      tr.appendChild(cellSelect({ left: 'Влево ←', right: 'Вправо →' },
        signal.face || 'left', function (value) {
          signal.face = value; markDirty(true); scheduleStructure();
        }));
      tr.appendChild(cellSelect(ASPECT_LABELS, signal.aspect || 'green', function (value) {
        signal.aspect = value; markDirty(true);
      }));
      tr.appendChild(textCell(String(row.routeCount)));
      tr.appendChild(textCell(row.x + '; ' + row.y, 'muted'));
      grid.body.appendChild(tr);
    });
    wrap.appendChild(grid.node);
    host.appendChild(wrap);
  }

  // -------------------------------------------------------------- враждебность

  const HOSTILITY_CHUNK = 100;

  function renderHostility(host) {
    const wrap = section('Взаимно враждебные маршруты',
      'Такие маршруты нельзя установить одновременно.');
    const rows = state.report.hostility || [];
    if (!rows.length) {
      wrap.appendChild(el('p', 'muted', 'Враждебных маршрутов нет.'));
      host.appendChild(wrap);
      return;
    }
    const grid = table(['Маршрут', 'Название', 'Враждебен', 'Название', 'Причина']);
    const note = el('p', 'hint-row hidden');
    const controls = el('div', 'btn-row hidden');
    let shown = 0;

    const updateMore = function () {
      controls.textContent = '';
      if (shown < rows.length) {
        note.textContent = 'Показано ' + shown + ' из ' + rows.length + ' пар.';
        note.classList.remove('hidden');
        if (rows.length - shown > HOSTILITY_CHUNK) {
          const next = el('button', null,
            'Показать ещё ' + Math.min(HOSTILITY_CHUNK, rows.length - shown));
          next.type = 'button';
          next.addEventListener('click', function () { appendChunk(HOSTILITY_CHUNK); });
          controls.appendChild(next);
        }
        const all = el('button', null, 'Показать все (' + rows.length + ')');
        all.type = 'button';
        all.addEventListener('click', function () { appendChunk(rows.length - shown); });
        controls.appendChild(all);
        controls.classList.remove('hidden');
      } else if (rows.length > HOSTILITY_CHUNK) {
        note.textContent = 'Показаны все ' + rows.length + ' пар.';
        note.classList.remove('hidden');
        controls.classList.add('hidden');
      } else {
        note.classList.add('hidden');
        controls.classList.add('hidden');
      }
    };

    const appendChunk = function (count) {
      const end = Math.min(rows.length, shown + count);
      if (end <= shown) return;
      const fragment = document.createDocumentFragment();
      for (let i = shown; i < end; i += 1) {
        const row = rows[i];
        const tr = el('tr');
        tr.appendChild(textCell(row.a, 'strong'));
        tr.appendChild(textCell(row.aName));
        tr.appendChild(textCell(row.b, 'strong'));
        tr.appendChild(textCell(row.bName));
        tr.appendChild(textCell(row.reason, 'muted'));
        fragment.appendChild(tr);
      }
      shown = end;
      grid.body.appendChild(fragment);
      updateMore();
    };

    wrap.appendChild(grid.node);
    wrap.appendChild(note);
    wrap.appendChild(controls);
    appendChunk(HOSTILITY_CHUNK);
    host.appendChild(wrap);
  }

  // ------------------------------------------------------------------ сводка

  function renderSummary(host) {
    const summary = state.report.routeSummary || {};
    const wrap = section('Сводка');
    const grid = el('div', 'stat-grid');
    [
      ['Всего маршрутов', summary.total || 0],
      ['Поездных', summary.train || 0],
      ['Маневровых', summary.shunting || 0],
      ['Враждебных пар', summary.hostilePairs || 0],
      ['Стрелок в маршрутах', summary.switchesInRoutes || 0],
      ['Участков пути', summary.sections || 0],
    ].forEach(function (pair) {
      const stat = el('div', 'stat');
      stat.appendChild(el('b', null, String(pair[1])));
      stat.appendChild(el('span', null, pair[0]));
      grid.appendChild(stat);
    });
    wrap.appendChild(grid);
    host.appendChild(wrap);
  }

  function renderIssues(host) {
    const issues = state.report.issues || [];
    const wrap = section('Замечания по логической модели');
    if (!issues.length) {
      wrap.appendChild(el('p', 'muted', 'Замечаний нет.'));
      host.appendChild(wrap);
      return;
    }
    issues.forEach(function (issue) {
      const node = el('div', 'issue issue-' + issue.level, issue.message);
      if (issue.ids && issue.ids.length) {
        const link = el('a', 'issue-link', 'Показать в редакторе');
        link.href = '/editor/' + state.schemeId;
        node.appendChild(document.createTextNode(' '));
        node.appendChild(link);
      }
      wrap.appendChild(node);
    });
    host.appendChild(wrap);
  }

  // ------------------------------------------------------------------ рендер

  function renderAll() {
    const root = $('#tables-root');
    const active = document.activeElement;
    const focusKey = active && active.dataset ? active.dataset.fk : null;
    const caret = focusKey && typeof active.selectionStart === 'number'
      ? active.selectionStart : null;
    const scrollX = window.scrollX;
    const scrollY = window.scrollY;
    const oldWrap = root.querySelector('.dep-wrap');
    const depScroll = oldWrap ? oldWrap.scrollLeft : 0;

    root.textContent = '';
    renderSummary(root);
    renderRoutes(root);
    renderSections(root);
    renderBindings(root);
    renderHostility(root);
    renderIssues(root);

    if (focusKey) {
      const next = root.querySelector('[data-fk="' + focusKey + '"]');
      if (next) {
        next.focus();
        if (caret !== null && typeof next.setSelectionRange === 'function') {
          try { next.setSelectionRange(caret, caret); } catch (error) { /* ignore */ }
        }
      }
    }
    const newWrap = root.querySelector('.dep-wrap');
    if (newWrap && depScroll) newWrap.scrollLeft = depScroll;
    window.scrollTo(scrollX, scrollY);
  }

  function debounce(fn, ms) {
    let timer = null;
    return function () {
      clearTimeout(timer);
      timer = setTimeout(fn, ms);
    };
  }

  const scheduleStructure = debounce(function () { syncStructure(); }, 900);

  const scheduleAutosave = debounce(function () {
    if (!state.dirty) return;
    save(true);
  }, 3000);

  async function syncStructure() {
    try {
      const refreshed = await api('/api/routes/refresh', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.scheme.routes = refreshed.routes;
      state.report = await api('/api/report', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      renderAll();
      return true;
    } catch (error) {
      toast('Не удалось пересчитать таблицы: ' + error.message, { type: 'error' });
      return false;
    }
  }

  async function save(silent) {
    try {
      const record = await api('/api/schemes/' + state.schemeId, {
        method: 'PUT',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.scheme = record.scheme;
      markDirty(false);
      if (!silent) toast('Сохранено', { type: 'ok' });
    } catch (error) {
      if (silent) console.warn('Автосохранение не удалось:', error);
      toast('Ошибка сохранения: ' + error.message, { type: 'error' });
    }
  }

  async function rebuild() {
    if (!window.confirm('Заново построить маршруты по геометрии схемы?\n'
      + 'Ручные маршруты и номера сохранятся.')) return;
    try {
      const data = await api('/api/routes/build', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme, keepManual: true }),
      });
      state.scheme.routes = data.routes;
      state.report = await api('/api/report', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      renderAll();
      markDirty(true);
      toast('Собрано маршрутов: ' + data.routes.length
        + (data.stats.dropped ? ', отброшено вариантов: ' + data.stats.dropped : ''),
        { type: 'ok' });
    } catch (error) {
      toast(error.message, { type: 'error' });
    }
  }

  async function refresh() {
    const ok = await syncStructure();
    if (!ok) return;
    markDirty(true);
    toast('Враждебность пересчитана', { type: 'ok' });
  }

  function bind() {
    $('#btn-save').addEventListener('click', function () { save(); });
    $('#btn-rebuild').addEventListener('click', rebuild);
    $('#btn-refresh').addEventListener('click', refresh);
    $('#btn-add-route').addEventListener('click', addRoute);
    window.addEventListener('keydown', function (event) {
      if ((event.ctrlKey || event.metaKey) && event.key.toLowerCase() === 's') {
        event.preventDefault();
        save();
      }
    });
    window.addEventListener('beforeunload', function (event) {
      if (!state.dirty) return undefined;
      event.preventDefault();
      event.returnValue = '';
      return '';
    });
  }

  document.addEventListener('DOMContentLoaded', function () {
    bind();
    renderAll();
    markDirty(false);
  });
}());
