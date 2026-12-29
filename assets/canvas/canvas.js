// The surface of a canvas, and a frame on a page of its own (ui/canvas.rs). It takes the frames from the list that live.js
// keeps current, and changes only what is different there: a frame that is put in the page again starts again.
//
// What a frame runs is hostile, for all we know. Nothing here listens to a message, or reads anything of a frame.
(() => {
  const surface = document.querySelector('.surface');
  const world = surface?.firstElementChild;
  const place = document.getElementById('canvas:place');
  const { lang } = document.documentElement;

  let most = 24; // that run at a time: those nearest to the middle of the view
  const AT_ONCE = 4; // that load
  const LEGIBLE = 48; // pixels on the screen: a narrower one is not worth running

  const frames = new Map(); // id -> { box, body, item, at, address, iframe }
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
    frame.iframe.remove();
    frame.iframe = undefined;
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
      old?.remove();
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
    const resting = frame !== used;
    frame.iframe.tabIndex = resting ? -1 : 0;
    frame.iframe.ariaHidden = resting;
  }

  // ---- Using one ----

  function use(frame, fill) {
    if (used && used !== frame) leave();
    used = frame;
    frame.taken = 0;
    frame.box.classList.remove('stopped');
    if (!frame.iframe) run(frame);
    if (!frame.iframe) return void (used = undefined);
    frame.box.classList.add('used');
    if (fill && !frame.box.popover) {
      // The top layer is outside of the surface, and the frame gets there without being moved in the page.
      frame.box.popover = 'manual';
      frame.box.showPopover();
    } else if (!fill && surface && view.z < 0.5) see([frame]);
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
    if (used?.loads) return;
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
    if (!frame || frame === used) return;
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
    const { style } = frame.box;
    style.width = `${at.width}px`;
    style.height = `${at.height}px`;
    style.translate = `${at.x}px ${at.y}px`;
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

  // ---- Following the list ----

  function add(item) {
    const box = document.createElement('article');
    box.className = 'frame';
    box.innerHTML = '<div class="frame-bar"></div><div class="frame-body"></div>';
    world.append(box);
    const frame = { box, body: box.lastChild };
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
      // What somebody has in their hands stays as it is until they let go of it.
      if (frame === used || frame === held?.frame) continue;
      if (surface && !frame.saving) put(frame, listed(frame));
      const bar = item.innerHTML;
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
        if (frame.iframe) run(frame);
      }
    }
    if (!surface) return;
    for (const [id, frame] of frames) {
      if (there.has(frame) || frame === used || frame === held?.frame) continue;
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
    if (!frame) return buttons[name]?.();
    if (name === 'use' || name === 'fill') use(frame, name === 'fill');
    else if (name === 'back') leave();
    else if (target.closest('.frame-body')) use(frame);
    else if (frame === used && !name) frame.iframe?.focus({ preventScroll: true });
  });

  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      if (held) letGo(true);
      else leave();
    }
    if (!surface?.contains(event.target) || event.ctrlKey || event.metaKey || event.altKey || used?.box.popover) return;
    const arrow = ARROWS[event.key];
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
      if (frame && frame !== used && target.matches(':focus-visible')) reveal(frame);
    });
    new ResizeObserver(later).observe(surface);
  }

  // ---- To begin ----

  const alone = document.querySelector('.frame.alone');
  if (alone) {
    const { alone: id, document: address, width, height } = alone.dataset;
    const body = alone.lastElementChild;
    const frame = { box: alone, body, address, title: body.firstElementChild.title };
    frames.set(id, frame);
    prepare(frame, body.firstElementChild);
    // As it is on the canvas, but never so small that a page made for a computer cannot be read on a phone.
    new ResizeObserver(() => {
      const z = between(0.6, body.clientWidth / width, 1);
      alone.style.setProperty('--z', z);
      alone.style.setProperty('--height', `${height * z}px`);
    }).observe(body);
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
