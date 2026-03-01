<script>
  import { onDestroy, onMount, tick } from 'svelte';

  const MAX_UPLOAD_BYTES = 12 * 1024 * 1024;

  const samples = [
    { label: 'People', before: '/assets/visualize-human-before.webp', after: '/assets/visualize-human-after.webp' },
    { label: 'Product', before: '/assets/visualize-product-before.webp', after: '/assets/visualize-product-after.webp' },
    { label: 'Car', before: '/assets/visualize-car-before.webp', after: '/assets/visualize-car-after.webp' },
    { label: 'Animals', before: '/assets/visualize-animal-before.webp', after: '/assets/visualize-animal-after.webp' },
    { label: 'Graphics', before: '/assets/visualize-graphics-before.webp', after: '/assets/visualize-graphics-after.webp' },
    { label: 'Real Estate', before: '/assets/visualize-real-estate-before.webp', after: '/assets/visualize-real-estate-after.webp' },
  ];

  const sampleThumbs = [
    '/assets/nophoto1.jpeg',
    '/assets/nophoto2.jpeg',
    '/assets/nophoto3.jpeg',
    '/assets/nophoto4.jpeg',
  ];

  let inputRef;
  let resultsSectionRef;

  let queue = [];
  let processing = false;
  let statusText = 'Ready';
  let results = [];
  let batchTotal = 0;
  let hasResultsPanel = false;
  let dragDepth = 0;
  let pageDragActive = false;

  let showcaseIndex = 0;
  let showcaseSlider = 100;
  let showcaseTimer = null;
  let showcaseManualControl = false;
  let showcaseSwitching = false;
  let showcaseSnapReset = false;
  let progressHideTimer = null;
  let progressFadeTimer = null;
  let progressFadingOut = false;
  let showGlobalProgress = true;
  const revealAnimRaf = new Map();

  const cleanups = [];

  $: showcase = samples[showcaseIndex] || samples[0];
  $: completedCount = results.filter((item) => item.done || item.failed).length;
  $: globalProgress =
    batchTotal > 0
      ? Math.round(results.reduce((sum, item) => sum + (item.progress || 0), 0) / Math.max(1, batchTotal))
      : 0;
  $: globalText = batchTotal > 0 ? `Completed ${completedCount}/${batchTotal}` : 'Waiting for images...';
  $: {
    const done = hasResultsPanel && !processing && batchTotal > 0 && globalProgress >= 100;
    if (done) {
      if (!progressHideTimer) {
        progressHideTimer = setTimeout(() => {
          progressFadingOut = true;
          progressFadeTimer = setTimeout(() => {
            showGlobalProgress = false;
            progressFadingOut = false;
            progressFadeTimer = null;
          }, 520);
          progressHideTimer = null;
        }, 1800);
      }
    } else {
      if (progressHideTimer) {
        clearTimeout(progressHideTimer);
        progressHideTimer = null;
      }
      if (progressFadeTimer) {
        clearTimeout(progressFadeTimer);
        progressFadeTimer = null;
      }
      progressFadingOut = false;
      showGlobalProgress = true;
    }
  }

  function clamp(value, min, max) {
    return Math.min(max, Math.max(min, value));
  }

  function easeOutExpo(t) {
    if (t <= 0) return 0;
    if (t >= 1) return 1;
    return 1 - 2 ** (-10 * t);
  }

  function dividerStyle(value) {
    const p = clamp(value ?? 100, 0, 100);
    const edge = Math.min(p, 100 - p);
    const opacity = clamp(edge / 7, 0, 1);
    const shift = p < 50 ? (1 - opacity) * -8 : (1 - opacity) * 8;
    return `left:${p}%;opacity:${opacity};transform:translateX(${shift.toFixed(2)}px);`;
  }

  function sliderFromPointer(event) {
    const rect = event.currentTarget.getBoundingClientRect();
    if (!rect.width) return null;
    const pct = ((event.clientX - rect.left) / rect.width) * 100;
    return clamp(pct, 0, 100);
  }

  function safeDownloadName(name) {
    const base = String(name || 'image').replace(/\.[^/.]+$/, '');
    const clean = base.replace(/[^a-zA-Z0-9._-]+/g, '_').replace(/^_+|_+$/g, '');
    return `${clean || 'image'}-bgless.png`;
  }

  function hasDraggedFiles(dataTransfer) {
    const types = dataTransfer?.types;
    return Boolean(types && Array.from(types).includes('Files'));
  }

  function updateResult(index, patch) {
    const next = results.slice();
    next[index] = { ...next[index], ...patch };
    results = next;
  }

  function updateResultProgress(index, value) {
    updateResult(index, { progress: clamp(value, 0, 100) });
  }

  function collectFiles(listLike) {
    return Array.from(listLike || []).filter((file) => file && file.size > 0);
  }

  function openPicker(event) {
    event?.preventDefault();
    try {
      if (typeof inputRef?.showPicker === 'function') {
        inputRef.showPicker();
        return;
      }
    } catch {
      // ignore
    }
    inputRef?.click();
  }

  function enqueueFiles(files, source) {
    if (!files.length) return;
    queue = [...queue, ...files];
    hasResultsPanel = true;
    statusText = `${source} ${files.length} image(s). Starting...`;
    void flushQueue();
  }

  function animateResultReveal(index) {
    const existing = revealAnimRaf.get(index);
    if (existing) cancelAnimationFrame(existing);

    const start = performance.now();
    const duration = 1900;
    const from = 100;
    const to = 0;

    const step = (now) => {
      const t = clamp((now - start) / duration, 0, 1);
      const eased = easeOutExpo(t);
      const slider = from + (to - from) * eased;
      updateResult(index, { slider });

      if (t < 1) {
        const raf = requestAnimationFrame(step);
        revealAnimRaf.set(index, raf);
      } else {
        revealAnimRaf.delete(index);
      }
    };

    const raf = requestAnimationFrame(step);
    revealAnimRaf.set(index, raf);
  }

  async function requestJson(url, options, fallbackMessage) {
    const response = await fetch(url, options);
    const data = await response.json().catch(() => ({}));

    if (!response.ok) {
      throw new Error(data.message || fallbackMessage || `HTTP ${response.status}`);
    }

    return data;
  }

  function createTicket() {
    return requestJson('/v1/ticket', { method: 'POST' }, 'Queue is full');
  }

  function fetchTicket(ticketId, uploadToken) {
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

  function sleep(ms) {
    return new Promise((resolve) => setTimeout(resolve, ms));
  }

  async function waitForTicket(ticketId, uploadToken, options) {
    const { intervalMs = 1300, onTick, doneWhen, failedMessage = 'Failed' } = options;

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

  async function processSingleFile(file, index, total) {
    const beforeUrl = URL.createObjectURL(file);
    updateResult(index, {
      name: file.name || `image-${index + 1}`,
      status: `Uploading ${index + 1}/${total}`,
      beforeUrl,
      progress: 2,
    });

    try {
      if (file.size > MAX_UPLOAD_BYTES) {
        throw new Error('File exceeds 12MB limit');
      }

      const ticket = await createTicket();
      updateResultProgress(index, 8);

      const ticketId = ticket.ticket_id;
      const uploadToken = ticket.upload_token;

      if (!ticketId || !uploadToken) {
        throw new Error('Missing ticket upload data');
      }

      if (!(ticket.can_upload || ticket.status === 'can_upload')) {
        await waitForTicket(ticketId, uploadToken, {
          intervalMs: 1400,
          onTick: (current) => {
            const position = current.position ?? '?';
            updateResult(index, { status: `In queue: ${position}` });
            updateResultProgress(index, 10);
          },
          doneWhen: (current) => current.can_upload || current.status === 'can_upload',
          failedMessage: 'Queue wait failed',
        });
      }

      updateResult(index, { status: 'Uploading file...' });

      await uploadWithProgress(ticketId, uploadToken, file, (percent) => {
        updateResultProgress(index, 12 + percent * 0.55);
      });

      updateResult(index, { status: 'Removing background...' });
      updateResultProgress(index, 72);

      const resultId = await waitForTicket(ticketId, uploadToken, {
        intervalMs: 1200,
        onTick: (current) => {
          if (current.status === 'processing') {
            updateResultProgress(index, 86);
          }
        },
        doneWhen: (current) => (current.status === 'done' && current.result_id ? current.result_id : null),
        failedMessage: 'Processing failed',
      });

      const pngBlob = await downloadResult(resultId);
      const afterUrl = URL.createObjectURL(pngBlob);

      updateResult(index, {
        status: 'Done',
        progress: 100,
        done: true,
        failed: false,
        afterUrl,
        downloadName: safeDownloadName(file.name),
        slider: 100,
      });
      animateResultReveal(index);
      return true;
    } catch (error) {
      updateResult(index, {
        status: String(error?.message || 'Something went wrong'),
        progress: 100,
        done: false,
        failed: true,
      });
      return false;
    }
  }

  async function processBatch(files) {
    hasResultsPanel = true;
    showGlobalProgress = true;
    batchTotal = files.length;
    results = files.map((file, index) => ({
      id: `${Date.now()}-${index}`,
      name: file.name || `image-${index + 1}`,
      status: 'Waiting...',
      progress: 0,
      beforeUrl: '',
      afterUrl: '',
      slider: 100,
      done: false,
      failed: false,
      downloadName: safeDownloadName(file.name || `image-${index + 1}`),
    }));
    await tick();
    const reduced = window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    if (resultsSectionRef) {
      const top = window.scrollY + resultsSectionRef.getBoundingClientRect().top;
      window.scrollTo({ top: Math.max(0, top), behavior: reduced ? 'auto' : 'smooth' });
    }

    let hasErrors = false;

    for (let i = 0; i < files.length; i += 1) {
      statusText = `Processing ${i + 1}/${files.length}`;
      const ok = await processSingleFile(files[i], i, files.length);
      if (!ok) hasErrors = true;
    }

    statusText = hasErrors ? 'Finished with errors' : `Finished ${files.length} image(s).`;
  }

  async function flushQueue() {
    if (processing) return;
    processing = true;

    try {
      while (queue.length) {
        const batch = queue.slice();
        queue = [];
        await processBatch(batch);
      }
    } finally {
      processing = false;
    }
  }

  async function enqueueSample(url) {
    try {
      statusText = 'Loading sample...';
      const response = await fetch(url);
      if (!response.ok) throw new Error(`HTTP ${response.status}`);
      const blob = await response.blob();
      const file = new File([blob], url.split('/').pop() || 'sample.jpg', { type: blob.type || 'image/jpeg' });
      enqueueFiles([file], 'Selected sample');
    } catch (error) {
      statusText = `Sample load failed: ${String(error?.message || error)}`;
    }
  }

  function setShowcase(index) {
    showcaseIndex = index;
    showcaseSlider = 100;
    showcaseSwitching = false;
  }

  function scheduleShowcase(delayMs = 1000) {
    if (showcaseTimer) clearTimeout(showcaseTimer);

    const preDelayMs = 180;
    const sweepMs = 1700;
    const holdAfterCutoutMs = 900;
    const switchFadeMs = 260;

    showcaseTimer = setTimeout(() => {
      if (showcaseManualControl) return;
      showcaseSwitching = false;

      showcaseTimer = setTimeout(() => {
        if (showcaseManualControl) return;
        showcaseSnapReset = false;
        showcaseSlider = 0;

        showcaseTimer = setTimeout(() => {
          if (showcaseManualControl) return;
          showcaseSwitching = true;

          showcaseTimer = setTimeout(() => {
            showcaseSnapReset = true;
            showcaseIndex = (showcaseIndex + 1) % samples.length;
            showcaseSlider = 100;

            showcaseTimer = setTimeout(() => {
              showcaseSwitching = false;
              // Keep transition disabled just after fade-in so reset is always instant.
              showcaseTimer = setTimeout(() => {
                showcaseSnapReset = false;
              }, 40);
              scheduleShowcase(900);
            }, switchFadeMs);
          }, switchFadeMs);
        }, sweepMs + holdAfterCutoutMs);
      }, preDelayMs);
    }, delayMs);
  }

  function stopShowcase() {
    if (showcaseTimer) {
      clearTimeout(showcaseTimer);
      showcaseTimer = null;
    }
  }

  function onShowcasePointer(event) {
    const pct = sliderFromPointer(event);
    if (pct === null) return;
    stopShowcase();
    showcaseManualControl = true;
    showcaseSlider = pct;
  }

  function onResultPointer(index, event) {
    const pct = sliderFromPointer(event);
    if (pct === null) return;
    updateResult(index, { slider: pct });
  }

  function setupGlobalDnD() {
    const setDrag = (active) => {
      pageDragActive = active;
    };

    const onDragEnter = (event) => {
      if (!hasDraggedFiles(event.dataTransfer)) return;
      event.preventDefault();
      dragDepth += 1;
      setDrag(true);
    };

    const onDragOver = (event) => {
      if (!hasDraggedFiles(event.dataTransfer)) return;
      event.preventDefault();
      setDrag(true);
    };

    const onDragLeave = (event) => {
      if (!hasDraggedFiles(event.dataTransfer)) return;
      dragDepth = Math.max(0, dragDepth - 1);
      if (!dragDepth) setDrag(false);
    };

    const onDrop = (event) => {
      if (!hasDraggedFiles(event.dataTransfer)) return;
      event.preventDefault();
      dragDepth = 0;
      setDrag(false);
      const files = collectFiles(event.dataTransfer?.files);
      if (files.length) enqueueFiles(files, 'Dropped');
    };

    const onPaste = (event) => {
      const items = event.clipboardData?.items || [];
      const files = [];
      for (const item of items) {
        if (item.kind !== 'file') continue;
        const file = item.getAsFile();
        if (file) files.push(file);
      }
      if (files.length) enqueueFiles(files, 'Pasted');
    };

    document.addEventListener('dragenter', onDragEnter);
    document.addEventListener('dragover', onDragOver);
    document.addEventListener('dragleave', onDragLeave);
    document.addEventListener('drop', onDrop);
    document.addEventListener('paste', onPaste);

    cleanups.push(() => document.removeEventListener('dragenter', onDragEnter));
    cleanups.push(() => document.removeEventListener('dragover', onDragOver));
    cleanups.push(() => document.removeEventListener('dragleave', onDragLeave));
    cleanups.push(() => document.removeEventListener('drop', onDrop));
    cleanups.push(() => document.removeEventListener('paste', onPaste));
  }

  onMount(() => {
    setupGlobalDnD();
    scheduleShowcase();
  });

  onDestroy(() => {
    stopShowcase();
    if (progressHideTimer) clearTimeout(progressHideTimer);
    if (progressFadeTimer) clearTimeout(progressFadeTimer);
    for (const raf of revealAnimRaf.values()) cancelAnimationFrame(raf);
    revealAnimRaf.clear();
    for (const item of results) {
      if (item.beforeUrl) URL.revokeObjectURL(item.beforeUrl);
      if (item.afterUrl) URL.revokeObjectURL(item.afterUrl);
    }
    for (const fn of cleanups) fn();
  });
</script>

<svelte:head>
  <title>bgless.app - Remove Background</title>
</svelte:head>

<div class="mx-auto w-full max-w-7xl px-4 pb-16 pt-5 sm:px-7 lg:px-10">
  <section class="grid min-h-[100svh] content-center gap-9 py-8 sm:gap-12">
    <header class="space-y-6 text-center">
      <p class="mx-auto inline-flex items-center rounded-full border border-white/60 bg-white/60 px-5 py-2 text-sm font-semibold tracking-[0.28em] text-slate-600 uppercase backdrop-blur-xl">bgless.app</p>
      <h1 class="hero-title mt-10 text-6xl font-semibold leading-[0.9] text-slate-900 sm:text-7xl md:mt-14 md:text-8xl lg:text-[7rem]">Remove Image<br />Background</h1>
    </header>

    <div class="grid gap-6 lg:grid-cols-2 lg:items-start">
      <article class="glass rounded-[2rem] p-4 sm:p-6">
        <video class="w-full rounded-2xl object-cover shadow-xl" autoplay muted playsinline preload="metadata" src="/assets/emilia-main-c.mp4" aria-hidden="true"></video>
        <p class="mt-5 text-center text-lg font-semibold text-slate-700 sm:text-xl">Full resolution <span class="rounded-full bg-sky-500 px-3 py-1 text-white">Free</span> Unlimited usage</p>
      </article>

      <article class="glass rounded-[2rem] p-4 sm:p-6">
        <input
          bind:this={inputRef}
          class="hidden"
          type="file"
          accept="image/*,.png,.jpg,.jpeg,.webp,.avif,.jxl,image/avif,image/jxl"
          multiple
          on:change={(event) => {
            const files = collectFiles(event.currentTarget.files);
            if (files.length) enqueueFiles(files, 'Selected');
            event.currentTarget.value = '';
          }}
        />

        <button
          class="glass-soft grid min-h-[18rem] w-full place-items-center rounded-2xl p-8 text-center outline-none transition hover:brightness-[0.98] focus-visible:ring-2 focus-visible:ring-sky-300"
          type="button"
          on:click={openPicker}
        >
          <div class="space-y-5">
            <span class="mx-auto inline-flex h-20 items-center rounded-3xl bg-sky-500 px-12 text-2xl font-semibold text-white shadow-lg sm:h-24 sm:px-16 sm:text-3xl">Upload Image</span>
            <p class="text-base text-slate-600 sm:text-lg">Drop files here or paste with <kbd class="rounded-md border border-slate-300 px-2 py-1 text-sm">Ctrl+V</kbd></p>
            <p class="text-sm text-slate-500 sm:text-base">Max 12MB per file</p>
          </div>
        </button>

        <div class="mt-6">
          <p class="mb-3 text-sm font-medium tracking-wide text-slate-500 uppercase">No image? Try one of these</p>
          <div class="grid grid-cols-4 gap-3">
            {#each sampleThumbs as thumb}
              <button class="overflow-hidden rounded-xl border border-white/70 shadow-sm transition hover:scale-[1.02]" type="button" on:click={() => enqueueSample(thumb)}>
                <img src={thumb} alt="Sample" class="aspect-square w-full object-cover" loading="lazy" />
              </button>
            {/each}
          </div>
        </div>
      </article>
    </div>

    {#if hasResultsPanel}
      <section bind:this={resultsSectionRef} class="glass mb-28 rounded-[2rem] p-6 sm:mb-40 sm:p-9 lg:mb-56" aria-live="polite">
        <div class="mb-5 flex items-center justify-between gap-4">
          <h2 class="text-2xl font-semibold text-slate-900 sm:text-3xl">{processing ? 'Processing' : 'Background Removed'}</h2>
          <p class="text-sm font-medium text-slate-600 sm:text-base">{statusText}</p>
        </div>

        {#if showGlobalProgress}
          <div class={`transition-all duration-500 ${progressFadingOut ? 'opacity-0 -translate-y-1' : 'opacity-100 translate-y-0'}`}>
            <p class="mb-4 text-base text-slate-600 sm:text-lg">{globalText}</p>
            <div class="h-3 overflow-hidden rounded-full bg-white/65">
              <div class="h-full rounded-full bg-sky-500 transition-[width] duration-700 ease-out" style={`width: ${globalProgress}%`}></div>
            </div>
          </div>
        {/if}

        {#if results.length}
          <div class="mt-8 grid gap-6">
          {#each results as item, index}
            <article class="glass-soft rounded-2xl p-5 sm:p-7">
              <div class="mb-4 flex items-center justify-between gap-4 text-sm sm:text-base">
                <strong class="truncate text-slate-800">{index + 1}/{batchTotal} {item.name}</strong>
                <span class:item.failed class="text-slate-600">{item.done ? '' : item.status}</span>
              </div>

              {#if item.beforeUrl}
                <div class="space-y-3">
                  {#if item.afterUrl}
                    <div
                      class="compare-shell aspect-[4/3]"
                      role="button"
                      tabindex="0"
                      aria-label="Adjust before/after comparison"
                      on:pointermove={(event) => onResultPointer(index, event)}
                      on:pointerdown={(event) => onResultPointer(index, event)}
                    >
                      <img src={item.afterUrl} alt="After" class="h-full w-full object-cover" draggable="false" />
                      <div class="compare-before" style={`clip-path: inset(0 ${100 - (item.slider ?? 100)}% 0 0);`}>
                        <img src={item.beforeUrl} alt="Before" class="h-full w-full object-cover" draggable="false" />
                      </div>
                      <div class="compare-divider" style={dividerStyle(item.slider ?? 100)}></div>
                    </div>
                    <div class="flex justify-end">
                      <a
                        href={item.afterUrl}
                        download={item.downloadName}
                        class="inline-flex rounded-xl bg-sky-500 px-5 py-2.5 text-sm font-semibold text-white shadow-lg transition hover:brightness-95"
                      >
                        Download PNG
                      </a>
                    </div>
                  {:else}
                    <div class="relative overflow-hidden rounded-xl">
                      <img src={item.beforeUrl} alt="Original" class="aspect-[4/3] w-full rounded-xl object-cover opacity-90" draggable="false" />
                      {#if !item.failed}
                        <div class="processing-wave"></div>
                      {/if}
                    </div>
                  {/if}
                </div>
              {/if}
            </article>
          {/each}
          </div>
        {/if}
      </section>
    {/if}
  </section>

  <section class="grid gap-6">
    <div class="text-center">
      <h2 class="text-4xl font-semibold tracking-tight text-slate-900 sm:text-5xl">Stunning quality</h2>
    </div>

    <div class="glass rounded-[2rem] p-5 sm:p-7">
      <div class="mb-4 flex flex-wrap justify-center gap-3">
        {#each samples as sample, index}
          <button
            type="button"
            class={`rounded-full px-5 py-2.5 text-base font-medium transition ${index === showcaseIndex ? 'bg-sky-500 text-white' : 'bg-sky-500/20 text-sky-700 hover:bg-sky-500/30'}`}
            on:click={() => {
              stopShowcase();
              setShowcase(index);
              scheduleShowcase();
            }}
          >
            {sample.label}
          </button>
        {/each}
      </div>

      <div
        class={`compare-shell aspect-[16/10] transition-opacity duration-300 sm:aspect-[16/9] ${showcaseSwitching ? 'opacity-0' : 'opacity-100'}`}
        role="button"
        tabindex="0"
        aria-label="Adjust showcase comparison"
        on:pointermove={onShowcasePointer}
        on:pointerdown={onShowcasePointer}
        on:mouseleave={() => {
          showcaseManualControl = false;
          showcaseSnapReset = false;
          scheduleShowcase();
        }}
      >
        <img src={showcase.after} alt="After" class="h-full w-full object-cover" loading="lazy" draggable="false" />
        <div class={`compare-before ${(showcaseManualControl || showcaseSnapReset) ? '' : 'transition-[clip-path] duration-[1700ms] [transition-timing-function:cubic-bezier(0.25,0.1,0.25,1)]'}`} style={`clip-path: inset(0 ${100 - showcaseSlider}% 0 0);`}>
          <img src={showcase.before} alt="Before" class="h-full w-full object-cover" loading="lazy" draggable="false" />
        </div>
        <div class={`compare-divider ${(showcaseManualControl || showcaseSnapReset) ? '' : 'transition-[left,opacity,transform] duration-[1700ms] [transition-timing-function:cubic-bezier(0.25,0.1,0.25,1)]'}`} style={dividerStyle(showcaseSlider)}></div>
      </div>

    </div>
  </section>

  <section class="mt-8 grid gap-7 lg:grid-cols-2">
    <article class="glass rounded-[2rem] p-7 sm:p-10">
      <h3 class="text-2xl font-semibold text-slate-900 sm:text-3xl">Background removal in seconds.</h3>
      <p class="mt-4 text-lg text-slate-600 sm:text-xl">Upload one image, get a clean transparent PNG, and download instantly.</p>
      <p class="mt-6 text-base text-slate-600"><strong>Use cases:</strong> Products, People, Cars, Listings</p>
      <p class="mt-3 text-base text-slate-600"><strong>Used by:</strong> Individuals, Ecommerce, Marketing, Developers</p>
      <a class="mt-8 inline-flex items-center gap-2 rounded-xl bg-sky-500 px-5 py-3 text-base font-medium text-white" href="https://github.com/Pondiniii/bgless.app" target="_blank" rel="noopener noreferrer">
        <svg viewBox="0 0 16 16" width="18" height="18" aria-hidden="true">
          <path fill="currentColor" d="M8 0C3.58 0 0 3.67 0 8.2c0 3.63 2.29 6.71 5.47 7.8.4.08.55-.18.55-.4 0-.2-.01-.87-.01-1.58-2.01.38-2.53-.5-2.69-.96-.09-.24-.48-.96-.82-1.16-.28-.16-.68-.56-.01-.57.63-.01 1.08.6 1.23.85.72 1.24 1.87.89 2.33.68.07-.54.28-.89.5-1.1-1.78-.21-3.64-.92-3.64-4.09 0-.9.31-1.63.82-2.2-.08-.21-.36-1.06.08-2.21 0 0 .67-.22 2.2.84A7.38 7.38 0 0 1 8 3.6a7.4 7.4 0 0 1 2 .28c1.53-1.06 2.2-.84 2.2-.84.44 1.15.16 2 .08 2.21.51.57.82 1.3.82 2.2 0 3.18-1.87 3.88-3.65 4.09.29.25.54.73.54 1.48 0 1.07-.01 1.93-.01 2.2 0 .22.15.49.55.4A8.22 8.22 0 0 0 16 8.2C16 3.67 12.42 0 8 0Z"/>
        </svg>
        <span>View source on GitHub</span>
      </a>
    </article>

    <article class="glass rounded-[2rem] p-7 sm:p-10">
      <h3 class="text-2xl font-semibold text-slate-900 sm:text-3xl">Linux CLI usage</h3>
      <div class="mt-5 space-y-4 text-sm text-sky-700 sm:text-base">
        <p class="rounded-xl bg-sky-500/20 p-4"><code>curl -fsSLO https://bgless.app/bgless.app</code></p>
        <p class="rounded-xl bg-sky-500/20 p-4"><code>chmod +x bgless.app</code></p>
        <p class="rounded-xl bg-sky-500/20 p-4"><code>./bgless.app /path/to/photo-or-folder</code></p>
      </div>
      <a href="/bgless.app" download class="mt-8 inline-flex rounded-xl bg-sky-500 px-6 py-3 text-base font-semibold text-white">Download helper script</a>
    </article>
  </section>
</div>

<div class={`drop-overlay ${pageDragActive ? 'active' : ''}`} aria-hidden={!pageDragActive}>
  <div class="glass max-w-sm rounded-3xl px-8 py-6 text-center">
    <p class="text-xl font-semibold text-slate-900">Drop images anywhere</p>
    <p class="mt-1 text-sm text-slate-600">Release to upload and remove background</p>
  </div>
</div>
