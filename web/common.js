const glyphs = {
  grid: "M3 3h7v7H3z M14 3h7v7h-7z M3 14h7v7H3z M14 14h7v7h-7z",
  book: "M3 4c4-1 6-1 9 2 3-3 5-3 9-2v15c-4-1-6-1-9 2-3-3-5-3-9-2z M12 6v15",
  layers: "m3 8 9-5 9 5-9 5z M3 12l9 5 9-5 M3 16l9 5 9-5",
  sliders: "M3 6h6m4 0h8M3 12h11m4 0h3M3 18h3m4 0h11 M9 3v6m5 0v6M6 15v6",
  wheel:
    "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M3.5 10c6-3 11-3 17 0 M4 13c4-1 6 1 6 7m10-7c-4-1-6 1-6 7 M13 12a1 1 0 1 1-2 0 1 1 0 0 1 2 0",
  chart: "M4 20V4m0 16h17 M8 16v-4m5 4V8m5 8V5",
  settings:
    "M4 7h16M4 17h16 M10 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0 M19 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0",
  cloud:
    "M6 17a5 5 0 0 1-1-10 7 7 0 0 1 13 1 4.5 4.5 0 0 1 0 9 M12 12v9m-3-3 3 3 3-3",
  search: "M17 10a7 7 0 1 1-14 0 7 7 0 1 1 14 0z m-2 5 6 6",
  menu: "M3 6h18M3 12h18M3 18h18",
  sun: "M16 12a4 4 0 1 1-8 0 4 4 0 0 1 8 0z M12 2v3m0 14v3M2 12h3m14 0h3M5 5l2 2m10 10 2 2M5 19l2-2M17 7l2-2",
  moon: "M20 14A8 8 0 0 1 10 4a9 9 0 1 0 10 10z",
  arrow: "M4 12h15m-6-6 6 6-6 6",
  chevron: "m9 5 7 7-7 7",
  check: "m4 12 5 5 11-11",
  clock: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M12 6v6l4 2",
  repeat:
    "M20 7v5h-5 M4 17v-5h5 M6 7a7 7 0 0 1 12-1l2 4 M4 14l2 4a7 7 0 0 0 12-1",
  bookmark: "M6 3h12v18l-6-4-6 4z",
  target:
    "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0z M12 12h.01",
  flag: "M5 21V4m0 1c5-4 9 4 15 0v10c-6 4-10-4-15 0",
  calendar: "M3 6h18v15H3z M7 3v5m10-5v5M3 11h18",
  list: "M8 6h13M8 12h13M8 18h13 M3 6h.1M3 12h.1M3 18h.1",
  car: "m3 15 1-5 2-5h12l2 5 1 5v3H3z M4 10h16 M6 14h2m8 0h2 M5 18v2m14-2v2",
  info: "M21 12a9 9 0 1 1-18 0 9 9 0 0 1 18 0z M12 10v7m0-10h.01",
  triangle: "m12 3 10 17H2z M12 9v5m0 3h.01",
  expand: "M3 9V3h6m6 0h6v6m0 6v6h-6m-6 0H3v-6",
  close: "m5 5 14 14m0-14L5 19",
  download: "M12 3v12m-5-5 5 5 5-5 M4 16v5h16v-5",
  play: "m7 4 13 8-13 8z",
  map: "m3 5 6-2 6 3 6-2v15l-6 2-6-3-6 2z M9 3v15m6-12v15",
  lock: "M4 10h16v11H4z M8 10V7a4 4 0 0 1 8 0v3",
  x: "m6 6 12 12m0-12L6 18",
};
export const icon = (name, size = 20) =>
  `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="${glyphs[name] ?? ""}"/></svg>`;
export const esc = (x) =>
  String(x ?? "").replace(
    /[&<>"']/g,
    (v) =>
      ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" })[
        v
      ],
  );
export const fmt = (n) =>
  new Intl.NumberFormat("pl-PL", { useGrouping: "always" }).format(
    Number(n) || 0,
  );
export const pct = (n, total) =>
  total ? Math.min(100, Math.round((100 * n) / total)) : 0;
export const date = (value) =>
  value
    ? new Date(value).toLocaleDateString("pl-PL", {
        day: "numeric",
        month: "long",
        year: "numeric",
      })
    : "—";
export const bytes = (n) =>
  n < 1e6
    ? `${fmt(Math.ceil(n / 1000))} kB`
    : `${(n / 1e6).toLocaleString("pl-PL", { maximumFractionDigits: 1 })} MB`;
export const main = document.querySelector("main");
export function answerShortcut(kind, choice) {
  if (kind === "ABC" && ["A", "B", "C"].includes(choice)) return choice;
  if (kind !== "TN") return "";
  return choice === "T" ? "P" : choice === "N" ? "L" : "";
}

export function answerLegend(kind, feedback) {
  if (feedback) return "Odpowiedzi";
  const keys = kind === "TN" ? "P lub L" : kind === "ABC" ? "A, B lub C" : "";
  return "Wybierz odpowiedź" + (keys ? ` <small class="shortcut-hint">${keys} zatwierdza od razu</small>` : "");
}

export function bindAnswerShortcuts(ctx) {
  function choose(event) {
    if (event.defaultPrevented || event.repeat || event.isComposing ||
        event.ctrlKey || event.altKey || event.metaKey) return;
    if (event.key.length !== 1) return;
    const target = event.target;
    if (!(target instanceof Element) || (target !== document.body && !main.contains(target)) ||
        target.isContentEditable || target.closest("input, textarea, select, [role=textbox], [role=combobox]") ||
        document.querySelector("dialog[open], .expanded-video")) return;
    const key = CSS.escape(event.key.toUpperCase());
    const button = main.querySelector(`.answer-group button[aria-keyshortcuts="${key}"]:enabled`);
    if (!button || button.closest("[hidden], [inert]")) return;
    event.preventDefault();
    button.focus({ preventScroll: true });
    button.dispatchEvent(new Event("quick-answer", { bubbles: true }));
  }
  document.addEventListener("keydown", choose);
  ctx.cleanup(() => document.removeEventListener("keydown", choose));
}

export const $ = (s, el = main) => el.querySelector(s);
export const $$ = (s, el = main) => Array.from(el.querySelectorAll(s));
export function heading(title, sub = "", extra = "") {
  return `<div class="page-heading"><div><h1>${esc(title)}</h1>${sub ? `<p>${esc(sub)}</p>` : ""}</div>${extra}</div>`;
}
export function empty(title, message, link = "", label = "") {
  return `<div class="empty"><span class="icon-tile muted">${icon("layers")}</span><h3>${esc(title)}</h3><p>${esc(message)}</p>${link ? `<a class="button secondary" href="${esc(link)}">${esc(label)}</a>` : ""}</div>`;
}
export function notice(text) {
  return `<p class="notice">${icon("info", 17)}<span>${esc(text)}</span></p>`;
}
export async function api(path, body, options = {}) {
  const res = await fetch("/api/" + path, {
    method: body === undefined ? "GET" : "POST",
    cache: "no-store",
    ...options,
    headers: {
      ...(body === undefined ? {} : { "Content-Type": "application/json" }),
      ...options.headers,
    },
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok)
    throw Error(
      data.error || data.message || `Serwer zwrócił kod ${res.status}.`,
    );
  return data;
}
let toastId;
export function tell(message) {
  const el = document.querySelector("#toast");
  el.textContent = message;
  el.hidden = false;
  clearTimeout(toastId);
  toastId = setTimeout(() => (el.hidden = true), 5500);
}
export function action(el, event, fn) {
  el?.addEventListener(event, async (e) => {
    try {
      await fn(e);
    } catch (error) {
      tell(error.message || "Operacja się nie powiodła.");
    }
  });
}
export function busy(el, fn) {
  return async (e) => {
    if (el.disabled) return;
    el.disabled = true;
    try {
      return await fn(e);
    } finally {
      el.disabled = false;
    }
  };
}
export const go = (path) => {
  location.hash = "/" + path;
};
export const currentHash = () =>
  decodeURI(location.hash.slice(2).split("?")[0]);
export function topicLabel(value) {
  return value && value !== "__unclassified__" ? value : "Do opracowania";
}
export async function start(config) {
  const view = await api("sessions", config);
  go("sesja/" + encodeURIComponent(view.id));
}
export const progress = (value, total) =>
  `<progress value="${Number(value) || 0}" max="${Number(total) || 1}" aria-label="Rozwiązane pytania">${pct(value, total)}%</progress>`;
export function linkSource(url, label) {
  try {
    const u = new URL(url);
    if (!["http:", "https:"].includes(u.protocol)) return esc(label);
    return `<a target="_blank" rel="noopener noreferrer" href="${esc(u.href)}">${esc(label || u.hostname)} ↗</a>`;
  } catch {
    return esc(label);
  }
}
