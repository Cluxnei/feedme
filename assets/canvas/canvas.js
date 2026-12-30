// The surface of a canvas, and a frame on a page of its own (ui/canvas.rs). It takes the frames from the list that live.js
// keeps current, and changes only what is different there: a frame that is put in the page again starts again.
//
// What a frame runs is hostile, for all we know. Nothing here listens to a message, or reads anything of a frame.
(() => {
  const surface = document.querySelector('.surface');
  const alone = document.querySelector('.frame.alone');
  if (!surface && !alone) return;
  const world = surface?.firstElementChild;
  const place = document.getElementById('canvas:place');
  const { lang } = document.documentElement;

  let most = 24; // that run at a time: those nearest to the middle of the view
  const AT_ONCE = 4; // that load
  const LEGIBLE = 48; // pixels on the screen: a narrower one is not worth running

  const frames = new Map(); // id -> { box, body, marks, item, page, at, address, version, iframe }
  let used; // the frame that has the mouse and the keyboard
  let held; // what is being moved or resized
  let loading = 0;

  const tell = (text) => { document.getElementById('said').textContent = text; };
  const act = (frame, name) => frame.box.querySelector(`[data-act="${name}"]`);

  // ---- The view ----

  // A point p of the canvas is at p * z + (x, y) on the surface.
  const view = { x: 0, y: 0, z: 1 };
  const between = (least, value, most) => Math.min(most, Math.max(least, value));
  const percent = new Intl.NumberFormat(lang, { style: 'percent' });
  let drawn;

  function show() {
    drawn ||= requestAnimationFrame(() => {
      drawn = 0;
      surface.style.setProperty('--x', `${view.x}px`);
      surface.style.setProperty('--y', `${view.y}px`);
      surface.style.setProperty('--z', view.z);
      // Too far to read what is above them, which is most of the work with many.
      surface.classList.toggle('far', view.z < 0.05);
      // What is above one may lie on the one before it: the server leaves 80 between two.
      surface.classList.toggle('tight', view.z < 0.4);
      document.querySelector('.canvas-tools .zoom').textContent = percent.format(view.z);
      beside();
      later();
    });
  }

  // `to` times the size of the canvas, with the point (x, y) of the surface where it is.
  function zoom(to, x = surface.clientWidth / 2, y = surface.clientHeight / 2) {
    const z = between(0.01, to, 4);
    view.x = x - (x - view.x) * z / view.z;
    view.y = y - (y - view.y) * z / view.z;
    view.z = z;
    show();
  }

  function see(which, most = 1) {
    if (!which.length) return;
    const edge = (side) => which.map(({ at }) => side(at));
    const left = Math.min(...edge((at) => at.x)), top = Math.min(...edge((at) => at.y));
    const width = Math.max(...edge((at) => at.x + at.width)) - left;
    const height = Math.max(...edge((at) => at.y + at.height)) - top;
    // Above each is its title, and below them the buttons.
    const [w, h] = [surface.clientWidth, surface.clientHeight];
    const side = Math.min(32, w / 20);
    view.z = between(0.01, Math.min((w - 2 * side) / width, (h - 104) / height), most);
    view.x = (w - width * view.z) / 2 - left * view.z;
    view.y = 44 + (h - 104 - height * view.z) / 2 - top * view.z;
    show();
  }

  // ---- The frames that run ----

  const onScreen = ({ at }) => ({
    left: at.x * view.z + view.x, top: at.y * view.z + view.y, width: at.width * view.z, height: at.height * view.z,
  });

  let soon;
  const later = () => { soon ??= setTimeout(() => { soon = undefined; tend(); }, 120); };

  // Runs what is near the view, and lets go of the rest.
  function tend() {
    if (!surface) return;
    const [w, h] = [surface.clientWidth, surface.clientHeight];
    const near = [];
    for (const frame of frames.values()) {
      const { left, top, width, height } = onScreen(frame);
      const away = Math.max(-left - width, left - w, (-top - height) * w / h, (top - h) * w / h);
      // No room for its buttons.
      frame.box.classList.toggle('small', (width < 170 || view.z < 0.2) && frame !== used);
      const far = Math.hypot(left + width / 2 - w / 2, top + height / 2 - h / 2);
      if (frame === used || frame === held?.frame) near.unshift([frame, -1]);
      else if (away < w / 2 && width >= LEGIBLE && !(frame.taken > 1)) near.push([frame, Math.max(away, 0) * 9 + far]);
    }
    near.sort((a, b) => a[1] - b[1]);
    const chosen = new Set(near.slice(0, most).map(([frame]) => frame));
    for (const frame of frames.values()) if (frame.iframe && !chosen.has(frame)) stop(frame);
    for (const frame of chosen) {
      if (loading >= AT_ONCE) break;
      if (!frame.iframe) run(frame);
    }
  }

  // Some browsers run them in the same process as our page. Where they hold it up, fewer run.
  let last = performance.now(), slow = 0;
  setInterval(() => {
    const late = performance.now() - last - 500;
    last += late + 500;
    // Once may be a tab that was hidden, or a computer that slept.
    slow = document.hidden || late < 150 ? 0 : slow + 1;
    if (slow < 2 || most < 4) return;
    most = Math.ceil(most / 2);
    later();
  }, 500);

  function stop(frame) {
    const { iframe } = frame;
    frame.iframe = undefined;
    frame.loads = false;
    drop(iframe);
  }

  // One taken out while loading never says so: its place is freed here.
  function drop(iframe) {
    iframe?.remove();
    iframe?.over?.();
  }

  function run(frame) {
    if (!frame.address) return;
    const old = frame.iframe;
    const iframe = document.createElement('iframe');
    // The same as in ui/canvas.rs, where a page has it from the start.
    iframe.sandbox = 'allow-scripts';
    iframe.title = frame.title;
    iframe.src = frame.address;
    prepare(frame, iframe);
    let done = () => {
      done = () => {};
      loading--;
      later();
      drop(old);
      if (frame.iframe !== iframe) return;
      if (frame === used) {
        // The document that had the focus is gone. It is not given twice to what has it already.
        iframe.blur();
        iframe.focus({ preventScroll: true });
      }
      setTimeout(() => { frame.loads = false; });
    };
    loading++;
    frame.loads = true;
    iframe.over = () => done();
    iframe.addEventListener('load', () => done());
    // One that never ends to load does not keep the others from it.
    setTimeout(() => done(), 3000);
    // Under the version that it takes the place of, until there is something to see.
    frame.body.prepend(iframe);
  }

  function prepare(frame, iframe) {
    frame.iframe = iframe;
    rest(frame);
  }

  // Out of reach of the keyboard, as canvas.css keeps it from the mouse, until somebody uses it. Not `inert`: Firefox then
  // does not say which one took the focus.
  function rest(frame) {
    const resting = frame !== used || shut();
    frame.iframe.tabIndex = resting ? -1 : 0;
    frame.iframe.ariaHidden = resting;
  }

  // ---- Using one ----

  function use(frame, fill) {
    aim();
    close();
    if (used && used !== frame) leave();
    used = frame;
    frame.taken = 0;
    frame.box.classList.remove('stopped', 'small');
    if (!frame.iframe) run(frame);
    if (!frame.iframe) return void (used = undefined);
    frame.box.classList.add('used');
    if (fill && !frame.box.popover) {
      // The top layer is outside of the surface, and the frame gets there without being moved in the page.
      frame.box.popover = 'manual';
      frame.box.showPopover();
      fit(frame);
    } else if (!frame.box.popover && surface && view.z < 0.5) see([frame]);
    rest(frame);
    frame.iframe.focus({ preventScroll: true });
    tell(frame.box.querySelector('.frame-using').textContent);
  }

  function leave() {
    const frame = used;
    if (!frame) return;
    used = undefined;
    frame.box.classList.remove('used');
    if (frame.box.popover) {
      frame.box.hidePopover();
      frame.box.popover = null;
      fit(frame);
    }
    if (frame.iframe) rest(frame);
    tell('');
    // What was published meanwhile.
    follow();
    const now = document.activeElement;
    // Its button to go back is not there any more.
    if (now === document.body || now?.localName === 'iframe' || !now?.checkVisibility()) act(frame, 'use')?.focus({ preventScroll: true });
  }

  // The keyboard comes back to our page: by Esc, which the guard of a frame gives back (assets/canvas/guard.js), by the
  // mouse or by Tab. What is above the frame is its own: its buttons would be gone before the click. Around one that fills
  // the window there is nothing else to go to.
  let pressed;
  addEventListener('pointerdown', ({ target }) => { pressed = target; }, true);
  for (const type of ['pointerup', 'pointercancel']) addEventListener(type, () => { pressed = undefined; }, true);
  addEventListener('focus', () => {
    // It lets go of it by itself, when the document comes.
    if (used?.loads || shut()) return;
    if (!used || used.box.contains(pressed)) return;
    const now = document.activeElement;
    if (!used.box.popover || now === used.iframe || !used.box.contains(now)) leave();
  });

  // A frame that nobody uses can take the keyboard all the same, and with it what is being typed. It goes back at once, and
  // who does it again does not run any more.
  let ours;
  addEventListener('focusin', ({ target }) => { if (target.localName !== 'iframe') ours = target; });
  addEventListener('blur', () => setTimeout(() => {
    const thief = document.activeElement;
    const frame = [...frames.values()].find(({ iframe }) => iframe && iframe === thief);
    if (!frame || frame === used && !shut()) return;
    frame.taken = (frame.taken ?? 0) + 1;
    if (frame.taken > 1) {
      stop(frame);
      frame.box.classList.add('stopped');
    }
    thief.blur();
    focus();
    ours?.focus({ preventScroll: true });
  }));

  // ---- Where they are ----

  const SIDES = ['x', 'y', 'width', 'height'];

  function put(frame, at) {
    frame.at = at;
    if (!surface) return fit(frame);
    const { style } = frame.box;
    style.width = `${at.width}px`;
    style.height = `${at.height}px`;
    style.translate = `${at.x}px ${at.y}px`;
  }

  // On a page of its own, and in all of the window, a frame has the size that it has on the canvas, and is drawn larger or
  // smaller. If it were laid out again for the room that there is, its pins would be on something else. It is never so small
  // that a page made for a computer cannot be read on a phone: then it scrolls.
  function fit(frame) {
    const { box, body, at: { width, height } } = frame;
    const fills = !!box.popover;
    if (!fills && surface) {
      frame.tall = undefined;
    } else {
      const room = [box.clientWidth, fills ? box.clientHeight - box.firstElementChild.offsetHeight : Infinity];
      const z = between(0.6, Math.min(room[0] / width, room[1] / height), fills ? 2 : 1);
      const [w, h] = frame.drawn = [width * z, height * z];
      const spare = (axis) => (fills ? Math.max(0, (room[axis] - frame.drawn[axis]) / 2) : 0);
      for (const [name, value] of Object.entries({ w: width, h: height, left: spare(0), top: spare(1), 'drawn-w': w, 'drawn-h': h })) {
        box.style.setProperty(`--${name}`, `${value}px`);
      }
      box.style.setProperty('--fit', z);
      // Not for a part of a pixel.
      body.classList.toggle('larger', w > room[0] + 1 || h > room[1] + 1);
      frame.tall = h;
    }
    for (const pin of frame.marks.querySelectorAll('.pin')) lean(frame, pin);
    beside();
  }

  // Moved by (x, y) pixels of the screen, or resized by them.
  function change({ frame, from, sizing }, x, y) {
    const by = (value) => Math.round(value / view.z);
    const size = (value) => between(40, value, 10000);
    const spot = (value) => between(-1e7, value, 1e7);
    put(frame, sizing
      ? { ...from, width: size(from.width + by(x)), height: size(from.height + by(y)) }
      : { ...from, x: spot(from.x + by(x)), y: spot(from.y + by(y)) });
  }

  const listed = ({ item }) => Object.fromEntries(SIDES.map((side) => [side, +item.dataset[side]]));

  async function save(frame) {
    const { at } = frame;
    frame.saving = undefined;
    if (SIDES.every((side) => at[side] === listed(frame)[side])) return;
    const form = new URLSearchParams(new FormData(place));
    for (const side of SIDES) form.set(side, at[side]);
    let why = '';
    frame.saving = at;
    try {
      const answer = await fetch(frame.item.dataset.place, { method: 'POST', body: form, signal: AbortSignal.timeout(20000) });
      if (answer.redirected) return location.reload();
      if (!answer.ok) why = await answer.json();
    } catch {
      why = place.dataset.failed;
    }
    // Moved again meanwhile: that is on its way too.
    if (frame.saving !== at) return;
    frame.saving = undefined;
    if (why) put(frame, listed(frame));
    else for (const side of SIDES) frame.item.dataset[side] = at[side];
    say(why);
  }

  let quiet;
  function say(text) {
    const said = document.querySelector('.canvas-said');
    said.textContent = text;
    said.hidden = !text;
    if (text) tell(text);
    clearTimeout(quiet);
    quiet = setTimeout(() => { said.hidden = true; }, 8000);
  }

  // ---- Comments ----

  // What is said on a frame is over it, in our own page: pins, and a panel with what one of them says. Where a new one goes is
  // read of the layer that has the pins. That is above the frame while somebody chooses, so a frame gets nothing of the click.
  const talk = document.getElementById('canvas:talk');
  const panel = talk.lastElementChild;
  const hint = document.getElementById('canvas:hint');
  const blank = document.getElementById('canvas:new')?.content; // only for who may comment
  const cross = blank?.querySelector('.cross').cloneNode();
  const author = blank?.querySelector('[name="author"]').value;
  const own = document.querySelector('.thread-view'); // what the page of a comment has
  const narrow = matchMedia('(max-width: 640px)'); // there, canvas.css has the panel at the bottom
  let aiming; // the frame with the cross, while a click on any of them places a comment
  let shown; // in the panel: its frame, and the id of a comment or, of a new one, its place
  let turn = 0;

  // A frame that fills the window stays so, and gets no click and no key until this is over.
  const shut = () => !!(aiming || shown);
  function settle() {
    document.body.classList.toggle('aiming', !!aiming);
    document.body.classList.toggle('shut', shut());
    if (shut() && !used?.box.popover) leave();
    if (used?.iframe) rest(used);
  }

  // What is not sent yet stays in this browser, in the way and by the names of `drafts` in live.js, which clears them at a
  // logout. Of a new one, the first line is its place. It has an address of its own, since one about all of the frame may be begun too.
  const kept = new Map(); // for a browser that stores nothing
  function keep(name, text) {
    kept.set(name, text);
    try {
      if (text) localStorage[name] = text;
      else delete localStorage[name];
    } catch {}
  }
  function recall(name) {
    try { return localStorage[name] ?? ''; } catch { return kept.get(name) ?? ''; }
  }
  const nameOf = (form) => `draft:${author}:${form.getAttribute('action').split('?')[0]}`;
  const newOn = (frame) => `draft:${author}:${frame.page}/comments/at`;
  const begun = (frame) => {
    const [place, ...text] = blank ? recall(newOn(frame)).split('\n') : [''];
    return [place, text.join('\n').replace('\0', '')];
  };

  function spot(node, x, y) {
    node.style.left = `${x * 100}%`;
    node.style.top = `${y * 100}%`;
    // It leans to the middle, so that nothing of it is outside of the frame, over or under another one.
    node.classList.toggle('back', x > 0.5);
  }

  // Where what is outside of the frame is cut off, a pin near the top hangs from its point.
  function lean(frame, pin) {
    pin.classList.toggle('under', parseFloat(pin.style.top) / 100 * frame.tall < 40);
  }

  // Where somebody began to write.
  function mine(frame) {
    const place = shown?.frame === frame && shown.place || begun(frame)[0];
    if (!frame.mine && !place) return;
    frame.mine ??= frame.marks.appendChild(blank.querySelector('.mine').cloneNode(true));
    frame.mine.hidden = !place;
    const at = new URLSearchParams(place);
    spot(frame.mine, at.get('x'), at.get('y'));
    lean(frame, frame.mine);
  }

  const pinOf = ({ frame, id }) => (id ? frame.marks.querySelector(`[data-comment="${id}"]`) : frame.mine);

  function current() {
    const id = shown?.id ?? own?.dataset.comment;
    for (const pin of document.querySelectorAll('.frame-marks [data-comment]')) pin.classList.toggle('now', pin.dataset.comment === id);
    const newer = panel.querySelector('.newer');
    if (newer) newer.hidden = new URLSearchParams(shown.place).get('version') === shown.frame.version;
    beside();
  }

  // The panel goes along with its pin.
  function beside() {
    const node = shown && [pinOf(shown), shown.by, shown.frame.box].find((node) => node?.isConnected && node.checkVisibility());
    if (!node) return;
    const { left, right, top } = node.getBoundingClientRect();
    const [w, h, all] = [talk.offsetWidth, talk.offsetHeight, document.documentElement.clientWidth];
    const x = right + 8 + w < all ? right + 8 : left - 8 - w;
    talk.style.translate = `${between(8, x, all - w - 8)}px ${between(8, top, innerHeight - h - 8)}px`;
  }

  function present(next, view) {
    const before = shown;
    shown = next;
    panel.replaceChildren(view);
    if (before) mine(before.frame);
    mine(next.frame);
    settle();
    talk.togglePopover(true);
    current();
    // Its pin, out from under the panel.
    const pin = pinOf(next);
    if (!pin) return;
    if (surface && !used) return bring(pin);
    pin.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' });
    if (!used && narrow.matches) scrollBy({ top: Math.max(0, pin.getBoundingClientRect().bottom + 16 - talk.getBoundingClientRect().top), behavior: 'instant' });
  }

  // Whatever was asked for does not open any more. Says whether there was something to close.
  function close() {
    turn++;
    if (!shown) return false;
    const { frame, by } = shown;
    const pin = pinOf(shown);
    shown = undefined;
    talk.togglePopover(false);
    panel.replaceChildren();
    mine(frame);
    settle();
    current();
    [pin, by, aiming && cross, act(frame, 'comment'), act(frame, 'use')]
      .find((node) => node?.isConnected && node.checkVisibility())?.focus({ preventScroll: true });
    return true;
  }

  // A new one, at a place of the frame or where it was begun. What was written goes along.
  function write(frame, place = begun(frame)[0]) {
    // On its way, it is not begun again somewhere else.
    if (panel.querySelector('form')?.sent) return;
    turn++;
    const view = blank.querySelector('.thread-view').cloneNode(true);
    const form = view.querySelector('form');
    const field = form.elements.body;
    form.setAttribute('action', `${frame.page}/comments/at?${place}`);
    form.dataset.edited = place;
    field.value = begun(frame)[1];
    const save = () => keep(newOn(frame), field.value.trim() && `${place}\n${field.value}`);
    save();
    field.addEventListener('input', save);
    present({ frame, place }, view);
    field.focus({ preventScroll: true });
  }

  // A comment as its own page has it, or what corrects one. That page opens if there is nothing to show of it.
  const { src } = document.currentScript;
  async function look(href, frame, by) {
    const mark = ++turn;
    let view;
    try {
      const answer = await fetch(href, { headers: { 'X-Page-Language': lang }, signal: AbortSignal.timeout(20000) });
      if (answer.ok) view = new DOMParser().parseFromString(await answer.text(), 'text/html').querySelector('.thread-view');
    } catch {}
    if (mark !== turn) return;
    if (!view) return void (location = href);
    const form = view.querySelector('.comment-form');
    if (form) {
      const { body: field } = form.elements;
      // It begins with the version of the comment that it corrects.
      const head = `${form.dataset.edited ?? ''}\n`;
      const before = recall(nameOf(form));
      if (before.startsWith(head)) field.value = before.slice(head.length).replace('\0', '');
      field.addEventListener('input', () => keep(nameOf(form), field.value.trim() && head + field.value));
      form.querySelector('a')?.addEventListener('click', () => keep(nameOf(form), ''));
    }
    present({ frame, id: view.dataset.comment, by }, view);
    if (view.querySelector('.diagram')) import(src.replace('canvas.js', 'draw.js')).then((drawing) => drawing.default());
    const { hash } = new URL(href, location);
    if (hash) panel.querySelector(`[id="${hash.slice(1)}"]`)?.scrollIntoView({ block: 'nearest' });
    (view.querySelector('[autofocus]') ?? view).focus({ preventScroll: true });
  }

  async function send(form) {
    if (form.sent) return;
    form.sent = true;
    const { frame, place, by } = shown;
    const field = form.elements.body;
    const name = nameOf(form);
    if (field) field.readOnly = true;
    let answer, said;
    try {
      answer = await fetch(form.getAttribute('action'), {
        method: 'POST', body: new URLSearchParams(new FormData(form)), signal: AbortSignal.timeout(20000),
        headers: { Accept: 'application/json', 'X-Page-Language': lang },
      });
      said = await answer.json();
    } catch {}
    form.sent = false;
    if (field) field.readOnly = false;
    if (answer?.ok && !answer.redirected && said) {
      if (field) keep(name, '');
      mine(frame);
      if (form.isConnected) look(said, frame, by);
    } else if (!form.isConnected) return;
    else if (answer?.redirected || answer?.status === 401) {
      // The session ended. Sent as without this script, it goes through the login, and live.js knows it by its own name.
      if (field) keep(name, `${form.dataset.edited ?? ''}\n${field.value}\0`);
      form.submit();
    } else {
      const note = form.querySelector('.error') ?? document.createElement('p');
      note.className = 'error';
      note.textContent = typeof said === 'string' ? said : talk.dataset.failed;
      form.prepend(note);
      tell(note.textContent);
      field?.focus({ preventScroll: true });
    }
  }
  // Before live.js, which takes the second time that a form is sent for a mistake.
  addEventListener('submit', (event) => {
    if (!talk.contains(event.target)) return;
    event.preventDefault();
    event.stopPropagation();
    send(event.target);
  }, true);

  // Clicks place comments, on any frame. The keyboard has a cross for it, on `frame`. Without one, that is over.
  function aim(frame) {
    if (!blank || !frame && !aiming) return;
    aiming = frame;
    hint.togglePopover(!!frame);
    document.querySelector('.canvas-tools [data-act="comment"]')?.setAttribute('aria-pressed', !!frame);
    settle();
    tell(frame ? hint.firstElementChild.textContent : '');
    if (!frame) {
      const focused = document.activeElement === cross || !document.activeElement?.checkVisibility();
      const before = of(cross);
      cross.remove();
      if (focused) (before && act(before, 'comment')?.checkVisibility() ? act(before, 'comment') : surface)?.focus({ preventScroll: true });
      return;
    }
    cross.ariaLabel = cross.dataset.name.replace('$title', () => frame.title);
    frame.marks.append(cross);
    const { left, top, width, height } = frame.marks.getBoundingClientRect();
    point((innerWidth / 2 - left) / width, (innerHeight / 2 - top) / height);
    if (surface && !used) bring(cross);
    cross.focus({ preventScroll: true });
  }

  let aimed; // where the cross is
  function point(x, y) {
    aimed = [between(0, x, 1), between(0, y, 1)];
    spot(cross, ...aimed);
  }

  const nearest = () => used ?? [...frames.values()].map((frame) => {
    const { left, top, right, bottom } = frame.marks.getBoundingClientRect();
    const [x, y] = [innerWidth / 2, innerHeight / 2];
    return [frame, Math.hypot(Math.max(left - x, x - right, 0), Math.max(top - y, y - bottom, 0))];
  }).sort((a, b) => a[1] - b[1])[0]?.[0];

  // A click on what is said, or on where something may be. False if it is about something else.
  function talked(event, frame) {
    const { target } = event;
    const link = target.closest('a');
    const inside = talk.contains(link);
    if (link && (link.dataset.comment || inside && link.href.startsWith(`${location.origin}${shown.frame.page}/comments/`))) {
      // In another tab, it is a link.
      if (event.ctrlKey || event.metaKey || event.shiftKey) return true;
      event.preventDefault();
      if (own && link.dataset.comment === own.dataset.comment) {
        leave();
        own.scrollIntoView({ block: 'nearest' });
        own.focus({ preventScroll: true });
      } else look(link.href, frame ?? shown?.frame ?? nearest(), inside ? shown.by : link);
    } else if (target.closest('.mine')) write(frame);
    else if (aiming && target.closest('.frame-marks')) {
      const { left, top, width, height } = frame.marks.getBoundingClientRect();
      // Enter on the cross is a click without a place.
      if (event.detail) point((event.clientX - left) / width, (event.clientY - top) / height);
      const [x, y] = aimed.map((part) => +part.toFixed(4));
      write(frame, `version=${frame.version}&x=${x}&y=${y}`);
    } else return false;
    return true;
  }

  // The window gets another size, or a phone is turned.
  addEventListener('resize', () => { if (used?.box.popover) fit(used); });
  for (const type of ['scroll', 'resize']) addEventListener(type, beside, { capture: true, passive: true });
  new ResizeObserver(beside).observe(talk);

  // ---- Following the list ----

  const MARKS = '<div class="frame-marks"><span class="pins"></span></div>';

  function add(item) {
    const box = document.createElement('article');
    box.className = 'frame';
    box.innerHTML = `<div class="frame-bar"></div><div class="frame-body">${MARKS}</div>`;
    world.append(box);
    const body = box.lastChild;
    const frame = { box, body, marks: body.lastChild };
    frames.set(item.dataset.frame, frame);
    return frame;
  }

  function follow() {
    const there = new Set();
    for (const item of document.querySelectorAll('.frame-list > li')) {
      const { frame: id, document: address } = item.dataset;
      const frame = frames.get(id) ?? (surface && add(item));
      if (!frame) continue;
      there.add(frame);
      frame.item = item;
      const pins = item.lastElementChild;
      if (frame.pins !== pins.innerHTML) {
        frame.pins = pins.innerHTML;
        const [holder] = frame.marks.children;
        const focused = holder.contains(document.activeElement) && document.activeElement.dataset.comment;
        holder.innerHTML = frame.pins;
        for (const pin of holder.children) {
          spot(pin, pin.dataset.x, pin.dataset.y);
          lean(frame, pin);
        }
        if (focused) (holder.querySelector(`[data-comment="${focused}"]`) ?? act(frame, 'use'))?.focus({ preventScroll: true });
      }
      if (!frame.page) {
        frame.page = item.querySelector('.frame-title').getAttribute('href');
        mine(frame);
      }
      // What somebody has in their hands stays as it is until they let go of it.
      if (frame === used || frame === held?.frame) continue;
      if (!frame.saving) put(frame, listed(frame));
      const bar = item.innerHTML.replace(pins.outerHTML, '');
      if (frame.bar !== bar) {
        frame.bar = bar;
        const focused = frame.box.contains(document.activeElement) && document.activeElement.dataset.act;
        const [above] = frame.box.children;
        above.innerHTML = bar;
        // This one is at the corner.
        frame.box.querySelector(':scope > button')?.remove();
        frame.box.append(...above.querySelectorAll('[data-act="size"]'));
        frame.title = item.querySelector('.frame-title').textContent;
        if (focused) act(frame, focused)?.focus({ preventScroll: true });
      }
      if (frame.address !== address) {
        frame.address = address;
        frame.version = item.dataset.version;
        // Of the page's own form, while nothing is written in it.
        const form = document.querySelector('#comments .comment-form');
        if (form && !form.elements.body.value) form.setAttribute('action', form.getAttribute('action').replace(/\d+$/, frame.version));
        if (frame.iframe) run(frame);
      }
    }
    current();
    if (!surface) return;
    for (const [id, frame] of frames) {
      if (there.has(frame) || frame === used || frame === held?.frame) continue;
      if (frame === aiming) aim();
      if (frame.iframe) stop(frame);
      frame.box.remove();
      frames.delete(id);
    }
    later();
  }

  // ---- The mouse, fingers and the keyboard ----

  const buttons = {
    in: () => zoom(view.z * 1.25),
    out: () => zoom(view.z / 1.25),
    full: () => zoom(1),
    all: () => see([...frames.values()]),
    comment: () => aim(aiming ? undefined : nearest()),
    stop: () => aim(),
    close,
    resolved: () => {
      const on = document.body.classList.toggle('resolved-too');
      document.querySelector('[data-act="resolved"]').setAttribute('aria-pressed', on);
    },
  };
  const keys = { '+': 'in', '=': 'in', '-': 'out', 0: 'all', 1: 'full' };
  const ARROWS = { ArrowLeft: [-1, 0], ArrowRight: [1, 0], ArrowUp: [0, -1], ArrowDown: [0, 1] };

  const of = (node) => [...frames.values()].find(({ box }) => box.contains(node));

  let moved; // a click that ends a move is none
  document.addEventListener('click', (event) => {
    const { target } = event;
    if (moved) {
      moved = false;
      event.preventDefault();
      // The keyboard goes back to where it was.
      used?.iframe?.focus({ preventScroll: true });
      return;
    }
    const name = target.closest('[data-act]')?.dataset.act;
    const frame = of(target);
    if (talked(event, frame)) return;
    if (!frame) return buttons[name]?.();
    if (name === 'use' || name === 'fill') use(frame, name === 'fill');
    else if (name === 'back') leave();
    else if (name === 'comment') aim(frame === aiming ? undefined : frame);
    else if (target.closest('.frame-body')) use(frame);
    else if (frame === used && !name && !shut()) frame.iframe?.focus({ preventScroll: true });
  });

  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      // It is of a way to type, or of an image that was opened.
      if (event.isComposing || document.querySelector('dialog[open]')) return;
      if (held) letGo(true);
      else if (!close()) aiming ? aim() : leave();
    }
    if (event.ctrlKey || event.metaKey || event.altKey) return;
    const arrow = ARROWS[event.key];
    if (arrow && event.target === cross) {
      const { width, height } = cross.parentNode.getBoundingClientRect();
      const step = event.shiftKey ? 50 : 10;
      point(aimed[0] + arrow[0] * step / width, aimed[1] + arrow[1] * step / height);
      if (surface && !used) bring(cross);
      tell(cross.dataset.at.replace('$x', percent.format(aimed[0])).replace('$y', percent.format(aimed[1])));
      return event.preventDefault();
    }
    // By where the key is, on a keyboard without a Latin c.
    const c = /^c$/i.test(event.key) || event.key > '~' && event.code === 'KeyC';
    if (c && !event.repeat && (event.target === document.body || event.target.closest('.canvas, .frame'))) {
      aim(aiming ? undefined : of(event.target) ?? nearest());
      return event.preventDefault();
    }
    if (!surface?.contains(event.target) || used?.box.popover) return;
    const name = event.target.dataset.act;
    if (keys[event.key]) buttons[keys[event.key]]();
    else if (arrow && (name === 'move' || name === 'size')) {
      const frame = of(event.target);
      const step = event.shiftKey ? 50 : 10;
      change({ frame, from: frame.at, sizing: name === 'size' }, arrow[0] * step, arrow[1] * step);
      reveal(frame);
      clearTimeout(frame.timer);
      // Meanwhile, nothing puts it back.
      frame.saving = frame.at;
      frame.timer = setTimeout(() => save(frame), 500);
    } else if (arrow && event.target === surface) {
      view.x -= arrow[0] * 80;
      view.y -= arrow[1] * 80;
      show();
    } else return;
    event.preventDefault();
  });

  // What the keyboard is at has to be seen.
  function reveal(frame) {
    const { left, top, width } = onScreen(frame);
    const [w, h] = [surface.clientWidth, surface.clientHeight];
    if (width >= 160 && left < w - 60 && left + width > 60 && top > 30 && top < h - 30) return;
    if (width < 160) return see([frame]);
    view.x += (w - width) / 2 - left;
    view.y += 60 - top;
    show();
  }

  // Moves the view no more than it takes to have something of a frame in it, and under nothing.
  function bring(node) {
    const { left, right, top, bottom } = node.getBoundingClientRect();
    const all = surface.getBoundingClientRect();
    const floor = shown && narrow.matches ? talk.getBoundingClientRect().top : all.bottom;
    const by = (from, to, least, most) => (from < least + 16 ? least + 16 - from : Math.min(most - 16 - to, 0));
    view.x += by(left, right, all.left, all.right);
    view.y += by(top, bottom, all.top, floor);
    show();
  }

  function letGo(back) {
    const { frame, from } = held;
    held = undefined;
    surface.classList.remove('busy');
    if (!frame) return;
    if (back) put(frame, from);
    else save(frame);
    follow();
  }

  if (surface) {
    const fingers = new Map(); // that are down: pointer -> [x, y] on the surface
    const spot = ({ clientX, clientY }) => {
      const { left, top } = surface.getBoundingClientRect();
      return [clientX - left, clientY - top];
    };
    surface.addEventListener('pointerdown', (event) => {
      if (event.button > 1) return;
      moved = false;
      if (used?.box.popover) return;
      // One that was let go of where nobody saw it.
      if (event.isPrimary) fingers.clear();
      fingers.set(event.pointerId, spot(event));
      if (fingers.size > 1) return held?.frame && letGo(true);
      const { target } = event;
      const frame = of(target);
      if (used && frame !== used) leave();
      const sizing = !!target.closest('[data-act="size"]');
      const moves = frame && !frame.box.popover && (sizing || target.closest('.frame-bar') && act(frame, 'move'));
      held = { frame: moves ? frame : undefined, from: frame?.at, sizing, start: spot(event), x: view.x, y: view.y };
    });
    surface.addEventListener('pointermove', (event) => {
      const before = fingers.get(event.pointerId);
      if (!before) return;
      const now = spot(event);
      const other = [...fingers].find(([id]) => id !== event.pointerId)?.[1];
      fingers.set(event.pointerId, now);
      if (other) {
        // Two fingers: what is between them stays there.
        const apart = (at) => Math.hypot(at[0] - other[0], at[1] - other[1]);
        const middle = (axis) => (now[axis] + other[axis]) / 2;
        view.x += (now[0] - before[0]) / 2;
        view.y += (now[1] - before[1]) / 2;
        moved = true;
        return zoom(view.z * apart(now) / Math.max(apart(before), 1), middle(0), middle(1));
      }
      if (!held) return;
      const [x, y] = [now[0] - held.start[0], now[1] - held.start[1]];
      if (!moved && Math.hypot(x, y) < 4) return;
      if (!moved) {
        moved = true;
        surface.classList.add('busy');
        surface.setPointerCapture(event.pointerId);
      }
      if (held.frame) return change(held, x, y);
      view.x = held.x + x;
      view.y = held.y + y;
      show();
    });
    for (const type of ['pointerup', 'pointercancel']) {
      surface.addEventListener(type, (event) => {
        fingers.delete(event.pointerId);
        if (!fingers.size) surface.classList.remove('busy');
        if (held && !fingers.size) letGo(type === 'pointercancel' || !moved);
        // The one that stays does not go on from where the two were.
        held = undefined;
        if (moved) setTimeout(() => { moved = false; });
      });
    }
    // A link would be dragged itself.
    surface.addEventListener('dragstart', (event) => event.preventDefault());
    surface.addEventListener('wheel', (event) => {
      // What fills the window scrolls by itself.
      if (used?.box.popover) return;
      event.preventDefault();
      const line = event.deltaMode ? 24 : 1;
      const [x, y] = [event.deltaX * line, event.deltaY * line];
      if (event.shiftKey || Math.abs(x) > Math.abs(y)) {
        view.x -= x || y;
        return show();
      }
      // A trackpad's pinch comes as the wheel with Ctrl, in small steps.
      zoom(view.z * Math.exp(-between(-100, y, 100) * (event.ctrlKey ? 0.01 : 0.002)), ...spot(event));
    }, { passive: false });
    surface.addEventListener('focusin', ({ target }) => {
      const frame = of(target);
      if (!frame || frame === used || !target.matches(':focus-visible')) return;
      if (frame.marks.contains(target)) bring(target);
      else reveal(frame);
    });
    new ResizeObserver(later).observe(surface);
  }

  // ---- To begin ----

  if (alone) {
    const { alone: id, document: address, version, width, height } = alone.dataset;
    const body = alone.lastElementChild;
    body.insertAdjacentHTML('beforeend', MARKS);
    const at = { width: +width, height: +height };
    const frame = { box: alone, body, marks: body.lastChild, at, address, version, title: body.firstElementChild.title };
    frames.set(id, frame);
    prepare(frame, body.firstElementChild);
    new ResizeObserver(() => fit(frame)).observe(alone);
  }
  const list = document.querySelector('.frame-list')?.closest('[data-live]');
  if (list) new MutationObserver(follow).observe(list, { childList: true });
  follow();
  if (surface) {
    // A link from the page of a frame.
    const go = () => {
      const frame = frames.get(location.hash.replace('#frame-', ''));
      if (frame) see([frame]);
      return frame;
    };
    addEventListener('hashchange', go);
    go() || buttons.all();
  }
})();
