const answerKey = "prawko-video-answer-mode";
const autoplayKey = "prawko-video-autoplay";
let mode = "ready";
let autoplay = false;

try {
  if (localStorage.getItem(answerKey) === "immediate") mode = "immediate";
  autoplay = localStorage.getItem(autoplayKey) === "true";
} catch {}

window.addEventListener("storage", (event) => {
  if (event.key === answerKey || event.key === null) {
    mode = event.newValue === "immediate" ? "immediate" : "ready";
    const field = document.getElementById("video-answer-mode");
    if (field) field.value = mode;
  }
  if (event.key === autoplayKey || event.key === null) {
    autoplay = event.newValue === "true";
    const field = document.getElementById("video-autoplay");
    if (field) field.checked = autoplay;
  }
});

export function answersBeforeVideoLoads() {
  return mode === "immediate";
}

export function tryStudyAutoplay(video) {
  if (autoplay && video.paused && !video.ended) video.play().catch(() => {});
}

export const videoPreferenceControls = `<label>Odpowiedzi przy filmie<select id="video-answer-mode"><option value="ready">Po załadowaniu pierwszej klatki</option><option value="immediate">Od razu</option></select></label>
  <label class="tick"><input id="video-autoplay" type="checkbox"> Automatycznie odtwarzaj filmy</label>`;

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

export function bindVideoPreferences() {
  const field = document.getElementById("video-answer-mode");
  field.value = mode;
  field.addEventListener("change", () => {
    mode = field.value;
    try {
      localStorage.setItem(answerKey, mode);
    } catch {}
  });
  const toggle = document.getElementById("video-autoplay");
  toggle.checked = autoplay;
  toggle.addEventListener("change", () => {
    autoplay = toggle.checked;
    try {
      localStorage.setItem(autoplayKey, String(autoplay));
    } catch {}
  });
}
