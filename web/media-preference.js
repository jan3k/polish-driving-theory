const key = "prawko-video-answer-mode";
let mode = "ready";

export const videoAnswerControl = `<label class="video-answer-mode">Odpowiedzi przy filmie<select id="video-answer-mode"><option value="ready">Po załadowaniu pierwszej klatki</option><option value="immediate">Od razu</option></select></label>`;

const videoSpeeds = [0.25, 0.5, 0.75, 1, 1.25, 1.5, 1.75, 2];
export const videoSpeedControl = `<label class="speed">Prędkość filmu<select aria-label="Prędkość filmu">${videoSpeeds.map(rate => `<option value="${rate}"${rate === 1 ? " selected" : ""}>${String(rate).replace(".", ",")}×</option>`).join("")}</select></label>`;

export function bindVideoSpeed(video, select, rate, onChange) {
  function apply(value) {
    const speed = videoSpeeds.includes(value) ? value : 1;
    select.value = String(speed);
    if (video.defaultPlaybackRate !== speed) video.defaultPlaybackRate = speed;
    if (video.playbackRate !== speed) video.playbackRate = speed;
  }
  apply(rate);
  select.addEventListener("change", () => {
    const speed = Number(select.value);
    apply(speed);
    onChange(speed);
  });
  video.addEventListener("ratechange", () => {
    const speed = video.playbackRate;
    if (speed === Number(select.value)) return;
    if (videoSpeeds.includes(speed)) {
      apply(speed);
      onChange(speed);
    } else {
      apply(Number(select.value));
    }
  });
  return apply;
}

export function bindVideoAnswerMode(onChange) {
  const field = document.getElementById("video-answer-mode");
  if (!field) return;
  try {
    mode = localStorage.getItem(key) === "immediate" ? "immediate" : "ready";
  } catch {}
  field.value = mode;
  field.addEventListener("change", () => {
    mode = field.value;
    try {
      localStorage.setItem(key, mode);
    } catch {}
    onChange?.();
  });
}
