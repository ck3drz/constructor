/* Страница списка схем: создание, дублирование, удаление, поиск и сортировка. */
(function () {
  'use strict';

  function $(sel) { return document.querySelector(sel); }

  function toast(message, options) {
    options = options || {};
    const node = $('#toast');
    if (!node) { window.alert(message); return; }
    node.textContent = message;
    node.classList.remove('show', 'error', 'ok', 'warn');
    if (options.type) node.classList.add(options.type);
    node.classList.add('show');
    clearTimeout(toast._t);
    toast._t = setTimeout(function () { node.classList.remove('show'); },
      options.type === 'error' ? 5000 : 2600);
  }

  async function api(url, options) {
    const response = await fetch(url, Object.assign({
      headers: { 'Content-Type': 'application/json' },
    }, options || {}));
    const text = await response.text();
    let data = null;
    try { data = text ? JSON.parse(text) : null; } catch (e) { data = null; }
    if (!response.ok) {
      throw new Error((data && data.error) || ('Ошибка ' + response.status));
    }
    return data;
  }

  function formatLocalTimes() {
    document.querySelectorAll('time.local-time').forEach(function (node) {
      const raw = node.dataset.utc || node.textContent;
      let value = String(raw).trim();
      if (value && !/[zZ]|[+-]\d\d:?\d\d$/.test(value)) value += 'Z';
      const date = new Date(value);
      if (Number.isNaN(date.getTime())) return;
      node.title = 'UTC: ' + raw;
      node.textContent = date.toLocaleString('ru-RU', {
        day: '2-digit', month: '2-digit', year: 'numeric',
        hour: '2-digit', minute: '2-digit',
      });
    });
  }

  async function createScheme(title) {
    try {
      const payload = {
        meta: { title: title || 'Схема станции' },
        elements: [],
      };
      const record = await api('/api/schemes', {
        method: 'POST',
        body: JSON.stringify({ scheme: payload }),
      });
      window.location.href = '/editor/' + record.id;
    } catch (error) {
      toast('Не удалось создать схему: ' + error.message, { type: 'error' });
    }
  }

  async function createTestStation() {
    try {
      const record = await api('/api/schemes/test', { method: 'POST' });
      window.location.href = '/editor/' + record.id;
    } catch (error) {
      toast('Не удалось создать демо-станцию: ' + error.message, { type: 'error' });
    }
  }

  // ------------------------------------------------------------ модальное окно

  let returnFocus = null;

  function openCreateDialog() {
    const dialog = $('#new-scheme-dialog');
    const input = $('#new-scheme-name');
    if (!dialog) { createScheme(window.prompt('Название новой схемы:', 'Схема станции')); return; }
    returnFocus = document.activeElement;
    dialog.classList.remove('hidden');
    if (input) { input.focus(); input.select(); }
  }

  function closeCreateDialog() {
    const dialog = $('#new-scheme-dialog');
    if (dialog) dialog.classList.add('hidden');
    if (returnFocus && typeof returnFocus.focus === 'function') returnFocus.focus();
    returnFocus = null;
  }

  // ---------------------------------------------------- поиск и сортировка

  function applyListTools() {
    const list = $('#scheme-list');
    if (!list) return;
    const cards = Array.prototype.slice.call(list.querySelectorAll('.scheme-card'));
    const query = ($('#scheme-search') ? $('#scheme-search').value : '').trim().toLowerCase();
    const sort = $('#scheme-sort') ? $('#scheme-sort').value : 'updated-desc';
    const visible = cards.filter(function (card) {
      if (!query) return true;
      const text = [card.dataset.title, card.dataset.station, card.dataset.code]
        .join(' ').toLowerCase();
      return text.indexOf(query) >= 0;
    });
    visible.sort(function (a, b) {
      if (sort === 'title-asc') {
        return String(a.dataset.title || '').localeCompare(String(b.dataset.title || ''), 'ru');
      }
      const da = Date.parse(a.dataset.updated || '') || 0;
      const db = Date.parse(b.dataset.updated || '') || 0;
      return sort === 'updated-asc' ? da - db : db - da;
    });
    cards.forEach(function (card) {
      const hit = visible.indexOf(card) >= 0;
      card.classList.toggle('hidden', !hit);
    });
    visible.forEach(function (card) { list.appendChild(card); });
    const counter = $('#list-count');
    if (counter) {
      counter.textContent = cards.length
        ? 'Показано: ' + visible.length + ' из ' + cards.length : '';
    }
    const empty = $('#empty-state');
    if (empty && cards.length) {
      empty.classList.toggle('hidden', visible.length > 0);
      const heading = empty.querySelector('h2');
      const note = empty.querySelector('p');
      if (visible.length) {
        if (heading) heading.textContent = 'Пока нет ни одной схемы';
        if (note) note.textContent = 'Создайте первую схему — сервер сразу загрузит '
          + 'демонстрационную станцию, если база пуста.';
      } else {
        if (heading) heading.textContent = 'Ничего не найдено';
        if (note) note.textContent = 'Измените запрос или создайте новую схему.';
      }
    }
  }

  document.addEventListener('DOMContentLoaded', function () {
    formatLocalTimes();

    const buttons = document.querySelectorAll('#btn-new, #btn-new-2');
    Array.prototype.forEach.call(buttons, function (button) {
      button.addEventListener('click', openCreateDialog);
    });
    const testButtons = document.querySelectorAll('#btn-test-station, #btn-test-station-2');
    Array.prototype.forEach.call(testButtons, function (button) {
      button.addEventListener('click', createTestStation);
    });

    const dialog = $('#new-scheme-dialog');
    if (dialog) {
      dialog.addEventListener('click', function (event) {
        if (event.target === dialog) closeCreateDialog();
      });
      const closeBtn = $('#new-scheme-close');
      if (closeBtn) closeBtn.addEventListener('click', closeCreateDialog);
      const cancel = $('#new-scheme-cancel');
      if (cancel) cancel.addEventListener('click', closeCreateDialog);
      const form = $('#new-scheme-form');
      if (form) form.addEventListener('submit', function (event) {
        event.preventDefault();
        const input = $('#new-scheme-name');
        const title = (input && input.value.trim()) || 'Схема станции';
        closeCreateDialog();
        createScheme(title);
      });
      dialog.addEventListener('keydown', function (event) {
        if (event.key === 'Escape') { event.preventDefault(); closeCreateDialog(); }
        if (event.key !== 'Tab') return;
        const focusable = Array.prototype.slice.call(dialog.querySelectorAll(
          'button:not([disabled]), input:not([disabled])'
        )).filter(function (node) { return node.offsetParent !== null; });
        if (!focusable.length) return;
        const first = focusable[0];
        const last = focusable[focusable.length - 1];
        if (event.shiftKey && document.activeElement === first) {
          event.preventDefault(); last.focus();
        } else if (!event.shiftKey && document.activeElement === last) {
          event.preventDefault(); first.focus();
        }
      });
    }

    const search = $('#scheme-search');
    if (search) search.addEventListener('input', applyListTools);
    const sort = $('#scheme-sort');
    if (sort) sort.addEventListener('change', applyListTools);
    applyListTools();

    document.querySelectorAll('.scheme-card').forEach(function (card) {
      const id = card.dataset.id;
      card.querySelectorAll('button[data-act]').forEach(function (button) {
        button.addEventListener('click', async function () {
          const action = button.dataset.act;
          try {
            if (action === 'delete') {
              const title = card.dataset.title || 'Схему';
              if (!window.confirm('Удалить «' + title + '» без возможности восстановления?')) return;
              await api('/api/schemes/' + id, { method: 'DELETE' });
              card.remove();
              const remaining = document.querySelectorAll('.scheme-card').length;
              if (!remaining) {
                document.getElementById('empty-state').classList.remove('hidden');
                const tools = $('#list-tools');
                if (tools) tools.classList.add('hidden');
              } else {
                applyListTools();
              }
              toast('Схема удалена');
            } else if (action === 'duplicate') {
              const record = await api('/api/schemes/' + id + '/duplicate',
                { method: 'POST' });
              window.location.href = '/editor/' + record.id;
            }
          } catch (error) {
            toast(error.message, { type: 'error' });
          }
        });
      });
    });
  });
}());
