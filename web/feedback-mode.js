const key = "prawko-feedback-mode";
let mode = "detailed";

try {
  if (localStorage.getItem(key) === "quick") mode = "quick";
} catch {}

window.addEventListener("storage", (event) => {
  if (event.key !== key && event.key !== null) return;
  mode = event.newValue === "quick" ? "quick" : "detailed";
  const field = document.getElementById("feedback-mode");
  if (field) field.value = mode;
});

export const feedbackModeControl = `<label class="feedback-mode">Po zatwierdzeniu odpowiedzi<select id="feedback-mode"><option value="detailed">Pokaż wyjaśnienie</option><option value="quick">Bez wyjaśnień · automatycznie dalej</option></select></label>`;

export function isQuickFeedback() {
  return mode === "quick";
}

export function bindFeedbackMode(onChange) {
  const field = document.getElementById("feedback-mode");
  if (!field) return;
  field.value = mode;
  field.addEventListener("change", () => {
    mode = field.value;
    try {
      localStorage.setItem(key, mode);
    } catch {}
    onChange?.();
  });
}

export function scheduleQuickAdvance(callback) {
  let timer;
  function cancel() {
    clearTimeout(timer);
    document.removeEventListener("visibilitychange", arm);
  }
  function arm() {
    clearTimeout(timer);
    if (document.hidden) return;
    timer = setTimeout(() => {
      cancel();
      callback();
    }, 1000);
  }
  document.addEventListener("visibilitychange", arm);
  arm();
  return cancel;
}
