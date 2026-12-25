/* Геометрия элементов схемы. Зеркало railway/geometry.py — правила должны совпадать. */
window.Rail = window.Rail || {};

(function (Rail) {
  'use strict';

  let CATALOG = null;
  let DEFAULTS = {};

  Rail.setCatalog = function (catalog) {
    CATALOG = catalog;
    DEFAULTS = {};
    (catalog.types || []).forEach(function (t) {
      const d = {};
      (t.props || []).forEach(function (p) { d[p.key] = p.default; });
      DEFAULTS[t.type] = d;
    });
  };

  Rail.catalog = function () { return CATALOG; };
  Rail.typeSpec = function (type) {
    return ((CATALOG && CATALOG.types) || []).find(function (t) { return t.type === type; });
  };
  Rail.grid = function () { return (CATALOG && CATALOG.grid) || 24; };

  /** Значение свойства элемента с подстановкой значения по умолчанию. */
  Rail.prop = function (el, key, fallback) {
    if (el && el[key] !== undefined && el[key] !== null) return el[key];
    const d = DEFAULTS[el && el.type];
    if (d && d[key] !== undefined) return d[key];
    return fallback;
  };

  Rail.defaultsFor = function (type) {
    const spec = Rail.typeSpec(type);
    const out = {};
    (spec ? spec.props : []).forEach(function (p) { out[p.key] = p.default; });
    return out;
  };

  Rail.isRail = function (el) {
    const spec = Rail.typeSpec(el.type);
    return !!(spec && spec.rail);
  };

  Rail.attach = function (el) {
    const spec = Rail.typeSpec(el.type);
    return !!(spec && spec.attach);
  };

  Rail.zOf = function (type) {
    const spec = Rail.typeSpec(type);
    return spec && spec.z !== undefined ? spec.z : 50;
  };

  // ---------------------------------------------------------------- базовое

  Rail.handSign = function (el) {
    return Rail.prop(el, 'hand', 'right') === 'right' ? 1 : -1;
  };

  Rail.branchSign = function (el) {
    return Rail.prop(el, 'branch', 'down') === 'down' ? 1 : -1;
  };

  /** Точки квадратичной кривой Безье. */
  Rail.sampleQuad = function (p0, p1, p2, steps) {
    steps = steps || 14;
    const pts = [];
    for (let i = 0; i <= steps; i += 1) {
      const t = i / steps;
      const u = 1 - t;
      pts.push([
        u * u * p0[0] + 2 * u * t * p1[0] + t * t * p2[0],
        u * u * p0[1] + 2 * u * t * p1[1] + t * t * p2[1],
      ]);
    }
    return pts;
  };

  /** Длина чёрточки положения — доля длины стрелочного перевода. */
  Rail.DASH_LENGTH_RATIO = 0.45;
  /** Смещение чёрточки от пути, клеток. */
  Rail.DASH_OFFSET = 0.5;
  /** Толщина чёрточки, «эталонных» пикселей. */
  Rail.DASH_WIDTH = 2.2;

  /** Отклонённая ветвь стрелки — прямой отрезок (как в АПК ДК, без кривых). */
  Rail.branchPoints = function (el) {
    const x = +el.x || 0;
    const y = +el.y || 0;
    const s = Rail.handSign(el);
    const len = +Rail.prop(el, 'len', 3);
    const dy = Rail.branchSign(el) * +Rail.prop(el, 'rise', 1);
    return [[x, y], [x + s * len, y + dy]];
  };

  /** Чёрточка положения стрелки: идёт параллельно установленному пути. */
  Rail.positionDash = function (el) {
    const x = +el.x || 0;
    const y = +el.y || 0;
    const s = Rail.handSign(el);
    const len = +Rail.prop(el, 'len', 3);
    const dy = Rail.branchSign(el) * +Rail.prop(el, 'rise', 1);

    const point = [x, y];
    const straight = [x + s * len, y];
    const branch = [x + s * len, y + dy];
    const plus = Rail.prop(el, 'pos', 'plus') === 'plus';
    const start = point;
    const end = plus ? straight : branch;
    const other = plus ? branch : straight;

    const direction = [end[0] - start[0], end[1] - start[1]];
    const otherDirection = [other[0] - point[0], other[1] - point[1]];
    const norm = Math.hypot(direction[0], direction[1]) || 1;
    const along = [direction[0] / norm, direction[1] / norm];
    let normal = [-along[1], along[0]];
    if (normal[0] * otherDirection[0] + normal[1] * otherDirection[1] > 0) {
      normal = [-normal[0], -normal[1]];
    }
    const middle = [(start[0] + end[0]) / 2 + normal[0] * Rail.DASH_OFFSET,
      (start[1] + end[1]) / 2 + normal[1] * Rail.DASH_OFFSET];
    const half = len * Rail.DASH_LENGTH_RATIO / 2;
    return [[middle[0] - along[0] * half, middle[1] - along[1] * half],
      [middle[0] + along[0] * half, middle[1] + along[1] * half]];
  };

  // ------------------------------------------------------------- порты/линии

  /** Точки привязки: [{name, x, y}] в клетках. */
  Rail.ports = function (el) {
    const x = +el.x || 0;
    const y = +el.y || 0;
    const n = function (key, def) { return +Rail.prop(el, key, def); };

    switch (el.type) {
      case 'track': {
        const len = n('len', 10);
        return [{ name: 'a', x: x, y: y }, { name: 'b', x: x + len, y: y }];
      }
      case 'switch': {
        const s = Rail.handSign(el);
        const len = n('len', 3);
        const dy = Rail.branchSign(el) * n('rise', 1);
        return [
          { name: 'point', x: x, y: y },
          { name: 'straight', x: x + s * len, y: y },
          { name: 'branch', x: x + s * len, y: y + dy },
        ];
      }
      case 'crossing': {
        const len = n('len', 3);
        let dy = n('rise', 1);
        if (Rail.prop(el, 'dir', 'down') === 'up') dy = -dy;
        return [
          { name: 'a1', x: x, y: y },
          { name: 'a2', x: x + len, y: y + dy },
          { name: 'b1', x: x, y: y + dy },
          { name: 'b2', x: x + len, y: y },
        ];
      }
      case 'bumper':
        return [{ name: 'track', x: x, y: y }];
      default:
        return [{ name: 'at', x: x, y: y }];
    }
  };

  /** Осевые линии элемента — массив ломаных в клетках. */
  Rail.railLines = function (el) {
    const x = +el.x || 0;
    const y = +el.y || 0;
    const n = function (key, def) { return +Rail.prop(el, key, def); };

    switch (el.type) {
      case 'track':
        return [[[x, y], [x + n('len', 10), y]]];
      case 'switch': {
        const s = Rail.handSign(el);
        const len = n('len', 3);
        const dy = Rail.branchSign(el) * n('rise', 1);
        return [
          [[x, y], [x + s * len, y]],
          Rail.branchPoints(el),
        ];
      }
      case 'crossing': {
        const p = Rail.ports(el);
        const by = {};
        p.forEach(function (q) { by[q.name] = [q.x, q.y]; });
        return [[by.a1, by.a2], [by.b1, by.b2]];
      }
      case 'bumper':
        return [[[x, y], [x, y]]];
      default:
        return [];
    }
  };

  /* Показания и роли линз по ИСИ РЖД (приложение № 1 к ПТЭ, приказ
     Минтранса РФ от 23.06.2022 № 250) — зеркало railway/catalog.py. */
  const ASPECT_LAMPS = {
    green: [['green'], null],
    yellow_blink: [['yellow'], 'yellow'],
    yellow: [['yellow'], null],
    two_yellow_blink: [['yellow', 'yellow2'], 'yellow2'],
    two_yellow: [['yellow', 'yellow2'], null],
    red: [['red'], null],
    lunar: [['lunar'], null],
    lunar_blink: [['lunar'], 'lunar'],
    blue: [['blue'], null],
    green_blink: [['green'], 'green'],
    green_yellow: [['green', 'yellow'], null],
    off: [[], null],
  };
  const SHUNT_PURPOSES = ['маневровый', 'горочный'];

  /** Набор линз (ролей огней) светофора по ИСИ. */
  Rail.signalLampKinds = function (el) {
    const purpose = String(Rail.prop(el, 'purpose', 'выходной') || 'выходной');
    let lamps;
    if (SHUNT_PURPOSES.indexOf(purpose) >= 0) {
      lamps = ['lunar', 'blue'];
    } else {
      lamps = ['red', 'yellow', 'green'];
      if (Rail.prop(el, 'lunar', false)) lamps.push('lunar');
    }
    const aspect = String(Rail.prop(el, 'aspect', 'green') || 'green');
    const def = ASPECT_LAMPS[aspect] || ASPECT_LAMPS.green;
    def[0].forEach(function (role) {
      if (lamps.indexOf(role) >= 0) return;
      // Без отдельного лунного огня лунно-белое показание светит зелёной линзой
      if (role === 'lunar') return;
      lamps.push(role);
    });
    return lamps;
  };

  /** { active: [индексы горящих огней], blink: индекс мигающего или null } */
  Rail.signalAspectLamps = function (el) {
    const lamps = Rail.signalLampKinds(el);
    const aspect = String(Rail.prop(el, 'aspect', 'green') || 'green');
    const def = ASPECT_LAMPS[aspect] || ASPECT_LAMPS.green;
    const indexOf = function (role) {
      if (lamps.indexOf(role) >= 0) return lamps.indexOf(role);
      const fallback = { lunar: 'green', yellow2: 'yellow' }[role];
      return fallback && lamps.indexOf(fallback) >= 0 ? lamps.indexOf(fallback) : -1;
    };
    const active = [];
    def[0].forEach(function (role) {
      const i = indexOf(role);
      if (i >= 0 && active.indexOf(i) < 0) active.push(i);
    });
    let blink = def[1] === null ? -1 : indexOf(def[1]);
    if (Rail.prop(el, 'blink', false) && aspect !== 'off' && active.length && blink < 0) {
      blink = active[0];
    }
    return { active: active, blink: blink < 0 ? null : blink };
  };

  Rail.signalMetrics = function (el) {
    let head_w, head_h, lens, mast_h;
    if (Rail.prop(el, 'kind', 'mast') === 'dwarf') {
      head_w = 0.72; head_h = 0.80; lens = 0.125; mast_h = 0.10;
    } else {
      head_w = 0.56; head_h = 1.05; lens = 0.115; mast_h = 0.75;
    }
    // Высота головки растёт, если линз больше трёх (шаг между линзами — 2.6 радиуса)
    const count = el.type === 'signal' ? Rail.signalLampKinds(el).length : 3;
    const min_h = lens * 2.6 * Math.max(count, 1);
    if (min_h > head_h) head_h = Math.round(min_h * 1000) / 1000;
    return { head_w: head_w, head_h: head_h, lens: lens, mast_h: mast_h };
  };

  Rail.signalHeight = function (el) {
    const m = Rail.signalMetrics(el);
    return m.mast_h + m.head_h;
  };

  /** Габаритный прямоугольник [x0, y0, x1, y1] в клетках. */
  Rail.bbox = function (el) {
    const x = +el.x || 0;
    const y = +el.y || 0;
    const n = function (key, def) { return +Rail.prop(el, key, def); };

    switch (el.type) {
      case 'platform':
        return [x, y, x + n('w', 10), y + n('h', 0.8)];
      case 'boundary': {
        const h = n('h', 6);
        const label = String(Rail.prop(el, 'label', '') || '');
        const lw = label.length * 10.5 * 0.58 / Rail.grid();
        return [x - 0.2, y - h / 2, x + Math.max(0.3, 0.3 + lw), y + h / 2 + 0.9];
      }
      case 'text': {
        const txt = String(Rail.prop(el, 'text', '') || '');
        const size = n('size', 14);
        const lines = txt.split('\n');
        const width = Math.max(1, ...lines.map(function (s) { return s.length; })) * size * 0.58 / Rail.grid();
        const height = lines.length * size * 1.35 / Rail.grid();
        const align = Rail.prop(el, 'align', 'center');
        let x0 = x - width / 2;
        if (align === 'left') x0 = x;
        if (align === 'right') x0 = x - width;
        return [x0, y - height * 0.8, x0 + width, y + height * 0.35];
      }
      case 'arrow': {
        const len = n('len', 6);
        const sign = Rail.prop(el, 'dir', 'right') === 'right' ? 1 : -1;
        const tip = x + sign * len;
        const label = String(Rail.prop(el, 'label', '') || '');
        const half = label.length * 11.5 * 0.58 / Rail.grid() / 2;
        return [Math.min(x, tip) - half, y - 1.4,
          Math.max(x, tip) + half, y + 2.2];
      }
      case 'signal': {
        const h = Rail.signalHeight(el);
        const sign = Rail.prop(el, 'side', 'up') === 'up' ? -1 : 1;
        const y0 = Math.min(y, y + sign * h);
        const y1 = Math.max(y, y + sign * h);
        return [x - 1.0, y0 - 0.4, x + 1.0, y1 + 0.4];
      }
      case 'limitpost': {
        const sign = Rail.prop(el, 'side', 'up') === 'up' ? -1 : 1;
        return [x - 0.8, Math.min(y, y + sign * 1.2) - 0.4,
          x + 0.8, Math.max(y, y + sign * 1.2) + 0.4];
      }
      case 'insulation':
        return [x - 0.8, y - 0.6, x + 0.8, y + 0.6];
      case 'switch': {
        const len = n('len', 3);
        const dy = n('rise', 1);
        const s = Rail.handSign(el);
        return [Math.min(x, x + s * len) - 0.6, y - 0.8,
          Math.max(x, x + s * len) + 0.6, y + dy + 0.8];
      }
      default: {
        const pts = [].concat.apply([], Rail.railLines(el));
        if (!pts.length) return [x - 1, y - 1, x + 1, y + 1];
        const xs = pts.map(function (p) { return p[0]; });
        const ys = pts.map(function (p) { return p[1]; });
        return [Math.min.apply(null, xs), Math.min.apply(null, ys),
          Math.max.apply(null, xs), Math.max.apply(null, ys)];
      }
    }
  };

  Rail.schemeBBox = function (elements, pad) {
    pad = pad === undefined ? 2 : pad;
    if (!elements.length) return [-10, -6, 30, 6];
    let x0 = Infinity, y0 = Infinity, x1 = -Infinity, y1 = -Infinity;
    elements.forEach(function (el) {
      const b = Rail.bbox(el);
      x0 = Math.min(x0, b[0]); y0 = Math.min(y0, b[1]);
      x1 = Math.max(x1, b[2]); y1 = Math.max(y1, b[3]);
    });
    return [x0 - pad, y0 - pad, x1 + pad, y1 + pad];
  };

  /** Расстояние от точки до отрезка. */
  Rail.pointSegDist = function (px, py, ax, ay, bx, by) {
    const dx = bx - ax;
    const dy = by - ay;
    const lenSq = dx * dx + dy * dy;
    if (lenSq <= 1e-12) return Math.hypot(px - ax, py - ay);
    let t = ((px - ax) * dx + (py - ay) * dy) / lenSq;
    t = Math.max(0, Math.min(1, t));
    return Math.hypot(px - (ax + t * dx), py - (ay + t * dy));
  };

  Rail.dist = function (a, b) { return Math.hypot(a[0] - b[0], a[1] - b[1]); };

  Rail.newId = function () {
    return Math.random().toString(36).slice(2, 8) + Date.now().toString(36).slice(-4);
  };

  Rail.snapGrid = function (value) { return Math.round(value); };

  /** Ближайшая точка на рельсовых линиях схемы (для привязки светофоров и т.п.). */
  Rail.nearestOnRails = function (elements, point, excludeId, maxDist) {
    let best = null;
    elements.forEach(function (el) {
      if (el.id === excludeId || !Rail.isRail(el)) return;
      Rail.railLines(el).forEach(function (line) {
        for (let i = 0; i + 1 < line.length; i += 1) {
          const a = line[i], b = line[i + 1];
          const dx = b[0] - a[0];
          const dy = b[1] - a[1];
          const lenSq = dx * dx + dy * dy;
          let t = lenSq <= 1e-12 ? 0 : ((point[0] - a[0]) * dx + (point[1] - a[1]) * dy) / lenSq;
          t = Math.max(0, Math.min(1, t));
          const p = [a[0] + t * dx, a[1] + t * dy];
          const d = Rail.dist(p, point);
          if (d <= maxDist && (!best || d < best.d)) best = { d: d, point: p };
        }
      });
    });
    return best;
  };
}(window.Rail));
