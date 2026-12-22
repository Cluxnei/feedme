// Plays the four steps once when they come into view, and moves the followed card between columns.
// Without this script, or with reduced motion, the steps are plain radio buttons.
(() => {
  const replay = document.querySelector('.replay');
  const button = replay.querySelector('button');
  const steps = [...replay.querySelectorAll('input')];
  const still = matchMedia('(prefers-reduced-motion: reduce)');
  let timer;

  const show = (step) => {
    const check = () => { step.checked = true; };
    if (still.matches || !document.startViewTransition) check();
    else document.startViewTransition(check);
  };
  const stop = () => {
    clearInterval(timer);
    timer = undefined;
    button.textContent = button.dataset.play;
  };
  const play = () => {
    button.textContent = button.dataset.pause;
    if (steps.at(-1).checked) show(steps[0]);
    timer = setInterval(() => {
      const next = steps[steps.findIndex((step) => step.checked) + 1];
      show(next);
      if (next === steps.at(-1)) stop();
    }, 4500);
  };

  button.hidden = false;
  button.addEventListener('click', () => (timer ? stop() : play()));
  // Whoever chooses a step, or reads or selects something in it, has taken over.
  for (const event of ['input', 'pointerdown', 'focusin'])
    replay.addEventListener(event, ({ target }) => {
      if (target !== button) {
        seen.disconnect();
        if (timer) stop();
      }
    });

  const seen = new IntersectionObserver(([entry]) => {
    if (!entry.isIntersecting) return;
    seen.disconnect();
    if (!still.matches) play();
  }, { threshold: 0.5 });
  seen.observe(replay.querySelector('.steps'));
})();
