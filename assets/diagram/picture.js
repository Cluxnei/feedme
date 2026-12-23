// Shows one drawing, in a frame that has no origin and no network. Nothing in it can be used: it is a picture.
addEventListener('message', ({ source, data: { svg, background } }) => {
  if (source !== parent) return;
  const drawn = new DOMParser().parseFromString(svg, 'text/html').querySelector('svg');
  for (const node of drawn.querySelectorAll('script, iframe, object, embed, meta, link, image, img')) node.remove();
  for (const node of drawn.querySelectorAll('*')) {
    for (const { name } of [...node.attributes]) if (/^on|^(xlink:)?href$/.test(name) && !node.getAttribute(name).startsWith('#')) node.removeAttribute(name);
  }
  // Its colours are in there too.
  drawn.style.maxWidth = '';
  drawn.setAttribute('width', '100%');
  drawn.setAttribute('height', '100%');
  document.body.style.cssText = `margin: 0; height: 100vh; overflow: hidden; background: ${background === 'dark' ? '#1f1f1c' : '#fff'}`;
  document.body.inert = true;
  document.body.replaceChildren(drawn);
  // Where the first box of a flowchart is, for a drawing that is larger than its place.
  const { x = 0, y = 0, width = 0, height = 0 } = drawn.querySelector('.node, .mindmap-node')?.getBoundingClientRect() ?? {};
  parent.postMessage({ x: (x + width / 2) / innerWidth, y: (y + height / 2) / innerHeight }, '*');
});
parent.postMessage('ready', '*');
