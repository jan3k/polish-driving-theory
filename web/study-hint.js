export function createStudyHint(element, text, onShow) {
  let eligible = false;
  let shown = false;
  let remaining = 15_000;
  let started;
  let timer;

  function pause() {
    if (started === undefined) return;
    clearTimeout(timer);
    remaining = Math.max(0, remaining - (performance.now() - started));
    started = undefined;
  }

  function sync() {
    const visible = eligible && !document.hidden && element.isConnected;
    if (visible && shown && !element.hasChildNodes()) {
      const label = document.createElement("strong");
      label.textContent = "Podpowiedź";
      element.append(label, document.createTextNode(text));
    }
    element.hidden = !(visible && shown);
    if (!visible || shown) {
      pause();
      return;
    }
    if (started !== undefined) return;
    started = performance.now();
    timer = setTimeout(() => {
      pause();
      if (!eligible || document.hidden || !element.isConnected) return;
      shown = true;
      sync();
      onShow();
    }, remaining);
  }

  document.addEventListener("visibilitychange", sync);
  return {
    get shown() { return shown; },
    update(active, alreadyShown = false) {
      eligible = active;
      shown ||= alreadyShown;
      sync();
    },
    dispose() {
      eligible = false;
      pause();
      element.hidden = true;
      document.removeEventListener("visibilitychange", sync);
    },
  };
}
