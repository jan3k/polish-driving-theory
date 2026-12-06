const key = "prawko-video-answer-mode";
let mode = "ready";

export const videoAnswerControl = `<label class="video-answer-mode">Odpowiedzi przy filmie<select id="video-answer-mode"><option value="ready">Po załadowaniu pierwszej klatki</option><option value="immediate">Od razu</option></select></label>`;

export function bindVideoAnswerMode(onChange) {
  const field = document.getElementById("video-answer-mode");
  if (!field) return;
  try {
    mode = localStorage.getItem(key) === "immediate" ? "immediate" : "ready";
  } catch {
    // The preference still works in this tab when storage is unavailable.
  }
  field.value = mode;
  field.addEventListener("change", () => {
    mode = field.value;
    try {
      localStorage.setItem(key, mode);
    } catch {}
    onChange?.();
  });
}
