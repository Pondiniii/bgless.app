const $ = (selector, root = document) => root.querySelector(selector);
const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));

const tabsEl = $('#tabs');
const beforeImg = $('#before-img');
const afterImg = $('#after-img');
const compare = $('#compare');
const beforeLayer = $('#before-layer');
const divider = $('#divider');

const dropzone = $('#dropzone');
const fileInput = $('#file-input');
const uploadBtn = $('#upload-btn');
const dropOverlay = $('#drop-overlay');

const resultsModal = $('#results-modal');
const resultsTitle = $('#results-title');
const globalProgressText = $('#global-progress-text');
const globalProgressBar = $('#global-progress-bar');
const resultsList = $('#results-list');

const MAX_UPLOAD_BYTES = 12 * 1024 * 1024;

const samples = [
  { key: 'People', before: '/assets/visualize-human-before.webp', after: '/assets/visualize-human-after.webp' },
  { key: 'Product', before: '/assets/visualize-product-before.webp', after: '/assets/visualize-product-after.webp' },
  { key: 'Car', before: '/assets/visualize-car-before.webp', after: '/assets/visualize-car-after.webp' },
  { key: 'Animals', before: '/assets/visualize-animal-before.webp', after: '/assets/visualize-animal-after.webp' },
  { key: 'Graphics', before: '/assets/visualize-graphics-before.webp', after: '/assets/visualize-graphics-after.webp' },
  { key: 'Real Estate', before: '/assets/visualize-real-estate-before.webp', after: '/assets/visualize-real-estate-after.webp' },
];

const state = {
  queue: [],
  processing: false,
  batch: { total: 0, progressByFile: [] },
  showcase: {
    index: 0,
    hover: false,
    pos: 100,
    timer: 0,
    raf: 0,
    token: 1,
  },
};

const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
const easeInOutCubic = (t) => (t < 0.5 ? 4 * t * t * t : 1 - (((-2 * t + 2) ** 3) / 2));

function setQueueStatus(_text) {}

function setResultsTitle(text) {
  if (!resultsTitle) return;
  const nextText = String(text || '').trim();
  if (resultsTitle.textContent === nextText) return;
  resultsTitle.textContent = nextText;
}

function setComparePosition(beforeLayerEl, dividerEl, pct, onChange) {
  const next = clamp(pct, 0, 100);
  beforeLayerEl.style.clipPath = `inset(0 ${100 - next}% 0 0)`;
  dividerEl.style.left = `${next}%`;

  // Fade and tuck the divider when it's very close to the left edge.
  const leftFadeZonePct = 14;
  const edgeProgress = clamp(next / leftFadeZonePct, 0, 1);
  const opacity = edgeProgress ** 1.5;
  const extraLeftShiftPx = (1 - edgeProgress) * -12;
  dividerEl.style.opacity = String(opacity);
  dividerEl.style.transform = `translateX(${(-5 + extraLeftShiftPx).toFixed(2)}px)`;

  if (onChange) onChange(next);
}

function bindCompareDrag(compareEl, beforeLayerEl, dividerEl, onChange, onInteract) {
  let dragging = false;

  const setFromClientX = (clientX) => {
    const rect = compareEl.getBoundingClientRect();
    if (!rect.width) return;
    const pct = ((clientX - rect.left) / rect.width) * 100;
    setComparePosition(beforeLayerEl, dividerEl, pct, onChange);
  };

  compareEl.addEventListener('mousemove', (event) => setFromClientX(event.clientX));

  compareEl.addEventListener('pointerdown', (event) => {
    dragging = true;
    compareEl.setPointerCapture(event.pointerId);
    if (onInteract) onInteract();
    setFromClientX(event.clientX);
  });

  compareEl.addEventListener('pointermove', (event) => {
    if (dragging) setFromClientX(event.clientX);
  });

  const stopDrag = () => {
    dragging = false;
  };

  compareEl.addEventListener('pointerup', stopDrag);
  compareEl.addEventListener('pointercancel', stopDrag);
}

function clearShowcaseHandles() {
  if (state.showcase.timer) {
    clearTimeout(state.showcase.timer);
    state.showcase.timer = 0;
  }

  if (state.showcase.raf) {
    cancelAnimationFrame(state.showcase.raf);
    state.showcase.raf = 0;
  }
}

function stopShowcase() {
  clearShowcaseHandles();
  state.showcase.token += 1;
}

function setActiveTab(index) {
  $$('.tab', tabsEl).forEach((tab, i) => {
    tab.classList.toggle('active', i === index);
  });
}

async function showSample(index, withFade) {
  const sample = samples[index];
  if (!sample) return;

  state.showcase.index = index;

  if (withFade) {
    compare.classList.add('switching');
    await sleep(160);
  }

  beforeImg.src = sample.before;
  afterImg.src = sample.after;
  setComparePosition(beforeLayer, divider, 100, (pos) => {
    state.showcase.pos = pos;
  });
  setActiveTab(index);

  if (withFade) {
    requestAnimationFrame(() => compare.classList.remove('switching'));
  }
}

function scheduleShowcase(delayMs) {
  if (state.showcase.hover) return;

  if (state.showcase.timer) {
    clearTimeout(state.showcase.timer);
    state.showcase.timer = 0;
  }

  const token = state.showcase.token;
  state.showcase.timer = setTimeout(() => runShowcaseLoop(token), delayMs);
}

function animateShowcaseSweep(token) {
  return new Promise((resolve) => {
    const start = clamp(state.showcase.pos, 0, 100);
    if (start <= 0.5) {
      setComparePosition(beforeLayer, divider, 0, (pos) => {
        state.showcase.pos = pos;
      });
      resolve(true);
      return;
    }

    const durationMs = Math.max(300, 2300 * (start / 100));
    const startAt = performance.now();

    const tick = (now) => {
      if (token !== state.showcase.token || state.showcase.hover) {
        state.showcase.raf = 0;
        resolve(false);
        return;
      }

      const t = clamp((now - startAt) / durationMs, 0, 1);
      const next = start + (0 - start) * easeInOutCubic(t);
      setComparePosition(beforeLayer, divider, next, (pos) => {
        state.showcase.pos = pos;
      });

      if (t >= 1) {
        state.showcase.raf = 0;
        resolve(true);
        return;
      }

      state.showcase.raf = requestAnimationFrame(tick);
    };

    state.showcase.raf = requestAnimationFrame(tick);
  });
}

async function runShowcaseLoop(token) {
  if (token !== state.showcase.token || state.showcase.hover) return;

  if (document.visibilityState !== 'visible') {
    scheduleShowcase(600);
    return;
  }

  const completed = await animateShowcaseSweep(token);
  if (!completed || token !== state.showcase.token || state.showcase.hover) return;

  const next = (state.showcase.index + 1) % samples.length;
  await showSample(next, true);

  if (token !== state.showcase.token || state.showcase.hover) return;
  scheduleShowcase(320);
}

function renderTabs() {
  tabsEl.innerHTML = '';

  samples.forEach((sample, index) => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'tab';
    button.textContent = sample.key;

    button.addEventListener('click', async () => {
      stopShowcase();
      await showSample(index, true);
      scheduleShowcase(1200);
    });

    tabsEl.appendChild(button);
  });
}

function initShowcase() {
  renderTabs();
  void showSample(0, false);

  bindCompareDrag(
    compare,
    beforeLayer,
    divider,
    (pos) => {
      state.showcase.pos = pos;
    },
    () => {
      stopShowcase();
      scheduleShowcase(1300);
    },
  );

  compare.addEventListener('mouseenter', () => {
    state.showcase.hover = true;
    stopShowcase();
  });

  compare.addEventListener('mouseleave', () => {
    state.showcase.hover = false;
    scheduleShowcase(1100);
  });

  document.addEventListener('visibilitychange', () => {
    if (document.visibilityState !== 'visible') {
      stopShowcase();
      return;
    }

    scheduleShowcase(500);
  });

  scheduleShowcase(900);
}

function createResultItem(file, index, total) {
  const card = document.createElement('article');
  card.className = 'result-item';

  const meta = document.createElement('div');
  meta.className = 'result-meta';

  const name = document.createElement('span');
  name.textContent = `${index + 1}/${total} - ${file.name || `image-${index + 1}`}`;

  const status = document.createElement('span');
  status.className = 'status';
  status.textContent = '';

  meta.appendChild(name);
  meta.appendChild(status);

  const preview = document.createElement('div');
  preview.className = 'result-preview';

  card.appendChild(meta);
  card.appendChild(preview);
  resultsList.appendChild(card);

  return {
    card,
    status,
    progressFill: null,
    preview,
    pendingText: null,
    previewFinalized: false,
  };
}

function setResultStatus(item, text) {
  const nextText = String(text || '').trim();
  if (item.status.textContent === nextText) return;
  item.status.textContent = nextText;
  item.status.classList.toggle('is-empty', !nextText);
}

function setResultProgress(item, percent) {
  if (!item.progressFill) return;
  item.progressFill.style.width = `${clamp(percent, 0, 100)}%`;
}

function setBatchFileProgress(fileIndex, progressFraction) {
  const list = state.batch.progressByFile;
  if (!Array.isArray(list) || fileIndex < 0 || fileIndex >= list.length) return;
  const next = clamp(progressFraction, 0, 1);
  list[fileIndex] = Math.max(list[fileIndex] || 0, next);
  updateGlobalProgress();
}

function openResults(total) {
  state.batch = { total, progressByFile: new Array(total).fill(0) };
  resultsList.innerHTML = '';
  globalProgressBar.style.width = '0%';
  setResultsTitle('Uploading...');
  updateGlobalProgress();
  resultsModal.classList.remove('hidden');
  requestAnimationFrame(() => {
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    resultsModal.scrollIntoView({
      behavior: reduced ? 'auto' : 'smooth',
      block: 'center',
      inline: 'nearest',
    });
  });
}

function updateGlobalProgress() {
  const rawTotal = state.batch.total || 0;
  if (rawTotal <= 0) {
    globalProgressBar.style.width = '0%';
    globalProgressText.textContent = 'Waiting for images...';
    return;
  }

  const total = Math.max(1, rawTotal);
  const progressUnits = (state.batch.progressByFile || []).reduce(
    (sum, value) => sum + (Number.isFinite(value) ? value : 0),
    0,
  );
  const done = clamp(progressUnits, 0, total);
  const percent = Math.round((done / total) * 100);
  const completedCount = (state.batch.progressByFile || []).reduce(
    (sum, value) => sum + ((Number.isFinite(value) && value >= 0.999) ? 1 : 0),
    0,
  );

  globalProgressBar.style.width = `${percent}%`;
  globalProgressText.textContent = `Completed ${completedCount}/${rawTotal}`;
}

function safeDownloadName(name) {
  const base = String(name || 'image').replace(/\.[^/.]+$/, '');
  const cleaned = base.replace(/[^a-zA-Z0-9._-]+/g, '_').replace(/^_+|_+$/g, '');
  return `${cleaned || 'image'}-bgless.png`;
}

function playResultSliderIntro(compareEl, beforeLayerEl, dividerEl) {
  const prefersReduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
  if (prefersReduced) {
    setComparePosition(beforeLayerEl, dividerEl, 0);
    return;
  }

  const durationMs = 1400;
  const startAt = performance.now() + 80;
  let rafId = 0;
  let stopped = false;

  const stop = () => {
    stopped = true;
    if (rafId) cancelAnimationFrame(rafId);
  };

  compareEl.addEventListener('pointerdown', stop, { once: true });
  compareEl.addEventListener('mouseenter', stop, { once: true });

  setComparePosition(beforeLayerEl, dividerEl, 100);

  const tick = (now) => {
    if (stopped) return;
    const t = clamp((now - startAt) / durationMs, 0, 1);
    const next = 100 * (1 - easeInOutCubic(t));
    setComparePosition(beforeLayerEl, dividerEl, next);

    if (t >= 1) return;
    rafId = requestAnimationFrame(tick);
  };

  rafId = requestAnimationFrame(tick);
}

function renderPendingPreview(item, beforeUrl) {
  const pending = document.createElement('div');
  pending.className = 'pending-preview';

  const image = document.createElement('img');
  image.src = beforeUrl;
  image.alt = 'Original';

  const overlay = document.createElement('div');
  overlay.className = 'pending-overlay';
  pending.appendChild(image);
  pending.appendChild(overlay);

  item.preview.innerHTML = '';
  item.preview.appendChild(pending);
  item.pendingText = null;
  item.previewFinalized = false;
}

function renderResultCompare(item, beforeUrl, afterBlob, fileName) {
  const afterUrl = URL.createObjectURL(afterBlob);

  const compareEl = document.createElement('div');
  compareEl.className = 'compare result-compare';

  const after = document.createElement('img');
  after.src = afterUrl;
  after.alt = 'After';

  const beforeWrap = document.createElement('div');
  beforeWrap.className = 'before-layer';

  const before = document.createElement('img');
  before.src = beforeUrl;
  before.alt = 'Before';
  beforeWrap.appendChild(before);

  const dividerEl = document.createElement('div');
  dividerEl.className = 'divider';

  compareEl.appendChild(after);
  compareEl.appendChild(beforeWrap);
  compareEl.appendChild(dividerEl);

  const actions = document.createElement('div');
  actions.className = 'result-actions';

  const link = document.createElement('a');
  link.href = afterUrl;
  link.download = safeDownloadName(fileName);
  link.textContent = 'Download PNG';
  actions.appendChild(link);

  item.preview.innerHTML = '';
  item.preview.appendChild(compareEl);
  item.preview.appendChild(actions);
  item.pendingText = null;
  item.previewFinalized = true;

  setComparePosition(beforeWrap, dividerEl, 100);
  bindCompareDrag(compareEl, beforeWrap, dividerEl);
  playResultSliderIntro(compareEl, beforeWrap, dividerEl);
}

async function requestJson(url, options, fallbackMessage) {
  const response = await fetch(url, options);
  const data = await response.json().catch(() => ({}));

  if (!response.ok) {
    throw new Error(data.message || fallbackMessage || `HTTP ${response.status}`);
  }

  return data;
}

async function createTicket() {
  return requestJson('/v1/ticket', { method: 'POST' }, 'Queue is full');
}

async function fetchTicket(ticketId, uploadToken) {
  return requestJson(
    `/v1/ticket/${ticketId}`,
    {
      headers: {
        'x-ticket-token': uploadToken,
      },
    },
    'Ticket expired',
  );
}

async function waitForTicket(ticketId, uploadToken, options) {
  const {
    intervalMs = 1200,
    onTick,
    doneWhen,
    failedMessage = 'Failed',
  } = options;

  while (true) {
    await sleep(intervalMs);
    const ticket = await fetchTicket(ticketId, uploadToken);

    if (ticket.status === 'failed') {
      throw new Error(ticket.message || failedMessage);
    }

    if (onTick) onTick(ticket);

    const done = doneWhen(ticket);
    if (done) return done;
  }
}

function uploadWithProgress(ticketId, uploadToken, file, onProgress) {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest();
    xhr.open('POST', `/v1/upload/${ticketId}`);
    xhr.responseType = 'text';
    xhr.setRequestHeader('x-ticket-token', uploadToken);

    xhr.upload.onprogress = (event) => {
      if (!event.lengthComputable) return;
      onProgress((event.loaded / event.total) * 100);
    };

    xhr.onload = () => {
      const raw = String(xhr.responseText || '{}');
      let data = {};

      try {
        data = JSON.parse(raw);
      } catch {
        data = {};
      }

      if (xhr.status >= 200 && xhr.status < 300) {
        resolve(data);
        return;
      }

      reject(new Error(data.message || `HTTP ${xhr.status}`));
    };

    xhr.onerror = () => reject(new Error('Network error'));
    xhr.ontimeout = () => reject(new Error('Upload timeout'));

    const formData = new FormData();
    formData.append('file', file, file.name || 'image');
    xhr.send(formData);
  });
}

async function downloadResult(resultId) {
  const response = await fetch(`/v1/result/${resultId}`);

  if (!response.ok) {
    const data = await response.json().catch(() => ({}));
    throw new Error(data.message || `HTTP ${response.status}`);
  }

  return response.blob();
}

async function processSingleFile(file, index, total, onProgress) {
  const item = createResultItem(file, index, total);
  const beforeUrl = URL.createObjectURL(file);
  renderPendingPreview(item, beforeUrl);

  try {
    onProgress(0.02);

    if (file.size > MAX_UPLOAD_BYTES) {
      throw new Error('File exceeds 12MB limit');
    }

    const ticket = await createTicket();
    onProgress(0.08);
    const ticketId = ticket.ticket_id;
    const uploadToken = ticket.upload_token;

    if (!ticketId || !uploadToken) {
      throw new Error('Missing ticket upload data');
    }

    if (!(ticket.can_upload || ticket.status === 'can_upload')) {
      await waitForTicket(ticketId, uploadToken, {
        intervalMs: 1500,
        onTick: (current) => {
          const position = current.position ?? '?';
          setQueueStatus(`You are in queue... position: ${position}`);
          onProgress(0.1);
        },
        doneWhen: (current) => current.can_upload || current.status === 'can_upload',
        failedMessage: 'Queue wait failed',
      });
    }

    await uploadWithProgress(ticketId, uploadToken, file, (percent) => {
      setResultProgress(item, percent * 0.7);
      onProgress(0.1 + ((percent / 100) * 0.55));
    });

    setResultProgress(item, 75);
    onProgress(0.68);

    const resultId = await waitForTicket(ticketId, uploadToken, {
      intervalMs: 1200,
      onTick: (current) => {
        if (current.status === 'processing') {
          setResultsTitle('Removing Background...');
          onProgress(0.84);
        } else if (current.status === 'uploaded') {
          onProgress(0.72);
        } else if (current.status && current.status !== 'done') {
          onProgress(0.78);
        }
      },
      doneWhen: (current) => (current.status === 'done' && current.result_id ? current.result_id : null),
      failedMessage: 'Processing failed',
    });

    setResultProgress(item, 90);
    onProgress(0.92);

    const pngBlob = await downloadResult(resultId);

    setResultProgress(item, 100);
    setResultStatus(item, '');
    onProgress(1);
    renderResultCompare(item, beforeUrl, pngBlob, file.name || `image-${index + 1}`);
    return true;
  } catch (_error) {
    setResultProgress(item, 100);
    setResultStatus(item, 'Something went wrong');
    onProgress(1);
    return false;
  }
}

async function processBatch(files) {
  openResults(files.length);
  let hasErrors = false;

  for (let i = 0; i < files.length; i += 1) {
    const file = files[i];
    setQueueStatus(`Processing ${i + 1}/${files.length}: ${file.name || 'image'}`);

    const ok = await processSingleFile(file, i, files.length, (fraction) => {
      setBatchFileProgress(i, fraction);
    });
    if (!ok) hasErrors = true;
  }

  setResultsTitle(hasErrors ? 'Something went wrong' : 'Background Removed');
  setQueueStatus(`Finished ${files.length} image(s).`);
}

async function flushQueue() {
  if (state.processing) return;

  state.processing = true;

  try {
    while (state.queue.length) {
      const batch = state.queue.splice(0, state.queue.length);
      await processBatch(batch);
    }
  } finally {
    state.processing = false;
  }
}

function collectFiles(listLike) {
  return Array.from(listLike || []).filter((file) => file && file.size > 0);
}

function enqueueFiles(files, sourceLabel) {
  if (!files.length) return;

  state.queue.push(...files);
  setQueueStatus(`${sourceLabel} ${files.length} image(s). Starting...`);
  void flushQueue();
}

function wireUpload() {
  const openPicker = (event) => {
    if (event) event.preventDefault();
    try {
      if (typeof fileInput.showPicker === 'function') {
        fileInput.showPicker();
        return;
      }
    } catch {
      // Fallback below for browsers that reject showPicker().
    }
    fileInput.click();
  };

  dropzone.addEventListener('click', openPicker);

  dropzone.addEventListener('keydown', (event) => {
    if (event.key === 'Enter' || event.key === ' ') {
      openPicker(event);
    }
  });

  uploadBtn.addEventListener('click', (event) => {
    event.stopPropagation();
    openPicker(event);
  });

  fileInput.addEventListener('change', () => {
    const files = collectFiles(fileInput.files);
    if (!files.length) return;

    enqueueFiles(files, 'Selected');
    fileInput.value = '';
  });

  const hasDraggedFiles = (dataTransfer) => {
    const types = dataTransfer?.types;
    return Boolean(types && Array.from(types).includes('Files'));
  };

  let dragDepth = 0;
  const setPageDragState = (active) => {
    document.body.classList.toggle('drop-page-active', active);
    dropzone.classList.toggle('active', active);
    if (dropOverlay) dropOverlay.setAttribute('aria-hidden', active ? 'false' : 'true');
  };

  document.addEventListener('dragenter', (event) => {
    if (!hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    dragDepth += 1;
    setPageDragState(true);
  });

  document.addEventListener('dragover', (event) => {
    if (!hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    setPageDragState(true);
  });

  document.addEventListener('dragleave', (event) => {
    if (!hasDraggedFiles(event.dataTransfer)) return;
    dragDepth = Math.max(0, dragDepth - 1);
    if (!dragDepth) setPageDragState(false);
  });

  document.addEventListener('dragend', () => {
    dragDepth = 0;
    setPageDragState(false);
  });

  document.addEventListener('drop', (event) => {
    if (!hasDraggedFiles(event.dataTransfer)) return;
    event.preventDefault();
    dragDepth = 0;
    setPageDragState(false);

    const files = collectFiles(event.dataTransfer?.files);
    if (!files.length) return;

    enqueueFiles(files, 'Dropped');
  });

  document.addEventListener('paste', (event) => {
    const items = event.clipboardData?.items || [];
    const files = [];

    for (const item of items) {
      if (item.kind !== 'file') continue;
      const file = item.getAsFile();
      if (file) files.push(file);
    }

    if (!files.length) return;
    enqueueFiles(files, 'Pasted');
  });

  $$('.thumb').forEach((button) => {
    button.addEventListener('click', async () => {
      const url = button.dataset.sample;
      if (!url) return;

      try {
        setQueueStatus('Loading sample...');

        const response = await fetch(url);
        if (!response.ok) throw new Error(`HTTP ${response.status}`);

        const blob = await response.blob();
        const file = new File([blob], url.split('/').pop() || 'sample.jpg', {
          type: blob.type || 'image/jpeg',
        });

        enqueueFiles([file], 'Selected sample');
      } catch (error) {
        setQueueStatus(`Sample load failed: ${String(error.message || error)}`);
      }
    });
  });
}

function initCliCopyButtons() {
  $$('.cli pre').forEach((pre) => {
    if ($('.cli-copy-btn', pre)) return;

    const code = $('code', pre);
    if (!code) return;

    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'cli-copy-btn';
    button.textContent = 'Copy';

    button.addEventListener('click', async () => {
      try {
        await navigator.clipboard.writeText(code.textContent || '');
        button.textContent = 'Copied';
      } catch {
        button.textContent = 'Failed';
      }

      setTimeout(() => {
        button.textContent = 'Copy';
      }, 1200);
    });

    pre.appendChild(button);
  });
}

function init() {
  const resetHorizontalScroll = () => {
    if (window.scrollX !== 0) {
      window.scrollTo({ left: 0, top: window.scrollY, behavior: 'auto' });
    }
  };
  window.addEventListener('resize', resetHorizontalScroll, { passive: true });
  window.addEventListener('orientationchange', resetHorizontalScroll);
  resetHorizontalScroll();
  requestAnimationFrame(resetHorizontalScroll);

  uploadBtn.disabled = false;
  initShowcase();
  wireUpload();
  initCliCopyButtons();
}

init();
