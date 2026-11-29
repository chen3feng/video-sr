import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';

const root = path.resolve(import.meta.dirname, '..');
const read = (...parts) => fs.readFileSync(path.join(root, ...parts), 'utf8');

const en = JSON.parse(read('src/locales/en-US.json'));
const zh = JSON.parse(read('src/locales/zh-CN.json'));
const enKeys = Object.keys(en).sort();
const zhKeys = Object.keys(zh).sort();

function collect(pattern, text) {
  const found = new Set();
  for (const match of text.matchAll(pattern)) found.add(match[1]);
  return found;
}

function rustSource() {
  const dir = path.join(root, 'src-tauri/src');
  const files = [];
  const walk = (current) => {
    for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
      const full = path.join(current, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name.endsWith('.rs')) {
        const text = fs.readFileSync(full, 'utf8');
        // Tests use fixture filenames such as "model.bin"; only scan
        // production code for message keys.
        files.push(text.split('#[cfg(test)]')[0]);
      }
    }
  };
  walk(dir);
  return files.join('\n');
}

const errorKeyMap = (() => {
  const app = read('src/app.js');
  const block = app.slice(
    app.indexOf('const ERROR_KEY_MAP = {'),
    app.indexOf('};', app.indexOf('const ERROR_KEY_MAP = {'))
  );
  return Object.fromEntries(
    [...block.matchAll(/'([^']+)':\s*'([^']+)'/g)].map((match) => [match[1], match[2]])
  );
})();

test('both locales define exactly the same keys', () => {
  const missingInZh = enKeys.filter((key) => !(key in zh));
  const missingInEn = zhKeys.filter((key) => !(key in en));
  assert.deepEqual(missingInZh, [], `keys missing from zh-CN: ${missingInZh.join(', ')}`);
  assert.deepEqual(missingInEn, [], `keys missing from en-US: ${missingInEn.join(', ')}`);
});

test('every translation is a non-empty string', () => {
  for (const [locale, dict] of [
    ['en-US', en],
    ['zh-CN', zh],
  ]) {
    for (const [key, value] of Object.entries(dict)) {
      assert.equal(typeof value, 'string', `${locale}/${key} is not a string`);
      assert.ok(value.trim().length > 0, `${locale}/${key} is empty`);
    }
  }
});

test('translations use the same placeholders', () => {
  const tokens = (text) => new Set([...text.matchAll(/\{(\w+)\}/g)].map((match) => match[1]));
  for (const key of enKeys) {
    const enTokens = [...tokens(en[key])].sort();
    const zhTokens = [...tokens(zh[key])].sort();
    assert.deepEqual(zhTokens, enTokens, `placeholder mismatch for ${key}`);
  }
});

test('markup only references keys that exist', () => {
  const html = read('src/index.html');
  const keys = collect(/data-i18n(?:-title|-placeholder|-aria)?="([^"]+)"/g, html);
  assert.ok(keys.size > 50, 'expected the markup to use i18n keys');
  for (const key of keys) {
    assert.ok(key in en, `index.html references missing key ${key}`);
  }
});

test('frontend string literals only reference keys that exist', () => {
  const prefixes = new Set([
    'app',
    'top',
    'source',
    'actions',
    'queue',
    'settings',
    'common',
    'status',
    'logs',
    'models',
    'prefs',
    'presets',
    'scale',
    'interp',
    'engine',
    'compute',
    'gpu',
    'env',
    'output',
    'stage',
    'error',
    'toast',
    'meta',
  ]);
  const app = read('src/app.js');
  const candidates = collect(/'([a-zA-Z][\w]*\.[\w.]+)'/g, app);
  const used = [...candidates].filter(
    (key) => prefixes.has(key.split('.')[0]) && !(key in errorKeyMap)
  );
  assert.ok(used.length > 40, 'expected the frontend to use i18n keys');
  for (const key of used) {
    assert.ok(key in en, `app.js references missing key ${key}`);
  }
});

test('backend message keys are covered by the locale files', () => {
  const keys = collect(
    /"((?:error|stage|env|model|gpu|presets|toast)\.[A-Za-z0-9_.]+)"/g,
    rustSource()
  );
  assert.ok(keys.size > 20, 'expected the backend to emit message keys');
  for (const key of keys) {
    const mapped = errorKeyMap[key] || key;
    assert.ok(mapped in en, `backend key ${key} (mapped to ${mapped}) is missing from en-US`);
    assert.ok(mapped in zh, `backend key ${key} (mapped to ${mapped}) is missing from zh-CN`);
  }
});

test('error key map only points at existing keys', () => {
  assert.ok(Object.keys(errorKeyMap).length > 0, 'expected the error key map to be parsed');
  for (const [from, to] of Object.entries(errorKeyMap)) {
    assert.ok(to in en, `error map ${from} -> ${to} is missing from en-US`);
    assert.ok(to in zh, `error map ${from} -> ${to} is missing from zh-CN`);
  }
});

test('the two locales do not drift on interpolation markers', () => {
  for (const key of enKeys) {
    assert.equal(
      (en[key].match(/\{\w+\}/g) || []).length,
      (zh[key].match(/\{\w+\}/g) || []).length,
      `placeholder count differs for ${key}`
    );
  }
});
