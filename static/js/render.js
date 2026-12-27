/* Отрисовка элементов путевой схемы в SVG.
   Зеркало railway/render_svg.py — визуальный язык должен совпадать.
   Все координаты — в клетках; толщины и размеры шрифтов заданы в пикселях
   «эталонного» масштаба и делятся на размер клетки. */
window.Rail = window.Rail || {};

(function (Rail) {
  'use strict';

  const SVG_NS = 'http://www.w3.org/2000/svg';

  const THEMES = {
    light: {
      rail: '#1f2933',
      text: '#10202e',
      muted: '#5b6b7c',
      accent: '#b45309',
      platformFill: '#e8eef5',
      platformStroke: '#8fa3b8',
      freightFill: '#eef1e6',
      freightStroke: '#a8a67f',
      mast: '#33475b',
      head: '#22303d',
      headEdge: '#0d151c',
      gridLine: '#eef2f7',
      boundary: '#8b6cc1',
      boundaryText: '#7b5bb5',
      insulation: '#b23a48',
      background: '#ffffff',
    },
    dark: {
      rail: '#d6e2ef',
      text: '#e8f1fb',
      muted: '#a3b6ca',
      accent: '#f0a34a',
      platformFill: '#223449',
      platformStroke: '#4f6d8d',
      freightFill: '#2c3525',
      freightStroke: '#74805c',
      mast: '#9db2c8',
      head: '#27394c',
      headEdge: '#09121b',
      gridLine: '#1e2b3b',
      boundary: '#a689e8',
      boundaryText: '#b9a0f2',
      insulation: '#e0606f',
      background: '#0f151e',
    },
  };

  const THEME = Object.assign({}, THEMES.light);
  let activeTheme = 'light';

  function setTheme(name) {
    activeTheme = name === 'dark' ? 'dark' : 'light';
    Object.assign(THEME, THEMES[activeTheme]);
  }

  const TRACK_STYLE = {
    main: { w: 3.4, dash: null },
    station: { w: 2.2, dash: null },
    siding: { w: 1.8, dash: null },
    access: { w: 1.8, dash: '8 5' },
    deadend: { w: 2.2, dash: '3 3' },
  };

  // Цвета линз: (горит, не горит). Роли — как в каталоге (ИСИ РЖД)
  const LENS = {
    red: ['#e02b2b', '#f6b0b0'],
    yellow: ['#f0a92a', '#f8dda6'],
    yellow2: ['#f0a92a', '#f8dda6'],
    green: ['#1f9d55', '#a8dcbd'],
    lunar: ['#8fc6f0', '#cfe6fa'],
    blue: ['#2f6fe0', '#b9cdf5'],
  };

  function mk(name, attrs) {
    const node = document.createElementNS(SVG_NS, name);
    if (attrs) {
      Object.keys(attrs).forEach(function (k) {
        if (attrs[k] !== null && attrs[k] !== undefined) node.setAttribute(k, attrs[k]);
      });
    }
    return node;
  }

  function round(v) { return Math.round(v * 1000) / 1000; }

  function line(a, b, o, g) {
    o = o || {};
    return mk('line', {
      x1: round(a[0]), y1: round(a[1]), x2: round(b[0]), y2: round(b[1]),
      stroke: o.color || THEME.rail,
      'stroke-width': round((o.width === undefined ? 2 : o.width) / g),
      'stroke-linecap': o.cap || 'round',
      'stroke-dasharray': o.dash || null,
      opacity: o.opacity !== undefined ? o.opacity : null,
    });
  }

  function poly(pts, o, g) {
    o = o || {};
    const d = 'M ' + pts.map(function (p) { return round(p[0]) + ',' + round(p[1]); }).join(' L ');
    return mk('path', {
      d: d,
      fill: 'none',
      stroke: o.color || THEME.rail,
      'stroke-width': round((o.width === undefined ? 2 : o.width) / g),
      'stroke-linecap': 'round',
      'stroke-linejoin': 'round',
      'stroke-dasharray': o.dash || null,
    });
  }

  function circle(cx, cy, r, o, g) {
    o = o || {};
    return mk('circle', {
      cx: round(cx), cy: round(cy), r: round(r / g),
      fill: o.fill || 'none',
      stroke: o.stroke || null,
      'stroke-width': o.stroke ? round((o.width === undefined ? 1 : o.width) / g) : null,
      opacity: o.opacity !== undefined ? o.opacity : null,
    });
  }

  function rect(x, y, w, h, o, g) {
    o = o || {};
    return mk('rect', {
      x: round(x), y: round(y), width: round(w), height: round(h),
      fill: o.fill || 'none',
      stroke: o.stroke || null,
      'stroke-width': o.stroke ? round((o.width === undefined ? 1 : o.width) / g) : null,
      rx: o.rx ? round(o.rx / g) : null,
      opacity: o.opacity !== undefined ? o.opacity : null,
    });
  }

  function text(x, y, value, o, g) {
    o = o || {};
    const node = mk('text', {
      x: round(x), y: round(y),
      'font-family': o.family || "'Segoe UI', Roboto, Arial, sans-serif",
      'font-size': round((o.size || 12) / g),
      'text-anchor': o.anchor || 'middle',
      fill: o.fill || THEME.text,
      'font-weight': o.weight || '400',
      'paint-order': 'stroke',
      stroke: THEME.background,
      'stroke-width': round((o.halo === false ? 0 : 3.5) / g),
      'stroke-linejoin': 'round',
      'xml:space': 'preserve',
    });
    String(value === null || value === undefined ? '' : value).split('\n')
      .forEach(function (lineText, i) {
        const tspan = mk('tspan', { x: round(x), dy: i === 0 ? 0 : round((o.size || 12) * 1.35 / g) });
        tspan.textContent = lineText;
        node.appendChild(tspan);
      });
    return node;
  }

  // ------------------------------------------------------------- элементы

  function drawTrack(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const len = +Rail.prop(el, 'len', 10);
    const style = TRACK_STYLE[Rail.prop(el, 'kind', 'station')] || TRACK_STYLE.station;
    let dash = style.dash;
    if (Rail.prop(el, 'dashed', false)) dash = '8 5';
    out.push(line([x, y], [x + len, y], { width: style.w, dash: dash }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) {
      const above = Rail.prop(el, 'labelPos', 'above') === 'above';
      out.push(text(x + len / 2, y + (above ? -11 : 17) / g, label,
        { size: 12.5, weight: '700' }, g));
    }
    return out;
  }

  function drawSwitch(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const s = Rail.handSign(el);
    const len = +Rail.prop(el, 'len', 3);
    const dy = Rail.branchSign(el) * +Rail.prop(el, 'rise', 1);

    // Прямой и отклонённый пути — прямые отрезки с чёткими углами (как в АПК ДК)
    out.push(line([x, y], [x + s * len, y], { width: 2.4 }, g));
    out.push(poly(Rail.branchPoints(el), { width: 2.4 }, g));

    // Чёрточка положения: перечёркивает закрытый путь
    const dash = Rail.positionDash(el);
    out.push(line(dash[0], dash[1], { width: Rail.DASH_WIDTH }, g));
    out.push(circle(x, y, 1.7, { fill: THEME.rail }, g));

    const number = String(Rail.prop(el, 'number', '') || '');
    if (number) {
      const above = Rail.prop(el, 'labelPos', 'above') === 'above';
      out.push(text(x + s * len * 0.55, y + (above ? -8 : 18) / g, number,
        { size: 11, weight: '700', fill: THEME.accent }, g));
    }
    return out;
  }

  function drawCrossing(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const len = +Rail.prop(el, 'len', 3);
    const dy = +Rail.prop(el, 'rise', 1) * (Rail.prop(el, 'dir', 'down') === 'up' ? -1 : 1);
    out.push(line([x, y], [x + len, y + dy], { width: 2.4 }, g));
    out.push(line([x, y + dy], [x + len, y], { width: 2.4 }, g));
    const number = String(Rail.prop(el, 'number', '') || '');
    if (number) {
      out.push(text(x + len / 2, y + dy / 2 + 4 / g, number,
        { size: 11, weight: '700', fill: THEME.accent }, g));
    }
    return out;
  }

  function drawBumper(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const toward = Rail.prop(el, 'dir', 'right') === 'right' ? 1 : -1;
    const half = 0.45;
    out.push(line([x, y - half], [x, y + half], { width: 4 }, g));
    [-1, 1].forEach(function (side) {
      out.push(line([x, y + side * half], [x + toward * 0.55, y + side * half],
        { width: 2.4 }, g));
    });
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) out.push(text(x, y - 14 / g, label, { size: 11, fill: THEME.muted }, g));
    return out;
  }

  function drawSignal(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const side = Rail.prop(el, 'side', 'up') === 'up' ? -1 : 1;
    const dwarf = Rail.prop(el, 'kind', 'mast') === 'dwarf';
    const lamps = Rail.signalLampKinds(el);      // роли линз по ИСИ РЖД
    const lit = Rail.signalAspectLamps(el);      // горящие и мигающий огни
    const m = Rail.signalMetrics(el);
    let centerY;
    if (dwarf) {
      centerY = y + side * (0.1 + m.head_h / 2);
    } else {
      out.push(line([x, y], [x, y + side * m.mast_h], { width: 2, color: THEME.mast }, g));
      centerY = y + side * (m.mast_h + m.head_h / 2);
    }
    const top = centerY - m.head_h / 2;
    out.push(rect(x - m.head_w / 2, top, m.head_w, m.head_h,
      { fill: THEME.head, stroke: THEME.headEdge, width: 1, rx: 2 }, g));

    const lensPx = m.lens * g;   // метрики заданы в клетках, circle() ждёт пиксели
    const count = Math.max(lamps.length, 1);
    lamps.forEach(function (role, i) {
      const cy = top + m.head_h * (i + 0.5) / count;
      const pair = LENS[role] || LENS.green;
      const isLit = lit.active.indexOf(i) >= 0;
      if (isLit) out.push(circle(x, cy, lensPx * 2.4, { fill: pair[0], opacity: 0.2 }, g));
      const lamp = circle(x, cy, lensPx,
        { fill: isLit ? pair[0] : pair[1], stroke: THEME.headEdge, width: 0.7 }, g);
      if (isLit && i === lit.blink) {
        // Мигающий огонь (жёлтый мигающий, верхний мигающий, зелёный мигающий,
        // пригласительный лунно-белый мигающий)
        lamp.appendChild(mk('animate', {
          attributeName: 'opacity', values: '1;0.15;1', dur: '1s', repeatCount: 'indefinite',
        }));
      }
      out.push(lamp);
    });

    const face = Rail.prop(el, 'face', 'left') === 'left' ? -1 : 1;
    out.push(line([x + face * m.head_w / 2, centerY],
      [x + face * (m.head_w / 2 + 0.26), centerY], { width: 1.8, color: THEME.mast }, g));
    if (!dwarf) out.push(circle(x, y, 1.7, { fill: THEME.mast }, g));

    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) {
      const left = Rail.prop(el, 'labelSide', 'left') === 'left';
      out.push(text(x + (left ? -1 : 1) * (m.head_w / 2 + 0.18), centerY + 4 / g, label,
        { size: 11, weight: '700', anchor: left ? 'end' : 'start' }, g));
    }
    return out;
  }

  function drawLimitpost(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const side = Rail.prop(el, 'side', 'up') === 'up' ? -1 : 1;
    const top = y + side * 0.85;
    out.push(line([x, y], [x, top], { width: 2.2, color: THEME.mast }, g));
    out.push(circle(x, top, 3.2, { fill: THEME.mast }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) {
      out.push(text(x, top + (side > 0 ? 14 : -8) / g, label,
        { size: 10.5, fill: THEME.muted }, g));
    }
    return out;
  }

  function drawInsulation(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    out.push(line([x, y - 0.34], [x, y + 0.34], { width: 3.4, color: THEME.insulation }, g));
    out.push(circle(x - 0.26, y, 1.8, { fill: THEME.background, stroke: THEME.insulation, width: 1.4 }, g));
    out.push(circle(x + 0.26, y, 1.8, { fill: THEME.background, stroke: THEME.insulation, width: 1.4 }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) out.push(text(x, y - 12 / g, label, { size: 10.5, fill: THEME.muted }, g));
    return out;
  }

  function drawPlatform(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const w = +Rail.prop(el, 'w', 10);
    const h = +Rail.prop(el, 'h', 0.8);
    const freight = Rail.prop(el, 'kind', 'passenger') !== 'passenger';
    out.push(rect(x, y, w, h, {
      fill: freight ? THEME.freightFill : THEME.platformFill,
      stroke: freight ? THEME.freightStroke : THEME.platformStroke,
      width: 1.4, rx: 3,
    }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) out.push(text(x + w / 2, y + h / 2 + 4 / g, label,
      { size: 11, fill: THEME.muted }, g));
    return out;
  }

  function drawBoundary(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const h = +Rail.prop(el, 'h', 6);
    out.push(line([x, y - h / 2], [x, y + h / 2],
      { width: 1.8, color: THEME.boundary, dash: '7 5' }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) {
      out.push(text(x + 6 / g, y + h / 2 + 15 / g, label,
        { size: 10.5, anchor: 'start', fill: THEME.boundaryText }, g));
    }
    return out;
  }

  function drawArrow(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const len = +Rail.prop(el, 'len', 6);
    const sign = Rail.prop(el, 'dir', 'right') === 'right' ? 1 : -1;
    const tip = [x + sign * len, y];
    out.push(line([x, y], tip, { width: 2.2, color: THEME.muted }, g));
    const head = 0.42;
    out.push(poly([[tip[0] - sign * head, y - head * 0.55], tip,
      [tip[0] - sign * head, y + head * 0.55]], { width: 2.2, color: THEME.muted }, g));
    const label = String(Rail.prop(el, 'label', '') || '');
    if (label) {
      const above = Rail.prop(el, 'labelPos', 'above') === 'above';
      out.push(text(x + sign * len / 2, y + (above ? -8 : 16) / g, label,
        { size: 11.5, fill: THEME.muted }, g));
    }
    return out;
  }

  function drawText(el, g) {
    const out = [];
    const x = +el.x, y = +el.y;
    const align = Rail.prop(el, 'align', 'center');
    const anchor = { left: 'start', center: 'middle', right: 'end' }[align] || 'middle';
    const size = +Rail.prop(el, 'size', 14);
    let color = Rail.prop(el, 'color', THEME.text);
    if (String(color).toLowerCase() === '#10202e') color = THEME.text;
    out.push(text(x, y, Rail.prop(el, 'text', ''), {
      size: size, anchor: anchor, fill: color,
      weight: Rail.prop(el, 'bold', false) ? '700' : '400',
    }, g));
    return out;
  }

  const DRAWERS = {
    track: drawTrack,
    switch: drawSwitch,
    crossing: drawCrossing,
    bumper: drawBumper,
    signal: drawSignal,
    limitpost: drawLimitpost,
    insulation: drawInsulation,
    platform: drawPlatform,
    boundary: drawBoundary,
    arrow: drawArrow,
    text: drawText,
  };

  /** SVG-группа одного элемента. */
  function elementNode(el, grid) {
    const drawer = DRAWERS[el.type];
    const group = mk('g', { 'data-id': el.id, class: 'el el-' + el.type });
    if (drawer) drawer(el, grid).forEach(function (n) { group.appendChild(n); });
    return group;
  }

  Rail.Render = {
    THEME: THEME,
    setTheme: setTheme,
    currentTheme: function () { return activeTheme; },
    mk: mk,
    line: line,
    poly: poly,
    circle: circle,
    rect: rect,
    text: text,
    elementNode: elementNode,
    drawers: DRAWERS,
  };
}(window.Rail));
