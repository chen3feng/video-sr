import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import vm from 'node:vm';

const root = path.resolve(import.meta.dirname, '..');
const source = fs.readFileSync(path.join(root, 'src/i18n.js'), 'utf8');
const locales = Object.fromEntries(
  fs
    .readdirSync(path.join(root, 'src/locales'))
    .filter((name) => name.endsWith('.json'))
    .map((name) => [
      name.replace(/\.json$/, ''),
      JSON.parse(fs.readFileSync(path.join(root, 'src/locales', name), 'utf8')),
    ])
);

function loadI18n({ language = 'en-US', saved = null } = {}) {
  const store = new Map(saved ? [['videosr.locale', saved]] : []);
  const context = {
    console,
    localStorage: {
      getItem: (key) => (store.has(key) ? store.get(key) : null),
      setItem: (key, value) => store.set(key, value),
    },
    navigator: { language },
    document: {
      documentElement: {},
      title: '',
      querySelectorAll: () => [],
    },
    fetch: async (url) => {
      const match = String(url).match(/locales\/(.+)\.json$/);
      const body = match ? locales[match[1]] : undefined;
      if (!body) {
        return { ok: false, status: 404, json: async () => ({}) };
      }
      return { ok: true, status: 200, json: async () => body };
    },
    CustomEvent: class {
      constructor(type, init) {
        this.type = type;
        this.detail = init && init.detail;
      }
    },
  };
  context.window = context;
  context.dispatchEvent = () => {};
  vm.createContext(context);
  vm.runInContext(source, context);
  return context;
}

test('detectLocale follows the system language', () => {
  assert.equal(loadI18n({ language: 'zh-CN' }).i18n.detectLocale(), 'zh-CN');
  assert.equal(loadI18n({ language: 'zh-TW' }).i18n.detectLocale(), 'zh-CN');
  assert.equal(loadI18n({ language: 'en-GB' }).i18n.detectLocale(), 'en-US');
  assert.equal(loadI18n({ language: 'fr-FR' }).i18n.detectLocale(), 'en-US');
});

test('detectLocale prefers a saved supported locale', () => {
  assert.equal(loadI18n({ language: 'en-US', saved: 'zh-CN' }).i18n.detectLocale(), 'zh-CN');
  assert.equal(loadI18n({ language: 'zh-CN', saved: 'en-US' }).i18n.detectLocale(), 'en-US');
  assert.equal(loadI18n({ language: 'zh-CN', saved: 'de-DE' }).i18n.detectLocale(), 'zh-CN');
});

test('boot loads the fallback dictionary and exposes translations', async () => {
  const context = loadI18n({ language: 'en-US' });
  await context.i18nBoot;
  assert.equal(context.i18n.ready, true);
  assert.equal(context.i18n.locale, 'en-US');
  assert.equal(context.i18n.t('app.name'), 'VideoSR');
  assert.equal(context.i18n.t('missing.key'), 'missing.key');
  assert.equal(
    context.i18n.t('output.summary', { w: 1920, h: 1080, fps: '59.94' }),
    '1920 × 1080 · 59.94 fps'
  );
});

test('setLocale switches languages, persists the choice, and keeps fallbacks', async () => {
  const context = loadI18n({ language: 'en-US' });
  await context.i18nBoot;
  await context.i18n.setLocale('zh-CN');
  assert.equal(context.i18n.locale, 'zh-CN');
  assert.equal(context.document.documentElement.lang, 'zh-CN');
  assert.equal(context.localStorage.getItem('videosr.locale'), 'zh-CN');
  assert.equal(context.i18n.t('app.tagline'), 'AI 视频超分与补帧');
  assert.equal(context.i18n.t('error.unknown'), '出现未知错误。');
  // A key missing from the active dictionary falls back to English.
  assert.equal(context.i18n.t('missing.key'), 'missing.key');
});

test('setLocale rejects unsupported languages', async () => {
  const context = loadI18n({ language: 'zh-CN' });
  await context.i18nBoot;
  await context.i18n.setLocale('fr-FR');
  assert.equal(context.i18n.locale, 'en-US');
});

test('interpolation leaves unknown placeholders intact', async () => {
  const context = loadI18n({ language: 'en-US' });
  await context.i18nBoot;
  assert.equal(
    context.i18n.t('error.toolMissing', { tool: 'ffmpeg' }),
    'A required tool is missing: ffmpeg'
  );
  assert.equal(context.i18n.t('queue.progress', { frame: 3 }), '3 / {total}');
});

test('formatDuration renders clocks', async () => {
  const { i18n } = loadI18n();
  assert.equal(i18n.formatDuration(0), '—');
  assert.equal(i18n.formatDuration(-1), '—');
  assert.equal(i18n.formatDuration(Number.NaN), '—');
  assert.equal(i18n.formatDuration(59), '0:59');
  assert.equal(i18n.formatDuration(90), '1:30');
  assert.equal(i18n.formatDuration(3661), '1:01:01');
});

test('formatBytes renders binary units', async () => {
  const { i18n } = loadI18n();
  assert.equal(i18n.formatBytes(0), '—');
  assert.equal(i18n.formatBytes(512), '512 B');
  assert.equal(i18n.formatBytes(1536), '1.5 KB');
  assert.equal(i18n.formatBytes(10 * 1024), '10 KB');
  assert.equal(i18n.formatBytes(2 * 1024 ** 3), '2.0 GB');
});

test('formatNumber uses the active locale', async () => {
  const context = loadI18n({ language: 'en-US' });
  await context.i18nBoot;
  assert.equal(context.i18n.formatNumber(1234.4), '1,234');
  assert.equal(context.i18n.formatNumber(Number.NaN), '—');
});

test('humanizeKey turns identifiers into labels', () => {
  const { i18n } = loadI18n();
  assert.equal(i18n.humanizeKey('error.modelMissing'), 'Model Missing');
  assert.equal(i18n.humanizeKey('stage.upscaleCoreml'), 'Upscale Coreml');
  assert.equal(i18n.humanizeKey(''), '');
});
