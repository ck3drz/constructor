/* Страница списка схем: создание, дублирование, удаление. */
(function () {
  'use strict';

  function toast(message) {
    window.alert(message);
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

  async function createScheme() {
    const title = window.prompt('Название новой схемы:', 'Схема станции');
    if (title === null) return;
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
      toast('Не удалось создать схему: ' + error.message);
    }
  }

  async function createTestStation() {
    try {
      const record = await api('/api/schemes/test', { method: 'POST' });
      window.location.href = '/editor/' + record.id;
    } catch (error) {
      toast('Не удалось создать тестовую станцию: ' + error.message);
    }
  }

  document.addEventListener('DOMContentLoaded', function () {
    const buttons = document.querySelectorAll('#btn-new, #btn-new-2');
    Array.prototype.forEach.call(buttons, function (button) {
      button.addEventListener('click', createScheme);
    });
    const testButtons = document.querySelectorAll('#btn-test-station, #btn-test-station-2');
    Array.prototype.forEach.call(testButtons, function (button) {
      button.addEventListener('click', createTestStation);
    });

    document.querySelectorAll('.scheme-card').forEach(function (card) {
      const id = card.dataset.id;
      card.querySelectorAll('button[data-act]').forEach(function (button) {
        button.addEventListener('click', async function () {
          const action = button.dataset.act;
          try {
            if (action === 'delete') {
              if (!window.confirm('Удалить схему без возможности восстановления?')) return;
              await api('/api/schemes/' + id, { method: 'DELETE' });
              card.remove();
              if (!document.querySelectorAll('.scheme-card').length) {
                document.getElementById('empty-state').classList.remove('hidden');
              }
            } else if (action === 'duplicate') {
              const record = await api('/api/schemes/' + id + '/duplicate',
                { method: 'POST' });
              window.location.href = '/editor/' + record.id;
            }
          } catch (error) {
            toast(error.message);
          }
        });
      });
    });
  });
}());
