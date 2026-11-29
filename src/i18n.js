/* Tiny flat-key i18n loader.  Locale files are plain JSON so they are easy
 * to extend without a build step. */
(function () {
  const SUPPORTED = ['zh-CN', 'en-US'];
  const FALLBACK = 'en-US';
  const STORAGE_KEY = 'videosr.locale';

  const state = {
    locale: FALLBACK,
    dict: {},
    fallback: {},
    ready: false,
  };

  function detectLocale() {
    const saved = localStorage.getItem(STORAGE_KEY);
    if (saved && SUPPORTED.includes(saved)) return saved;
    const nav = (navigator.language || navigator.userLanguage || '').toLowerCase();
    return nav.startsWith('zh') ? 'zh-CN' : FALLBACK;
  }

  async function loadDict(locale) {
    try {
      const res = await fetch(`locales/${locale}.json`, { cache: 'no-cache' });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      return await res.json();
    } catch (err) {
      console.warn('i18n load failed', locale, err);
      return {};
    }
  }

  function interpolate(text, params) {
    if (!params) return text;
    return text.replace(/\{(\w+)\}/g, (match, key) => {
      const value = params[key];
      return value === undefined || value === null ? match : String(value);
    });
  }

  function t(key, params) {
    if (!key) return '';
    const text = state.dict[key] ?? state.fallback[key] ?? key;
    return interpolate(text, params);
  }

  function apply(root) {
    const scope = root || document;
    scope.querySelectorAll('[data-i18n]').forEach((el) => {
      el.textContent = t(el.getAttribute('data-i18n'));
    });
    scope.querySelectorAll('[data-i18n-title]').forEach((el) => {
      el.setAttribute('title', t(el.getAttribute('data-i18n-title')));
    });
    scope.querySelectorAll('[data-i18n-placeholder]').forEach((el) => {
      el.setAttribute('placeholder', t(el.getAttribute('data-i18n-placeholder')));
    });
    scope.querySelectorAll('[data-i18n-aria]').forEach((el) => {
      el.setAttribute('aria-label', t(el.getAttribute('data-i18n-aria')));
    });
  }

  async function setLocale(locale, opts = {}) {
    const next = SUPPORTED.includes(locale) ? locale : FALLBACK;
    state.locale = next;
    localStorage.setItem(STORAGE_KEY, next);
    document.documentElement.lang = next;
    const [current, fallback] = await Promise.all([
      next === FALLBACK ? Promise.resolve(null) : loadDict(next),
      loadDict(FALLBACK),
    ]);
    state.dict = current || fallback;
    state.fallback = fallback;
    state.ready = true;
    apply(document);
    document.title = t('app.name');
    if (!opts.silent) {
      window.dispatchEvent(new CustomEvent('i18n:changed', { detail: { locale: next } }));
    }
  }

  function formatDuration(seconds) {
    if (!Number.isFinite(seconds) || seconds <= 0) return '—';
    const total = Math.round(seconds);
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    if (h > 0) return `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}`;
    return `${m}:${String(s).padStart(2, '0')}`;
  }

  function formatBytes(bytes) {
    if (!bytes || bytes <= 0) return '—';
    const units = ['B', 'KB', 'MB', 'GB'];
    let value = bytes;
    let i = 0;
    while (value >= 1024 && i < units.length - 1) {
      value /= 1024;
      i += 1;
    }
    return `${value.toFixed(value >= 10 || i === 0 ? 0 : 1)} ${units[i]}`;
  }

  function formatNumber(n) {
    if (!Number.isFinite(n)) return '—';
    return new Intl.NumberFormat(state.locale).format(Math.round(n));
  }

  function humanizeKey(key) {
    if (!key) return '';
    const tail = key.split('.').pop();
    return tail.replace(/([a-z])([A-Z])/g, '$1 $2').replace(/^./, (c) => c.toUpperCase());
  }

  const api = {
    SUPPORTED,
    state,
    t,
    apply,
    setLocale,
    detectLocale,
    formatDuration,
    formatBytes,
    formatNumber,
    humanizeKey,
    get locale() {
      return state.locale;
    },
    get ready() {
      return state.ready;
    },
  };

  window.i18n = api;

  window.i18nBoot = (async function boot() {
    const locale = detectLocale();
    await setLocale(locale, { silent: true });
    return locale;
  })();
})();
