// Keeps pages current: at an event over SSE, the live regions it concerns fetch their HTML again (ui::live_region).
(() => {
  const { body, documentElement: root } = document;
  let source, retry, last;

  // ---- Swapping ----

  const states = new WeakMap(); // region -> { timer, loading, stale }
  const stateOf = (region) => states.get(region) ?? states.set(region, {}).get(region);

  // Do not pull the page from under someone. The value of a disabled field, a task's box, never equals its default.
  const inUse = (region) =>
    region.querySelector('dialog[open], :popover-open') ||
    (!getSelection().isCollapsed && getSelection().containsNode(region, true)) ||
    [...region.querySelectorAll('input:enabled, textarea:enabled')].some(
      (field) => field === document.activeElement || field.value !== field.defaultValue);

  const refresh = (region) => {
    const state = stateOf(region);
    clearTimeout(state.timer);
    state.timer = setTimeout(() => load(region, state), 80);
  };

  async function load(region, state) {
    if (!region.isConnected) return;
    if (state.loading || inUse(region)) return void (state.stale = true);
    state.loading = true;
    state.stale = false;
    try {
      const response = await fetch(region.dataset.live, { headers: { 'X-Page-Language': root.lang } });
      // Signed out, or gone: a full load says so.
      const gone = response.status >= 400 && response.status < 500 && response.status !== 429;
      if (response.redirected || gone) return location.reload();
      if (!response.ok) throw new Error(response.status);
      const html = await response.text();
      if (inUse(region)) state.stale = true;
      else swap(region, html);
    } catch {
      state.timer = setTimeout(() => load(region, state), 5000);
      return;
    } finally {
      state.loading = false;
    }
    if (state.stale && !inUse(region)) refresh(region);
  }

  function swap(region, html) {
    const { content } = Object.assign(document.createElement('template'), { innerHTML: html });
    for (const node of content.querySelectorAll('[id]')) {
      const before = document.getElementById(node.id);
      if (!before) node.classList.add('is-new');
      else if (node.localName === 'details') node.open = before.open;
    }
    const scrolled = [];
    for (const old of region.querySelectorAll('[id], pre, table')) {
      const { id, scrollLeft: left, scrollTop: top } = old;
      const node = id ? content.getElementById(id)
        : [...content.querySelectorAll('pre, table')].find((node) => node.isEqualNode(old));
      if (left || top) scrolled.push([node, { left, top, behavior: 'instant' }]);
    }
    // What is read stays where it is on the screen: the field with the focus or, below the very top, the first line,
    // of the column under the pointer if any, that is still in its list.
    const active = document.activeElement;
    const place = region.closest('.wiki-side, .wiki-main, main');
    const box = place.popover ? place : root;
    const lines = [];
    for (const css of ['input:focus, textarea:focus', '.column:hover .card', '[id]:not(:has([id]))'].slice(0, box.scrollTop ? 3 : 1)) {
      for (const node of place.querySelectorAll(css)) {
        const { top, bottom, left } = node.getBoundingClientRect();
        const key = `#${node.parentNode.closest('[id]').id} #${node.id}`;
        if (bottom > 0 && top < innerHeight && left >= 0 && left < innerWidth) lines.push([node, key, top]);
      }
    }
    // A link or button keeps the focus if its address tells it, in the same line first. An avatar links to the
    // same place as the name after it, and the keyboard skips it.
    const link = active.id ? `#${active.id}`
      : `[href="${CSS.escape(active.getAttribute('href'))}"]${active.tabIndex < 0 ? '' : ':not([tabindex="-1"])'}`;
    const line = region.contains(active) && `#${active.closest('[data-live] [id]')?.id} ${link}`;
    region.replaceChildren(content);
    for (const [node, to] of scrolled) node?.scrollTo(to);
    lines.some(([node, key, top]) => {
      const now = node.isConnected ? node : region.querySelector(key);
      if (now) box.scrollBy({ top: now.getBoundingClientRect().top - top, behavior: 'instant' });
      return now;
    });
    if (line) (region.querySelector(line) ?? region.querySelector(link))?.focus({ preventScroll: true });
  }

  const regions = () => document.querySelectorAll('[data-live]');
  // Whatever kept a region in use may be over.
  for (const type of ['focusout', 'toggle', 'close', 'input', 'selectionchange']) {
    document.addEventListener(type, () => {
      for (const region of regions()) if (states.get(region)?.stale) refresh(region);
    }, true);
  }

  // ---- Listening ----

  function connect() {
    clearTimeout(retry);
    const url = new URL(body.dataset.events, location);
    if (last) url.searchParams.set('since', last);
    source = new EventSource(url);
    source.onopen = () => { root.dataset.stream = 'on'; retry = 0; };
    source.onerror = () => {
      root.dataset.stream = 'off';
      // The browser reconnects by itself unless it was refused.
      if (source.readyState !== EventSource.CLOSED) return;
      // Asking once says why, if the session ended.
      if (!retry) regions().forEach(refresh);
      retry = setTimeout(connect, 5000);
    };
    source.onmessage = ({ data, lastEventId }) => {
      last = lastEventId;
      const { type } = JSON.parse(data).subject;
      for (const region of regions()) {
        const on = region.dataset.liveOn;
        if (!on || on.split(' ').includes(type)) refresh(region);
      }
    };
  }

  function disconnect() {
    clearTimeout(retry);
    source?.close();
  }

  if (body.dataset.events) {
    // A hidden tab lets go of its connection, as browsers allow six per site.
    const follow = () => (document.hidden ? disconnect() : connect());
    document.addEventListener('visibilitychange', follow);
    // Back from the back/forward cache, where connections do not survive.
    addEventListener('pageshow', (event) => { if (event.persisted) { disconnect(); follow(); } });
    addEventListener('pagehide', disconnect);
    follow();
  }

  // ---- Images ----

  // One opens larger in the page's dialog. With a key for another tab, it is a link.
  const viewer = document.querySelector('.viewer');
  document.addEventListener('click', (event) => {
    const link = event.target.closest('a[data-image]');
    if (!link || !viewer || event.ctrlKey || event.metaKey || event.shiftKey) return;
    event.preventDefault();
    const href = link.getAttribute('href');
    const line = link.closest('[data-live] [id]')?.id;
    const image = viewer.querySelector('img');
    viewer.querySelector('strong').textContent = image.alt = link.dataset.image;
    viewer.querySelector('a').href = image.src = href;
    viewer.showModal();
    viewer.onclose = () => {
      image.removeAttribute('src');
      // The browser gives the focus back, unless a live update replaced the link.
      if (!link.isConnected) {
        (document.getElementById(line) ?? document).querySelector(`a[data-image][href="${CSS.escape(href)}"]`)?.focus();
      }
    };
  });

  // Images pasted or dropped on the comment form join the ones chosen in its field.
  const field = document.querySelector('.comment-form [type="file"]');
  if (field) {
    const { form } = field;
    const check = () => {
      const sizes = [...field.files].map((file) => file.size);
      const max = Number(field.dataset.max);
      const fits = sizes.every((size) => size <= max) && sizes.reduce((a, b) => a + b, 0) <= 4 * max;
      field.setCustomValidity(fits ? '' : field.dataset.tooLarge);
      form.elements.body.required = !sizes.length;
    };
    const take = (event, data) => {
      const images = [...data.files].filter((file) => file.type && field.accept.includes(file.type));
      if (!images.length) return;
      event.preventDefault();
      const all = new DataTransfer();
      for (const file of [...field.files, ...images]) all.items.add(file);
      field.files = all.files;
      check();
    };
    // Text from an office program brings a picture of itself.
    form.addEventListener('paste', (event) => {
      if (!event.clipboardData.types.includes('text/plain')) take(event, event.clipboardData);
    });
    // Beside the form, the browser would open the file.
    document.addEventListener('dragover', (event) => {
      if (event.dataTransfer.types.includes('Files')) event.preventDefault();
    });
    document.addEventListener('drop', (event) => {
      if (!event.dataTransfer.files.length) return;
      event.preventDefault();
      if (form.contains(event.target)) take(event, event.dataTransfer);
    });
    field.addEventListener('change', check);
    check(); // The browser may have kept the files of a page that was left and come back to.
  }

  // ---- Forms ----

  // A form on its way is not sent again, unless the page is still here after 10 s: the load was stopped.
  let sent;
  const free = () => { sent = 0; };
  document.addEventListener('submit', (event) => {
    if (event.target === sent) {
      event.preventDefault();
      event.stopPropagation();
    } else if (event.target.method === 'post') {
      sent = event.target;
      setTimeout(free, 10000);
    }
  }, true);
  addEventListener('pagehide', free);

  // ---- Copying, and choices that are kept ----

  // What is shown once: loading the page again must not make another.
  const once = document.querySelector('[data-once]');
  if (once) history.replaceState(null, '', once.dataset.once);

  root.dataset.script = 'on'; // shows the buttons
  document.addEventListener('click', async ({ target }) => {
    const button = target.closest('.copy button');
    if (!button) return;
    const text = button.previousElementSibling;
    try {
      await navigator.clipboard.writeText(text.textContent);
    } catch {
      // No clipboard over plain http.
      getSelection().selectAllChildren(text);
      if (!document.execCommand('copy')) return;
    }
    const words = button.dataset.words ??= button.textContent;
    button.textContent = button.dataset.done;
    setTimeout(() => { button.textContent = words; }, 2000);
  });

  for (const input of document.querySelectorAll('.choice input')) {
    const key = `choice-${input.name}`;
    // Storage may be off: then the choice lasts as long as the page.
    try {
      if (localStorage[key] === input.value) input.checked = true;
      input.addEventListener('change', () => { localStorage[key] = input.value; });
    } catch {}
  }

  // ---- Drafts ----

  // A comment being written stays in this browser until it is posted or someone logs out. One sent
  // without a session comes back from the server (web/comments.rs).
  function drafts() {
    // The server says which one it took. NUL ends what was sent: written in since, it stays.
    const posted = document.cookie.match(/feedme_posted=([^;]+)/)?.[1];
    document.cookie = 'feedme_posted=;path=/;max-age=0';
    if (localStorage[posted]?.endsWith('\0')) delete localStorage[posted];

    document.addEventListener('submit', ({ target }) => {
      if (target.getAttribute('action') !== '/logout') return;
      for (const key in localStorage) if (key.startsWith('draft:')) delete localStorage[key];
    });

    const form = document.querySelector('.comment-form');
    const author = form?.elements.author.value;
    if (!author) return;
    // The answer to logging in may be this page itself.
    if (location.pathname === '/login') history.replaceState(null, '', form.action);
    const field = form.elements.body;
    const key = `draft:${author}:${form.getAttribute('action')}`;
    const notice = form.querySelector('.notice');
    // It starts with the version of the comment that it corrects: not to come back over a newer one.
    const version = `${form.dataset.edited ?? ''}\n`;
    if (!localStorage[key]?.startsWith(version)) delete localStorage[key];
    const draft = localStorage[key]?.slice(version.length).replace('\0', '');
    if (notice.hidden && draft?.trim() && draft !== field.value) {
      field.value = draft;
      notice.hidden = false;
      // Back from the login page, or in another language: go on there.
      const came = document.referrer.replace(location.origin, '').split('?')[0];
      if (came === '/login' || came === location.pathname) field.focus();
    }
    const keep = (end) => { localStorage[key] = version + field.value + end; };
    field.addEventListener('input', () => {
      if (field.value.trim()) keep('');
      else {
        delete localStorage[key];
        notice.hidden = true;
      }
    });
    // Cancel, when correcting a comment.
    form.querySelector('a')?.addEventListener('click', () => { delete localStorage[key]; });
    form.addEventListener('submit', () => keep('\0'));
  }
  try { drafts(); } catch { /* A browser that stores nothing. */ }

  // ---- Keyboard ----

  // Browsers leave a focused card half hidden.
  document.addEventListener('keyup', ({ key }) => {
    if (key === 'Tab') document.activeElement.closest('.card')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
  });

  // ---- Relative times, as ui::relative_time counts, in the page's words ----

  const [now, plurals, ...ago] = body.dataset.ago.split('|');
  setInterval(() => {
    for (const time of document.querySelectorAll('time[datetime]')) {
      const minutes = Math.floor((Date.now() - Date.parse(time.dateTime)) / 60000);
      if (minutes >= 10080) continue;
      const unit = minutes < 60 ? 0 : minutes < 1440 ? 1 : 2;
      const count = Math.floor(minutes / [1, 60, 1440][unit]);
      time.textContent = minutes < 1 ? now
        : ago[unit * ago.length / 3 + +plurals[count]].replace('{count}', count);
    }
    // A sign of life is no event: ask for it.
    if (document.hidden || !getSelection().isCollapsed) return;
    for (const region of regions()) if (region.querySelector('.working')) refresh(region);
  }, 30000);
})();
