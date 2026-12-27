/* Таблица основных маршрутов: строки — маршруты, столбцы — стрелки и участки.
   Общий рендерер для редактора и страницы таблиц (см. railway/routes.py). */
window.Rail = window.Rail || {};

(function (Rail) {
  'use strict';

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function input(value, size, onChange, focusKey) {
    const node = document.createElement('input');
    node.type = 'text';
    node.value = value === undefined || value === null ? '' : value;
    if (size) node.size = size;
    if (focusKey) node.dataset.fk = focusKey;
    node.addEventListener('input', function () { onChange(node.value, { immediate: false }); });
    node.addEventListener('change', function () {
      onChange(node.value, { immediate: true });
    });
    return node;
  }

  /**
   * Рисует таблицу основных маршрутов.
   * host — контейнер, table — данные из /api/report (dependencyTable),
   * options.scheme + options.onChange включают правку прямо в таблице.
   */
  Rail.renderDependencyTable = function (host, table, options) {
    options = options || {};
    host.textContent = '';
    if (!table || !table.rows || !table.rows.length) {
      host.appendChild(el('p', 'muted', 'Маршруты не заданы.'));
      return;
    }
    const editable = !!options.editable && !!options.scheme;
    const scheme = options.scheme;
    const switches = table.switchColumns || [];
    const sections = table.sectionColumns || [];

    const routeById = function (id) {
      return ((scheme && scheme.routes) || []).find(function (route) {
        return route.id === id;
      });
    };
    const changed = function (value, detail) {
      if (options.onChange) options.onChange(value, detail || {});
    };
    const toggleCell = function (cell) {
      const route = routeById(cell.dataset.routeId);
      const switchIndex = parseInt(cell.dataset.switchIndex, 10);
      const column = switches[switchIndex];
      if (!route || !column) return;
      const current = route.switches || [];
      const states = column.ids.map(function (elementId) {
        return current.find(function (item) { return item.id === elementId; });
      });
      let now = null;
      if (states.length && states.every(function (item) {
        return item && item.pos === 'plus';
      })) now = '+';
      else if (states.length && states.every(function (item) {
        return item && item.pos === 'minus';
      })) now = '-';
      const next = now === null ? 'plus' : (now === '+' ? 'minus' : null);
      route.switches = current.filter(function (item) {
        return column.ids.indexOf(item.id) < 0;
      });
      if (next) {
        column.ids.forEach(function (elementId) {
          route.switches.push({ id: elementId, pos: next });
        });
      }
      changed(undefined, { immediate: true });
    };

    const wrap = el('div', 'dep-wrap');
    const grid = el('table', 'grid-table dep-table');
    const thead = el('thead');

    const headTop = el('tr');
    const headSecond = el('tr');

    const nameHead = el('th', 'vhead', 'Наименование');
    nameHead.colSpan = 2;
    nameHead.scope = 'colgroup';
    headTop.appendChild(nameHead);

    [['Номер маршрута', 7], ['Наименование маршрута', null], ['Литер светофора', null]]
      .forEach(function (pair) {
        const th = el('th', 'vhead', pair[0]);
        th.rowSpan = 2;
        th.scope = 'col';
        if (pair[1]) th.style.minWidth = pair[1] + 'px';
        headTop.appendChild(th);
      });

    if (switches.length) {
      const th = el('th', 'vhead group-head', 'Стрелки');
      th.colSpan = switches.length;
      headTop.appendChild(th);
    }
    if (sections.length) {
      const th = el('th', 'vhead group-head', 'Участки пути');
      th.colSpan = sections.length;
      headTop.appendChild(th);
    }
    thead.appendChild(headTop);

    const directionHead = el('th', null, 'Направление');
    headSecond.appendChild(directionHead);
    const kindHead = el('th', null, 'Вид маршрута');
    headSecond.appendChild(kindHead);

    switches.forEach(function (column) {
      const th = el('th', 'dep-number', column.label);
      th.title = 'Стрелка' + (column.numbers.length > 1 ? 'и ' : ' ') + column.label;
      headSecond.appendChild(th);
    });
    sections.forEach(function (column) {
      const th = el('th', 'section-head', column.name);
      th.title = 'Участок ' + column.name + ' (путь ' + column.track + ')';
      headSecond.appendChild(th);
    });
    thead.appendChild(headSecond);
    grid.appendChild(thead);

    const tbody = el('tbody');
    if (editable && switches.length) {
      tbody.addEventListener('click', function (event) {
        const cell = event.target.closest ? event.target.closest('td.dep-cell.editable') : null;
        if (cell && cell.dataset.routeId) toggleCell(cell);
      });
      tbody.addEventListener('keydown', function (event) {
        if (event.key !== 'Enter' && event.key !== ' ') return;
        const cell = event.target.closest ? event.target.closest('td.dep-cell.editable') : null;
        if (!cell || !cell.dataset.routeId) return;
        event.preventDefault();
        toggleCell(cell);
      });
    }
    let index = 0;
    (table.groups || []).forEach(function (group) {
      const directionCell = el('td', 'group-cell', group.label);
      directionCell.rowSpan = group.count;
      group.types.forEach(function (type, typeIndex) {
        const typeCell = el('td', 'group-cell', type.label);
        typeCell.rowSpan = type.count;
        for (let i = 0; i < type.count; i += 1) {
          const row = table.rows[index];
          index += 1;
          if (!row) continue;
          const tr = el('tr');
          if (typeIndex === 0 && i === 0) tr.appendChild(directionCell);
          if (i === 0) tr.appendChild(typeCell);

          const numberCell = el('td', 'dep-number');
          if (editable) {
            numberCell.appendChild(input(row.number, 3, function (value, detail) {
              const route = routeById(row.id);
              if (route) { route.number = value; changed(value, detail); }
            }, 'route:' + row.id + ':number'));
          } else {
            numberCell.textContent = row.number;
          }
          tr.appendChild(numberCell);

          const nameCell = el('td', 'dep-name');
          if (editable) {
            nameCell.appendChild(input(row.shortName, 14, function (value, detail) {
              const route = routeById(row.id);
              if (route) { route.name = value; changed(value, detail); }
            }, 'route:' + row.id + ':name'));
          } else {
            nameCell.textContent = row.shortName;
          }
          nameCell.title = row.name || row.shortName;
          tr.appendChild(nameCell);

          tr.appendChild(el('td', 'dep-number strong', row.signal));

          switches.forEach(function (column, switchIndex) {
            const value = row.switches[column.id];
            const cell = el('td', 'dep-cell' + (value ? ' pos-' + (value === '+' ? 'plus' : 'minus') : ''),
              value || '·');
            if (editable) {
              cell.classList.add('editable');
              cell.dataset.routeId = row.id;
              cell.dataset.switchIndex = String(switchIndex);
              cell.title = 'Щёлкните или нажмите Enter, чтобы изменить положение';
              cell.tabIndex = 0;
              cell.setAttribute('role', 'button');
              cell.setAttribute('aria-label', 'Стрелка ' + column.label + ': '
                + (value === '+' ? 'плюсовое положение' : (value === '-' ? 'минусовое положение' : 'не входит в маршрут')));
            }
            tr.appendChild(cell);
          });

          sections.forEach(function (column) {
            const value = row.sections[column.id];
            tr.appendChild(el('td', 'dep-cell section-cell'
              + (value ? ' filled' : ''), value ? String(value) : '·'));
          });

          tbody.appendChild(tr);
        }
      });
    });
    grid.appendChild(tbody);
    wrap.appendChild(grid);
    host.appendChild(wrap);

    const hint = el('p', 'hint-row', table.comment || '');
    host.appendChild(hint);
  };
}(window.Rail));
