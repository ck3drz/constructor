/* Редактор путевой схемы: состояние, отрисовка, привязки, панели, экспорт. */
(function () {
  'use strict';

  const Rail = window.Rail;
  const SVG_NS = 'http://www.w3.org/2000/svg';

  const CANVAS_THEMES = {
    light: {
      gridMinor: '#f2f5f9',
      gridMajor: '#e6ecf3',
      select: '#1f6feb',
      marqueeFill: 'rgba(31,111,235,.08)',
      portBusy: '#94a3b8',
      portFree: '#1f9d55',
      portOutline: '#ffffff',
      sectionActive: '#0f9d58',
      sectionIdle: '#7f93a8',
      sectionBound: '#c0392b',
      sectionLabel: '#5b6b7c',
      route: '#e0245e',
      routeMinusFill: '#fdecea',
      routePlusFill: '#e8f6ee',
      routeMinus: '#c0392b',
      routePlus: '#1f9d55',
      routeHalo: '#ffffff',
    },
    dark: {
      gridMinor: '#1c2735',
      gridMajor: '#2a3a4f',
      select: '#5c9dff',
      marqueeFill: 'rgba(92,157,255,.12)',
      portBusy: '#788da3',
      portFree: '#5ccb8e',
      portOutline: '#0f151e',
      sectionActive: '#5ccb8e',
      sectionIdle: '#93a6bc',
      sectionBound: '#ff8576',
      sectionLabel: '#a3b6ca',
      route: '#ff5c8a',
      routeMinusFill: '#3a1f1e',
      routePlusFill: '#163526',
      routeMinus: '#ff8576',
      routePlus: '#5ccb8e',
      routeHalo: '#0f151e',
    },
  };

  function canvasTheme() {
    return document.documentElement.getAttribute('data-theme') === 'dark'
      ? CANVAS_THEMES.dark : CANVAS_THEMES.light;
  }

  // ------------------------------------------------------------------ утилиты

  const $ = function (sel) { return document.querySelector(sel); };

  function mkSvg(name, attrs) {
    const node = document.createElementNS(SVG_NS, name);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        if (attrs[k] !== null && attrs[k] !== undefined) node.setAttribute(k, attrs[k]);
      });
    }
    return node;
  }

  function debounce(fn, ms) {
    let timer = null;
    return function () {
      const args = arguments;
      clearTimeout(timer);
      timer = setTimeout(function () { fn.apply(null, args); }, ms);
    };
  }

  function clamp(v, a, b) { return Math.max(a, Math.min(b, v)); }

  /** Уведомление: options.type ('ok' | 'error' | 'warn'), options.action {label, onClick}. */
  function toast(message, options) {
    options = options || {};
    const node = $('#toast');
    if (!node) return;
    clearTimeout(toast._t);
    node.textContent = '';
    node.classList.remove('show', 'error', 'ok', 'warn', 'action');
    const text = document.createElement('span');
    text.textContent = message;
    node.appendChild(text);
    if (options.type) node.classList.add(options.type);
    if (options.action) {
      node.classList.add('action');
      const button = document.createElement('button');
      button.type = 'button';
      button.className = 'toast-action';
      button.textContent = options.action.label;
      button.addEventListener('click', function () {
        node.classList.remove('show');
        options.action.onClick();
      });
      node.appendChild(button);
    }
    node.classList.add('show');
    const duration = options.duration || (options.action ? 6000
      : (options.type === 'error' ? 5000 : 2200));
    toast._t = setTimeout(function () { node.classList.remove('show'); }, duration);
  }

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

  // ------------------------------------------------------------------ состояние

  const state = {
    schemeId: window.SCHEME_ID,
    catalog: null,
    scheme: null,
    selection: new Set(),
    tool: null,
    clipboard: [],
    history: [],
    histIndex: -1,
    dirty: false,
    view: { x: -10, y: -10, w: 80, h: 50 },
    grid: true,
    drag: null,
    ghost: null,
    snapHint: null,
    marquee: null,
    spaceDown: false,
    issues: [],
    activeRouteId: null,
    sections: [],
    activeSectionId: null,
    showSections: true,
    sectionPickRoute: null,
    sectionsError: null,
    validationError: null,
    savedJson: null,
    rev: 0,
    flashIds: null,
    flashUntil: 0,
  };

  const SNAP_FALLBACK_PX = 16;
  const WHEEL_ZOOM_RATE = 1.0022;
  let svg = null;
  let layerGrid = null;
  let layerContent = null;
  let layerOverlay = null;
  let boardSize = { w: 900, h: 600 };
  let boardObserver = null;
  let gridCache = null;
  let wheelPending = null;
  let wheelRaf = 0;
  let pendingView = null;
  let viewRaf = 0;
  let svgPoint = null;

  // ------------------------------------------------------------------ выборки

  function elements() { return state.scheme.elements; }

  function elementById(id) {
    return elements().find(function (e) { return e.id === id; });
  }

  function selectedElements() {
    return elements().filter(function (e) { return state.selection.has(e.id); });
  }

  function unitPx() {
    const width = boardSize.w || 800;
    return width / state.view.w;
  }

  function snapTolerance() {
    return clamp(SNAP_FALLBACK_PX / unitPx(), 0.25, 1.15);
  }

  // ------------------------------------------------------------------ привязки

  /** Подбирает координаты элемента с учётом привязки к портам и путям. */
  function applySnap(el, rawX, rawY, excludeId) {
    const probe = Object.assign({}, el, { x: rawX, y: rawY });
    const tol = snapTolerance();
    const myPorts = Rail.ports(probe);
    let best = null;

    elements().forEach(function (other) {
      if (other.id === excludeId || !Rail.isRail(other)) return;
      const otherLines = Rail.railLines(other);

      // 1) порт к порту
      Rail.ports(other).forEach(function (tp) {
        myPorts.forEach(function (mp) {
          const d = Math.hypot(tp.x - mp.x, tp.y - mp.y);
          if (d < tol && (!best || d < best.d)) {
            best = { d: d, x: rawX + (tp.x - mp.x), y: rawY + (tp.y - mp.y), port: tp };
          }
        });
      });

      // 2) порт в линию (врезка стрелки в путь, стык посередине)
      otherLines.forEach(function (line) {
        for (let i = 0; i + 1 < line.length; i += 1) {
          const a = line[i];
          const b = line[i + 1];
          myPorts.forEach(function (mp) {
            const dx = b[0] - a[0];
            const dy = b[1] - a[1];
            const lenSq = dx * dx + dy * dy;
            let t = lenSq <= 1e-12 ? 0 : ((mp.x - a[0]) * dx + (mp.y - a[1]) * dy) / lenSq;
            t = clamp(t, 0, 1);
            const p = [a[0] + t * dx, a[1] + t * dy];
            const d = Math.hypot(p[0] - mp.x, p[1] - mp.y);
            if (d < tol && (!best || d < best.d)) {
              best = { d: d, x: rawX + (p[0] - mp.x), y: rawY + (p[1] - mp.y), port: p };
            }
          });
        }
      });
    });

    // 3) для светофоров, столбиков, изостыков — прилипание к ближнему пути
    if (Rail.attach(el)) {
      const near = Rail.nearestOnRails(elements(), [rawX, rawY], excludeId, tol);
      if (near && (!best || near.d < best.d)) {
        best = { d: near.d, x: near.point[0], y: near.point[1], port: near.point };
      }
    }

    if (best) return { x: best.x, y: best.y, snapped: true, hint: best.port };
    return { x: Math.round(rawX), y: Math.round(rawY), snapped: false, hint: null };
  }

  // ------------------------------------------------------------------ история

  /** Содержимое схемы без вида — для сравнения с сохранённой версией. */
  function contentSnapshot() {
    return JSON.stringify({
      meta: state.scheme.meta,
      elements: state.scheme.elements,
      routes: state.scheme.routes || [],
      hiddenRoutes: state.scheme.hiddenRoutes || [],
      sectionNames: state.scheme.sectionNames || {},
    });
  }

  function snapshot() {
    return JSON.stringify({
      meta: state.scheme.meta,
      view: state.scheme.view,
      elements: state.scheme.elements,
      routes: state.scheme.routes || [],
      hiddenRoutes: state.scheme.hiddenRoutes || [],
      sectionNames: state.scheme.sectionNames || {},
    });
  }

  function pushHistory() {
    commitHistory(snapshot());
  }

  function commitHistory(state_json) {
    state.history = state.history.slice(0, state.histIndex + 1);
    state.history.push(state_json);
    if (state.history.length > 120) state.history.shift();
    state.histIndex = state.history.length - 1;
    updateHistoryButtons();
  }

  /* Отложенная запись в историю: снимок берётся ДО правки (при первом
     изменении серии), а в стек попадает после паузы в наборе. */
  let pendingSnapshot = null;
  let pendingTimer = null;

  function pushHistoryDebounced() {
    if (pendingSnapshot === null) pendingSnapshot = snapshot();
    clearTimeout(pendingTimer);
    pendingTimer = setTimeout(function () {
      if (pendingSnapshot !== null) commitHistory(pendingSnapshot);
      pendingSnapshot = null;
    }, 700);
  }

  function restoreHistory(index) {
    const data = JSON.parse(state.history[index]);
    state.scheme.meta = data.meta;
    state.scheme.elements = data.elements;
    state.scheme.view = data.view;
    if (data.routes !== undefined) state.scheme.routes = data.routes;
    if (data.hiddenRoutes !== undefined) state.scheme.hiddenRoutes = data.hiddenRoutes;
    if (data.sectionNames !== undefined) state.scheme.sectionNames = data.sectionNames;
    state.selection.forEach(function (id) {
      if (!elementById(id)) state.selection.delete(id);
    });
    if (state.activeRouteId && !(state.scheme.routes || []).some(function (route) {
      return route.id === state.activeRouteId;
    })) state.activeRouteId = null;
    state.histIndex = index;
    markDirty(contentSnapshot() !== state.savedJson);
    renderAll();
    buildPropsPanel();
    if ($('#tab-routes') && !$('#tab-routes').classList.contains('hidden')) buildRoutesPanel();
    if ($('#tab-sections') && !$('#tab-sections').classList.contains('hidden')) buildSectionsPanel();
    updateHistoryButtons();
    scheduleValidation();
  }

  function undo() { if (state.histIndex > 0) restoreHistory(state.histIndex - 1); }
  function redo() {
    if (state.histIndex < state.history.length - 1) restoreHistory(state.histIndex + 1);
  }

  function updateHistoryButtons() {
    $('#btn-undo').disabled = state.histIndex <= 0;
    $('#btn-redo').disabled = state.histIndex >= state.history.length - 1;
  }

  function markDirty(flag) {
    state.dirty = flag;
    const dot = $('#dirty-dot');
    if (dot) dot.classList.toggle('on', flag);
    if (flag) {
      state.rev += 1;
      saveDraft();
      scheduleAutosave();
    } else {
      clearDraft();
    }
  }

  /** Изменение схемы: отрисовать, пометить «грязной», обновить проверку. */
  function changed(options) {
    options = options || {};
    markDirty(true);
    if (options.content !== false) renderContent();
    if (options.overlay !== false) renderOverlay();
    if (options.panels) {
      buildPropsPanel();
      if ($('#tab-routes') && !$('#tab-routes').classList.contains('hidden')) {
        buildRoutesPanel();
      }
      if ($('#tab-sections') && !$('#tab-sections').classList.contains('hidden')) {
        buildSectionsPanel();
      }
    }
    scheduleValidation();
    refreshSections();
  }

  // ------------------------------------------------------------------ отрисовка

  function renderAll() {
    renderGrid();
    renderContent();
    renderOverlay();
    syncFieldsFromSelection();
  }

  function applyCanvasTheme(theme) {
    const value = theme === 'dark' ? 'dark' : 'light';
    if (Rail.Render && Rail.Render.setTheme) Rail.Render.setTheme(value);
    gridCache = null;
    if (!state.catalog || !state.scheme || !layerContent) return;
    buildPalette();
    document.querySelectorAll('.palette-item').forEach(function (node) {
      node.classList.toggle('active', node.dataset.type === state.tool);
    });
    const search = $('#palette-search');
    if (search && search.value.trim()) search.dispatchEvent(new Event('input'));
    renderGrid();
    renderContent();
    renderOverlay();
  }

  function renderGrid() {
    if (!layerGrid) return;
    if (!state.grid) {
      if (gridCache) {
        layerGrid.textContent = '';
        gridCache = null;
      }
      return;
    }
    const v = state.view;
    const g = Rail.grid();
    const vx0 = Math.floor(v.x);
    const vx1 = Math.ceil(v.x + v.w);
    const vy0 = Math.floor(v.y);
    const vy1 = Math.ceil(v.y + v.h);
    const showMinor = (vx1 - vx0) < 300 && (vy1 - vy0) < 200;
    const cache = gridCache;
    if (cache && cache.minor === showMinor && cache.g === g
      && v.x >= cache.x0 && v.y >= cache.y0
      && v.x + v.w <= cache.x1 && v.y + v.h <= cache.y1) {
      return;
    }

    // Сетка строится с запасом вокруг вида, чтобы не пересоздавать DOM
    // на каждом кадре масштабирования и панорамирования.
    const marginX = Math.max(v.w * 0.5, 8);
    const marginY = Math.max(v.h * 0.5, 8);
    const x0 = Math.floor(v.x - marginX);
    const x1 = Math.ceil(v.x + v.w + marginX);
    const y0 = Math.floor(v.y - marginY);
    const y1 = Math.ceil(v.y + v.h + marginY);
    layerGrid.textContent = '';

    const palette = canvasTheme();
    let minor = '';
    if (showMinor) {
      for (let x = x0; x <= x1; x += 1) {
        if (x % 5 === 0) continue;
        minor += 'M ' + x + ' ' + y0 + ' L ' + x + ' ' + y1 + ' ';
      }
      for (let y = y0; y <= y1; y += 1) {
        if (y % 5 === 0) continue;
        minor += 'M ' + x0 + ' ' + y + ' L ' + x1 + ' ' + y + ' ';
      }
    }
    if (minor) {
      layerGrid.appendChild(mkSvg('path', {
        d: minor, stroke: palette.gridMinor, 'stroke-width': String(1 / g), fill: 'none',
      }));
    }

    let major = '';
    for (let x = x0; x <= x1; x += 1) {
      if (x % 5 !== 0) continue;
      major += 'M ' + x + ' ' + y0 + ' L ' + x + ' ' + y1 + ' ';
    }
    for (let y = y0; y <= y1; y += 1) {
      if (y % 5 !== 0) continue;
      major += 'M ' + x0 + ' ' + y + ' L ' + x1 + ' ' + y + ' ';
    }
    if (major) {
      layerGrid.appendChild(mkSvg('path', {
        d: major, stroke: palette.gridMajor, 'stroke-width': String(1.2 / g), fill: 'none',
      }));
    }
    gridCache = { x0: x0, y0: y0, x1: x1, y1: y1, minor: showMinor, g: g };
  }

  function renderContent() {
    layerContent.textContent = '';
    const g = Rail.grid();
    const ordered = elements()
      .map(function (el, index) { return { el: el, index: index }; })
      .sort(function (a, b) {
        const za = Rail.zOf(a.el.type);
        const zb = Rail.zOf(b.el.type);
        return za === zb ? a.index - b.index : za - zb;
      });
    const fragment = document.createDocumentFragment();
    ordered.forEach(function (item) {
      fragment.appendChild(Rail.Render.elementNode(item.el, g));
    });
    layerContent.appendChild(fragment);
  }

  function renderOverlay() {
    layerOverlay.textContent = '';
    const g = Rail.grid();
    const palette = canvasTheme();

    // габариты выделенных
    selectedElements().forEach(function (el) {
      const b = Rail.bbox(el);
      const pad = 0.18;
      const node = mkSvg('rect', {
        x: b[0] - pad, y: b[1] - pad,
        width: (b[2] - b[0]) + pad * 2, height: (b[3] - b[1]) + pad * 2,
        fill: 'none', stroke: palette.select, 'stroke-width': String(1.4 / g),
        'stroke-dasharray': (5 / g) + ' ' + (3 / g), rx: 2 / g,
      });
      layerOverlay.appendChild(node);
    });

    // кратковременная подсветка элементов, к которым перешли из замечаний
    if (state.flashIds && Date.now() < state.flashUntil) {
      state.flashIds.forEach(function (id) {
        const el = elementById(id);
        if (!el) return;
        const b = Rail.bbox(el);
        const pad = 0.35;
        layerOverlay.appendChild(mkSvg('rect', {
          x: b[0] - pad, y: b[1] - pad,
          width: (b[2] - b[0]) + pad * 2, height: (b[3] - b[1]) + pad * 2,
          fill: '#ff9f1a', 'fill-opacity': 0.18, stroke: '#e07a00',
          'stroke-width': String(2 / g), rx: 3 / g,
        }));
      });
    }

    // порты выделенных путевых элементов
    const connected = connectedPortSet();
    selectedElements().forEach(function (el) {
      if (!Rail.isRail(el)) return;
      Rail.ports(el).forEach(function (p) {
        const busy = connected[JSON.stringify([Math.round(p.x * 1000) / 1000,
          Math.round(p.y * 1000) / 1000])];
        layerOverlay.appendChild(mkSvg('circle', {
          cx: p.x, cy: p.y, r: 0.16,
          fill: busy ? palette.portBusy : palette.portFree,
          stroke: palette.portOutline, 'stroke-width': String(1.2 / g),
        }));
      });
    });

    if (state.snapHint) {
      layerOverlay.appendChild(mkSvg('circle', {
        cx: state.snapHint[0], cy: state.snapHint[1], r: 0.28,
        fill: 'none', stroke: '#e0245e', 'stroke-width': String(2 / g),
      }));
      layerOverlay.appendChild(mkSvg('circle', {
        cx: state.snapHint[0], cy: state.snapHint[1], r: 0.1, fill: '#e0245e',
      }));
    }

    if (state.marquee) {
      const m = state.marquee;
      layerOverlay.appendChild(mkSvg('rect', {
        x: Math.min(m.a[0], m.b[0]), y: Math.min(m.a[1], m.b[1]),
        width: Math.abs(m.b[0] - m.a[0]), height: Math.abs(m.b[1] - m.a[1]),
        fill: palette.marqueeFill, stroke: palette.select,
        'stroke-width': String(1 / g), 'stroke-dasharray': (4 / g) + ' ' + (3 / g),
      }));
    }

    if (state.ghost) {
      const node = Rail.Render.elementNode(state.ghost, g);
      node.setAttribute('opacity', '0.55');
      layerOverlay.appendChild(node);
    }

    drawActiveRoute(g);
    drawSections(g);
  }

  // ------------------------------------------------------------------ участки

  function sectionById(id) {
    return state.sections.find(function (s) { return s.id === id; });
  }

  function sectionsOfElement(elementId) {
    return state.sections.filter(function (section) {
      return (section.switches || []).indexOf(elementId) >= 0
        || (section.signals || []).indexOf(elementId) >= 0;
    });
  }

  function nearestSection(point, maxDistance) {
    let best = null;
    state.sections.forEach(function (section) {
      (section.segments || []).forEach(function (line) {
        for (let i = 0; i + 1 < line.length; i += 1) {
          const d = Rail.pointSegDist(point[0], point[1],
            line[i][0], line[i][1], line[i + 1][0], line[i + 1][1]);
          if (!best || d < best.d) best = { d: d, section: section };
        }
      });
    });
    if (!best || (maxDistance !== undefined && best.d > maxDistance)) return null;
    return best;
  }

  function sectionsAdjacent(a, b) {
    if (!a || !b) return false;
    const keyOf = function (p) { return p[0] + ',' + p[1]; };
    const set = {};
    (a.bounds || []).forEach(function (p) { set[keyOf(p)] = true; });
    return (b.bounds || []).some(function (p) { return set[keyOf(p)]; });
  }

  function boundaryDirection(section, node) {
    for (let i = 0; i < (section.segments || []).length; i += 1) {
      const line = section.segments[i];
      for (let j = 0; j + 1 < line.length; j += 1) {
        const a = line[j];
        const b = line[j + 1];
        if (Math.hypot(a[0] - node[0], a[1] - node[1]) < 0.02) {
          return unitVector(a, b);
        }
        if (Math.hypot(b[0] - node[0], b[1] - node[1]) < 0.02) {
          return unitVector(b, a);
        }
      }
    }
    return null;
  }

  function unitVector(a, b) {
    const dx = b[0] - a[0];
    const dy = b[1] - a[1];
    const length = Math.hypot(dx, dy);
    return length < 1e-9 ? null : [dx / length, dy / length];
  }

  /** Отрисовка участков пути: подсветка, засечки границ и номера. */
  function drawSections(g) {
    if (!state.showSections || !state.sections.length) return;
    const showNames = unitPx() > 11;
    const palette = canvasTheme();
    state.sections.forEach(function (section) {
      const active = section.id === state.activeSectionId;
      const color = active ? palette.sectionActive : palette.sectionIdle;
      (section.segments || []).forEach(function (line) {
        if (line.length < 2) return;
        layerOverlay.appendChild(Rail.Render.poly(line, {
          color: color, width: active ? 6 : 2.4, opacity: active ? 0.45 : 0.22,
        }, g));
      });
      (section.bounds || []).forEach(function (node) {
        const direction = boundaryDirection(section, node);
        if (!direction) return;
        const nx = -direction[1];
        const ny = direction[0];
        const half = active ? 0.34 : 0.26;
        layerOverlay.appendChild(Rail.Render.line(
          [node[0] - nx * half, node[1] - ny * half],
          [node[0] + nx * half, node[1] + ny * half],
          { color: active ? palette.sectionActive : palette.sectionBound, width: active ? 3.2 : 2.4 }, g));
      });
      if (showNames || active) {
        if (state.drag && !active) return;
        const label = Rail.Render.text(section.center[0], section.center[1] - 0.16 / 1,
          section.name, {
            size: active ? 12 : 10, weight: active ? '700' : '600',
            fill: active ? palette.sectionActive : palette.sectionLabel, halo: true,
          }, g);
        layerOverlay.appendChild(label);
      }
    });
  }

  async function refreshSectionsNow() {
    try {
      const data = await api('/api/sections', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.sections = data.sections || [];
      state.sectionsError = null;
      if ($('#tab-sections') && !$('#tab-sections').classList.contains('hidden')) {
        buildSectionsPanel();
      }
      renderOverlay();
      return true;
    } catch (error) {
      /* участки не критичны для рисования, но ошибку запоминаем */
      state.sectionsError = error.message || 'сервер недоступен';
      return false;
    }
  }

  const refreshSections = debounce(function () { refreshSectionsNow(); }, 500);

  function buildSectionsPanel() {
    const host = $('#tab-sections');
    if (!host) return;
    host.textContent = '';

    const bar = document.createElement('div');
    bar.className = 'btn-row';
    const refresh = document.createElement('button');
    refresh.textContent = 'Обновить участки';
    refresh.addEventListener('click', function () { refreshSections(); });
    bar.appendChild(refresh);
    const show = document.createElement('button');
    show.textContent = state.showSections ? 'Скрыть на схеме' : 'Показать на схеме';
    show.addEventListener('click', function () {
      state.showSections = !state.showSections;
      $('#btn-sections').classList.toggle('on', state.showSections);
      buildSectionsPanel();
      renderOverlay();
    });
    bar.appendChild(show);
    host.appendChild(bar);

    const hint = document.createElement('div');
    hint.className = 'hint-row';
    hint.textContent = 'Путь разбит на участки (рельсовые цепи) изолирующими стыками, '
      + 'стрелками и светофорами. Всего участков: ' + state.sections.length
      + '. Имя участка можно изменить.';
    host.appendChild(hint);

    if (!state.sections.length) {
      const note = document.createElement('div');
      note.className = 'empty-note';
      note.textContent = 'Участки не найдены — добавьте пути, стрелки и изостыки.';
      host.appendChild(note);
      return;
    }

    const list = document.createElement('div');
    list.className = 'routes-list';
    state.sections.forEach(function (section) {
      const item = document.createElement('div');
      item.className = 'route-item'
        + (section.id === state.activeSectionId ? ' active' : '');

      const title = document.createElement('div');
      title.className = 'route-title';
      const nameInput = document.createElement('input');
      nameInput.type = 'text';
      nameInput.value = section.name;
      nameInput.size = 6;
      nameInput.className = 'section-name';
      nameInput.title = 'Имя участка';
      nameInput.addEventListener('click', function (event) { event.stopPropagation(); });
      nameInput.addEventListener('input', function () {
        const value = nameInput.value.trim();
        state.scheme.sectionNames = state.scheme.sectionNames || {};
        if (value) state.scheme.sectionNames[section.id] = value;
        else delete state.scheme.sectionNames[section.id];
        section.name = value || section.name;
        section.manual = !!value;
        markDirty(true);
      });
      title.appendChild(nameInput);
      const badge = document.createElement('span');
      badge.className = 'route-num';
      badge.textContent = (section.switches || []).length ? 'СП' : 'путь';
      title.appendChild(badge);
      item.appendChild(title);

      const meta = document.createElement('div');
      meta.className = 'route-meta';
      const switches = (section.switches || []).map(function (id) {
        const element = elementById(id);
        return '№' + (element ? (Rail.prop(element, 'number', '') || '?') : '?');
      }).join(', ');
      const signals = (section.signals || []).map(function (id) {
        const element = elementById(id);
        return element ? (Rail.prop(element, 'label', '') || '?') : '?';
      }).join(', ');
      const used = (state.scheme.routes || []).filter(function (route) {
        return (route.sections || []).indexOf(section.id) >= 0;
      });
      meta.textContent = 'путь ' + (section.track || '—')
        + ' · ' + section.length + ' кл.'
        + (switches ? ' · стрелки: ' + switches : '')
        + (signals ? ' · светофоры: ' + signals : '')
        + ' · маршрутов: ' + used.length;
      item.appendChild(meta);

      if (used.length) {
        const chips = document.createElement('div');
        chips.className = 'hint-row';
        used.forEach(function (route) {
          const chip = document.createElement('button');
          chip.type = 'button';
          chip.className = 'switch-chip';
          chip.textContent = route.number || '—';
          chip.title = routeTitle(route);
          chip.addEventListener('click', function (event) {
            event.stopPropagation();
            selectTab('routes');
            state.activeRouteId = route.id;
            state.activeSectionId = section.id;
            buildRoutesPanel();
            renderOverlay();
          });
          chips.appendChild(chip);
        });
        item.appendChild(chips);
      }

      item.tabIndex = 0;
      item.setAttribute('role', 'button');
      const toggleSection = function () {
        state.activeSectionId = (state.activeSectionId === section.id) ? null : section.id;
        buildSectionsPanel();
        renderOverlay();
      };
      item.addEventListener('click', function (event) {
        if (event.target !== item) return;
        toggleSection();
      });
      item.addEventListener('keydown', function (event) {
        if (event.target !== item) return;
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          toggleSection();
        }
      });
      list.appendChild(item);
    });
    host.appendChild(list);
  }

  /** Подсветка выбранного маршрута: трасса, светофор и стрелки. */
  function drawActiveRoute(g) {
    const route = activeRoute();
    if (!route) return;
    const palette = canvasTheme();
    const path = (route.path || []).map(function (p) { return [p[0], p[1]]; });
    if (path.length >= 2) {
      layerOverlay.appendChild(Rail.Render.poly(path,
        { color: palette.route, width: 7, opacity: 0.35 }, g));
      layerOverlay.appendChild(Rail.Render.poly(path,
        { color: palette.route, width: 1.6, opacity: 0.85, dash: (5 / g) + ' ' + (4 / g) }, g));
    }
    const signal = elementById(route.signal);
    if (signal) {
      layerOverlay.appendChild(mkSvg('circle', {
        cx: signal.x, cy: signal.y, r: 0.55, fill: 'none',
        stroke: palette.route, 'stroke-width': String(2.4 / g),
      }));
    }
    (route.switches || []).forEach(function (item) {
      const sw = elementById(item.id);
      if (!sw) return;
      layerOverlay.appendChild(mkSvg('circle', {
        cx: sw.x, cy: sw.y, r: 0.42,
        fill: item.pos === 'minus' ? palette.routeMinusFill : palette.routePlusFill,
        stroke: item.pos === 'minus' ? palette.routeMinus : palette.routePlus,
        'stroke-width': String(2 / g),
      }));
      const label = mkSvg('text', {
        x: sw.x, y: sw.y - 0.55 / 1, 'font-size': String(0.55),
        'text-anchor': 'middle', fill: item.pos === 'minus' ? palette.routeMinus : palette.routePlus,
        'font-weight': '700', 'font-family': "'Segoe UI', Arial, sans-serif",
        'paint-order': 'stroke', stroke: palette.routeHalo, 'stroke-width': String(0.18),
      });
      label.textContent = item.pos === 'minus' ? '−' : '+';
      layerOverlay.appendChild(label);
    });
  }

  function activeRoute() {
    if (!state.activeRouteId) return null;
    return (state.scheme.routes || []).find(function (r) {
      return r.id === state.activeRouteId;
    }) || null;
  }

  /** Путь, к которому логически привязан светофор (или ручное значение). */
  function resolveSignalTrack(signal) {
    const manual = String(Rail.prop(signal, 'track', '') || '').trim();
    let best = null;
    elements().forEach(function (el) {
      if (el.type !== 'track') return;
      Rail.railLines(el).forEach(function (line) {
        for (let i = 0; i + 1 < line.length; i += 1) {
          const d = Rail.pointSegDist(signal.x, signal.y,
            line[i][0], line[i][1], line[i + 1][0], line[i + 1][1]);
          if (!best || d < best.d) best = { d: d, el: el };
        }
      });
    });
    const auto = best
      ? (String(Rail.prop(best.el, 'label', '') || '').trim() || 'без номера') : '';
    return {
      manual: !!manual,
      label: manual || auto,
      auto: auto,
      distance: best ? best.d : null,
    };
  }

  function routesOfElement(elementId) {
    return (state.scheme.routes || []).filter(function (route) {
      return route.signal === elementId
        || (route.switches || []).some(function (item) { return item.id === elementId; });
    });
  }

  function connectedPortSet() {
    const index = {};
    elements().forEach(function (el) {
      if (!Rail.isRail(el)) return;
      Rail.ports(el).forEach(function (p) {
        const key = JSON.stringify([Math.round(p.x * 1000) / 1000, Math.round(p.y * 1000) / 1000]);
        index[key] = index[key] || new Set();
        index[key].add(el.id);
      });
    });
    const out = {};
    Object.keys(index).forEach(function (key) { out[key] = index[key].size > 1; });
    return out;
  }

  function setView(x, y, w, h) {
    const nextW = Math.max(2, w);
    const nextH = Math.max(2, h);
    const v = state.view;
    if (v && v.x === x && v.y === y && v.w === nextW && v.h === nextH) return;
    state.view = { x: x, y: y, w: nextW, h: nextH };
    svg.setAttribute('viewBox', [state.view.x, state.view.y, state.view.w, state.view.h].join(' '));
    updateHud();
    renderGrid();
  }

  function scheduleView(x, y, w, h) {
    pendingView = { x: x, y: y, w: w, h: h };
    if (viewRaf) return;
    viewRaf = window.requestAnimationFrame(function () {
      viewRaf = 0;
      const next = pendingView;
      pendingView = null;
      if (next) setView(next.x, next.y, next.w, next.h);
    });
  }

  function measureBoard() {
    if (!svg) return;
    const w = svg.clientWidth;
    const h = svg.clientHeight;
    if (w > 0) boardSize.w = w;
    if (h > 0) boardSize.h = h;
  }

  function fitView() {
    const b = Rail.schemeBBox(elements(), 3);
    const boardW = boardSize.w || 900;
    const boardH = boardSize.h || 600;
    const aspect = boardW / boardH;
    let w = b[2] - b[0];
    let h = b[3] - b[1];
    if (w / h < aspect) w = h * aspect; else h = w / aspect;
    setView(b[0] - (w - (b[2] - b[0])) / 2, b[1] - (h - (b[3] - b[1])) / 2, w, h);
    updateHud();
  }

  function updateHud() {
    const scale = unitPx() / Rail.grid();
    $('#hud-zoom').textContent = Math.round(scale * 100) + '%';
    const count = state.selection.size;
    $('#hud-sel').textContent = count === 0 ? 'ничего не выбрано'
      : (count === 1 ? describe(elementById(Array.from(state.selection)[0]))
        : 'выбрано элементов: ' + count);
    const toolNode = $('#hud-tool');
    if (toolNode) {
      const spec = state.tool ? Rail.typeSpec(state.tool) : null;
      toolNode.textContent = spec ? 'Инструмент: ' + spec.label + ' · Esc — отменить' : '';
      toolNode.classList.toggle('on', !!spec);
    }
  }

  function describe(el) {
    if (!el) return '—';
    const spec = Rail.typeSpec(el.type);
    const name = spec ? spec.label : el.type;
    const label = Rail.prop(el, 'label', '') || Rail.prop(el, 'number', '')
      || Rail.prop(el, 'text', '');
    return name + (label ? ' «' + label + '»' : '') + ' · ' + el.x + '; ' + el.y;
  }

  // ------------------------------------------------------------- координаты

  function toGridAt(clientX, clientY) {
    if (!svgPoint) svgPoint = svg.createSVGPoint();
    svgPoint.x = clientX;
    svgPoint.y = clientY;
    const ctm = svg.getScreenCTM();
    const local = ctm ? svgPoint.matrixTransform(ctm.inverse()) : svgPoint;
    return [local.x, local.y];
  }

  function toGrid(event) {
    return toGridAt(event.clientX, event.clientY);
  }

  // ------------------------------------------------------------ взаимодействие

  function isRailTarget(target) {
    return target && target.closest && target.closest('g.el');
  }

  function onMouseDown(event) {
    if (event.button === 2) return;
    const group = isRailTarget(event.target);
    const point = toGrid(event);

    if (event.button === 1 || state.spaceDown) {
      const ctm = svg.getScreenCTM();
      state.drag = {
        mode: 'pan',
        startClientX: event.clientX,
        startClientY: event.clientY,
        scaleX: ctm && ctm.a ? ctm.a : 1,
        scaleY: ctm && ctm.d ? ctm.d : 1,
        view: Object.assign({}, state.view),
      };
      $('#board').classList.add('panning');
      event.preventDefault();
      return;
    }

    if (state.sectionPickRoute && event.button === 0) {
      const found = nearestSection(point, 2.5);
      if (found) appendSectionToPicked(found.section);
      return;
    }

    if (group) {
      const id = group.getAttribute('data-id');
      if (!state.selection.has(id)) {
        if (!event.shiftKey) state.selection.clear();
        state.selection.add(id);
      } else if (event.shiftKey) {
        state.selection.delete(id);
      }
      buildPropsPanel();
      renderOverlay();
      updateHud();
      if (state.selection.size && state.selection.has(id)) {
        const el = elementById(id);
        state.drag = {
          mode: 'move',
          start: point,
          primary: id,
          pushed: false,
          origin: selectedElements().map(function (e) {
            return { id: e.id, x: e.x, y: e.y };
          }),
          originPrimary: { x: el.x, y: el.y },
        };
      }
      return;
    }

    // пустое место
    if (state.tool) {
      placeElement(state.tool, point);
      return;
    }

    if (!event.shiftKey) state.selection.clear();
    state.drag = { mode: 'marquee', start: point, additive: event.shiftKey,
      base: new Set(state.selection) };
    state.marquee = { a: point, b: point };
    buildPropsPanel();
    renderOverlay();
    updateHud();
  }

  function onMouseMove(event) {
    const drag = state.drag;
    if (drag && drag.mode === 'pan') {
      const sx = drag.scaleX || 1;
      const sy = drag.scaleY || 1;
      const dx = (event.clientX - drag.startClientX) / sx;
      const dy = (event.clientY - drag.startClientY) / sy;
      scheduleView(drag.view.x - dx, drag.view.y - dy, drag.view.w, drag.view.h);
      return;
    }

    const point = toGrid(event);
    $('#hud-pos').textContent = Math.round(point[0]) + '; ' + Math.round(point[1]);

    if (!drag) {
      if (state.tool) {
        const el = makeElement(state.tool, point[0], point[1]);
        const snapped = applySnap(el, point[0], point[1], null);
        el.x = snapped.x;
        el.y = snapped.y;
        state.ghost = el;
        state.snapHint = snapped.snapped ? snapped.hint : null;
        renderOverlay();
      }
      return;
    }

    if (drag.mode === 'move') {
      const primary = elementById(drag.primary);
      if (!primary) return;
      if (!drag.pushed) {
        const moved = Math.abs(point[0] - drag.start[0]) > 0.01
          || Math.abs(point[1] - drag.start[1]) > 0.01;
        if (!moved) return;
        pushHistory();
        drag.pushed = true;
      }
      const el = Object.assign({}, primary, {
        x: drag.originPrimary.x + (point[0] - drag.start[0]),
        y: drag.originPrimary.y + (point[1] - drag.start[1]),
      });
      let targetX = el.x;
      let targetY = el.y;
      if (event.shiftKey) targetY = drag.originPrimary.y;
      const snapped = applySnap(el, targetX, targetY, primary.id);
      const dx = snapped.x - drag.originPrimary.x;
      const dy = snapped.y - drag.originPrimary.y;
      drag.origin.forEach(function (origin) {
        const item = elementById(origin.id);
        if (!item) return;
        item.x = Math.round((origin.x + dx) * 1000) / 1000;
        item.y = Math.round((origin.y + dy) * 1000) / 1000;
      });
      state.snapHint = snapped.snapped ? snapped.hint : null;
      changed({ content: true, overlay: true });
      syncFieldsFromSelection();
      return;
    }

    if (drag.mode === 'marquee') {
      state.marquee = { a: drag.start, b: point };
      const box = state.marquee;
      const x0 = Math.min(box.a[0], box.b[0]);
      const x1 = Math.max(box.a[0], box.b[0]);
      const y0 = Math.min(box.a[1], box.b[1]);
      const y1 = Math.max(box.a[1], box.b[1]);
      state.selection = new Set(drag.additive ? drag.base : []);
      elements().forEach(function (el) {
        const b = Rail.bbox(el);
        if (b[2] >= x0 && b[0] <= x1 && b[3] >= y0 && b[1] <= y1) state.selection.add(el.id);
      });
      renderOverlay();
      updateHud();
    }
  }

  function onMouseUp() {
    if (state.drag && state.drag.mode === 'marquee') {
      state.marquee = null;
      buildPropsPanel();
    }
    state.drag = null;
    $('#board').classList.remove('panning');
    renderOverlay();
    updateHud();
  }

  function onWheel(event) {
    event.preventDefault();
    const factor = clamp(Math.pow(WHEEL_ZOOM_RATE, event.deltaY), 1e-6, 1e6);
    if (!wheelPending) {
      wheelPending = { clientX: event.clientX, clientY: event.clientY, factor: factor };
    } else {
      wheelPending.clientX = event.clientX;
      wheelPending.clientY = event.clientY;
      wheelPending.factor = clamp(wheelPending.factor * factor, 1e-6, 1e6);
    }
    if (wheelRaf) return;
    wheelRaf = window.requestAnimationFrame(function () {
      wheelRaf = 0;
      const pending = wheelPending;
      wheelPending = null;
      if (!pending) return;
      const point = toGridAt(pending.clientX, pending.clientY);
      const v = state.view;
      const nw = clamp(v.w * pending.factor, 6, 1200);
      const nh = nw * (v.h / v.w);
      const kx = (point[0] - v.x) / v.w;
      const ky = (point[1] - v.y) / v.h;
      setView(point[0] - kx * nw, point[1] - ky * nh, nw, nh);
    });
  }

  // ------------------------------------------------------------------ элементы

  function makeElement(type, x, y) {
    return Object.assign({ id: Rail.newId(), type: type, x: x, y: y },
      Rail.defaultsFor(type));
  }

  function placeElement(type, point) {
    const el = makeElement(type, point[0], point[1]);
    const snapped = applySnap(el, point[0], point[1], null);
    el.x = snapped.x;
    el.y = snapped.y;
    pushHistory();
    elements().push(el);
    state.selection = new Set([el.id]);
    state.ghost = null;
    state.snapHint = null;
    changed({ panels: true });
    updateHud();
    toast('Добавлено: ' + (Rail.typeSpec(type) || {}).label);
  }

  function deleteSelection() {
    if (!state.selection.size) return;
    pushHistory();
    state.scheme.elements = elements().filter(function (el) {
      return !state.selection.has(el.id);
    });
    const count = state.selection.size;
    state.selection.clear();
    changed({ panels: true });
    updateHud();
    toast('Удалено элементов: ' + count);
  }

  function duplicateSelection() {
    if (!state.selection.size) return;
    pushHistory();
    const copies = selectedElements().map(function (el) {
      const copy = JSON.parse(JSON.stringify(el));
      copy.id = Rail.newId();
      copy.x = Math.round((copy.x + 1) * 100) / 100;
      copy.y = Math.round((copy.y + 1) * 100) / 100;
      return copy;
    });
    copies.forEach(function (c) { elements().push(c); });
    state.selection = new Set(copies.map(function (c) { return c.id; }));
    changed({ panels: true });
    updateHud();
  }

  function copySelection() {
    state.clipboard = selectedElements().map(function (el) {
      return JSON.parse(JSON.stringify(el));
    });
    if (state.clipboard.length) toast('Скопировано: ' + state.clipboard.length);
  }

  function pasteClipboard() {
    if (!state.clipboard.length) return;
    pushHistory();
    const copies = state.clipboard.map(function (el) {
      const copy = JSON.parse(JSON.stringify(el));
      copy.id = Rail.newId();
      copy.x = Math.round((copy.x + 2) * 100) / 100;
      copy.y = Math.round((copy.y + 2) * 100) / 100;
      return copy;
    });
    copies.forEach(function (c) { elements().push(c); });
    state.selection = new Set(copies.map(function (c) { return c.id; }));
    changed({ panels: true });
    updateHud();
  }

  function nudge(dx, dy) {
    if (!state.selection.size) return;
    pushHistory();
    selectedElements().forEach(function (el) {
      el.x = Math.round((el.x + dx) * 100) / 100;
      el.y = Math.round((el.y + dy) * 100) / 100;
    });
    changed({});
    syncFieldsFromSelection();
  }

  function setTool(type) {
    state.tool = type;
    state.ghost = null;
    state.snapHint = null;
    $('#board').classList.toggle('placing', !!type);
    $('#drop-hint').classList.toggle('hidden', !type);
    document.querySelectorAll('.palette-item').forEach(function (node) {
      node.classList.toggle('active', node.dataset.type === type);
    });
    updateHud();
    if (!type) renderOverlay();
  }

  // ------------------------------------------------------------------ панели

  function buildPalette() {
    const host = $('#palette');
    host.textContent = '';
    const catalog = state.catalog;
    catalog.groups.forEach(function (group) {
      const items = catalog.types.filter(function (t) { return t.group === group; });
      if (!items.length) return;
      const wrap = document.createElement('div');
      wrap.className = 'palette-group';
      const title = document.createElement('h4');
      title.textContent = group;
      wrap.appendChild(title);
      items.forEach(function (spec) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'palette-item';
        button.dataset.type = spec.type;
        button.dataset.search = (spec.label + ' ' + spec.short + ' ' + spec.hint).toLowerCase();
        button.title = spec.hint;
        button.innerHTML = '<span class="pi-icon">' + iconSvg(spec.type) + '</span>'
          + '<span class="pi-label">' + spec.short + '</span>';
        button.addEventListener('click', function () {
          setTool(state.tool === spec.type ? null : spec.type);
        });
        wrap.appendChild(button);
      });
      host.appendChild(wrap);
    });
  }

  function iconSvg(type) {
    const el = Object.assign({ id: 'preview', type: type, x: 0, y: 0 },
      Rail.defaultsFor(type));
    if (type === 'text') el.text = 'Ст';
    const b = Rail.bbox(el);
    const w = Math.max(b[2] - b[0], 0.6);
    const h = Math.max(b[3] - b[1], 0.9);
    const pad = Math.max(w, h) * 0.10 + 0.12;
    const viewBox = [b[0] - pad, b[1] - pad, w + pad * 2, h + pad * 2].join(' ');
    const node = Rail.Render.elementNode(el, 30);
    const text = new XMLSerializer().serializeToString(node);
    return '<svg viewBox="' + viewBox + '" preserveAspectRatio="xMidYMid meet">'
      + text + '</svg>';
  }

  function fieldRow(spec, value, onChange) {
    const wrap = document.createElement('div');
    wrap.className = 'field';
    const label = document.createElement('label');
    label.textContent = spec.label;
    wrap.appendChild(label);

    let input;
    if (spec.type === 'select') {
      input = document.createElement('select');
      spec.options.forEach(function (opt) {
        const option = document.createElement('option');
        option.value = opt.value;
        option.textContent = opt.label;
        input.appendChild(option);
      });
      input.value = value;
      input.addEventListener('change', function () { onChange(input.value); });
    } else if (spec.type === 'bool') {
      const row = document.createElement('div');
      row.className = 'row';
      input = document.createElement('input');
      input.type = 'checkbox';
      input.checked = !!value;
      input.addEventListener('change', function () { onChange(input.checked); });
      const caption = document.createElement('span');
      caption.textContent = input.checked ? 'да' : 'нет';
      input.addEventListener('change', function () {
        caption.textContent = input.checked ? 'да' : 'нет';
      });
      row.appendChild(input);
      row.appendChild(caption);
      wrap.appendChild(row);
      wrap._input = input;
      return wrap;
    } else if (spec.type === 'textarea') {
      input = document.createElement('textarea');
      input.value = value === undefined || value === null ? '' : value;
      input.addEventListener('input', function () { onChange(input.value); });
    } else if (spec.type === 'color') {
      input = document.createElement('input');
      input.type = 'color';
      let colorValue = value || '#10202e';
      if (String(colorValue).toLowerCase() === '#10202e'
        && document.documentElement.getAttribute('data-theme') === 'dark') {
        colorValue = Rail.Render.THEME.text;
      }
      input.value = colorValue;
      input.addEventListener('input', function () { onChange(input.value); });
    } else if (spec.type === 'number') {
      input = document.createElement('input');
      input.type = 'number';
      if (spec.min !== undefined) input.min = spec.min;
      if (spec.max !== undefined) input.max = spec.max;
      input.step = spec.step || 1;
      input.value = value;
      input.addEventListener('input', function () {
        const num = parseFloat(input.value);
        if (!Number.isNaN(num)) onChange(num);
      });
    } else {
      input = document.createElement('input');
      input.type = 'text';
      input.value = value === undefined || value === null ? '' : value;
      input.addEventListener('input', function () { onChange(input.value); });
      input.addEventListener('keydown', function (event) {
        if (event.key === 'Enter') input.blur();
      });
    }
    wrap.appendChild(input);
    wrap._input = input;
    return wrap;
  }

  /** Панель свойств: схема, один элемент или группа однотипных. */
  function buildPropsPanel() {
    const host = $('#tab-props');
    host.textContent = '';
    const selection = selectedElements();

    if (!selection.length) {
      const note = document.createElement('div');
      note.className = 'empty-note';
      note.innerHTML = '<b>Ничего не выбрано.</b><br>'
        + 'Выберите элемент на схеме или добавьте новый из палитры слева.<br><br>'
        + 'Подсказки:<br>• <kbd>Del</kbd> — удалить выбранное<br>'
        + '• <kbd>Ctrl</kbd>+<kbd>D</kbd> — дублировать<br>'
        + '• <kbd>Ctrl</kbd>+<kbd>C</kbd>/<kbd>V</kbd> — копировать и вставить<br>'
        + '• <kbd>F</kbd> — показать всю схему<br>'
        + '• <kbd>G</kbd> — сетка вкл/выкл<br><br>'
        + 'Карточка станции — на вкладке «Схема».';
      host.appendChild(note);
      return;
    }

    const types = new Set(selection.map(function (el) { return el.type; }));
    const spec = Rail.typeSpec(selection[0].type);
    const head = document.createElement('div');
    head.className = 'el-type-head';
    head.innerHTML = (spec ? spec.label : selection[0].type)
      + '<span class="tag">' + selection.length + ' шт.</span>';
    host.appendChild(head);

    if (types.size > 1) {
      const note = document.createElement('div');
      note.className = 'empty-note';
      note.textContent = 'Выбраны элементы разных типов — доступно только '
        + 'перемещение, копирование и удаление.';
      host.appendChild(note);
      buildElementActions(host);
      return;
    }

    // координаты
    host.appendChild(makeSectionTitle('Положение, клетки'));
    const coordWrap = document.createElement('div');
    coordWrap.className = 'field';
    const row = document.createElement('div');
    row.className = 'row';
    ['x', 'y'].forEach(function (axis) {
      const input = document.createElement('input');
      input.type = 'number';
      input.step = 1;
      input.value = selection[0][axis];
      input.dataset.axis = axis;
      input.addEventListener('input', function () {
        const num = parseFloat(input.value);
        if (Number.isNaN(num)) return;
        pushHistoryDebounced();
        const before = selection.map(function (el) { return el[axis]; });
        selection.forEach(function (el, i) {
          el[axis] = Math.round((num + (before[i] - before[0])) * 1000) / 1000;
        });
        changed({ overlay: true });
      });
      row.appendChild(input);
    });
    coordWrap.appendChild(row);
    host.appendChild(coordWrap);

    host.appendChild(makeSectionTitle('Свойства элемента'));
    spec.props.forEach(function (propSpec) {
      const value = Rail.prop(selection[0], propSpec.key, propSpec.default);
      const field = fieldRow(propSpec, value, function (newValue) {
        pushHistoryDebounced();
        selection.forEach(function (el) { el[propSpec.key] = newValue; });
        changed({ panels: false });
      });
      field.dataset.prop = propSpec.key;
      host.appendChild(field);
    });

    if (selection.length === 1) buildLogicalBlock(host, selection[0]);

    buildElementActions(host);
  }

  function buildSchemePanel() {
    const host = $('#tab-scheme');
    if (!host || host.childElementCount) return;
    const head = document.createElement('div');
    head.className = 'el-type-head';
    head.textContent = 'Карточка станции';
    host.appendChild(head);
    buildSchemeFields(host);
    const note = document.createElement('div');
    note.className = 'empty-note';
    note.innerHTML = 'Масштаб задаёт перевод клеток в метры для ведомостей '
      + 'и таблицы длин путей.';
    host.appendChild(note);
  }

  function buildSchemeFields(host) {
    state.catalog.schemeFields.forEach(function (spec) {
      const value = state.scheme.meta[spec.key];
      const field = fieldRow(spec, value, function (newValue) {
        state.scheme.meta[spec.key] = newValue;
        if (spec.key === 'title') $('#scheme-title').value = newValue;
        markDirty(true);
      });
      field.dataset.scheme = spec.key;
      host.appendChild(field);
    });
  }

  /** Логическая привязка выбранного элемента: путь, маршруты, положения стрелки. */
  function buildLogicalBlock(host, element) {
    const routes = state.scheme.routes || [];

    if (element.type === 'signal') {
      const binding = resolveSignalTrack(element);
      host.appendChild(makeSectionTitle('Логическая привязка'));
      const info = document.createElement('div');
      info.className = 'hint-row';
      info.textContent = 'Путь: ' + (binding.label || 'не определён')
        + (binding.manual ? ' (задан вручную)' : ' (по геометрии)')
        + (binding.distance !== null && binding.distance !== undefined
          ? ' · расстояние ' + binding.distance.toFixed(2) + ' кл.' : '');
      host.appendChild(info);

      const sectionInfo = document.createElement('div');
      sectionInfo.className = 'hint-row';
      const own = sectionsOfElement(element.id);
      sectionInfo.textContent = own.length
        ? 'Участок: ' + own.map(function (s) { return s.name; }).join(', ')
        : 'Участок не определён (обновите вкладку «Участки»).';
      host.appendChild(sectionInfo);

      const used = routes.filter(function (r) { return r.signal === element.id; })
        .sort(function (a, b) {
          return String(a.number || '').localeCompare(String(b.number || ''), 'ru',
            { numeric: true });
        });
      const list = document.createElement('div');
      list.className = 'hint-row';
      if (used.length) {
        list.appendChild(document.createTextNode('Открывает маршруты: '));
        used.forEach(function (route) {
          const chip = document.createElement('button');
          chip.type = 'button';
          chip.className = 'switch-chip';
          chip.textContent = (route.number || '—') + ' · ' + routeTitle(route);
          chip.title = 'Показать трассу маршрута';
          chip.addEventListener('click', function () {
            selectTab('routes');
            state.activeRouteId = route.id;
            buildRoutesPanel();
            renderOverlay();
          });
          list.appendChild(chip);
        });
      } else {
        list.textContent = 'Маршруты по этому светофору не заданы — '
          + 'нажмите «Собрать маршруты» на вкладке «Маршруты».';
      }
      host.appendChild(list);

      if (used.length) {
        const row = document.createElement('div');
        row.className = 'btn-row';
        const button = document.createElement('button');
        button.textContent = 'Открыть вкладку «Маршруты»';
        button.addEventListener('click', function () { selectTab('routes'); });
        row.appendChild(button);
        host.appendChild(row);
      }
      return;
    }

    if (element.type === 'switch') {
      const used = routesOfElement(element.id).sort(function (a, b) {
        return String(a.number || '').localeCompare(String(b.number || ''), 'ru',
          { numeric: true });
      });
      host.appendChild(makeSectionTitle('Маршруты со стрелкой'));
      const own = sectionsOfElement(element.id);
      const sectionInfo = document.createElement('div');
      sectionInfo.className = 'hint-row';
      sectionInfo.textContent = own.length
        ? 'Участок со стрелкой: ' + own.map(function (s) { return s.name; }).join(', ')
        : 'Участок не определён (обновите вкладку «Участки»).';
      host.appendChild(sectionInfo);
      if (!used.length) {
        const note = document.createElement('div');
        note.className = 'hint-row';
        note.textContent = 'Стрелка не входит ни в один маршрут.';
        host.appendChild(note);
        return;
      }
      const list = document.createElement('div');
      used.forEach(function (route) {
        const item = route.switches.find(function (s) { return s.id === element.id; });
        const chip = document.createElement('button');
        chip.type = 'button';
        chip.className = 'switch-chip ' + (item.pos === 'minus' ? 'minus' : 'plus');
        chip.textContent = (route.number || '—')
          + (item.pos === 'minus' ? ' −' : ' +');
        chip.title = routeTitle(route) + ' — показать трассу';
        chip.addEventListener('click', function () {
          selectTab('routes');
          state.activeRouteId = route.id;
          buildRoutesPanel();
          renderOverlay();
        });
        list.appendChild(chip);
      });
      host.appendChild(list);
      return;
    }
  }

  function makeSectionTitle(text) {
    const node = document.createElement('div');
    node.className = 'section-title';
    node.textContent = text;
    return node;
  }

  function buildElementActions(host) {
    const row = document.createElement('div');
    row.className = 'btn-row';
    const actions = [
      ['Дублировать', duplicateSelection],
      ['Копировать', copySelection],
      ['Вставить', pasteClipboard],
      ['Удалить', deleteSelection],
    ];
    actions.forEach(function (pair) {
      const button = document.createElement('button');
      button.textContent = pair[0];
      if (pair[0] === 'Удалить') button.className = 'danger';
      button.addEventListener('click', pair[1]);
      row.appendChild(button);
    });
    host.appendChild(row);
  }

  /** Обновляет поля X/Y без пересборки панели (во время перетаскивания). */
  function syncFieldsFromSelection() {
    const selection = selectedElements();
    if (selection.length !== 1) return;
    const host = $('#tab-props');
    const inputs = host.querySelectorAll('.field input[data-axis]');
    if (inputs.length === 2) {
      inputs[0].value = selection[0].x;
      inputs[1].value = selection[0].y;
    }
    updateHud();
  }

  // ------------------------------------------------------------------ маршруты

  const KIND_LABELS = { train: 'Поездной', shunting: 'Маневровый' };
  const TYPE_LABELS = {
    receive: 'Приём', departure: 'Отправление', through: 'Безостановочный пропуск',
    shunting: 'Маневровый', transmission: 'Передача', hump: 'Горочный',
  };

  function routeTitle(route) {
    return (TYPE_LABELS[route.type] || 'Маршрут')
      + ': ' + (route.fromTrack || '—') + ' → ' + (route.toTrack || '—');
  }

  function buildRoutesPanel() {
    const host = $('#tab-routes');
    if (!host) return;
    host.textContent = '';

    const bar = document.createElement('div');
    bar.className = 'btn-row';
    const buttons = [
      ['Собрать маршруты', buildRoutes, 'Построить маршруты по геометрии схемы'],
      ['+ Маршрут', addRouteManually, 'Добавить маршрут вручную'],
      ['Пересчитать', refreshRoutes, 'Пересчитать враждебность маршрутов'],
      ['Таблицы', openTables, 'Открыть таблицы зависимостей'],
    ];
    buttons.forEach(function (item) {
      const button = document.createElement('button');
      button.textContent = item[0];
      button.title = item[2];
      button.addEventListener('click', item[1]);
      bar.appendChild(button);
    });
    host.appendChild(bar);

    const routes = (state.scheme.routes || []).slice().sort(function (a, b) {
      return String(a.number || '').localeCompare(String(b.number || ''), 'ru',
        { numeric: true });
    });

    const hint = document.createElement('div');
    hint.className = 'hint-row';
    hint.textContent = routes.length
      ? 'Всего маршрутов: ' + routes.length
        + '. Выберите маршрут, чтобы увидеть трассу на схеме.'
      : 'Маршруты не заданы. Нажмите «Собрать маршруты» — они будут построены '
        + 'по светофорам и путевому развитию.';
    host.appendChild(hint);

    const list = document.createElement('div');
    list.className = 'routes-list';
    routes.forEach(function (route) {
      const item = document.createElement('div');
      item.className = 'route-item'
        + (route.id === state.activeRouteId ? ' active' : '');
      const title = document.createElement('div');
      title.className = 'route-title';
      const num = document.createElement('span');
      num.className = 'route-num';
      num.textContent = route.number || '—';
      title.appendChild(num);
      title.appendChild(document.createTextNode(routeTitle(route)));
      item.appendChild(title);

      const meta = document.createElement('div');
      meta.className = 'route-meta';
      const switches = (route.switches || []).map(function (sw) {
        const element = elementById(sw.id);
        return '№' + (element ? (Rail.prop(element, 'number', '') || '?') : '?')
          + (sw.pos === 'minus' ? '−' : '+');
      }).join(', ');
      meta.textContent = 'Светофор ' + (route.signalLabel || '—')
        + ' · ' + (KIND_LABELS[route.kind] || '')
        + ' · стрелки: ' + (switches || 'нет')
        + ((route.hostile || []).length
          ? ' · враждебных: ' + route.hostile.length : '');
      item.appendChild(meta);

      item.tabIndex = 0;
      item.setAttribute('role', 'button');
      item.addEventListener('click', function () { selectRoute(route.id); });
      item.addEventListener('keydown', function (event) {
        if (event.target !== item) return;
        if (event.key === 'Enter' || event.key === ' ') {
          event.preventDefault();
          selectRoute(route.id);
        }
      });
      list.appendChild(item);
    });
    host.appendChild(list);

    const route = activeRoute();
    if (route) buildRouteForm(host, route);
  }

  function selectRoute(id) {
    state.activeRouteId = (state.activeRouteId === id) ? null : id;
    buildRoutesPanel();
    renderOverlay();
  }

  function buildRouteForm(host, route) {
    const form = document.createElement('div');
    form.className = 'route-form';
    const head = document.createElement('div');
    head.className = 'el-type-head';
    head.innerHTML = 'Маршрут <span class="tag">'
      + (route.auto ? 'собран автоматически' : 'задан вручную') + '</span>';
    form.appendChild(head);

    host.appendChild(form);

    // светофор маршрута
    const signalField = document.createElement('div');
    signalField.className = 'field';
    const signalLabel = document.createElement('label');
    signalLabel.textContent = 'Светофор маршрута';
    signalField.appendChild(signalLabel);
    const signalSelect = document.createElement('select');
    elements().filter(function (el) { return el.type === 'signal'; })
      .forEach(function (el) {
        const option = document.createElement('option');
        option.value = el.id;
        option.textContent = String(Rail.prop(el, 'label', '') || 'без литера')
          + ' (' + (Rail.prop(el, 'purpose', '') || '') + ')';
        signalSelect.appendChild(option);
      });
    signalSelect.value = route.signal;
    signalSelect.addEventListener('change', function () {
      route.signal = signalSelect.value;
      const found = elementById(route.signal);
      route.signalLabel = found ? String(Rail.prop(found, 'label', '') || '') : '';
      markDirty(true);
      buildRoutesPanel();
    });
    signalField.appendChild(signalSelect);
    form.appendChild(signalField);

    state.catalog.routeFields.forEach(function (spec) {
      const field = fieldRow(spec, route[spec.key], function (value) {
        pushHistoryDebounced();
        route[spec.key] = value;
        markDirty(true);
        if (spec.key === 'number' || spec.key === 'name') {
          const item = document.querySelector('.route-item.active .route-num');
          if (item && spec.key === 'number') item.textContent = value || '—';
        }
      });
      form.appendChild(field);
    });

    // стрелки маршрута
    const switchTitle = document.createElement('div');
    switchTitle.className = 'section-title';
    switchTitle.textContent = 'Стрелки в маршруте';
    form.appendChild(switchTitle);
    const switches = document.createElement('div');
    switches.className = 'switch-cell';
    if (!(route.switches || []).length) {
      switches.appendChild(document.createTextNode('без стрелок'));
      switches.className += ' muted';
    }
    (route.switches || []).forEach(function (item) {
      const element = elementById(item.id);
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'switch-chip ' + (item.pos === 'minus' ? 'minus' : 'plus');
      chip.textContent = '№' + (element ? (Rail.prop(element, 'number', '') || '?') : '?')
        + (item.pos === 'minus' ? ' −' : ' +');
      chip.title = 'Переключить положение (по прямому / по отклонению)';
      chip.addEventListener('click', function () {
        item.pos = item.pos === 'minus' ? 'plus' : 'minus';
        markDirty(true);
        buildRoutesPanel();
        renderOverlay();
        scheduleRouteHostility();
      });
      switches.appendChild(chip);
    });
    form.appendChild(switches);

    const hostile = (route.hostile || []).map(function (id) {
      const other = (state.scheme.routes || []).find(function (r) { return r.id === id; });
      return other ? (other.number || '?') : '?';
    }).join(', ');
    const hostileRow = document.createElement('div');
    hostileRow.className = 'hint-row';
    hostileRow.textContent = 'Враждебные маршруты: ' + (hostile || 'нет');
    form.appendChild(hostileRow);

    buildRouteSections(form, route);

    const actions = document.createElement('div');
    actions.className = 'btn-row';
    const locate = document.createElement('button');
    locate.textContent = 'Показать начало';
    locate.addEventListener('click', function () {
      const signal = elementById(route.signal);
      if (!signal) return;
      state.selection = new Set([signal.id]);
      buildPropsPanel();
      updateHud();
      centerOn(signal.x, signal.y);
    });
    actions.appendChild(locate);

    const remove = document.createElement('button');
    remove.className = 'danger';
    remove.textContent = 'Удалить маршрут';
    remove.addEventListener('click', function () { removeRoute(route); });
    actions.appendChild(remove);
    form.appendChild(actions);
  }

  function centerOn(x, y) {
    const v = state.view;
    setView(x - v.w / 2, y - v.h / 2, v.w, v.h);
  }

  // ------------------------------------------------- маршрут по участкам пути

  function nextSections(chain) {
    if (!chain.length) return state.sections.slice();
    const last = sectionById(chain[chain.length - 1]);
    if (!last) return state.sections.slice();
    return state.sections.filter(function (section) {
      return chain.indexOf(section.id) < 0 && sectionsAdjacent(last, section);
    });
  }

  function buildRouteSections(form, route) {
    const title = document.createElement('div');
    title.className = 'section-title';
    title.textContent = 'Участки маршрута';
    form.appendChild(title);

    const chain = (route.sections || []).slice();
    const box = document.createElement('div');
    box.className = 'switch-cell';
    if (!state.sections.length) {
      box.classList.add('muted');
      box.textContent = 'Участки ещё не рассчитаны.';
    } else if (!chain.length) {
      box.classList.add('muted');
      box.textContent = 'Цепочка участков пуста — добавьте первый участок.';
    }
    chain.forEach(function (key, index) {
      const section = sectionById(key);
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'switch-chip';
      chip.textContent = (index + 1) + '. ' + (section ? section.name : '?');
      chip.title = 'Убрать этот участок и все следующие за ним';
      chip.addEventListener('click', function () {
        route.sections = chain.slice(0, index);
        markDirty(true);
        buildRoutesPanel();
        renderOverlay();
      });
      box.appendChild(chip);
    });
    form.appendChild(box);

    const available = document.createElement('div');
    available.className = 'switch-cell';
    const candidates = nextSections(chain);
    if (!candidates.length) {
      available.classList.add('muted');
      available.textContent = chain.length
        ? 'Продолжение не найдено — маршрут закончен.'
        : 'Нет доступных участков.';
    }
    candidates.slice(0, 14).forEach(function (section) {
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'switch-chip plus';
      chip.textContent = '+ ' + section.name;
      chip.title = 'Добавить участок «' + section.name + '»';
      chip.addEventListener('click', function () {
        route.sections = chain.concat([section.id]);
        markDirty(true);
        buildRoutesPanel();
        renderOverlay();
      });
      available.appendChild(chip);
    });
    form.appendChild(available);

    const actions = document.createElement('div');
    actions.className = 'btn-row';

    const apply = document.createElement('button');
    apply.className = 'primary';
    apply.textContent = 'Пересчитать по участкам';
    apply.title = 'Построить трассу и положения стрелок по цепочке участков';
    apply.addEventListener('click', function () { applyRouteSections(route); });
    actions.appendChild(apply);

    const pick = document.createElement('button');
    const picking = state.sectionPickRoute === route.id;
    pick.className = picking ? 'toggle on' : '';
    pick.textContent = picking ? 'Щёлкайте по схеме…' : 'Указывать на схеме';
    pick.addEventListener('click', function () {
      state.sectionPickRoute = picking ? null : route.id;
      state.activeRouteId = route.id;
      buildRoutesPanel();
      renderOverlay();
      if (!picking) toast('Щёлкайте по участкам на схеме, чтобы добавить их в маршрут');
    });
    actions.appendChild(pick);

    const start = document.createElement('button');
    start.textContent = 'От светофора';
    start.title = 'Начать цепочку с участка, в котором стоит светофор маршрута';
    start.addEventListener('click', function () {
      const signal = elementById(route.signal);
      if (!signal) { toast('У маршрута не указан светофор'); return; }
      const found = nearestSection([signal.x, signal.y], 1.0);
      if (!found) { toast('Не удалось определить участок светофора'); return; }
      route.sections = [found.section.id];
      markDirty(true);
      buildRoutesPanel();
      renderOverlay();
    });
    actions.appendChild(start);

    form.appendChild(actions);
  }

  async function applyRouteSections(route) {
    try {
      const data = await api('/api/routes/from-sections', {
        method: 'POST',
        body: JSON.stringify({
          scheme: state.scheme,
          sections: route.sections || [],
          signal: route.signal,
          routeId: route.id,
        }),
      });
      const built = data.route;
      ['path', 'switches', 'sections', 'toSignal', 'toTrack', 'fromTrack',
        'length', 'direction'].forEach(function (key) {
        route[key] = built[key];
      });
      route.auto = false;
      markDirty(true);
      pushHistory();
      buildRoutesPanel();
      renderOverlay();
      scheduleValidation();
      toast('Маршрут построен по участкам: стрелок ' + (route.switches || []).length);
    } catch (error) {
      toast('Не удалось построить маршрут: ' + error.message);
    }
  }

  function appendSectionToPicked(section) {
    const route = (state.scheme.routes || []).find(function (item) {
      return item.id === state.sectionPickRoute;
    });
    if (!route) { state.sectionPickRoute = null; return; }
    const chain = (route.sections || []).slice();
    if (chain.indexOf(section.id) >= 0) {
      toast('Участок «' + section.name + '» уже в маршруте');
      return;
    }
    if (chain.length && !sectionsAdjacent(sectionById(chain[chain.length - 1]), section)) {
      toast('Участок «' + section.name + '» не граничит с предыдущим');
      return;
    }
    chain.push(section.id);
    route.sections = chain;
    markDirty(true);
    buildRoutesPanel();
    renderOverlay();
    toast('Добавлен участок «' + section.name + '»');
  }

  function removeRoute(route) {
    state.scheme.routes = (state.scheme.routes || []).filter(function (item) {
      return item.id !== route.id;
    });
    if (state.activeRouteId === route.id) state.activeRouteId = null;
    markDirty(true);
    pushHistory();
    buildRoutesPanel();
    renderOverlay();
    scheduleValidation();
    toast('Маршрут «' + routeTitle(route) + '» удалён', {
      action: { label: 'Отменить', onClick: function () { undo(); } },
    });
  }

  function addRouteManually() {
    const signals = elements().filter(function (el) { return el.type === 'signal'; });
    const first = signals[0];
    const route = {
      id: Rail.newId(),
      number: String((state.scheme.routes || []).length + 1),
      name: 'Новый маршрут',
      kind: 'train',
      type: 'receive',
      signal: first ? first.id : '',
      signalLabel: first ? String(Rail.prop(first, 'label', '') || '') : '',
      aspect: 'green',
      direction: 'odd',
      fromTrack: '', toTrack: '', toSignal: '',
      switches: [], hostile: [], note: '', auto: false, path: [], length: 0,
    };
    state.scheme.routes = state.scheme.routes || [];
    state.scheme.routes.push(route);
    state.activeRouteId = route.id;
    markDirty(true);
    pushHistory();
    buildRoutesPanel();
    renderOverlay();
  }

  async function buildRoutes() {
    const existing = state.scheme.routes || [];
    if (existing.length && !window.confirm('Заново построить маршруты по геометрии схемы?\n'
      + 'Ручные маршруты и номера сохранятся, авто-маршруты будут пересобраны.')) return;
    try {
      const data = await api('/api/routes/build', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme, keepManual: true }),
      });
      state.scheme.routes = data.routes;
      state.activeRouteId = null;
      markDirty(true);
      pushHistory();
      buildRoutesPanel();
      renderOverlay();
      scheduleValidation();
      toast('Собрано маршрутов: ' + data.routes.length
        + (data.stats.dropped ? ', отброшено вариантов: ' + data.stats.dropped : '')
        + (data.stats.skippedSignals.length
          ? '. Без маршрутов: ' + data.stats.skippedSignals.join(', ') : ''), { type: 'ok' });
    } catch (error) {
      toast('Не удалось собрать маршруты: ' + error.message, { type: 'error' });
    }
  }

  async function refreshRoutes() {
    try {
      const data = await api('/api/routes/refresh', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.scheme.routes = data.routes;
      markDirty(true);
      buildRoutesPanel();
      renderOverlay();
      toast('Враждебность пересчитана');
    } catch (error) {
      toast(error.message);
    }
  }

  function openTables() {
    const win = window.open('about:blank', 'schemeTables_' + state.schemeId,
      'width=1280,height=860,resizable=yes,scrollbars=yes');
    if (!win) {
      toast('Разрешите всплывающие окна для открытия таблиц', { type: 'warn' });
      return;
    }
    ensureSaved().then(function (ok) {
      if (!ok) {
        try { win.close(); } catch (error) { /* окно уже закрыто */ }
        toast('Не удалось сохранить схему — открытие таблиц отменено', { type: 'error' });
        return;
      }
      win.location.href = window.location.origin + '/tables/' + state.schemeId;
    });
  }

  const scheduleRouteHostility = debounce(function () {
    api('/api/routes/refresh', {
      method: 'POST',
      body: JSON.stringify({ scheme: state.scheme }),
    }).then(function (data) {
      state.scheme.routes = data.routes;
      buildRoutesPanel();
      renderOverlay();
    }).catch(function () { /* не критично */ });
  }, 900);

  // ------------------------------------------------------- проверка и ведомости

  const runValidation = debounce(async function () {
    try {
      const data = await api('/api/validate', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.validationError = null;
      state.issues = data.issues || [];
      updateIssueBadge(data.summary);
      if (!$('#tab-check').classList.contains('hidden')) renderIssues(data);
    } catch (error) {
      state.validationError = error.message || 'сервер недоступен';
      const badge = $('#issue-badge');
      if (badge) {
        badge.textContent = '!';
        badge.classList.remove('ok', 'warn', 'error');
        badge.classList.add('error');
        badge.title = 'Проверка недоступна: ' + state.validationError;
      }
      const host = $('#tab-check');
      if (host && !host.classList.contains('hidden')) {
        host.textContent = 'Не удалось выполнить проверку: ' + state.validationError;
      }
    }
  }, 700);

  function scheduleValidation() { runValidation(); }

  function updateIssueBadge(summary) {
    const badge = $('#issue-badge');
    const errors = state.issues.filter(function (i) { return i.level === 'error'; }).length;
    const warnings = state.issues.filter(function (i) { return i.level === 'warning'; }).length;
    badge.textContent = errors + warnings;
    badge.classList.remove('error', 'warn', 'ok');
    if (errors) badge.classList.add('error');
    else if (warnings) badge.classList.add('warn');
    else badge.classList.add('ok');
    badge.title = state.validationError
      ? 'Проверка недоступна: ' + state.validationError
      : 'Ошибок: ' + errors + ', предупреждений: ' + warnings
        + (summary ? '' : '');
  }

  function renderIssues(data) {
    const host = $('#tab-check');
    host.textContent = '';
    const summary = data.summary || {};

    const grid = document.createElement('div');
    grid.className = 'stat-grid';
    [
      ['Элементов', summary.total || 0],
      ['Стрелок', summary.switches || 0],
      ['Светофоров', summary.signals || 0],
      ['Длина, м', summary.totalMeters || 0],
    ].forEach(function (pair) {
      const stat = document.createElement('div');
      stat.className = 'stat';
      stat.innerHTML = '<b>' + pair[1] + '</b><span>' + pair[0] + '</span>';
      grid.appendChild(stat);
    });
    host.appendChild(grid);

    const issues = data.issues || [];
    if (!issues.length) {
      const ok = document.createElement('div');
      ok.className = 'empty-note';
      ok.textContent = 'Замечаний нет — схема заполнена корректно.';
      host.appendChild(ok);
      return;
    }
    issues.forEach(function (issue) {
      const node = document.createElement('div');
      node.className = 'issue issue-' + issue.level;
      node.textContent = issue.message;
      if (issue.ids && issue.ids.length) {
        node.title = 'Показать элемент на схеме';
        node.tabIndex = 0;
        node.setAttribute('role', 'button');
        const jump = function () {
          state.selection = new Set(issue.ids);
          const first = elementById(issue.ids[0]);
          if (first) centerOn(first.x, first.y);
          state.flashIds = new Set(issue.ids);
          state.flashUntil = Date.now() + 1500;
          selectTab('props');
          buildPropsPanel();
          renderOverlay();
          updateHud();
          setTimeout(function () {
            if (Date.now() >= state.flashUntil) { state.flashIds = null; renderOverlay(); }
          }, 1550);
        };
        node.addEventListener('click', jump);
        node.addEventListener('keydown', function (event) {
          if (event.key === 'Enter' || event.key === ' ') { event.preventDefault(); jump(); }
        });
      }
      host.appendChild(node);
    });
  }

  const runReport = debounce(async function () {
    const host = $('#tab-report');
    host.textContent = 'Загрузка…';
    try {
      const data = await api('/api/report', {
        method: 'POST',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      renderReport(data);
    } catch (error) {
      host.textContent = 'Не удалось построить ведомости: ' + error.message;
    }
  }, 600);

  function renderReport(data) {
    const host = $('#tab-report');
    host.textContent = '';

    const makeTable = function (title, columns, rows, emptyText) {
      const head = document.createElement('div');
      head.className = 'section-title';
      head.textContent = title;
      host.appendChild(head);
      if (!rows.length) {
        const note = document.createElement('div');
        note.className = 'empty-note';
        note.textContent = emptyText;
        host.appendChild(note);
        return;
      }
      const table = document.createElement('table');
      table.className = 'report-table';
      const thead = document.createElement('thead');
      const tr = document.createElement('tr');
      columns.forEach(function (c) {
        const th = document.createElement('th');
        th.textContent = c;
        tr.appendChild(th);
      });
      thead.appendChild(tr);
      table.appendChild(thead);
      const tbody = document.createElement('tbody');
      rows.forEach(function (row) {
        const line = document.createElement('tr');
        row.forEach(function (cell) {
          const td = document.createElement('td');
          td.textContent = cell;
          line.appendChild(td);
        });
        tbody.appendChild(line);
      });
      table.appendChild(tbody);
      host.appendChild(table);
    };

    makeTable('Стрелочные переводы',
      ['№', 'Тип', 'Марка', 'Сторона', 'Откл.', 'X', 'Y'],
      data.switches.map(function (r) {
        return [r.number, r.kind, r.mark, r.hand, r.branch, r.x, r.y];
      }), 'Стрелочных переводов нет.');

    makeTable('Пути',
      ['Путь', 'Назначение', 'Клеток', 'Метров', 'X', 'Y'],
      data.tracks.map(function (r) {
        return [r.label, r.kind, r.cells, r.meters, r.x, r.y];
      }), 'Путей нет.');

    const head = document.createElement('div');
    head.className = 'section-title';
    head.textContent = 'Таблица основных маршрутов';
    host.appendChild(head);
    const depHost = document.createElement('div');
    depHost.className = 'dep-inspector';
    host.appendChild(depHost);
    Rail.renderDependencyTable(depHost, data.dependencyTable, {});

    makeTable('Светофоры',
      ['Литер', 'Назначение', 'Тип', 'Путь', 'Показание', 'Маршруты'],
      data.signals.map(function (r) {
        return [r.label, r.purpose, r.kind, r.track, r.aspect, r.routes || '—'];
      }), 'Светофоров нет.');

    const meta = data.meta || {};
    const note = document.createElement('div');
    note.className = 'empty-note';
    note.innerHTML = '<b>Итого:</b> путей — ' + data.tracks.length
      + ', стрелок — ' + data.switches.length
      + ', светофоров — ' + data.signals.length
      + '.<br>Масштаб: 1 клетка = ' + (meta.scale || 5) + ' м. '
      + 'Общая длина путевого развития: ' + (data.summary.totalMeters || 0) + ' м.';
    host.appendChild(note);
  }

  // ------------------------------------------------------------------ экспорт

  function standaloneSvg(options) {
    options = options || {};
    const g = Rail.grid();
    const b = Rail.schemeBBox(elements(), 2);
    const width = (b[2] - b[0]) * g;
    const height = (b[3] - b[1]) * g;
    const root = mkSvg('svg', {
      xmlns: SVG_NS, width: width, height: height,
      viewBox: [b[0], b[1], b[2] - b[0], b[3] - b[1]].join(' '),
    });
    root.appendChild(mkSvg('rect', {
      x: b[0], y: b[1], width: b[2] - b[0], height: b[3] - b[1], fill: '#ffffff',
    }));

    if (options.frame) {
      const meta = state.scheme.meta;
      const line1 = mkSvg('text', {
        x: b[0] + 8 / g, y: b[3] - 30 / g, 'font-size': 15 / g,
        'font-family': "'Segoe UI', Arial, sans-serif", 'font-weight': '700',
        fill: '#10202e',
      });
      line1.textContent = meta.title || '';
      root.appendChild(line1);
      const line2 = mkSvg('text', {
        x: b[2] - 8 / g, y: b[3] - 30 / g, 'font-size': 11.5 / g,
        'text-anchor': 'end', 'font-family': "'Segoe UI', Arial, sans-serif",
        fill: '#5b6b7c',
      });
      line2.textContent = 'Масштаб: 1 клетка = ' + (meta.scale || 5) + ' м';
      root.appendChild(line2);
      const line3 = mkSvg('text', {
        x: b[0] + 8 / g, y: b[3] - 12 / g, 'font-size': 11 / g,
        'font-family': "'Segoe UI', Arial, sans-serif", fill: '#5b6b7c',
      });
      line3.textContent = 'Станция: ' + (meta.station || '—') + '   Составил: '
        + (meta.author || '—');
      root.appendChild(line3);
    }

    const ordered = elements().slice().sort(function (a, b2) {
      return Rail.zOf(a.type) - Rail.zOf(b2.type);
    });
    const previousTheme = Rail.Render.currentTheme ? Rail.Render.currentTheme() : 'light';
    if (Rail.Render.setTheme) Rail.Render.setTheme('light');
    try {
      ordered.forEach(function (el) {
        root.appendChild(Rail.Render.elementNode(el, g));
      });
    } finally {
      if (Rail.Render.setTheme) Rail.Render.setTheme(previousTheme);
    }
    return '<?xml version="1.0" encoding="UTF-8"?>\n'
      + new XMLSerializer().serializeToString(root);
  }

  function download(blob, filename) {
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = filename;
    document.body.appendChild(link);
    link.click();
    document.body.removeChild(link);
    setTimeout(function () { URL.revokeObjectURL(url); }, 4000);
  }

  function fileStem() {
    const title = state.scheme.meta.title || 'shema';
    return title.replace(/[^\wа-яА-ЯёЁ \-()]/g, '_').slice(0, 60).trim() || 'shema';
  }

  const arduinoState = {
    code: '',
    data: null,
    swMode: 'toggle',
    swPin: 5,
    signalMode: 'auto',
    board: 'auto',
    servoMode: 'auto',
    boards: 1,
    rev: -1,
  };

  /** Модальные окна: удержание фокуса внутри и возврат фокуса при закрытии. */
  let modalReturnFocus = null;

  function trapModalKeydown(event) {
    if (event.key !== 'Tab') return;
    const dialog = event.currentTarget;
    const focusable = Array.prototype.slice.call(dialog.querySelectorAll(
      'button:not([disabled]), select:not([disabled]), input:not([disabled]), '
      + 'textarea:not([disabled]), a[href], [tabindex="0"]'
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

  function showModal(dialog) {
    if (!dialog) return;
    modalReturnFocus = document.activeElement;
    dialog.classList.remove('hidden');
    dialog.addEventListener('keydown', trapModalKeydown);
    const focusTarget = dialog.querySelector(
      '.modal-head button:not([disabled]), .arduino-code, [tabindex="0"]');
    if (focusTarget) focusTarget.focus();
  }

  function hideModal(dialog) {
    if (!dialog) return;
    dialog.classList.add('hidden');
    dialog.removeEventListener('keydown', trapModalKeydown);
    if (modalReturnFocus && typeof modalReturnFocus.focus === 'function') {
      modalReturnFocus.focus();
    }
    modalReturnFocus = null;
  }

  function setModalBusy(dialog, selectors, busy) {
    if (!dialog) return;
    selectors.forEach(function (selector) {
      const node = dialog.querySelector(selector);
      if (node) node.disabled = busy;
    });
  }

  // крестик закрытия не блокируем — окно можно закрыть и во время генерации
  const ARDUINO_BUTTONS = ['#arduino-refresh', '#arduino-copy', '#arduino-download',
    '#arduino-download-zip'];

  async function generateArduino(data) {
    try {
      const result = await api('/api/arduino', {
        method: 'POST',
        body: JSON.stringify(Object.assign({
          scheme: state.scheme,
          sw_mode: arduinoState.swMode,
          signal_mode: arduinoState.signalMode,
          board: arduinoState.board,
          servo_mode: arduinoState.servoMode,
          boards: arduinoState.boards,
        }, data || {})),
      });
      arduinoState.code = result.code || '';
      arduinoState.data = result;
      arduinoState.rev = state.rev;
      renderArduinoDialog();
      return result;
    } catch (error) {
      toast('Ошибка генерации скетча: ' + error.message, { type: 'error' });
      throw error;
    }
  }

  async function refreshArduinoPreview() {
    const dialog = $('#arduino-dialog');
    $('#arduino-code').textContent = 'Генерация кода…';
    $('#arduino-meta').textContent = '';
    $('#arduino-warnings').innerHTML = '';
    setModalBusy(dialog, ARDUINO_BUTTONS, true);
    try {
      await generateArduino();
    } catch (error) {
      arduinoState.code = '';
      arduinoState.data = null;
      arduinoState.rev = -1;
      $('#arduino-code').textContent = 'Ошибка генерации: ' + error.message;
    } finally {
      setModalBusy(dialog, ARDUINO_BUTTONS, false);
    }
  }

  async function openArduinoDialog() {
    const dialog = $('#arduino-dialog');
    if (!dialog) return;
    const mode = $('#arduino-mode');
    if (mode) mode.value = arduinoState.swMode;
    const signalMode = $('#arduino-signal-mode');
    if (signalMode) signalMode.value = arduinoState.signalMode;
    const board = $('#arduino-board');
    if (board) board.value = arduinoState.board;
    const servoMode = $('#arduino-servo-mode');
    if (servoMode) servoMode.value = arduinoState.servoMode;
    const boards = $('#arduino-boards');
    if (boards) boards.value = String(arduinoState.boards);
    showModal(dialog);
    await refreshArduinoPreview();
  }

  function closeArduinoDialog() {
    hideModal($('#arduino-dialog'));
  }

  function renderArduinoDialog() {
    if (!arduinoState.data) return;
    const data = arduinoState.data;
    const codeNode = $('#arduino-code');
    const metaNode = $('#arduino-meta');
    const warningsNode = $('#arduino-warnings');
    if (codeNode) codeNode.textContent = arduinoState.code;
    if (metaNode) {
      const signalCount = (data.signals || []).length;
      const pcfCount = (data.pcfModules || []).length;
      const pcaCount = (data.pcaModules || []).length;
      const boardsCount = data.boards || 1;
      const boardLabel = data.board === 'mega' ? 'Mega 2560' : 'Nano/Uno';
      const servoLabel = data.servoMode === 'pca9685'
        ? 'PCA9685' : (data.servoMode === 'arduino' ? 'Arduino-пины' : 'авто');
      metaNode.textContent = 'Стрелок: ' + (data.arrows || []).length
        + ' · светофоров: ' + signalCount
        + (pcfCount ? ' (PCF8574 модулей: ' + pcfCount + ')' : '')
        + (pcaCount ? ' (PCA9685 модулей: ' + pcaCount + ')' : '')
        + ' · плата: ' + boardLabel
        + ' · сервоприводы: ' + servoLabel
        + (boardsCount > 1 ? ' · плат: ' + boardsCount : '')
        + ' · режим: ' + (data.swMode || arduinoState.swMode)
        + (data.swPin ? ' (SW_PIN ' + data.swPin + ')' : '')
        + ' · строк: ' + arduinoState.code.split('\n').length;
    }
    if (warningsNode) {
      const warnings = data.warnings || [];
      warningsNode.innerHTML = '';
      warnings.forEach(function (text) {
        const line = document.createElement('div');
        line.className = 'arduino-warning';
        line.textContent = text;
        warningsNode.appendChild(line);
      });
      warningsNode.classList.toggle('hidden', !warnings.length);
    }
  }

  function copyArduinoCode() {
    if (!arduinoState.code) return;
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(arduinoState.code).then(function () {
        toast('Код скопирован в буфер обмена');
      }, function () {
        toast('Не удалось скопировать код');
      });
    } else {
      const area = document.createElement('textarea');
      area.value = arduinoState.code;
      document.body.appendChild(area);
      area.select();
      document.execCommand('copy');
      document.body.removeChild(area);
      toast('Код скопирован в буфер обмена');
    }
  }

  function downloadArduinoCode() {
    if (!arduinoState.code) return;
    const data = arduinoState.data || {};
    if ((data.boardPlans || []).length > 1) {
      toast('Для нескольких плат скачиваю ZIP со скетчами для каждой платы');
      downloadArduinoZip();
      return;
    }
    download(new Blob([arduinoState.code], { type: 'text/plain;charset=utf-8' }),
      fileStem() + '.ino');
    toast('Arduino-скетч сохранён');
  }

  async function downloadArduinoZip() {
    try {
      const response = await fetch('/api/arduino.zip', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          scheme: state.scheme,
          sw_mode: arduinoState.swMode,
          signal_mode: arduinoState.signalMode,
          board: arduinoState.board,
          servo_mode: arduinoState.servoMode,
          boards: arduinoState.boards,
        }),
      });
      if (!response.ok) {
        const text = await response.text();
        let data = null;
        try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
        throw new Error((data && data.error) || ('Ошибка ' + response.status));
      }
      const blob = await response.blob();
      download(blob, fileStem() + '-arduino.zip');
      toast('Arduino-проект с библиотеками сохранён (ZIP)');
    } catch (error) {
      toast('Ошибка сборки ZIP: ' + error.message);
    }
  }

  async function exportArduino() {
    if (!arduinoState.code || arduinoState.rev !== state.rev) return openArduinoDialog();
    downloadArduinoCode();
  }

  async function downloadSimulide() {
    try {
      const response = await fetch('/api/simulide.sim1', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          scheme: state.scheme,
          sw_mode: arduinoState.swMode,
          signal_mode: arduinoState.signalMode || 'auto',
        }),
      });
      if (!response.ok) {
        const text = await response.text();
        let data = null;
        try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
        throw new Error((data && data.error) || ('Ошибка ' + response.status));
      }
      const blob = await response.blob();
      download(blob, fileStem() + '.sim1');
      toast('Схема SimulIDE сохранена (.sim1)');
    } catch (error) {
      toast('Ошибка генерации .sim1: ' + error.message, { type: 'error' });
    }
  }

  // -------------------------------------------------------- ТЗ для SimulEDU

  const simuleduState = {
    data: null,
    text: '',
    rev: -1,
  };

  const SIMULEDU_BUTTONS = ['#simuledu-refresh', '#simuledu-copy', '#simuledu-download',
    '#simuledu-download-text'];

  async function generateSimuledu(data) {
    try {
      const result = await api('/api/simuledu-tz', {
        method: 'POST',
        body: JSON.stringify(Object.assign({ scheme: state.scheme }, data || {})),
      });
      simuleduState.data = result.tz || null;
      simuleduState.text = result.text || '';
      simuleduState.rev = state.rev;
      renderSimuleduDialog();
      return result;
    } catch (error) {
      toast('Ошибка генерации ТЗ: ' + error.message, { type: 'error' });
      throw error;
    }
  }

  async function refreshSimuleduPreview() {
    const dialog = $('#simuledu-dialog');
    $('#simuledu-code').textContent = 'Генерация ТЗ…';
    $('#simuledu-meta').textContent = '';
    $('#simuledu-warnings').innerHTML = '';
    setModalBusy(dialog, SIMULEDU_BUTTONS, true);
    try {
      await generateSimuledu();
    } catch (error) {
      simuleduState.data = null;
      simuleduState.text = '';
      simuleduState.rev = -1;
      $('#simuledu-code').textContent = 'Ошибка генерации ТЗ: ' + error.message;
    } finally {
      setModalBusy(dialog, SIMULEDU_BUTTONS, false);
    }
  }

  async function openSimuleduDialog() {
    const dialog = $('#simuledu-dialog');
    if (!dialog) return;
    showModal(dialog);
    await refreshSimuleduPreview();
  }

  function closeSimuleduDialog() {
    hideModal($('#simuledu-dialog'));
  }

  function renderSimuleduDialog() {
    if (!simuleduState.data) return;
    const data = simuleduState.data;
    const codeNode = $('#simuledu-code');
    const metaNode = $('#simuledu-meta');
    const warningsNode = $('#simuledu-warnings');
    if (codeNode) codeNode.textContent = simuleduState.text;
    const counts = data.counts || {};
    if (metaNode) {
      metaNode.textContent = 'устройств: ' + (counts.devices || 0)
        + ' · сервоприводы: ' + (counts.servos || 0)
        + ' · светодиоды: ' + (counts.leds || 0)
        + ' · PCF8574: ' + (counts.pcfModules || 0)
        + ' · переключатели: ' + (counts.toggles || 0)
        + ' · маршруты: ' + (counts.routes || 0);
    }
    if (warningsNode) {
      const warnings = data.warnings || [];
      warningsNode.innerHTML = '';
      warnings.forEach(function (text) {
        const line = document.createElement('div');
        line.className = 'arduino-warning';
        line.textContent = text;
        warningsNode.appendChild(line);
      });
      warningsNode.classList.toggle('hidden', !warnings.length);
    }
  }

  function copySimuleduText() {
    if (!simuleduState.text) return;
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(simuleduState.text).then(function () {
        toast('Текст ТЗ скопирован в буфер обмена');
      }, function () {
        toast('Не удалось скопировать ТЗ');
      });
    } else {
      const area = document.createElement('textarea');
      area.value = simuleduState.text;
      document.body.appendChild(area);
      area.select();
      document.execCommand('copy');
      document.body.removeChild(area);
      toast('Текст ТЗ скопирован в буфер обмена');
    }
  }

  function downloadSimuleduJson() {
    if (!simuleduState.data) return;
    download(new Blob([JSON.stringify(simuleduState.data, null, 2)],
      { type: 'application/json;charset=utf-8' }), 'tz-simuledu-' + fileStem() + '.json');
    toast('ТЗ для SimulEDU сохранено (JSON)');
  }

  function downloadSimuleduText() {
    if (!simuleduState.text) return;
    download(new Blob([simuleduState.text], { type: 'text/plain;charset=utf-8' }),
      'tz-simuledu-' + fileStem() + '.txt');
    toast('ТЗ для SimulEDU сохранено (TXT)');
  }

  async function exportSimuleduTz() {
    if (simuleduState.data && simuleduState.rev === state.rev) return downloadSimuleduJson();
    await openSimuleduDialog();
  }

  function exportPng(scale) {
    const text = standaloneSvg({ frame: true });
    const blob = new Blob([text], { type: 'image/svg+xml;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const image = new Image();
    image.onload = function () {
      const factor = scale || 2;
      const canvas = document.createElement('canvas');
      canvas.width = Math.round(image.width * factor) || 1600;
      canvas.height = Math.round(image.height * factor) || 900;
      const ctx = canvas.getContext('2d');
      ctx.fillStyle = '#ffffff';
      ctx.fillRect(0, 0, canvas.width, canvas.height);
      ctx.drawImage(image, 0, 0, canvas.width, canvas.height);
      URL.revokeObjectURL(url);
      canvas.toBlob(function (png) {
        if (png) download(png, fileStem() + '.png');
        else toast('Не удалось сохранить PNG');
      });
    };
    image.onerror = function () {
      toast('Не удалось собрать PNG — сохраните SVG');
      URL.revokeObjectURL(url);
    };
    image.src = url;
  }

  // ------------------------------------------------------------------ сервер

  const DRAFT_PREFIX = 'constructor:draft:';
  let draftTimer = null;

  function draftKey() { return DRAFT_PREFIX + state.schemeId; }

  /** Черновик в localStorage: защищает работу при закрытии окна и сбое. */
  function saveDraft() {
    clearTimeout(draftTimer);
    draftTimer = setTimeout(function () {
      if (!state.dirty || !state.scheme) return;
      try {
        localStorage.setItem(draftKey(), JSON.stringify({ at: Date.now(), scheme: state.scheme }));
      } catch (error) { /* хранилище недоступно — не мешаем работе */ }
    }, 300);
  }

  function clearDraft() {
    clearTimeout(draftTimer);
    try { localStorage.removeItem(draftKey()); } catch (error) { /* ignore */ }
  }

  /** Тихая автосохранение на сервер через паузу после правки. */
  const scheduleAutosave = debounce(function () {
    if (!state.dirty || state.drag) return;
    saveScheme(true);
  }, 2500);

  async function saveScheme(silent) {
    state.scheme.view = {
      grid: state.grid,
      x: Math.round(state.view.x * 100) / 100,
      y: Math.round(state.view.y * 100) / 100,
      zoom: Math.round((unitPx() / Rail.grid()) * 1000) / 1000,
    };
    try {
      const record = await api('/api/schemes/' + state.schemeId, {
        method: 'PUT',
        body: JSON.stringify({ scheme: state.scheme }),
      });
      state.scheme = record.scheme;
      state.savedJson = contentSnapshot();
      markDirty(false);
      if (!silent) toast('Схема сохранена', { type: 'ok' });
      return true;
    } catch (error) {
      if (silent) console.warn('Автосохранение не удалось:', error);
      toast('Ошибка сохранения: ' + error.message, { type: 'error' });
      return false;
    }
  }

  async function ensureSaved() {
    if (state.dirty) return saveScheme(true);
    return true;
  }

  function menuAction(action) {
    closeMenu();
    switch (action) {
      case 'export-svg':
        ensureSaved().then(function (ok) {
          if (!ok) {
            toast('Не удалось сохранить схему — экспорт SVG отменён', { type: 'error' });
            return;
          }
          window.location.href = '/api/schemes/' + state.schemeId
            + '/export.svg?frame=1&download=1';
        });
        break;
      case 'export-json':
        ensureSaved().then(function (ok) {
          if (!ok) {
            toast('Не удалось сохранить схему — экспорт JSON отменён', { type: 'error' });
            return;
          }
          window.location.href = '/api/schemes/' + state.schemeId + '/export.json';
        });
        break;
      case 'export-arduino':
        exportArduino();
        break;
      case 'export-arduino-zip':
        downloadArduinoZip();
        break;
      case 'export-simulide':
        downloadSimulide();
        break;
      case 'view-arduino':
        openArduinoDialog();
        break;
      case 'view-simuledu-tz':
        openSimuleduDialog();
        break;
      case 'export-simuledu-tz':
        exportSimuleduTz();
        break;
      case 'export-all':
        ensureSaved().then(function (ok) {
          if (!ok) {
            toast('Не удалось сохранить схему — экспорт отменён', { type: 'error' });
            return;
          }
          window.location.href = '/api/export/all';
        });
        break;
      case 'tables':
        openTables();
        break;
      case 'build-routes':
        selectTab('routes');
        buildRoutes();
        break;
      case 'rebuild-sections':
        selectTab('sections');
        refreshSectionsNow().then(function (ok) {
          if (ok) toast('Участки пересчитаны', { type: 'ok' });
          else toast('Не удалось пересчитать участки: '
            + (state.sectionsError || 'сервер недоступен'), { type: 'error' });
        });
        break;
      case 'export-png':
        exportPng(2);
        break;
      case 'print': {
        const win = window.open('about:blank', '_blank');
        ensureSaved().then(function (ok) {
          if (!ok) {
            if (win) win.close();
            toast('Не удалось сохранить схему — печать отменена', { type: 'error' });
            return;
          }
          if (win) win.location = window.location.origin + '/print/' + state.schemeId;
          else toast('Разрешите всплывающие окна для печати', { type: 'warn' });
        });
        break;
      }
      case 'duplicate':
        ensureSaved().then(function (ok) {
          if (!ok) {
            toast('Не удалось сохранить схему — дублирование отменено', { type: 'error' });
            return;
          }
          api('/api/schemes/' + state.schemeId + '/duplicate', { method: 'POST' })
            .then(function (record) {
              window.location.href = '/editor/' + record.id;
            })
            .catch(function (error) { toast(error.message, { type: 'error' }); });
        });
        break;
      case 'mcp-settings':
        if (window.McpSettings) window.McpSettings.open();
        break;
      case 'delete':
        if (!window.confirm('Удалить схему без возможности восстановления?')) return;
        api('/api/schemes/' + state.schemeId, { method: 'DELETE' })
          .then(function () {
            state.dirty = false;
            clearTimeout(toast._t);
            window.location.href = '/schemes';
          })
          .catch(function (error) { toast(error.message, { type: 'error' }); });
        break;
      default:
        break;
    }
  }

  function openMenu() {
    const list = $('#menu-list');
    const button = $('#btn-menu');
    if (!list || !button) return;
    list.classList.remove('hidden');
    button.setAttribute('aria-expanded', 'true');
    const first = list.querySelector('button[data-act]');
    if (first) first.focus();
  }

  function closeMenu() {
    const list = $('#menu-list');
    const button = $('#btn-menu');
    if (!list || !button) return;
    list.classList.add('hidden');
    button.setAttribute('aria-expanded', 'false');
  }

  // ------------------------------------------------------------------ клавиши

  function zoomBy(factor) {
    const v = state.view;
    const nw = clamp(v.w * factor, 6, 1200);
    const nh = nw * (v.h / v.w);
    const cx = v.x + v.w / 2;
    const cy = v.y + v.h / 2;
    setView(cx - nw / 2, cy - nh / 2, nw, nh);
  }

  function onKeyDown(event) {
    const simuleduDialog = $('#simuledu-dialog');
    if (simuleduDialog && !simuleduDialog.classList.contains('hidden')) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeSimuleduDialog();
      }
      return;
    }
    const arduinoDialog = $('#arduino-dialog');
    if (arduinoDialog && !arduinoDialog.classList.contains('hidden')) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeArduinoDialog();
      }
      return;
    }
    const menuList = $('#menu-list');
    if (menuList && !menuList.classList.contains('hidden')) {
      if (event.key === 'Escape') {
        event.preventDefault();
        closeMenu();
        $('#btn-menu').focus();
        return;
      }
    }
    const target = event.target;
    const typing = target && (target.tagName === 'INPUT' || target.tagName === 'TEXTAREA'
      || target.tagName === 'SELECT' || target.isContentEditable);
    const ctrl = event.ctrlKey || event.metaKey;

    if (event.code === 'Space' && !typing) {
      state.spaceDown = true;
      event.preventDefault();
      return;
    }

    if (typing) {
      if (event.key === 'Escape') target.blur();
      if (ctrl && event.key.toLowerCase() === 's') { event.preventDefault(); saveScheme(); }
      return;
    }

    if (ctrl && event.key.toLowerCase() === 's') { event.preventDefault(); saveScheme(); return; }
    if (ctrl && (event.key === '=' || event.key === '+')) {
      event.preventDefault(); zoomBy(1 / 1.2); return;
    }
    if (ctrl && event.key === '-') { event.preventDefault(); zoomBy(1.2); return; }
    if (ctrl && event.key === '0') { event.preventDefault(); fitView(); return; }
    if (ctrl && event.key.toLowerCase() === 'z') { event.preventDefault(); undo(); return; }
    if (ctrl && (event.key.toLowerCase() === 'y'
      || (event.shiftKey && event.key.toLowerCase() === 'z'))) {
      event.preventDefault(); redo(); return;
    }
    if (ctrl && event.key.toLowerCase() === 'c') {
      if (state.selection.size) event.preventDefault();
      copySelection(); return;
    }
    if (ctrl && event.key.toLowerCase() === 'v') {
      if (state.clipboard.length) event.preventDefault();
      pasteClipboard(); return;
    }
    if (ctrl && event.key.toLowerCase() === 'd') { event.preventDefault(); duplicateSelection(); return; }
    if (ctrl && event.key.toLowerCase() === 'a') {
      event.preventDefault();
      state.selection = new Set(elements().map(function (e) { return e.id; }));
      buildPropsPanel(); renderOverlay(); updateHud();
      return;
    }

    if (event.key === 'Enter' && state.tool) {
      // постановка выбранного инструмента в центр видимой области с клавиатуры
      event.preventDefault();
      placeElement(state.tool, [state.view.x + state.view.w / 2, state.view.y + state.view.h / 2]);
      return;
    }

    switch (event.key) {
      case 'Delete':
        event.preventDefault(); deleteSelection(); break;
      case 'Escape':
        setTool(null);
        state.selection.clear();
        buildPropsPanel(); renderOverlay(); updateHud();
        break;
      case 'ArrowLeft': event.preventDefault(); nudge(event.shiftKey ? -5 : -1, 0); break;
      case 'ArrowRight': event.preventDefault(); nudge(event.shiftKey ? 5 : 1, 0); break;
      case 'ArrowUp': event.preventDefault(); nudge(0, event.shiftKey ? -5 : -1); break;
      case 'ArrowDown': event.preventDefault(); nudge(0, event.shiftKey ? 5 : 1); break;
      case 'g': case 'G': case 'п': case 'П':
        if (target && target.tagName === 'INPUT') return;
        state.grid = !state.grid;
        $('#btn-grid').classList.toggle('on', state.grid);
        renderGrid();
        break;
      case 'f': case 'F': case 'а': case 'А':
        fitView(); break;
      default: break;
    }
  }

  // ------------------------------------------------------------------ запуск

  function bindUi() {
    $('#btn-undo').addEventListener('click', undo);
    $('#btn-redo').addEventListener('click', redo);
    $('#btn-fit').addEventListener('click', fitView);
    $('#btn-grid').addEventListener('click', function () {
      state.grid = !state.grid;
      this.classList.toggle('on', state.grid);
      renderGrid();
    });
    $('#btn-check').addEventListener('click', function () {
      selectTab('check');
      runValidation();
    });
    $('#btn-sections').addEventListener('click', function () {
      state.showSections = !state.showSections;
      this.classList.toggle('on', state.showSections);
      if (state.showSections && !state.sections.length) refreshSections();
      renderOverlay();
    });
    $('#btn-save').addEventListener('click', function () { saveScheme(); });
    const simuleduDialog = $('#simuledu-dialog');
    if (simuleduDialog) {
      simuleduDialog.addEventListener('click', function (event) {
        if (event.target === simuleduDialog) closeSimuleduDialog();
      });
      const closeSim = $('#simuledu-close');
      if (closeSim) closeSim.addEventListener('click', closeSimuleduDialog);
      const refreshSim = $('#simuledu-refresh');
      if (refreshSim) refreshSim.addEventListener('click', refreshSimuleduPreview);
      const copySim = $('#simuledu-copy');
      if (copySim) copySim.addEventListener('click', copySimuleduText);
      const downloadSim = $('#simuledu-download');
      if (downloadSim) downloadSim.addEventListener('click', downloadSimuleduJson);
      const downloadSimText = $('#simuledu-download-text');
      if (downloadSimText) downloadSimText.addEventListener('click', downloadSimuleduText);
    }
    const arduinoDialog = $('#arduino-dialog');
    if (arduinoDialog) {
      arduinoDialog.addEventListener('click', function (event) {
        if (event.target === arduinoDialog) closeArduinoDialog();
      });
      const close = $('#arduino-close');
      if (close) close.addEventListener('click', closeArduinoDialog);
      const refresh = $('#arduino-refresh');
      if (refresh) refresh.addEventListener('click', refreshArduinoPreview);
      const copy = $('#arduino-copy');
      if (copy) copy.addEventListener('click', copyArduinoCode);
      const downloadBtn = $('#arduino-download');
      if (downloadBtn) downloadBtn.addEventListener('click', downloadArduinoCode);
      const downloadZipBtn = $('#arduino-download-zip');
      if (downloadZipBtn) downloadZipBtn.addEventListener('click', downloadArduinoZip);
      const mode = $('#arduino-mode');
      if (mode) mode.addEventListener('change', function () {
        arduinoState.swMode = this.value === 'per-arrow' ? 'per-arrow' : 'toggle';
        refreshArduinoPreview();
      });
      const signalMode = $('#arduino-signal-mode');
      if (signalMode) signalMode.addEventListener('change', function () {
        arduinoState.signalMode = ['auto', 'arduino', 'pcf', 'off']
          .indexOf(this.value) >= 0 ? this.value : 'auto';
        refreshArduinoPreview();
      });
      const board = $('#arduino-board');
      if (board) board.addEventListener('change', function () {
        arduinoState.board = ['auto', 'uno', 'mega']
          .indexOf(this.value) >= 0 ? this.value : 'auto';
        refreshArduinoPreview();
      });
      const servoMode = $('#arduino-servo-mode');
      if (servoMode) servoMode.addEventListener('change', function () {
        arduinoState.servoMode = ['auto', 'arduino', 'pca9685']
          .indexOf(this.value) >= 0 ? this.value : 'auto';
        refreshArduinoPreview();
      });
      const boards = $('#arduino-boards');
      if (boards) boards.addEventListener('change', function () {
        const value = parseInt(this.value, 10);
        arduinoState.boards = (value >= 1 && value <= 8) ? value : 1;
        refreshArduinoPreview();
      });
    }
    const zoomIn = $('#zoom-in');
    if (zoomIn) zoomIn.addEventListener('click', function () { zoomBy(1 / 1.2); });
    const zoomOut = $('#zoom-out');
    if (zoomOut) zoomOut.addEventListener('click', function () { zoomBy(1.2); });
    const zoomFit = $('#zoom-fit');
    if (zoomFit) zoomFit.addEventListener('click', fitView);

    $('#btn-menu').addEventListener('click', function (event) {
      event.stopPropagation();
      const list = $('#menu-list');
      if (list.classList.contains('hidden')) openMenu(); else closeMenu();
    });
    $('#menu-list').addEventListener('keydown', function (event) {
      const items = Array.prototype.slice.call(this.querySelectorAll('button[data-act]'));
      const index = items.indexOf(document.activeElement);
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        items[(index + 1) % items.length].focus();
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        items[(index - 1 + items.length) % items.length].focus();
      } else if (event.key === 'Home') {
        event.preventDefault(); items[0].focus();
      } else if (event.key === 'End') {
        event.preventDefault(); items[items.length - 1].focus();
      }
    });
    $('#menu-list').addEventListener('click', function (event) {
      const button = event.target.closest('button[data-act]');
      if (button) menuAction(button.dataset.act);
    });
    document.addEventListener('click', function () { closeMenu(); });

    $('#scheme-title').addEventListener('input', function () {
      state.scheme.meta.title = this.value;
      const field = document.querySelector('#tab-scheme .field[data-scheme="title"] input');
      if (field) field.value = this.value;
      markDirty(true);
    });

    $('#palette-search').addEventListener('input', function () {
      const query = this.value.trim().toLowerCase();
      document.querySelectorAll('.palette-item').forEach(function (node) {
        const hit = !query || node.dataset.search.indexOf(query) >= 0;
        node.classList.toggle('hidden', !hit);
      });
      document.querySelectorAll('.palette-group').forEach(function (group) {
        const visible = Array.prototype.some.call(
          group.querySelectorAll('.palette-item'),
          function (n) { return !n.classList.contains('hidden'); });
        group.classList.toggle('hidden', !visible);
      });
    });

    document.querySelectorAll('#tabs button').forEach(function (button) {
      button.addEventListener('click', function () { selectTab(button.dataset.tab); });
    });

    svg.addEventListener('mousedown', onMouseDown);
    svg.addEventListener('mousemove', onMouseMove);
    svg.addEventListener('mouseleave', function () {
      state.ghost = null;
      state.snapHint = null;
      if (!state.drag) renderOverlay();
    });
    window.addEventListener('mouseup', onMouseUp);
    svg.addEventListener('wheel', onWheel, { passive: false });
    svg.addEventListener('contextmenu', function (event) {
      event.preventDefault();
      if (state.tool) setTool(null);
    });
    window.addEventListener('keydown', onKeyDown);
    window.addEventListener('keyup', function (event) {
      if (event.code === 'Space') state.spaceDown = false;
    });
    window.addEventListener('blur', function () { state.spaceDown = false; });
    window.addEventListener('resize', function () { measureBoard(); renderGrid(); });
    if (typeof ResizeObserver !== 'undefined') {
      boardObserver = new ResizeObserver(function () { measureBoard(); renderGrid(); });
      boardObserver.observe(svg);
    }
    document.addEventListener('station-theme-change', function (event) {
      applyCanvasTheme(event && event.detail ? event.detail.theme : null);
    });
    window.addEventListener('beforeunload', function (event) {
      if (!state.dirty) return undefined;
      event.preventDefault();
      event.returnValue = '';
      return '';
    });
  }

  function selectTab(name) {
    document.querySelectorAll('#tabs button').forEach(function (button) {
      const active = button.dataset.tab === name;
      button.classList.toggle('active', active);
      button.setAttribute('aria-selected', active ? 'true' : 'false');
    });
    ['props', 'routes', 'sections', 'scheme', 'check', 'report'].forEach(function (tab) {
      $('#tab-' + tab).classList.toggle('hidden', tab !== name);
    });
    if (name === 'routes') buildRoutesPanel();
    if (name === 'sections') buildSectionsPanel();
    if (name === 'check') runValidation();
    if (name === 'report') runReport();
  }

  async function init() {
    svg = $('#board');
    layerGrid = mkSvg('g', { class: 'layer-grid' });
    layerContent = mkSvg('g', { class: 'layer-content' });
    layerOverlay = mkSvg('g', { class: 'layer-overlay' });
    svg.appendChild(layerGrid);
    svg.appendChild(layerContent);
    svg.appendChild(layerOverlay);
    measureBoard();

    try {
      state.catalog = await api('/api/catalog');
    } catch (error) {
      document.body.innerHTML = '<p style="padding:24px">Не удалось загрузить каталог '
        + 'элементов: ' + error.message + '</p>';
      return;
    }
    Rail.setCatalog(state.catalog);
    if (Rail.Render && Rail.Render.setTheme) {
      Rail.Render.setTheme(document.documentElement.getAttribute('data-theme') === 'dark'
        ? 'dark' : 'light');
    }
    state.scheme = window.SCHEME_RECORD;
    state.savedJson = contentSnapshot();
    state.grid = !!(state.scheme.view && state.scheme.view.grid);
    $('#btn-grid').classList.toggle('on', state.grid);

    // восстановление черновика после закрытия окна или сбоя
    let restoredDraft = false;
    try {
      const draft = JSON.parse(localStorage.getItem(draftKey()) || 'null');
      if (draft && draft.scheme
        && JSON.stringify(draft.scheme) !== JSON.stringify(state.scheme)) {
        const when = draft.at ? new Date(draft.at).toLocaleString('ru-RU') : 'неизвестно';
        if (window.confirm('Найден несохранённый черновик от ' + when
          + '. Восстановить его?')) {
          state.scheme = draft.scheme;
          restoredDraft = true;
        } else {
          clearDraft();
        }
      }
    } catch (error) { /* черновик недоступен */ }

    buildPalette();
    bindUi();
    buildSchemePanel();
    buildPropsPanel();
    buildRoutesPanel();
    buildSectionsPanel();
    fitView();
    renderAll();
    pushHistory();
    updateHistoryButtons();
    updateIssueBadge();
    runValidation();
    refreshSections();
    if (restoredDraft) markDirty(true); else markDirty(false);
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
}());
