// The window that shows an image or a diagram larger. live.js brings it with the first one opened.
const at = (name) => new URL(name + new URL(import.meta.url).search, import.meta.url);

let making;
async function make() {
  const url = at('viewer.html');
  url.searchParams.set('lang', document.documentElement.lang);
  const style = document.createElement('link');
  style.rel = 'stylesheet';
  style.href = at('view.css');
  const styled = new Promise((done, failed) => { style.onload = done; style.onerror = failed; });
  document.head.append(style);
  const response = await fetch(url);
  if (!response.ok) throw new Error(response.status);
  const template = document.createElement('template');
  template.innerHTML = await response.text();
  await styled;
  const made = template.content.querySelector('dialog');
  document.body.append(made);
  prepare(made);
  return made;
}

// Where the picture is: how large each of its pixels, and how far its corner from the stage's.
let scale = 1, x = 0, y = 0, fitted = true, most = 1, scrolls = false;
let stage, image, level, picture;

// `picture` is a diagram: its size, and the frame that shows it in place of the image.
const size = () => (picture ? [picture.width, picture.height] : [image.naturalWidth || 300, image.naturalHeight || 150]);
const shown = () => picture?.shown ?? image;
const fit = () => {
  const [width, height] = size();
  return Math.min(stage.clientWidth / width, stage.clientHeight / height, most) || 1;
};

function place() {
  const [width, height] = size().map((side) => side * scale);
  // In the middle when it is smaller than the stage, and with no gap at an edge when it is larger.
  const keep = (value, side, room) => (side <= room ? (room - side) / 2 : Math.min(0, Math.max(room - side, value)));
  x = keep(x, width, stage.clientWidth);
  y = keep(y, height, stage.clientHeight);
  // Its size, not a scale: a diagram stays sharp.
  Object.assign(shown().style, { width: `${width}px`, height: `${height}px`, translate: `${x}px ${y}px` });
  stage.classList.toggle('larger', width > stage.clientWidth || height > stage.clientHeight);
  level.textContent = `${Math.round(scale * 100)}%`;
}

function zoom(to, px = stage.clientWidth / 2, py = stage.clientHeight / 2) {
  const whole = fit();
  const next = Math.min(Math.max(to, Math.min(whole, 1) / 2), Math.max(8, whole * 4));
  x = px - (px - x) * (next / scale);
  y = py - (py - y) * (next / scale);
  scale = next;
  fitted = false;
  place();
}

function whole() {
  scale = fit();
  fitted = true;
  place();
}

// A tall screenshot would be a thin strip: it opens as wide as it can be, at its top, and scrolls.
function start() {
  whole();
  const [width, height] = size();
  const wide = Math.min(stage.clientWidth / width, most);
  scrolls = height * scale >= stage.clientHeight - 1 && wide > scale * 1.6;
  if (!scrolls) return;
  scale = wide;
  fitted = false;
  y = 0;
  place();
}

function prepare(made) {
  stage = made.querySelector('.stage');
  image = stage.querySelector('img');
  level = made.querySelector('output');
  // What is in the dialog: the standard refuses a dialog itself.
  const full = () => (document.fullscreenElement ? document.exitFullscreen() : made.firstElementChild.requestFullscreen());
  const actions = { out: () => zoom(scale / 1.25), in: () => zoom(scale * 1.25), fit: whole, actual: () => zoom(1), full };
  if (!document.fullscreenEnabled) made.querySelector('[data-do="full"]').hidden = true;
  made.addEventListener('click', ({ target }) => actions[target.closest('[data-do]')?.dataset.do]?.());

  const step = 60;
  const move = (dx, dy) => { x += dx; y += dy; place(); };
  const keys = {
    '+': actions.in, '=': actions.in, '-': actions.out, _: actions.out, 0: whole, 1: actions.actual,
    ArrowLeft: () => move(step, 0), ArrowRight: () => move(-step, 0),
    ArrowUp: () => move(0, step), ArrowDown: () => move(0, -step),
  };
  made.addEventListener('keydown', (event) => {
    // One press, one step back: out of the full screen, and only the next one closes the window.
    if (event.key === 'Escape' && document.fullscreenElement) {
      event.preventDefault();
      return void document.exitFullscreen();
    }
    if (event.ctrlKey || event.metaKey || event.altKey || !Object.hasOwn(keys, event.key)) return;
    event.preventDefault();
    keys[event.key]();
  });

  const point = (event) => {
    const { left, top } = stage.getBoundingClientRect();
    return [event.clientX - left, event.clientY - top];
  };
  stage.addEventListener('wheel', (event) => {
    event.preventDefault();
    const lines = event.deltaMode ? 16 : 1;
    if (scrolls && !event.ctrlKey && !event.metaKey) return void move(-event.deltaX * lines, -event.deltaY * lines);
    // Two fingers on a trackpad come as a wheel with Ctrl, in small steps.
    zoom(scale * Math.exp(-event.deltaY * lines * (event.ctrlKey ? 0.01 : 0.002)), ...point(event));
  }, { passive: false });
  stage.addEventListener('dblclick', (event) => (fitted ? zoom(Math.max(1, scale * 2), ...point(event)) : whole()));

  const fingers = new Map();
  const middle = () => {
    const all = [...fingers.values()];
    const [mx, my] = [0, 1].map((axis) => all.reduce((sum, one) => sum + one[axis], 0) / all.length);
    return [mx, my, all.length > 1 ? Math.hypot(all[0][0] - all[1][0], all[0][1] - all[1][1]) : 0];
  };
  stage.addEventListener('pointerdown', (event) => {
    if (event.button) return;
    stage.setPointerCapture(event.pointerId);
    fingers.set(event.pointerId, point(event));
    stage.classList.add('held');
  });
  stage.addEventListener('pointermove', (event) => {
    if (!fingers.has(event.pointerId)) return;
    const [wasX, wasY, wasApart] = middle();
    fingers.set(event.pointerId, point(event));
    const [nowX, nowY, apart] = middle();
    x += nowX - wasX;
    y += nowY - wasY;
    if (wasApart && apart) zoom(scale * (apart / wasApart), nowX, nowY);
    else place();
  });
  for (const type of ['pointerup', 'pointercancel']) {
    stage.addEventListener(type, (event) => {
      fingers.delete(event.pointerId);
      if (!fingers.size) stage.classList.remove('held');
    });
  }
  new ResizeObserver(() => { if (made.open && (picture || image.naturalWidth)) (fitted ? whole : place)(); }).observe(stage);
}

export default async function open(link, diagram) {
  // Once for a page, unless it failed.
  making ??= make().catch((error) => { making = null; throw error; });
  const viewer = await making;
  if (viewer.open) return;
  const href = link.getAttribute('href');
  const line = link.closest('[data-live] [id]')?.id;
  const name = diagram?.name ?? link.dataset.image;
  most = diagram ? 2 : 1;
  viewer.querySelector('strong').textContent = image.alt = name;
  picture = diagram;
  image.hidden = viewer.querySelector('a').hidden = !!diagram;
  if (!diagram) {
    image.src = viewer.querySelector('a').href = href;
    image.onload = start;
  }
  viewer.showModal();
  if (diagram) {
    diagram.shown = diagram.frame();
    stage.append(diagram.shown);
    start();
  }
  viewer.onclose = () => {
    if (document.fullscreenElement) document.exitFullscreen();
    image.removeAttribute('src');
    picture?.shown.remove();
    picture = null;
    // The browser gives the focus back, unless a live update replaced the link meanwhile.
    // The same image may be in the list of files too: look where it was opened from.
    if (diagram && !link.isConnected) diagram.again();
    else if (!link.isConnected) {
      (document.getElementById(line) ?? document).querySelector(`a[data-image][href="${CSS.escape(href)}"]`)?.focus();
    }
  };
}
