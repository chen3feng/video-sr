/* VideoSR frontend — vanilla JS, no build step. */
(() => {
  'use strict';

  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const tr = (key, params) => window.i18n.t(key, params);
  const fmtDuration = (s) => window.i18n.formatDuration(s);
  const fmtBytes = (b) => window.i18n.formatBytes(b);
  const fmtNumber = (n) => window.i18n.formatNumber(n);
  const isZh = () => window.i18n.locale === 'zh-CN';
  const hasTauri = () => !!(window.__TAURI__ && window.__TAURI__.core);
  const invoke = (cmd, args) => window.__TAURI__.core.invoke(cmd, args);
  const listen = (event, cb) => window.__TAURI__.event.listen(event, cb);

  const VIDEO_EXTS = new Set([
    'mp4',
    'mkv',
    'mov',
    'avi',
    'webm',
    'm4v',
    'ts',
    'mts',
    'm2ts',
    'flv',
    'wmv',
    'mpg',
    'mpeg',
  ]);

  const DEFAULT_SETTINGS = {
    model: 'realesrgan-x4plus',
    scale: 2,
    engine: 'auto',
    interp: 1,
    stabilize: false,
    smooth: 10,
    crf: 16,
    detail: 25,
    gpuId: -1,
    outputDir: null,
    filenamePattern: '',
    keepTemp: false,
    coremlCompute: 'ane',
  };

  const DEFAULT_ENV = {
    platform: '',
    arch: '',
    ffmpeg: false,
    ffprobe: false,
    realesrgan: false,
    rife: false,
    coreml: false,
    modelsRoot: '',
    dataRoot: '',
    logsDir: '',
    defaultEngine: 'ncnn',
    warnings: [],
  };

  const DEFAULT_GPU = {
    gpus: [],
    preferred: -1,
    backend: 'ncnn',
    missing: true,
    noDriver: true,
    fallback: true,
    message: 'gpu.noGpu',
  };

  const ERROR_KEY_MAP = {
    'model.bundled': 'models.bundledDelete',
    'model.notInstalled': 'models.notInstalledDelete',
    'model.downloadInProgress': 'models.downloadInProgress',
    'model.noBaseUrl': 'models.noBaseUrl',
    'model.notInManifest': 'models.notInManifest',
    'model.noPackForPlatform': 'models.noPackForPlatform',
    'model.emptyPack': 'models.emptyPack',
    'model.downloadFailed': 'models.downloadFailed',
  };

  const state = {
    env: { ...DEFAULT_ENV },
    models: [],
    presets: [],
    settings: { ...DEFAULT_SETTINGS },
    gpus: { ...DEFAULT_GPU },
    manifest: { version: 0, baseUrl: '', models: [] },
    source: null, // { path, name, info, thumb }
    preview: { token: 0, loading: false, stale: false, hasImage: false },
    queue: [],
    running: false,
    batchTotal: 0,
    batchDone: 0,
    presetActiveId: null,
    logJobId: null,
    modelsProgress: {},
    modelBusy: {},
    promptConfirm: null,
    persistTimer: null,
    queueRaf: null,
    modelsRaf: null,
    previewTimer: null,
    lastStatus: null,
  };

  const el = {};

  // ---------------------------------------------------------------- helpers

  function basename(path) {
    if (!path) return '';
    const parts = String(path).split(/[\\/]/);
    return parts[parts.length - 1] || path;
  }

  function extOf(path) {
    const name = basename(path);
    const i = name.lastIndexOf('.');
    return i >= 0 ? name.slice(i + 1).toLowerCase() : '';
  }

  function isVideoPath(path) {
    return VIDEO_EXTS.has(extOf(path));
  }

  function normalizeSettings(raw) {
    const s = { ...DEFAULT_SETTINGS, ...(raw || {}) };
    s.scale = Math.min(4, Math.max(1, Number(s.scale) || 1));
    s.interp = Math.min(4, Math.max(1, Number(s.interp) || 1));
    s.smooth = Math.min(30, Math.max(1, Number(s.smooth) || 10));
    s.crf = Math.min(51, Math.max(0, Number(s.crf) || 0));
    s.detail = Math.min(100, Math.max(0, Number(s.detail) || 0));
    s.gpuId = Number.isFinite(Number(s.gpuId)) ? Number(s.gpuId) : -1;
    s.stabilize = !!s.stabilize;
    s.keepTemp = !!s.keepTemp;
    if (!['auto', 'coreml', 'ncnn'].includes(s.engine)) s.engine = 'auto';
    if (!['auto', 'ane', 'gpu', 'cpu'].includes(s.coremlCompute)) s.coremlCompute = 'ane';
    if (typeof s.filenamePattern !== 'string') s.filenamePattern = '';
    if (s.outputDir === undefined) s.outputDir = null;
    return s;
  }

  function currentModel() {
    return state.models.find((m) => m.id === state.settings.model && m.kind === 'upscale') || null;
  }

  function currentRife() {
    return state.models.find((m) => m.id === 'rife-v4.6') || null;
  }

  function modelName(model) {
    if (!model) return '';
    return isZh() ? model.titleZh : model.titleEn;
  }

  function modelDesc(model) {
    if (!model) return '';
    return isZh() ? model.descZh : model.descEn;
  }

  function formatFps(value) {
    if (!Number.isFinite(value) || value <= 0) return '—';
    const rounded = Math.round(value * 100) / 100;
    return Number.isInteger(rounded) ? String(rounded) : rounded.toFixed(2);
  }

  function parseError(err) {
    if (typeof err === 'string') {
      const i = err.indexOf('|');
      if (i >= 0) return { key: err.slice(0, i), detail: err.slice(i + 1) };
      return { key: err, detail: '' };
    }
    if (err && typeof err === 'object') {
      return { key: err.key || 'error.unknown', detail: err.detail || '' };
    }
    return { key: 'error.unknown', detail: String(err || '') };
  }

  function errorText(err, params) {
    const parsed = parseError(err);
    const key = ERROR_KEY_MAP[parsed.key] || parsed.key;
    let text = tr(key, params || {});
    if (text === key) text = tr('error.unknown');
    if (parsed.detail) text += ` — ${parsed.detail}`;
    return text;
  }

  function platformKey() {
    const p = state.env.platform;
    const a = state.env.arch;
    if (p === 'macos' && a === 'aarch64') return 'macos-arm64';
    if (p === 'macos') return 'macos-x64';
    if (p === 'windows' && a === 'x86_64') return 'windows-x64';
    if (p === 'windows' && a === 'aarch64') return 'windows-arm64';
    if (p === 'linux') return 'linux-x64';
    return 'unknown';
  }

  function manifestFiles(modelId) {
    const m = (state.manifest.models || []).find((x) => x.id === modelId);
    return (m && m.files && m.files[platformKey()]) || [];
  }

  function canDownload(model) {
    return !!state.manifest.baseUrl && manifestFiles(model.id).length > 0;
  }

  function placeholderImage() {
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="1280" height="720"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop stop-color="#0b1118"/><stop offset="1" stop-color="#151d2e"/></linearGradient></defs><rect width="1280" height="720" fill="url(#g)"/><circle cx="640" cy="360" r="56" fill="none" stroke="#38e3ff" stroke-opacity=".28" stroke-width="3"/><path d="M623 333v54l46-27-46-27Z" fill="#38e3ff" fill-opacity=".45"/></svg>`;
    return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
  }

  function updateRangeFill(input) {
    if (!input) return;
    const min = Number(input.min) || 0;
    const max = Number(input.max) || 100;
    const value = Number(input.value) || 0;
    const pct = max > min ? ((value - min) / (max - min)) * 100 : 0;
    input.style.setProperty('--pct', `${Math.max(0, Math.min(100, pct))}%`);
  }

  function setText(node, text) {
    if (node) node.textContent = text;
  }

  // ---------------------------------------------------------------- toasts

  function showToast(message, kind = 'info', ms = 3200) {
    if (!message) return;
    const box = document.createElement('div');
    box.className = `toast ${kind}`;
    box.textContent = message;
    el.toasts.appendChild(box);
    while (el.toasts.children.length > 4) el.toasts.firstChild.remove();
    setTimeout(() => {
      box.style.opacity = '0';
      box.style.transform = 'translateY(6px)';
      box.style.transition = 'opacity .2s ease, transform .2s ease';
      setTimeout(() => box.remove(), 220);
    }, ms);
  }

  // ---------------------------------------------------------------- status

  function setStatus(key, params, kind = 'ok') {
    state.lastStatus = { key, params, kind };
    renderStatus();
  }

  function renderStatus() {
    const s = state.lastStatus || { key: 'status.ready', params: {}, kind: 'ok' };
    setText(el.statusText, tr(s.key, s.params));
    el.statusDot.classList.remove('busy', 'error', 'cancelled');
    if (s.kind === 'busy') el.statusDot.classList.add('busy');
    else if (s.kind === 'error') el.statusDot.classList.add('error');
    else if (s.kind === 'cancelled') el.statusDot.classList.add('cancelled');
  }

  // ---------------------------------------------------------------- modals

  function openModal(id) {
    const node = document.getElementById(id);
    if (!node) return;
    node.hidden = false;
    if (id === 'modal-prompt') {
      setTimeout(() => {
        el.promptInput.focus();
        el.promptInput.select();
      }, 30);
    }
  }

  function closeModal(id) {
    const node = document.getElementById(id);
    if (!node) return;
    node.hidden = true;
    if (id === 'modal-prompt') state.promptConfirm = null;
  }

  function openPrompt(titleKey, value, onConfirm) {
    setText(el.promptTitle, tr(titleKey));
    el.promptInput.value = value || '';
    state.promptConfirm = onConfirm;
    openModal('modal-prompt');
  }

  function confirmPrompt() {
    const cb = state.promptConfirm;
    const value = el.promptInput.value.trim();
    closeModal('modal-prompt');
    if (cb) cb(value);
  }

  // ---------------------------------------------------------------- data

  async function loadAll() {
    if (!hasTauri()) {
      showToast('Tauri API is unavailable. Run the app through `npm run dev`.', 'err', 6000);
      return;
    }
    const results = await Promise.allSettled([
      invoke('cmd_check_environment'),
      invoke('cmd_list_models'),
      invoke('cmd_load_presets'),
      invoke('cmd_load_settings'),
      invoke('cmd_list_gpus'),
      invoke('cmd_model_manifest'),
    ]);
    const [env, models, presets, settings, gpus, manifest] = results;

    if (env.status === 'fulfilled') state.env = { ...DEFAULT_ENV, ...env.value };
    else showToast(errorText(env.reason), 'err');

    if (models.status === 'fulfilled') state.models = models.value || [];
    else showToast(errorText(models.reason), 'err');

    if (presets.status === 'fulfilled') state.presets = presets.value || [];

    if (settings.status === 'fulfilled') state.settings = normalizeSettings(settings.value);

    if (gpus.status === 'fulfilled') state.gpus = { ...DEFAULT_GPU, ...gpus.value };

    if (manifest.status === 'fulfilled') state.manifest = { ...state.manifest, ...manifest.value };

    if (!state.models.some((m) => m.id === state.settings.model && m.kind === 'upscale')) {
      const first = state.models.find((m) => m.kind === 'upscale');
      if (first) state.settings.model = first.id;
    }
  }

  async function refreshModels() {
    if (!hasTauri()) return;
    try {
      state.models = await invoke('cmd_list_models');
    } catch (err) {
      showToast(errorText(err), 'err');
      return;
    }
    if (!state.models.some((m) => m.id === state.settings.model && m.kind === 'upscale')) {
      const first = state.models.find((m) => m.kind === 'upscale');
      if (first) state.settings.model = first.id;
    }
    renderSettingsOptions();
    renderSegments();
    updateModelHint();
    updateInterpHint();
    renderSummary();
    if (!el.modalModels.hidden) scheduleModelsRender();
  }

  // ---------------------------------------------------------------- render

  function renderAll() {
    renderEnvStatus();
    renderSettingsOptions();
    syncSettingsControls();
    renderSegments();
    renderPresets();
    renderSummary();
    renderSourceMeta();
    renderQueue();
    renderStatus();
    if (!el.modalModels.hidden) scheduleModelsRender();
    if (!el.modalSettings.hidden) renderPrefs();
  }

  function renderEnvStatus() {
    const env = state.env;
    el.envStatus.innerHTML = '';

    const engine = document.createElement('span');
    engine.className = 'pill accent';
    const dot = document.createElement('span');
    dot.className = 'dot';
    engine.append(dot, document.createTextNode(env.coreml ? 'CoreML · ANE' : 'ncnn Vulkan'));
    el.envStatus.appendChild(engine);

    const gpu = document.createElement('span');
    gpu.className = 'pill';
    const gpuName =
      state.gpus.gpus && state.gpus.gpus[0] ? state.gpus.gpus[0].name : tr('gpu.noGpu');
    gpu.textContent = gpuName.length > 28 ? gpuName.slice(0, 27) + '…' : gpuName;
    gpu.title = gpuName;
    el.envStatus.appendChild(gpu);

    const installed = state.models.filter((m) => m.installed).length;
    const models = document.createElement('span');
    models.className = 'pill';
    models.textContent = `${installed}/${state.models.length || 0} ${tr('top.models').toLowerCase()}`;
    el.envStatus.appendChild(models);

    if (env.warnings && env.warnings.length) {
      const warn = document.createElement('button');
      warn.className = 'pill warn';
      warn.type = 'button';
      warn.textContent = `⚠ ${env.warnings.length}`;
      warn.title = env.warnings.map((k) => tr(k)).join('\n');
      warn.addEventListener('click', openSettings);
      el.envStatus.appendChild(warn);
    }

    setText(el.statusEngine, `${env.coreml ? 'CoreML' : 'ncnn'} · ${gpuName}`);
  }

  function renderSettingsOptions() {
    const upscaleModels = state.models.filter((m) => m.kind === 'upscale');
    el.modelSelect.innerHTML = '';
    if (!upscaleModels.length) {
      const opt = document.createElement('option');
      opt.value = '';
      opt.textContent = tr('error.modelMissing');
      opt.disabled = true;
      el.modelSelect.appendChild(opt);
    } else {
      for (const m of upscaleModels) {
        const opt = document.createElement('option');
        opt.value = m.id;
        const suffix = m.installed ? '' : ` · ${tr('common.notInstalled')}`;
        opt.textContent = `${modelName(m)}${m.recommended ? ' ★' : ''}${suffix}`;
        el.modelSelect.appendChild(opt);
      }
      if (!upscaleModels.some((m) => m.id === state.settings.model)) {
        state.settings.model = upscaleModels[0].id;
      }
      el.modelSelect.value = state.settings.model;
    }

    const model = currentModel();
    const engineOptions = [{ value: 'auto', label: tr('engine.auto') }];
    if (
      model &&
      state.env.coreml &&
      model.engineSupport &&
      model.engineSupport.includes('coreml')
    ) {
      engineOptions.push({ value: 'coreml', label: tr('engine.coreml') });
    }
    if (model && model.engineSupport && model.engineSupport.includes('ncnn')) {
      engineOptions.push({ value: 'ncnn', label: tr('engine.ncnn') });
    }
    if (!engineOptions.some((o) => o.value === state.settings.engine)) {
      state.settings.engine = 'auto';
    }
    el.engineSelect.innerHTML = '';
    for (const o of engineOptions) {
      const opt = document.createElement('option');
      opt.value = o.value;
      opt.textContent = o.label;
      el.engineSelect.appendChild(opt);
    }
    el.engineSelect.value = state.settings.engine;

    const computeOptions = [
      ['auto', tr('compute.auto')],
      ['ane', tr('compute.ane')],
      ['gpu', tr('compute.gpu')],
      ['cpu', tr('compute.cpu')],
    ];
    el.computeSelect.innerHTML = '';
    for (const [value, label] of computeOptions) {
      const opt = document.createElement('option');
      opt.value = value;
      opt.textContent = label;
      el.computeSelect.appendChild(opt);
    }
    el.computeSelect.value = state.settings.coremlCompute;

    el.gpuSelect.innerHTML = '';
    const auto = document.createElement('option');
    auto.value = '-1';
    auto.textContent = `${tr('gpu.auto')} — ${tr('gpu.autoHint')}`;
    el.gpuSelect.appendChild(auto);
    const gpus = state.gpus.gpus || [];
    for (const gpu of gpus) {
      const opt = document.createElement('option');
      opt.value = String(gpu.id);
      opt.textContent = gpu.name;
      el.gpuSelect.appendChild(opt);
    }
    if (!gpus.length) {
      const opt = document.createElement('option');
      opt.value = '-1';
      opt.textContent = tr('gpu.noGpu');
      opt.disabled = true;
      el.gpuSelect.appendChild(opt);
      state.settings.gpuId = -1;
    } else if (!gpus.some((g) => g.id === state.settings.gpuId)) {
      state.settings.gpuId = -1;
    }
    el.gpuSelect.value = String(state.settings.gpuId);
  }

  function syncSettingsControls() {
    const s = state.settings;
    el.stabilizeToggle.checked = s.stabilize;
    el.smoothRange.value = String(s.smooth);
    setText(el.smoothValue, String(s.smooth));
    el.crfRange.value = String(s.crf);
    setText(el.crfValue, String(s.crf));
    el.detailRange.value = String(s.detail);
    setText(el.detailValue, String(s.detail));
    el.outputDir.value = s.outputDir || '';
    el.filenamePattern.value = s.filenamePattern || '';
    el.keepTempToggle.checked = s.keepTemp;
    updateRangeFill(el.smoothRange);
    updateRangeFill(el.crfRange);
    updateRangeFill(el.detailRange);
    updateComputeVisibility();
    updateSmoothVisibility();
    updateCrfHint();
    updateModelHint();
    updateInterpHint();
    el.btnPreview.classList.toggle('stale', !!state.preview.stale && !!state.source);
  }

  function updateComputeVisibility() {
    const show = !!state.env.coreml && state.settings.engine !== 'ncnn';
    el.computeGroup.hidden = !show;
  }

  function updateSmoothVisibility() {
    el.smoothGroup.hidden = !state.settings.stabilize;
  }

  function updateCrfHint() {
    const crf = state.settings.crf;
    let label = tr('settings.crfMid');
    if (crf <= 12) label = tr('settings.crfLow');
    else if (crf >= 24) label = tr('settings.crfHigh');
    setText(el.crfHint, `${label} · ${tr('settings.crfHint')}`);
  }

  function updateModelHint() {
    const model = currentModel();
    el.modelHint.innerHTML = '';
    if (!model) {
      el.modelHint.textContent = tr('error.modelUnknown');
      return;
    }
    if (!model.installed) {
      const span = document.createElement('span');
      span.textContent = `${tr('settings.modelMissing')} `;
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'link-btn';
      btn.textContent = tr('top.models');
      btn.addEventListener('click', openModels);
      el.modelHint.append(span, btn);
      return;
    }
    const parts = [];
    if (model.coremlInstalled) parts.push(tr('settings.modelCoreml'));
    if (model.ncnnInstalled) parts.push(tr('settings.modelNcnn'));
    el.modelHint.textContent = parts.join(' · ');
  }

  function updateInterpHint() {
    el.interpHint.innerHTML = '';
    if (state.settings.interp <= 1) return;
    const rife = currentRife();
    if (!rife || !rife.installed) {
      const span = document.createElement('span');
      span.textContent = `${tr('settings.rifeMissing')} `;
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.className = 'link-btn';
      btn.textContent = tr('top.models');
      btn.addEventListener('click', openModels);
      el.interpHint.append(span, btn);
    } else {
      el.interpHint.textContent = `${modelName(rife)} · ${tr('common.installed')}`;
    }
  }

  function renderSegments() {
    const model = currentModel();
    const scaleValues = [1, 2, 3, 4];
    el.scaleSeg.innerHTML = '';
    for (const value of scaleValues) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.dataset.scale = String(value);
      btn.textContent = tr(`scale.${value}x`);
      const supported = value === 1 || !model || (model.scales || []).includes(value);
      btn.disabled = !supported;
      btn.classList.toggle('active', state.settings.scale === value);
      el.scaleSeg.appendChild(btn);
    }

    const interpValues = [1, 2, 3, 4];
    el.interpSeg.innerHTML = '';
    for (const value of interpValues) {
      const btn = document.createElement('button');
      btn.type = 'button';
      btn.dataset.interp = String(value);
      btn.textContent = value === 1 ? tr('interp.off') : tr(`interp.${value}x`);
      btn.classList.toggle('active', state.settings.interp === value);
      el.interpSeg.appendChild(btn);
    }
  }

  function renderPresets() {
    el.presetRow.innerHTML = '';
    for (const preset of state.presets) {
      const chip = document.createElement('button');
      chip.type = 'button';
      chip.className = 'preset-chip';
      chip.dataset.id = preset.id;
      if (state.presetActiveId === preset.id) chip.classList.add('active');
      const label = preset.nameKey ? tr(preset.nameKey) : preset.name;
      chip.appendChild(document.createTextNode(label || tr('common.unknown')));
      if (!preset.builtin) {
        const x = document.createElement('span');
        x.className = 'x';
        x.dataset.id = preset.id;
        x.textContent = '×';
        chip.appendChild(x);
      }
      el.presetRow.appendChild(chip);
    }
  }

  function renderSummary() {
    const info = state.source && state.source.info;
    if (!info) {
      setText(el.outputSummary, '—');
      setText(el.outputSub, tr('output.noSource'));
      return;
    }
    const scale = state.settings.scale;
    const interp = state.settings.interp;
    const w = Math.round(info.width * scale);
    const h = Math.round(info.height * scale);
    const fps = (info.fpsValue || 0) * interp;
    const frames = info.frames
      ? Math.round(info.frames * interp)
      : Math.round((info.duration || 0) * fps);
    setText(el.outputSummary, tr('output.summary', { w, h, fps: formatFps(fps) }));
    let sub = tr('output.frames', {
      frames: fmtNumber(frames),
      duration: fmtDuration(info.duration),
    });
    if (scale === 1 && interp === 1) sub += ` · ${tr('output.noUpscale')}`;
    else if (interp > 1) sub += ` · ${tr('output.interp', { x: interp })}`;
    setText(el.outputSub, sub);
  }

  function renderSourceMeta() {
    const src = state.source;
    if (!src) return;
    setText(el.sourceName, src.name || basename(src.path));
    setText(el.sourcePath, src.path);
    const info = src.info;
    el.sourceMeta.innerHTML = '';
    if (!info) return;
    const chips = [
      `${info.width} × ${info.height}`,
      `${formatFps(info.fpsValue)} fps`,
      fmtDuration(info.duration),
      (info.codec || '').toUpperCase(),
      info.audio ? tr('meta.audio') : tr('meta.noAudio'),
    ];
    if (info.frames) chips.push(tr('meta.frames', { n: fmtNumber(info.frames) }));
    for (const text of chips) {
      if (!text) continue;
      const chip = document.createElement('span');
      chip.className = 'meta-chip';
      chip.textContent = text;
      el.sourceMeta.appendChild(chip);
    }
    el.sourceThumb.style.backgroundImage = `url("${info.thumbnail || placeholderImage()}")`;
    el.imgOriginal.src = info.thumbnail || placeholderImage();
    el.previewStage.style.aspectRatio = `${info.width} / ${info.height}`;
  }

  // ---------------------------------------------------------------- source

  async function pickSource() {
    if (!hasTauri()) return;
    try {
      const paths = await invoke('cmd_pick_video_files', { title: tr('source.pickTitle') });
      await handlePaths(paths || [], 'source');
    } catch (err) {
      showToast(errorText(err), 'err');
    }
  }

  async function pickQueueFiles() {
    if (!hasTauri()) return;
    try {
      const paths = await invoke('cmd_pick_video_files', { title: tr('source.pickTitle') });
      await handlePaths(paths || [], 'queue');
    } catch (err) {
      showToast(errorText(err), 'err');
    }
  }

  async function handlePaths(paths, mode) {
    const videos = (paths || []).filter(isVideoPath);
    if (!videos.length) {
      showToast(tr('toast.dropUnsupported'), 'err');
      return;
    }
    let queued = 0;
    if (mode === 'source') {
      await selectSource(videos[0]);
      for (const path of videos.slice(1)) {
        if (addJob(path)) queued += 1;
      }
      if (queued > 0) showToast(tr('toast.queued', { count: queued }), 'ok');
    } else {
      if (!state.source) await selectSource(videos[0]);
      for (const path of videos) {
        if (addJob(path)) queued += 1;
      }
      if (queued > 0) showToast(tr('toast.queued', { count: queued }), 'ok');
      else showToast(tr('toast.duplicate'), 'info');
    }
  }

  async function selectSource(path) {
    if (!path) return;
    state.source = { path, name: basename(path), info: null, thumb: '' };
    el.dropzone.hidden = true;
    el.sourceLoaded.hidden = false;
    resetPreview();
    renderSourceMeta();
    setText(el.sourceMeta, '');
    renderSummary();
    if (!hasTauri()) return;
    try {
      const info = await invoke('cmd_probe_video', { input: path });
      if (!state.source || state.source.path !== path) return;
      state.source.info = info;
      state.source.thumb = info.thumbnail || '';
      renderSourceMeta();
      renderSummary();
      setTimeFromInfo(info);
      requestPreview();
    } catch (err) {
      if (state.source && state.source.path === path) {
        showToast(errorText(err), 'err');
      }
    }
  }

  function resetPreview() {
    state.preview.token += 1;
    state.preview.loading = false;
    state.preview.stale = true;
    state.preview.hasImage = false;
    el.imgPreview.removeAttribute('src');
    el.previewAfter.hidden = true;
    el.previewEmpty.hidden = false;
    el.previewLoading.hidden = true;
    el.btnPreview.disabled = false;
    el.btnPreview.classList.add('stale');
    el.previewStage.style.aspectRatio = '16 / 9';
    setText(el.timeLabel, '00:00');
  }

  function setTimeFromInfo(info) {
    const duration = info.duration || 0;
    const max = Math.max(1000, Math.round(duration * 1000));
    el.timeSlider.max = String(max);
    const initial = Math.min(1000, Math.round(duration * 100));
    el.timeSlider.value = String(Math.min(max, initial));
    updateTimeLabel();
  }

  function updateTimeLabel() {
    const t = Number(el.timeSlider.value) / 1000;
    setText(el.timeLabel, fmtDuration(t));
    updateRangeFill(el.timeSlider);
  }

  function updateSplit() {
    const value = Number(el.splitSlider.value) || 0;
    el.previewStage.style.setProperty('--split', `${value}%`);
    el.previewDivider.setAttribute('aria-valuenow', String(Math.round(value)));
    updateRangeFill(el.splitSlider);
  }

  function setSplitPercent(value) {
    const clamped = Math.min(100, Math.max(0, value));
    el.splitSlider.value = String(Math.round(clamped));
    updateSplit();
  }

  function splitFromClientX(clientX) {
    const rect = el.previewStage.getBoundingClientRect();
    if (!rect.width) return;
    setSplitPercent(((clientX - rect.left) / rect.width) * 100);
  }

  async function requestPreview() {
    if (!state.source || !state.source.info) {
      showToast(tr('toast.noSource'), 'info');
      return;
    }
    if (!hasTauri()) return;
    const token = ++state.preview.token;
    state.preview.loading = true;
    el.previewLoading.hidden = false;
    el.btnPreview.disabled = true;
    const time = Number(el.timeSlider.value) / 1000;
    const settings = { ...state.settings };
    try {
      const url = await invoke('cmd_preview_upscaled', {
        input: state.source.path,
        time,
        settings,
      });
      if (token !== state.preview.token) return;
      el.imgPreview.src = url;
      el.previewAfter.hidden = false;
      el.previewEmpty.hidden = true;
      state.preview.hasImage = true;
      state.preview.stale = false;
      el.btnPreview.classList.remove('stale');
    } catch (err) {
      if (token === state.preview.token) showToast(errorText(err), 'err', 5000);
    } finally {
      if (token === state.preview.token) {
        state.preview.loading = false;
        el.previewLoading.hidden = true;
        el.btnPreview.disabled = false;
      }
    }
  }

  function markPreviewStale() {
    if (!state.source) return;
    state.preview.stale = true;
    el.btnPreview.classList.add('stale');
  }

  // ---------------------------------------------------------------- settings changes

  function setSetting(key, value, opts = {}) {
    if (state.settings[key] === value) return;
    state.settings[key] = value;
    state.presetActiveId = null;
    if (opts.stale !== false) markPreviewStale();
    if (opts.persist !== false) schedulePersist();

    if (key === 'model') {
      const model = currentModel();
      if (
        model &&
        state.settings.scale > 1 &&
        !(model.scales || []).includes(state.settings.scale)
      ) {
        state.settings.scale = (model.scales || []).includes(4) ? 4 : 1;
      }
      renderSettingsOptions();
      renderSegments();
      renderSummary();
    }
    if (key === 'engine') {
      updateComputeVisibility();
      renderSettingsOptions();
    }
    if (key === 'scale' || key === 'interp') {
      renderSegments();
      renderSummary();
    }
    if (key === 'stabilize') updateSmoothVisibility();
    if (key === 'crf') updateCrfHint();
    if (key === 'interp') updateInterpHint();
    if (key === 'model') updateInterpHint();
    updateModelHint();
    renderPresets();
  }

  function schedulePersist() {
    clearTimeout(state.persistTimer);
    state.persistTimer = setTimeout(async () => {
      if (!hasTauri()) return;
      try {
        await invoke('cmd_save_settings', { settings: state.settings });
      } catch (err) {
        console.warn('save settings failed', err);
      }
    }, 500);
  }

  function applyPreset(id) {
    const preset = state.presets.find((p) => p.id === id);
    if (!preset) return;
    const preserved = {
      outputDir: state.settings.outputDir,
      filenamePattern: state.settings.filenamePattern,
      keepTemp: state.settings.keepTemp,
      engine: state.settings.engine,
      coremlCompute: state.settings.coremlCompute,
      gpuId: state.settings.gpuId,
    };
    state.settings = normalizeSettings({ ...preset.settings, ...preserved });
    state.presetActiveId = id;
    schedulePersist();
    renderSettingsOptions();
    syncSettingsControls();
    renderSegments();
    renderPresets();
    renderSummary();
    markPreviewStale();
  }

  async function savePreset() {
    openPrompt('presets.saveTitle', '', async (name) => {
      if (!name) {
        showToast(tr('presets.needName'), 'err');
        return;
      }
      const preset = {
        id: `user-${Date.now().toString(36)}`,
        name,
        nameKey: null,
        builtin: false,
        settings: { ...state.settings },
      };
      state.presets.push(preset);
      state.presetActiveId = preset.id;
      renderPresets();
      try {
        if (hasTauri()) {
          await invoke('cmd_save_presets', {
            presets: state.presets.filter((p) => !p.builtin),
          });
        }
        showToast(tr('presets.saved'), 'ok');
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
  }

  async function deletePreset(id) {
    const preset = state.presets.find((p) => p.id === id);
    if (!preset) return;
    if (!window.confirm(tr('presets.deleteConfirm', { name: preset.name || tr(preset.nameKey) })))
      return;
    state.presets = state.presets.filter((p) => p.id !== id);
    if (state.presetActiveId === id) state.presetActiveId = null;
    renderPresets();
    try {
      if (hasTauri()) {
        await invoke('cmd_save_presets', {
          presets: state.presets.filter((p) => !p.builtin),
        });
      }
      showToast(tr('presets.deleted'), 'ok');
    } catch (err) {
      showToast(errorText(err), 'err');
    }
  }

  // ---------------------------------------------------------------- queue

  function scheduleQueueRender() {
    if (state.queueRaf) return;
    state.queueRaf = requestAnimationFrame(() => {
      state.queueRaf = null;
      renderQueue();
    });
  }

  function addJob(path, output = null) {
    if (!path) return null;
    const duplicate = state.queue.some(
      (j) => j.input === path && (j.status === 'queued' || j.status === 'running')
    );
    if (duplicate) return null;
    const id = `j-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`;
    const job = {
      id,
      input: path,
      output: output || null,
      status: 'queued',
      percent: 0,
      stageKey: 'queue.waiting',
      stageParams: {},
      frame: null,
      total: null,
      errorKey: null,
      errorParams: null,
      logTail: null,
      outputPath: null,
      elapsedMs: null,
    };
    state.queue.push(job);
    scheduleQueueRender();
    return job;
  }

  function addCurrentToQueue() {
    if (!state.source) {
      showToast(tr('toast.noSource'), 'info');
      return;
    }
    const job = addJob(state.source.path);
    if (job) showToast(tr('toast.added'), 'ok');
    else showToast(tr('toast.duplicate'), 'info');
  }

  function stageText(job) {
    if (job.status === 'queued') return tr('queue.waiting');
    if (job.status === 'done') return tr('stage.done');
    if (job.status === 'cancelled') return tr('error.cancelled');
    if (job.status === 'error') {
      let text = tr(job.errorKey || 'error.unknown', job.errorParams || {});
      if (text === job.errorKey) text = tr('error.unknown');
      return text;
    }
    const base = tr(job.stageKey || 'stage.probe', job.stageParams || {});
    if (job.frame != null && job.total != null) {
      return `${base} · ${tr('queue.progress', { frame: fmtNumber(job.frame), total: fmtNumber(job.total) })}`;
    }
    return base;
  }

  function renderQueue() {
    setText(el.queueCount, String(state.queue.length));
    el.queueEmpty.hidden = state.queue.length > 0;
    el.queueList.innerHTML = '';
    for (const job of state.queue) {
      const row = document.createElement('div');
      row.className = `job ${job.status}`;

      const main = document.createElement('div');
      main.className = 'job-main';

      const top = document.createElement('div');
      top.className = 'job-top';
      const name = document.createElement('div');
      name.className = 'job-name';
      name.textContent = basename(job.input);
      name.title = job.input;
      top.appendChild(name);
      main.appendChild(top);

      const stage = document.createElement('div');
      stage.className = `job-stage${job.status === 'error' ? ' error-text' : ''}`;
      stage.textContent = stageText(job);
      stage.title = job.errorParams && job.errorParams.detail ? String(job.errorParams.detail) : '';
      main.appendChild(stage);

      const progress = document.createElement('div');
      progress.className = 'job-progress';
      const bar = document.createElement('div');
      bar.className = 'bar';
      const percent = job.status === 'done' ? 100 : Math.max(0, Math.min(100, job.percent || 0));
      bar.style.width = `${percent}%`;
      progress.appendChild(bar);
      main.appendChild(progress);
      row.appendChild(main);

      const status = document.createElement('div');
      status.className = `job-status ${job.status}`;
      status.textContent = tr(`queue.${job.status}`);
      row.appendChild(status);

      const actions = document.createElement('div');
      actions.className = 'job-actions';

      if (job.status === 'done' && job.outputPath) {
        const open = document.createElement('button');
        open.type = 'button';
        open.className = 'btn small ghost';
        open.dataset.action = 'open';
        open.dataset.id = job.id;
        open.textContent = tr('common.open');
        actions.appendChild(open);
      }
      if (job.status !== 'queued') {
        const log = document.createElement('button');
        log.type = 'button';
        log.className = 'btn small ghost';
        log.dataset.action = 'log';
        log.dataset.id = job.id;
        log.textContent = tr('common.log');
        actions.appendChild(log);
      }
      if (job.status === 'error' || job.status === 'cancelled') {
        const retry = document.createElement('button');
        retry.type = 'button';
        retry.className = 'btn small ghost';
        retry.dataset.action = 'retry';
        retry.dataset.id = job.id;
        retry.textContent = tr('common.retry');
        actions.appendChild(retry);
      }
      if (job.status !== 'running') {
        const remove = document.createElement('button');
        remove.type = 'button';
        remove.className = 'btn small ghost';
        remove.dataset.action = 'remove';
        remove.dataset.id = job.id;
        remove.textContent = tr('common.remove');
        actions.appendChild(remove);
      }
      row.appendChild(actions);
      el.queueList.appendChild(row);
    }
    updateStartButtons();
  }

  function updateStartButtons() {
    el.btnStart.hidden = state.running;
    el.btnStart.disabled = state.running;
    el.btnCancel.hidden = !state.running;
    el.btnCancel.disabled = false;
  }

  async function startBatch() {
    if (state.running) return;
    let queued = state.queue.filter((j) => j.status === 'queued');
    if (!queued.length && state.source) {
      addJob(state.source.path);
      queued = state.queue.filter((j) => j.status === 'queued');
    }
    if (!queued.length) {
      showToast(tr('error.noJobs'), 'info');
      return;
    }
    const model = currentModel();
    if (state.settings.scale > 1) {
      if (!model || !model.installed) {
        showToast(tr('error.modelMissing'), 'err');
        openModels();
        return;
      }
      if (state.settings.engine === 'coreml' && !model.coremlInstalled) {
        showToast(tr('error.coremlModelMissing'), 'err');
        openModels();
        return;
      }
      if (state.settings.engine === 'ncnn' && !model.ncnnInstalled) {
        showToast(tr('error.ncnnModelMissing'), 'err');
        openModels();
        return;
      }
    }
    if (state.settings.interp > 1) {
      const rife = currentRife();
      if (!rife || !rife.installed) {
        showToast(tr('error.rifeModelMissing'), 'err');
        openModels();
        return;
      }
    }
    if (!hasTauri()) return;

    state.running = true;
    state.batchTotal = queued.length;
    state.batchDone = 0;
    updateStartButtons();
    setStatus('status.batch', { done: 0, total: queued.length }, 'busy');
    renderQueue();
    try {
      await invoke('cmd_start_batch', {
        jobs: queued.map((j) => ({ id: j.id, input: j.input, output: j.output })),
        settings: { ...state.settings },
      });
      showToast(tr('toast.started'), 'info');
    } catch (err) {
      state.running = false;
      updateStartButtons();
      setStatus('status.ready', {}, 'ok');
      showToast(errorText(err), 'err');
    }
  }

  async function cancelBatch() {
    if (!state.running || !hasTauri()) return;
    el.btnCancel.disabled = true;
    setStatus('status.cancelling', {}, 'busy');
    try {
      await invoke('cmd_cancel_batch');
    } catch (err) {
      showToast(errorText(err), 'err');
    }
  }

  async function handleJobStarted(payload) {
    const job = state.queue.find((j) => j.id === payload.jobId);
    if (!job) return;
    job.status = 'running';
    job.percent = 0;
    job.stageKey = 'stage.probe';
    job.stageParams = {};
    job.frame = null;
    job.total = null;
    scheduleQueueRender();
  }

  function handleJobProgress(payload) {
    const job = state.queue.find((j) => j.id === payload.jobId);
    if (!job) return;
    job.status = 'running';
    job.percent = payload.percent || 0;
    job.stageKey = payload.messageKey || 'stage.probe';
    job.stageParams = payload.messageParams || {};
    job.frame = payload.frame;
    job.total = payload.total;
    scheduleQueueRender();
    if (state.running && state.batchTotal) {
      setStatus('status.batch', { done: state.batchDone, total: state.batchTotal }, 'busy');
    }
  }

  function handleJobDone(payload) {
    const job = state.queue.find((j) => j.id === payload.jobId);
    if (!job) return;
    job.status = 'done';
    job.percent = 100;
    job.outputPath = payload.output;
    job.elapsedMs = payload.elapsedMs;
    job.stageKey = 'stage.done';
    job.frame = payload.frames;
    job.total = payload.frames;
    state.batchDone += 1;
    scheduleQueueRender();
    if (state.running && state.batchTotal) {
      setStatus('status.batch', { done: state.batchDone, total: state.batchTotal }, 'busy');
    }
  }

  function handleJobError(payload) {
    const job = state.queue.find((j) => j.id === payload.jobId);
    if (!job) return;
    job.status = payload.cancelled ? 'cancelled' : 'error';
    job.errorKey = payload.key;
    job.errorParams = payload.params || {};
    job.logTail = payload.logTail || null;
    job.percent = 100;
    state.batchDone += 1;
    scheduleQueueRender();
  }

  function handleBatchDone(payload) {
    state.running = false;
    state.batchTotal = 0;
    state.batchDone = 0;
    if (payload.cancelled) {
      for (const job of state.queue) {
        if (job.status === 'running' || job.status === 'queued') job.status = 'cancelled';
      }
    }
    updateStartButtons();
    scheduleQueueRender();
    if (payload.cancelled) setStatus('status.cancelled', {}, 'cancelled');
    else if (payload.failed > 0) setStatus('status.batchError', {}, 'error');
    else setStatus('status.batchDone', {}, 'ok');
    showToast(
      tr('toast.batchSummary', { done: payload.done, failed: payload.failed }),
      payload.failed ? 'err' : 'ok'
    );
  }

  async function openJobLog(jobId) {
    state.logJobId = jobId;
    el.logDrawer.hidden = false;
    const job = state.queue.find((j) => j.id === jobId);
    setText(el.logContent, (job && job.logTail) || tr('logs.empty'));
    if (!hasTauri() || !jobId) return;
    try {
      const text = await invoke('cmd_read_log', { jobId });
      setText(el.logContent, text || tr('logs.empty'));
      el.logContent.scrollTop = el.logContent.scrollHeight;
    } catch (err) {
      setText(el.logContent, errorText(err));
    }
  }

  // ---------------------------------------------------------------- models

  function scheduleModelsRender() {
    if (state.modelsRaf) return;
    state.modelsRaf = requestAnimationFrame(() => {
      state.modelsRaf = null;
      renderModels();
    });
  }

  function openModels() {
    renderModels();
    openModal('modal-models');
  }

  function renderModels() {
    el.modelList.innerHTML = '';
    const groups = [
      { kind: 'upscale', title: tr('models.upscale') },
      { kind: 'interp', title: tr('models.interp') },
    ];
    for (const group of groups) {
      const models = state.models.filter((m) => m.kind === group.kind);
      if (!models.length) continue;
      const heading = document.createElement('div');
      heading.className = 'model-section-title';
      heading.textContent = group.title;
      el.modelList.appendChild(heading);
      for (const model of models) el.modelList.appendChild(buildModelCard(model));
    }
    el.modelFooter.innerHTML = '';
    const info = document.createElement('div');
    const source = state.manifest.baseUrl ? state.manifest.baseUrl : tr('models.noSource');
    info.textContent = `${tr('models.manifest', { version: state.manifest.version || 1 })} · ${source}`;
    el.modelFooter.appendChild(info);
    const folder = document.createElement('button');
    folder.type = 'button';
    folder.className = 'btn small ghost';
    folder.style.marginTop = '8px';
    folder.textContent = tr('models.openFolder');
    folder.addEventListener('click', async () => {
      if (!state.env.dataRoot) return;
      try {
        await invoke('cmd_open_path', { path: state.env.dataRoot });
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
    el.modelFooter.appendChild(folder);
  }

  function buildModelCard(model) {
    const card = document.createElement('div');
    card.className = `model-card${model.installed ? ' installed' : ''}`;

    const head = document.createElement('div');
    head.className = 'model-card-head';
    const titleWrap = document.createElement('div');
    const title = document.createElement('div');
    title.className = 'model-card-title';
    title.textContent = modelName(model);
    const id = document.createElement('div');
    id.className = 'model-card-id';
    id.textContent = model.id;
    titleWrap.append(title, id);
    head.appendChild(titleWrap);
    card.appendChild(head);

    const badges = document.createElement('div');
    badges.className = 'badges';
    if (model.recommended) badges.appendChild(badge(tr('models.recommended'), 'rec'));
    if (model.installed) badges.appendChild(badge(tr('models.installed'), 'ok'));
    if (model.bundled) badges.appendChild(badge(tr('models.bundled'), ''));
    if (model.dataInstalled) badges.appendChild(badge(tr('models.sourceData'), 'cyan'));
    for (const engine of model.engineSupport || []) {
      if (engine === 'coreml') {
        badges.appendChild(badge(tr('models.coreml'), model.coremlInstalled ? 'ok' : ''));
      } else if (engine === 'ncnn') {
        badges.appendChild(badge(tr('models.ncnn'), model.ncnnInstalled ? 'ok' : ''));
      }
    }
    card.appendChild(badges);

    const desc = document.createElement('div');
    desc.className = 'model-desc';
    desc.textContent = modelDesc(model);
    card.appendChild(desc);

    const meta = document.createElement('div');
    meta.className = 'model-meta';
    const size = document.createElement('span');
    size.textContent = fmtBytes(model.sizeBytes);
    const license = document.createElement('button');
    license.type = 'button';
    license.className = 'link-btn';
    license.textContent = tr('models.license', { license: model.license });
    license.addEventListener('click', async () => {
      if (!model.homepage) return;
      try {
        await invoke('cmd_open_url', { url: model.homepage });
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
    meta.append(size, license);
    card.appendChild(meta);

    const progress = state.modelsProgress[model.id];
    if (progress !== undefined) {
      const barWrap = document.createElement('div');
      barWrap.className = 'model-progress';
      const bar = document.createElement('div');
      bar.className = 'bar';
      bar.style.width = `${Math.max(0, Math.min(100, progress))}%`;
      barWrap.appendChild(bar);
      card.appendChild(barWrap);
      const label = document.createElement('div');
      label.className = 'hint';
      label.textContent = tr('models.downloading', { percent: Math.round(progress) });
      card.appendChild(label);
    }

    const actions = document.createElement('div');
    actions.className = 'model-actions';
    const busy = !!state.modelBusy[model.id] || progress !== undefined;

    if (!model.installed) {
      const download = document.createElement('button');
      download.type = 'button';
      download.className = 'btn primary';
      download.textContent = tr('models.download');
      download.disabled = busy || !canDownload(model);
      if (!canDownload(model)) download.title = tr('models.noSource');
      download.addEventListener('click', () => downloadModel(model));
      actions.appendChild(download);
    } else if (model.dataInstalled) {
      const del = document.createElement('button');
      del.type = 'button';
      del.className = 'btn ghost';
      del.textContent = busy ? tr('models.deleting') : tr('models.delete');
      del.disabled = busy;
      del.addEventListener('click', () => deleteModel(model));
      actions.appendChild(del);
    } else {
      const note = document.createElement('span');
      note.className = 'hint';
      note.textContent = tr('models.sourceBundled');
      actions.appendChild(note);
    }

    if (model.installed && canDownload(model)) {
      const missingCoreml =
        (model.engineSupport || []).includes('coreml') && !model.coremlInstalled;
      const missingNcnn = (model.engineSupport || []).includes('ncnn') && !model.ncnnInstalled;
      if (missingCoreml || missingNcnn) {
        const repair = document.createElement('button');
        repair.type = 'button';
        repair.className = 'btn secondary';
        repair.textContent = tr('models.repair');
        repair.disabled = busy;
        repair.addEventListener('click', () => downloadModel(model));
        actions.appendChild(repair);
      }
    }
    if (actions.children.length) card.appendChild(actions);
    return card;
  }

  function badge(text, kind) {
    const node = document.createElement('span');
    node.className = `badge ${kind || ''}`.trim();
    node.textContent = text;
    return node;
  }

  async function downloadModel(model) {
    if (!hasTauri()) return;
    if (state.modelBusy[model.id]) return;
    state.modelBusy[model.id] = true;
    state.modelsProgress[model.id] = 0;
    scheduleModelsRender();
    try {
      await invoke('cmd_download_model', { id: model.id });
    } catch (err) {
      delete state.modelBusy[model.id];
      delete state.modelsProgress[model.id];
      scheduleModelsRender();
      showToast(errorText(err), 'err');
    }
  }

  async function deleteModel(model) {
    if (!window.confirm(tr('models.deleteConfirm', { name: modelName(model) }))) return;
    state.modelBusy[model.id] = true;
    scheduleModelsRender();
    try {
      await invoke('cmd_delete_model', { id: model.id });
      showToast(tr('models.deletedToast', { name: modelName(model) }), 'ok');
    } catch (err) {
      showToast(errorText(err), 'err');
    } finally {
      delete state.modelBusy[model.id];
      await refreshModels();
      scheduleModelsRender();
    }
  }

  // ---------------------------------------------------------------- preferences

  function openSettings() {
    renderPrefs();
    openModal('modal-settings');
  }

  function renderPrefs() {
    const env = state.env;
    el.envList.innerHTML = '';
    const rows = [
      ['prefs.ffmpeg', env.ffmpeg],
      ['prefs.ffprobe', env.ffprobe],
      ['prefs.realesrgan', env.realesrgan],
      ['prefs.rife', env.rife],
    ];
    if (env.coreml || env.platform === 'macos') rows.push(['prefs.coreml', env.coreml]);
    for (const [key, ok] of rows) {
      const row = document.createElement('div');
      row.className = 'env-row';
      const label = document.createElement('span');
      label.textContent = tr(key);
      const status = document.createElement('span');
      status.className = ok ? 'ok' : 'bad';
      status.textContent = ok ? tr('prefs.available') : tr('prefs.missing');
      row.append(label, status);
      el.envList.appendChild(row);
    }
    el.prefsLogsDir.value = env.logsDir || '';
    setText(el.prefsVersion, tr('prefs.version', { version: '0.1.0' }));
    el.prefsLang.value = window.i18n.locale;
  }

  // ---------------------------------------------------------------- events

  function bindEvents() {
    el.btnPickSource.addEventListener('click', pickSource);
    el.btnChooseSource.addEventListener('click', pickSource);
    el.btnReplaceSource.addEventListener('click', pickSource);
    el.dropzone.addEventListener('click', pickSource);
    el.dropzone.addEventListener('keydown', (e) => {
      if (e.key === 'Enter' || e.key === ' ') {
        e.preventDefault();
        pickSource();
      }
    });

    el.btnModels.addEventListener('click', openModels);
    el.btnSettings.addEventListener('click', openSettings);
    el.langSelect.addEventListener('change', onLanguageChange);
    el.prefsLang.addEventListener('change', onLanguageChange);

    el.splitSlider.addEventListener('input', updateSplit);

    // The vertical divider is a direct manipulation handle for the same
    // value as the slider.  Pointer capture keeps the drag alive when the
    // cursor leaves the 2px line.
    let splitDragging = false;
    const endSplitDrag = (e) => {
      if (!splitDragging) return;
      splitDragging = false;
      if (e && el.previewDivider.hasPointerCapture(e.pointerId)) {
        el.previewDivider.releasePointerCapture(e.pointerId);
      }
    };
    el.previewDivider.addEventListener('pointerdown', (e) => {
      if (e.button !== 0) return;
      e.preventDefault();
      splitDragging = true;
      el.previewDivider.setPointerCapture(e.pointerId);
      splitFromClientX(e.clientX);
    });
    el.previewDivider.addEventListener('pointermove', (e) => {
      if (splitDragging) splitFromClientX(e.clientX);
    });
    el.previewDivider.addEventListener('pointerup', endSplitDrag);
    el.previewDivider.addEventListener('pointercancel', endSplitDrag);
    el.previewDivider.addEventListener('keydown', (e) => {
      const current = Number(el.splitSlider.value) || 0;
      const step = e.shiftKey ? 10 : 2;
      if (e.key === 'ArrowLeft') {
        e.preventDefault();
        setSplitPercent(current - step);
      } else if (e.key === 'ArrowRight') {
        e.preventDefault();
        setSplitPercent(current + step);
      } else if (e.key === 'Home') {
        e.preventDefault();
        setSplitPercent(0);
      } else if (e.key === 'End') {
        e.preventDefault();
        setSplitPercent(100);
      }
    });

    el.timeSlider.addEventListener('input', () => {
      updateTimeLabel();
      markPreviewStale();
      clearTimeout(state.previewTimer);
      if (state.preview.hasImage) {
        state.previewTimer = setTimeout(requestPreview, 600);
      }
    });
    el.btnPreview.addEventListener('click', requestPreview);

    el.modelSelect.addEventListener('change', (e) => setSetting('model', e.target.value));
    el.engineSelect.addEventListener('change', (e) => setSetting('engine', e.target.value));
    el.computeSelect.addEventListener('change', (e) => setSetting('coremlCompute', e.target.value));
    el.gpuSelect.addEventListener('change', (e) =>
      setSetting('gpuId', Number(e.target.value), { stale: false })
    );

    el.scaleSeg.addEventListener('click', (e) => {
      const btn = e.target.closest('button[data-scale]');
      if (!btn || btn.disabled) return;
      setSetting('scale', Number(btn.dataset.scale));
    });
    el.interpSeg.addEventListener('click', (e) => {
      const btn = e.target.closest('button[data-interp]');
      if (!btn) return;
      setSetting('interp', Number(btn.dataset.interp));
    });

    el.stabilizeToggle.addEventListener('change', (e) => setSetting('stabilize', e.target.checked));
    el.smoothRange.addEventListener('input', (e) => {
      setSetting('smooth', Number(e.target.value), { stale: false });
      setText(el.smoothValue, e.target.value);
      updateRangeFill(e.target);
    });
    el.crfRange.addEventListener('input', (e) => {
      setSetting('crf', Number(e.target.value), { stale: false });
      setText(el.crfValue, e.target.value);
      updateRangeFill(e.target);
      updateCrfHint();
    });
    el.detailRange.addEventListener('input', (e) => {
      setSetting('detail', Number(e.target.value));
      setText(el.detailValue, e.target.value);
      updateRangeFill(e.target);
    });
    el.keepTempToggle.addEventListener('change', (e) =>
      setSetting('keepTemp', e.target.checked, { stale: false })
    );
    el.filenamePattern.addEventListener('input', (e) =>
      setSetting('filenamePattern', e.target.value, { stale: false })
    );

    el.btnOutputDir.addEventListener('click', async () => {
      if (!hasTauri()) return;
      try {
        const dir = await invoke('cmd_pick_directory', { title: tr('settings.outputDir') });
        if (dir) {
          state.settings.outputDir = dir;
          el.outputDir.value = dir;
          schedulePersist();
        }
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
    el.btnClearOutput.addEventListener('click', () => {
      state.settings.outputDir = null;
      el.outputDir.value = '';
      schedulePersist();
    });

    el.btnSavePreset.addEventListener('click', savePreset);
    el.presetRow.addEventListener('click', (e) => {
      const x = e.target.closest('.x');
      if (x) {
        e.stopPropagation();
        deletePreset(x.dataset.id);
        return;
      }
      const chip = e.target.closest('.preset-chip');
      if (chip) applyPreset(chip.dataset.id);
    });

    el.btnAddQueue.addEventListener('click', addCurrentToQueue);
    el.btnQueueAdd.addEventListener('click', pickQueueFiles);
    el.btnQueueClear.addEventListener('click', () => {
      state.queue = state.queue.filter((j) => j.status === 'running' || j.status === 'queued');
      scheduleQueueRender();
    });
    el.queueList.addEventListener('click', async (e) => {
      const btn = e.target.closest('button[data-action]');
      if (!btn) return;
      const job = state.queue.find((j) => j.id === btn.dataset.id);
      if (!job) return;
      const action = btn.dataset.action;
      if (action === 'open' && job.outputPath) {
        try {
          await invoke('cmd_open_path', { path: job.outputPath });
        } catch (err) {
          showToast(errorText(err), 'err');
        }
      } else if (action === 'log') {
        openJobLog(job.id);
      } else if (action === 'retry') {
        job.status = 'queued';
        job.percent = 0;
        job.stageKey = 'queue.waiting';
        job.errorKey = null;
        job.errorParams = null;
        job.outputPath = null;
        scheduleQueueRender();
      } else if (action === 'remove') {
        state.queue = state.queue.filter((j) => j.id !== job.id);
        scheduleQueueRender();
      }
    });

    el.btnStart.addEventListener('click', startBatch);
    el.btnCancel.addEventListener('click', cancelBatch);

    el.btnLogs.addEventListener('click', () => {
      const target = state.logJobId || (state.queue.find((j) => j.status !== 'queued') || {}).id;
      if (target) openJobLog(target);
      else {
        state.logJobId = null;
        el.logDrawer.hidden = false;
        setText(el.logContent, tr('logs.empty'));
      }
    });
    el.btnLogRefresh.addEventListener('click', () => {
      if (state.logJobId) openJobLog(state.logJobId);
      else setText(el.logContent, tr('logs.empty'));
    });
    el.btnLogOpen.addEventListener('click', async () => {
      try {
        await invoke('cmd_open_logs');
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
    el.btnLogClose.addEventListener('click', () => {
      el.logDrawer.hidden = true;
    });

    el.btnPrefsOpenLogs.addEventListener('click', async () => {
      try {
        await invoke('cmd_open_logs');
      } catch (err) {
        showToast(errorText(err), 'err');
      }
    });
    el.btnAboutLicenses.addEventListener('click', () => {
      showToast(tr('prefs.licensesText'), 'info', 7000);
    });

    el.promptConfirm.addEventListener('click', confirmPrompt);
    el.promptInput.addEventListener('keydown', (e) => {
      if (e.key === 'Enter') confirmPrompt();
    });

    $$('[data-close]').forEach((btn) => {
      btn.addEventListener('click', () => closeModal(btn.dataset.close));
    });
    $$('.modal-backdrop').forEach((backdrop) => {
      backdrop.addEventListener('click', (e) => {
        if (e.target === backdrop) closeModal(backdrop.id);
      });
    });
    document.addEventListener('keydown', (e) => {
      if (e.key !== 'Escape') return;
      const open = $$('.modal-backdrop').filter((m) => !m.hidden);
      if (open.length) {
        closeModal(open[open.length - 1].id);
        return;
      }
      if (!el.logDrawer.hidden) el.logDrawer.hidden = true;
    });

    window.addEventListener('i18n:changed', () => {
      syncLanguageControls();
      renderAll();
    });
  }

  async function onLanguageChange(e) {
    const locale = e.target.value;
    if (locale === window.i18n.locale) return;
    await window.i18n.setLocale(locale);
  }

  function syncLanguageControls() {
    el.langSelect.value = window.i18n.locale;
    el.prefsLang.value = window.i18n.locale;
  }

  async function setupRealtimeEvents() {
    if (!hasTauri()) return;
    try {
      await listen('job-started', (e) => handleJobStarted(e.payload));
      await listen('job-progress', (e) => handleJobProgress(e.payload));
      await listen('job-done', (e) => handleJobDone(e.payload));
      await listen('job-error', (e) => handleJobError(e.payload));
      await listen('batch-done', (e) => handleBatchDone(e.payload));
      await listen('model-download', (e) => {
        const p = e.payload || {};
        state.modelsProgress[p.id] = p.percent || 0;
        if (!el.modalModels.hidden) scheduleModelsRender();
      });
      await listen('model-installed', async (e) => {
        const id = e.payload?.id;
        if (id) {
          delete state.modelsProgress[id];
          delete state.modelBusy[id];
          const model = state.models.find((m) => m.id === id);
          showToast(tr('models.installedToast', { name: model ? modelName(model) : id }), 'ok');
        }
        await refreshModels();
      });
      await listen('model-error', (e) => {
        const p = e.payload || {};
        if (p.id) {
          delete state.modelsProgress[p.id];
          delete state.modelBusy[p.id];
        }
        showToast(errorText(p.key || 'models.downloadFailed', p.params || {}), 'err', 5000);
        scheduleModelsRender();
      });
      await listen('model-retry', (e) => {
        const p = e.payload || {};
        showToast(tr('models.retry', { attempt: p.attempt || 1 }), 'info');
      });
    } catch (err) {
      console.warn('event setup failed', err);
    }
  }

  function setupDragDrop() {
    const api = window.__TAURI__;
    const wv =
      api?.webview?.getCurrentWebview?.() || api?.webviewWindow?.getCurrentWebviewWindow?.();
    if (wv?.onDragDropEvent) {
      wv.onDragDropEvent((event) => {
        const p = event.payload || {};
        if (p.type === 'over' || p.type === 'enter') {
          if (!el.dropzone.hidden) el.dropzone.classList.add('dragover');
        } else if (p.type === 'drop') {
          el.dropzone.classList.remove('dragover');
          if (p.paths && p.paths.length) handlePaths(p.paths, 'source');
        } else {
          el.dropzone.classList.remove('dragover');
        }
      }).catch((err) => console.warn('drag drop setup failed', err));
    } else if (api?.event?.listen) {
      api.event
        .listen('tauri://drag-drop', (event) => {
          const p = event.payload || {};
          if (p.paths && p.paths.length) handlePaths(p.paths, 'source');
        })
        .catch(() => {});
    }

    window.addEventListener('dragover', (e) => {
      e.preventDefault();
      if (!el.dropzone.hidden) el.dropzone.classList.add('dragover');
    });
    window.addEventListener('dragleave', (e) => {
      if (!e.relatedTarget) el.dropzone.classList.remove('dragover');
    });
    window.addEventListener('drop', (e) => {
      e.preventDefault();
      el.dropzone.classList.remove('dragover');
      const files = Array.from((e.dataTransfer && e.dataTransfer.files) || []);
      const paths = files.map((f) => f.path).filter(Boolean);
      if (paths.length) handlePaths(paths, 'source');
      else if (files.length) showToast(tr('toast.dropUnsupported'), 'info');
    });
  }

  // ---------------------------------------------------------------- init

  function cacheDom() {
    el.dropzone = $('#dropzone');
    el.sourceLoaded = $('#source-loaded');
    el.sourceThumb = $('#source-thumb');
    el.sourceName = $('#source-name');
    el.sourcePath = $('#source-path');
    el.sourceMeta = $('#source-meta');
    el.previewStage = $('#preview-stage');
    el.previewDivider = $('#preview-divider');
    el.imgOriginal = $('#img-original');
    el.imgPreview = $('#img-preview');
    el.previewAfter = $('#preview-after');
    el.previewEmpty = $('#preview-empty');
    el.previewLoading = $('#preview-loading');
    el.splitSlider = $('#split-slider');
    el.timeSlider = $('#time-slider');
    el.timeLabel = $('#time-label');
    el.btnPreview = $('#btn-preview');
    el.btnPickSource = $('#btn-pick-source');
    el.btnChooseSource = $('#btn-choose-source');
    el.btnReplaceSource = $('#btn-replace-source');
    el.presetRow = $('#preset-row');
    el.modelSelect = $('#model-select');
    el.modelHint = $('#model-hint');
    el.scaleSeg = $('#scale-seg');
    el.interpSeg = $('#interp-seg');
    el.interpHint = $('#interp-hint');
    el.engineSelect = $('#engine-select');
    el.computeSelect = $('#compute-select');
    el.computeGroup = $('#compute-group');
    el.gpuSelect = $('#gpu-select');
    el.stabilizeToggle = $('#stabilize-toggle');
    el.smoothGroup = $('#smooth-group');
    el.smoothRange = $('#smooth-range');
    el.smoothValue = $('#smooth-value');
    el.crfRange = $('#crf-range');
    el.crfValue = $('#crf-value');
    el.crfHint = $('#crf-hint');
    el.detailRange = $('#detail-range');
    el.detailValue = $('#detail-value');
    el.outputDir = $('#output-dir');
    el.btnOutputDir = $('#btn-output-dir');
    el.btnClearOutput = $('#btn-clear-output');
    el.filenamePattern = $('#filename-pattern');
    el.keepTempToggle = $('#keep-temp-toggle');
    el.btnSavePreset = $('#btn-save-preset');
    el.outputSummary = $('#output-summary');
    el.outputSub = $('#output-sub');
    el.btnAddQueue = $('#btn-add-queue');
    el.btnStart = $('#btn-start');
    el.btnCancel = $('#btn-cancel');
    el.queueCount = $('#queue-count');
    el.btnQueueAdd = $('#btn-queue-add');
    el.btnQueueClear = $('#btn-queue-clear');
    el.queueList = $('#queue-list');
    el.queueEmpty = $('#queue-empty');
    el.envStatus = $('#env-status');
    el.statusDot = $('#status-dot');
    el.statusText = $('#status-text');
    el.statusEngine = $('#status-engine');
    el.btnLogs = $('#btn-logs');
    el.appVersion = $('#app-version');
    el.logDrawer = $('#log-drawer');
    el.logContent = $('#log-content');
    el.btnLogRefresh = $('#btn-log-refresh');
    el.btnLogOpen = $('#btn-log-open');
    el.btnLogClose = $('#btn-log-close');
    el.modalModels = $('#modal-models');
    el.modelList = $('#model-list');
    el.modelFooter = $('#model-footer');
    el.modalSettings = $('#modal-settings');
    el.envList = $('#env-list');
    el.prefsLang = $('#prefs-lang');
    el.prefsLogsDir = $('#prefs-logs-dir');
    el.btnPrefsOpenLogs = $('#btn-prefs-open-logs');
    el.btnAboutLicenses = $('#btn-about-licenses');
    el.prefsVersion = $('#prefs-version');
    el.promptTitle = $('#prompt-title');
    el.promptInput = $('#prompt-input');
    el.promptConfirm = $('#prompt-confirm');
    el.toasts = $('#toasts');
    el.langSelect = $('#lang-select');
    el.btnModels = $('#btn-models');
    el.btnSettings = $('#btn-settings');
    el.bootOverlay = $('#boot-overlay');
  }

  async function init() {
    cacheDom();
    if (window.i18nBoot) await window.i18nBoot;
    syncLanguageControls();
    bindEvents();
    updateSplit();
    updateTimeLabel();
    await loadAll();
    renderAll();
    await setupRealtimeEvents();
    setupDragDrop();
    setTimeout(() => el.bootOverlay.classList.add('hidden'), 220);
  }

  init().catch((err) => {
    console.error('VideoSR init failed', err);
    const overlay = document.getElementById('boot-overlay');
    if (overlay) overlay.classList.add('hidden');
    const toasts = document.getElementById('toasts');
    if (toasts) {
      const box = document.createElement('div');
      box.className = 'toast err';
      box.textContent = String(err && err.message ? err.message : err);
      toasts.appendChild(box);
    }
  });
})();
