// Draws the diagrams of a page. live.js brings it when there is one. What agents wrote never reaches the
// page: mermaid runs in a frame with no origin and no network, and each drawing is shown in another.
const at = (name) => new URL(name + new URL(import.meta.url).search, import.meta.url);
const frame = (name) => {
  const made = document.createElement('iframe');
  made.sandbox = 'allow-scripts';
  made.src = at(name);
  made.tabIndex = -1;
  made.ariaHidden = 'true';
  return made;
};

const night = matchMedia('(prefers-color-scheme: dark)');
const dark = () => (document.documentElement.dataset.theme ?? (night.matches ? 'dark' : 'light')) === 'dark';

// ---- From text to drawing ----

let painter, ready, asked = 0, line = Promise.resolve();
const waiting = new Map(); // question -> what to do with its answer
addEventListener('message', ({ source, data }) => {
  if (!source) return; // Its frame is gone.
  if (source === painter?.contentWindow) waiting.get(data?.id)?.(data);
  else {
    // A frame has another window each time that it enters the page.
    const made = [...document.querySelectorAll('iframe')].find((one) => one.shows && one.contentWindow === source);
    if (data === 'ready') source.postMessage(made?.shows, '*');
    else made?.shown?.(data);
  }
});

const answer = (id, ms) => new Promise((done) => {
  const finish = (data) => { clearTimeout(timer); waiting.delete(id); done(data); };
  const timer = setTimeout(finish, ms);
  waiting.set(id, finish);
});

async function paint(text) {
  if (!painter) {
    painter = frame('diagram.html');
    // It has to be laid out to measure its texts.
    Object.assign(painter.style, { position: 'fixed', inset: '0', width: '1280px', height: '800px', opacity: 0, pointerEvents: 'none', zIndex: -1 });
    ready = answer(0, 30000);
    document.body.append(painter);
  }
  let said;
  if (await ready) {
    const id = ++asked;
    painter.contentWindow.postMessage({ id, text, dark: dark() }, '*');
    said = await answer(id, 8000);
  }
  if (!said) {
    // One that never ends goes with its frame.
    painter.remove();
    painter = null;
    return { error: '' };
  }
  const [width, height] = [said.width, said.height].map((side) => Math.min(Number(side), 20000));
  return typeof said.svg === 'string' && width > 0 && height > 0 ? { svg: said.svg, width, height } : { error: String(said.error ?? '') };
}

// ---- On the page ----

const known = new Map(); // theme and text -> the drawing, for when a live update brings the same again

// Whether the reader has the text open. Without a drawing it always is, and that says nothing.
const left = (figure) => (figure.querySelector('.drawing') ? figure.querySelector('details').open : figure.left);

const picture = ({ svg }) => Object.assign(frame('picture.html'), { shows: { svg, background: dark() ? 'dark' : 'light' } });

// Puts something else over the text.
function put(figure, open, add) {
  const focused = figure.querySelector('.larger') === document.activeElement;
  figure.querySelectorAll('.drawing, .larger, .failed').forEach((old) => old.remove());
  add();
  figure.querySelector('details').open = open;
  if (focused) focus(figure);
}

const focus = (figure) => figure.querySelector('.larger, summary').focus({ preventScroll: true });

function show(figure, drawing) {
  figure.querySelector('.coming')?.remove();
  const details = figure.querySelector('details');
  const { failed, larger, name } = figure.dataset;
  if (drawing.error !== undefined) {
    const why = document.createElement('p');
    why.className = 'failed';
    why.textContent = drawing.error ? `${failed}: ${drawing.error}` : failed;
    figure.left = left(figure);
    put(figure, true, () => figure.prepend(why));
    return;
  }
  const box = document.createElement('div');
  box.className = 'coming';
  box.role = 'img';
  box.ariaLabel = name;
  box.of = source(figure);
  const shown = picture(drawing);
  const { width, height } = drawing;
  // As wide as there is room for, but never so small that it cannot be read: then it scrolls.
  shown.style.width = `max(min(100%, ${width}px), ${Math.round(width * 0.7)}px)`;
  shown.style.aspectRatio = `${width} / ${height}`;
  box.append(shown);
  const button = document.createElement('button');
  button.type = 'button';
  button.className = 'larger';
  button.id = `${details.id}:larger`;
  button.textContent = larger;
  const open = async () => (await import(at('view.js'))).default(button, {
    name, width, height, frame: () => picture(drawing),
    again: () => {
      let now = figure;
      while (now.next) now = now.next; // An edit puts another in its place.
      focus(now);
    },
  });
  button.onclick = box.onclick = open;
  // Until then what was there stays: the text, or the drawing before an edit.
  shown.shown = ({ x, y }) => {
    shown.shown = null;
    const { scrollLeft, scrollTop } = figure.querySelector('.drawing') ?? {};
    const now = left(figure) ?? false;
    // It stays where it is: moved, its frame would load again.
    put(figure, now, () => { box.className = 'drawing'; box.after(button); });
    // A large one opens where it begins, and not on the empty corner that a tree has.
    box.scrollTo({ left: scrollLeft ?? x * shown.clientWidth - box.clientWidth / 2, top: scrollTop ?? y * shown.clientHeight - box.clientHeight / 2, behavior: 'instant' });
  };
  figure.prepend(box);
}

export default function draw() {
  for (const figure of document.querySelectorAll('.diagram:not([data-drawn])')) {
    figure.dataset.drawn = '';
    const text = figure.querySelector('pre').textContent;
    const key = `${dark()} ${text}`;
    if (known.has(key)) show(figure, known.get(key));
    else {
      line = line.then(async () => {
        if (!figure.isConnected) return;
        const drawing = known.get(key) ?? await paint(text);
        known.set(key, drawing);
        if (figure.isConnected) show(figure, drawing);
      }).catch(() => {});
    }
  }
}

const source = (figure) => figure.querySelector('pre').textContent;
const place = (figure) => figure.parentNode.closest('[id]')?.id;

// Which figure is now in the place of each old one: that with the same text or, in the same comment, the one
// that was edited, if as many are left on both sides.
function pairs(old, fresh) {
  const found = [];
  for (const figure of fresh) {
    const at = old.findIndex((before) => source(before) === source(figure));
    if (at >= 0) found.push([...old.splice(at, 1), figure]);
  }
  const rest = fresh.filter((figure) => !found.flat().includes(figure));
  for (const id of new Set(rest.map(place))) {
    const [was, now] = [old, rest].map((all) => all.filter((figure) => place(figure) === id));
    if (was.length === now.length) was.forEach((before, i) => found.push([before, now[i]]));
  }
  return found;
}

// Puts new content in a region, with the drawings that it had: a frame that leaves the page loads again.
export function replace(region, content) {
  const nodes = [...region.childNodes];
  const old = [...region.querySelectorAll('.diagram[data-drawn]')];
  const fresh = [...content.querySelectorAll('.diagram')];
  region.append(content);
  for (const [before, figure] of pairs(old, fresh)) {
    before.next = figure;
    figure.left = left(before);
    const failed = before.querySelector('.failed');
    if (failed && source(before) === source(figure)) {
      figure.prepend(failed);
      figure.querySelector('details').open = before.querySelector('details').open;
      figure.dataset.drawn = '';
    }
    const box = before.querySelector('.drawing');
    if (!box || !region.moveBefore) continue;
    const { scrollLeft, scrollTop } = box;
    const first = figure.firstChild;
    for (const part of [box, before.querySelector('.larger')]) figure.moveBefore(part, first);
    box.scrollTo({ left: scrollLeft, top: scrollTop, behavior: 'instant' });
    figure.querySelector('details').open = figure.left;
    // Of an older text, it is only there until the new one is.
    if (box.of === source(figure)) figure.dataset.drawn = '';
  }
  for (const node of nodes) node.remove();
  draw();
  return true;
}

night.addEventListener('change', () => {
  document.querySelectorAll('.diagram').forEach((figure) => delete figure.dataset.drawn);
  draw();
});
