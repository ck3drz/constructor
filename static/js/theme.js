/* Переключение светлой и тёмной темы с сохранением выбора в localStorage. */
(function () {
  'use strict';

  var STORAGE_KEY = 'station-scheme-theme';
  var root = document.documentElement;

  function currentTheme() {
    return root.getAttribute('data-theme') === 'dark' ? 'dark' : 'light';
  }

  function storedTheme() {
    try {
      var value = localStorage.getItem(STORAGE_KEY);
      return (value === 'dark' || value === 'light') ? value : null;
    } catch (error) {
      return null;
    }
  }

  function syncButtons() {
    var dark = currentTheme() === 'dark';
    document.querySelectorAll('[data-theme-toggle]').forEach(function (button) {
      button.textContent = dark ? 'Светлая тема' : 'Тёмная тема';
      button.title = dark ? 'Включить светлую тему' : 'Включить тёмную тему';
      button.setAttribute('aria-label', button.title);
      button.setAttribute('aria-pressed', dark ? 'true' : 'false');
    });
  }

  function applyTheme(theme, persist) {
    var value = theme === 'dark' ? 'dark' : 'light';
    root.setAttribute('data-theme', value);
    if (persist) {
      try {
        localStorage.setItem(STORAGE_KEY, value);
      } catch (error) { /* localStorage недоступен */ }
    }
    syncButtons();
    document.dispatchEvent(new CustomEvent('station-theme-change', {
      detail: { theme: value },
    }));
  }

  function init() {
    syncButtons();
    document.querySelectorAll('[data-theme-toggle]').forEach(function (button) {
      button.addEventListener('click', function () {
        applyTheme(currentTheme() === 'dark' ? 'light' : 'dark', true);
      });
    });
    if (window.matchMedia) {
      var query = window.matchMedia('(prefers-color-scheme: dark)');
      var onChange = function (event) {
        if (storedTheme() === null) applyTheme(event.matches ? 'dark' : 'light', false);
      };
      if (query.addEventListener) query.addEventListener('change', onChange);
      else if (query.addListener) query.addListener(onChange);
    }
  }

  if (document.readyState === 'loading') {
    document.addEventListener('DOMContentLoaded', init);
  } else {
    init();
  }
}());
