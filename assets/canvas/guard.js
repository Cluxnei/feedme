// Runs in a frame of a canvas before what somebody wrote for it (web/canvas/document.rs), and closes what the policy of
// its document leaves open in some browser. The page listens to nothing that a frame says: this only takes away.
(() => {
  // A way out that no policy covers in every browser, and one that would move the page around the frame.
  for (const name of ['RTCPeerConnection', 'webkitRTCPeerConnection']) delete window[name];
  for (const name of ['back', 'forward', 'go']) History.prototype[name] = () => {};
  // What another frame says is not heard.
  addEventListener('message', (event) => { if (event.source !== window) event.stopImmediatePropagation(); }, true);

  // No document in this one: it would have all of that again. Not in a shadow either, which only this makes: the server
  // takes `shadowrootmode` out of the body, and what else would read it, or make a copy of a shadow, is not there.
  const empty = (root) => {
    const look = () => root.querySelectorAll('iframe, frame, object, embed').forEach((node) => node.remove());
    new MutationObserver(look).observe(root, { childList: true, subtree: true });
  };
  empty(document);
  const { attachShadow } = Element.prototype;
  Element.prototype.attachShadow = function (options) {
    const root = attachShadow.call(this, { ...options, clonable: false });
    empty(root);
    return root;
  };
  for (const { prototype } of [Element, ShadowRoot]) delete prototype.setHTMLUnsafe;
  delete Document.parseHTMLUnsafe;
  Document.prototype.open = () => document;
  Document.prototype.write = Document.prototype.writeln = (...text) => {
    const { currentScript: script, body, documentElement } = document;
    if (script) script.insertAdjacentHTML('beforebegin', text.join(''));
    else (body ?? documentElement).insertAdjacentHTML('beforeend', text.join(''));
  };

  // The keyboard is somebody's until they go into the frame, and Esc gives it back.
  window.focus = () => {};
  for (const { prototype } of [HTMLElement, SVGElement]) {
    const { focus } = prototype;
    prototype.focus = function (options) { if (document.hasFocus()) focus.call(this, options); };
  }
  addEventListener('keydown', (event) => { if (event.key === 'Escape' && event.isTrusted) parent.focus(); }, true);
  document.currentScript.remove();
})();
