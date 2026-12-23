// Keeps pages current: an event arrives over SSE, the live regions it concerns fetch their HTML
// again and swap it in. See ui::live_region for the markup.
(() => {
  const { body, documentElement: root } = document;
  let source, retry, last;

  // ---- Swapping ----

  const states = new WeakMap(); // region -> { timer, loading, stale }
  const stateOf = (region) => states.get(region) ?? states.set(region, {}).get(region);

  // Do not pull the page from under someone. Disabled fields are the checkboxes of a task list, whose
  // value never equals its default.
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
      // Signed out, or gone: a full load says so. A 429 passes.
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
    const template = document.createElement('template');
    template.innerHTML = html;
    const old = new Map([...region.querySelectorAll('[id]')].map((node) => [node.id, node]));
    const scrolled = [];
    for (const node of template.content.querySelectorAll('[id]')) {
      const before = old.get(node.id);
      if (!before) node.classList.add('is-new');
      else {
        if (node.localName === 'details') node.open = before.open;
        if (before.scrollLeft || before.scrollTop) scrolled.push([node, before.scrollLeft, before.scrollTop]);
      }
    }
    // Wide code and tables have no id.
    for (const node of template.content.querySelectorAll('pre, table')) {
      const before = [...region.querySelectorAll('pre, table')].find(
        (old) => old.scrollLeft && old.isEqualNode(node));
      if (before) scrolled.push([node, before.scrollLeft]);
    }
    // A focused link or button keeps the focus if its replacement can be told by its address.
    const focused = region.contains(document.activeElement) && document.activeElement;
    const [id, href] = focused ? [focused.id, focused.getAttribute('href')] : [];
    // Many lines link to the same agent: look first in the one that had the focus.
    const line = focused && focused.closest('[data-live] [id]')?.id;
    // The box someone writes in, further down, stays where they see it.
    const field = !focused && document.activeElement?.matches('input, textarea') && document.activeElement;
    const { top: was, bottom } = field ? field.getBoundingClientRect() : {};
    region.replaceChildren(template.content);
    for (const [node, left, top] of scrolled) node.scrollTo({ left, top, behavior: 'instant' });
    if (bottom > 0 && was < innerHeight) {
      scrollBy({ top: field.getBoundingClientRect().top - was, behavior: 'instant' });
    }
    // An avatar links to the same place as the name after it, and the keyboard skips it.
    const link = `[href="${CSS.escape(href ?? '')}"]${focused?.tabIndex < 0 ? '' : ':not([tabindex="-1"])'}`;
    const again = (id && document.getElementById(id)) ||
      (href && ((line && document.getElementById(line)) || region).querySelector(link));
    if (again) again.focus({ preventScroll: true });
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
      // Asking says why, if the session ended. Once, as the server may be busy.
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
    // A hidden tab lets go of its connection (browsers allow six per site) and catches up later.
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
      // The browser gives the focus back, unless a live update replaced the link meanwhile.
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
    // Text copied from an office program brings a picture of itself: the text is what is meant.
    form.addEventListener('paste', (event) => {
      if (!event.clipboardData.types.includes('text/plain')) take(event, event.clipboardData);
    });
    // On the whole page: next to the form, the browser would open the file.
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
      // Over plain http there is no clipboard.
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

  // Browsers leave a focused card where it is as long as a bit of its column shows.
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
    // A sign of life is not an event, so ask, or an agent at work would seem silent.
    if (document.hidden || !getSelection().isCollapsed) return;
    for (const region of regions()) if (region.querySelector('.working')) refresh(region);
  }, 30000);
})();
