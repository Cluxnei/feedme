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
const pictures = new WeakMap(); // window of a frame -> what it shows
addEventListener('message', ({ source, data }) => {
  if (source === painter?.contentWindow) waiting.get(data?.id)?.(data);
  else if (pictures.has(source)) source.postMessage(pictures.get(source), '*');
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
const seen = new Set(); // whose text was closed once: after that it is as it was left

const picture = ({ svg }) => {
  const made = frame('picture.html');
  const show = { svg, background: dark() ? 'dark' : 'light' };
  // Its window only exists once it is in the page.
  queueMicrotask(() => pictures.set(made.contentWindow, show));
  return made;
};

function show(figure, drawing) {
  figure.querySelectorAll('.drawing, .larger, .failed').forEach((old) => old.remove());
  const details = figure.querySelector('details');
  const { failed, larger, name } = figure.dataset;
  if (drawing.error !== undefined) {
    const why = document.createElement('p');
    why.className = 'failed';
    why.textContent = drawing.error ? `${failed}: ${drawing.error}` : failed;
    figure.prepend(why);
    details.open = true;
    return;
  }
  const box = document.createElement('div');
  box.className = 'drawing';
  box.role = 'img';
  box.ariaLabel = name;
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
    again: () => document.getElementById(details.id)?.closest('.diagram').querySelector('.larger'),
  });
  button.onclick = box.onclick = open;
  figure.prepend(box, button);
  if (!seen.has(details.id)) details.open = false;
  seen.add(details.id);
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
        show(figure, drawing);
      }).catch(() => {});
    }
  }
}
// Puts new content in a region, with the drawings that it had: a frame that leaves the page loads again.
export function replace(region, content) {
  const old = [...region.childNodes];
  const drawn = [...region.querySelectorAll('.diagram[data-drawn]')].filter((figure) => figure.querySelector('.drawing'));
  region.append(content);
  for (const figure of region.moveBefore ? region.querySelectorAll('.diagram:not([data-drawn])') : []) {
    const text = figure.querySelector('pre').textContent;
    const at = drawn.findIndex((before) => before.querySelector('pre').textContent === text);
    if (at < 0) continue;
    const [before] = drawn.splice(at, 1);
    const box = before.querySelector('.drawing');
    const { scrollLeft: left, scrollTop: top } = box;
    const first = figure.firstChild;
    for (const part of [box, before.querySelector('.larger')]) figure.moveBefore(part, first);
    box.scrollTo({ left, top, behavior: 'instant' });
    figure.dataset.drawn = '';
  }
  for (const node of old) node.remove();
  draw();
  return true;
}

night.addEventListener('change', () => {
  document.querySelectorAll('.diagram').forEach((figure) => delete figure.dataset.drawn);
  draw();
});
