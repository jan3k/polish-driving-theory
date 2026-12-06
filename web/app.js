import { icon, esc, main, heading, empty, tell } from "./common.js";
import {
  dashboard,
  topics,
  builder,
  reviews,
  exam,
  library,
  stats,
} from "./views.js";
import { settings, sources, admin, theme, changeTheme } from "./settings.js";
import { session } from "./session.js";
import { offline, offlineSession, syncAttempts } from "./offline.js";
const routes = {
  "": ["Pulpit", "grid", dashboard],
  tematy: ["Tematy", "layers", topics],
  kreator: ["Kreator zestawu", "sliders", builder],
  powtorki: ["Powtórki", "repeat", reviews],
  egzamin: ["Egzamin próbny", "wheel", exam],
  baza: ["Baza pytań", "book", library],
  statystyki: ["Statystyki", "chart", stats],
  offline: ["Pakiety offline", "cloud", offline],
  ustawienia: ["Ustawienia", "settings", settings],
  sesja: ["Sesja", "book", session],
  pakiet: ["Nauka offline", "cloud", offlineSession],
  zrodla: ["Źródła i opracowanie", "info", sources],
  admin: ["Panel administratora", "lock", admin],
};
const nav = document.querySelector("#nav");
function navGroup(keys, label) {
  return `<div class="nav-group"${label ? ` aria-label="${esc(label)}"` : ""}>${label ? `<span class="nav-title">${label}</span>` : ""}${keys.map((key) => `<a href="#/${key}" data-page="${key}">${icon(routes[key][1], 19)}<span>${routes[key][0]}</span></a>`).join("")}</div>`;
}
nav.innerHTML =
  navGroup(["", "tematy", "kreator", "powtorki", "egzamin"], "Nauka") +
  navGroup(["baza", "statystyki", "offline"], "Biblioteka") +
  navGroup(["ustawienia"], "");
document.querySelector(".header-search").innerHTML =
  icon("search", 17) + "<span>Szukaj w bazie</span>";
const menu = document.querySelector("#menu-button"),
  overlay = document.querySelector("#overlay");
menu.innerHTML = icon("menu");
function setMenu(open) {
  document.body.classList.toggle("menu-open", open);
  menu.setAttribute("aria-expanded", String(open));
  overlay.hidden = !open;
  menu.setAttribute("aria-label", open ? "Zamknij menu" : "Otwórz menu");
  if (open) nav.querySelector("a").focus();
}
menu.onclick = () => setMenu(menu.getAttribute("aria-expanded") !== "true");
overlay.onclick = () => setMenu(false);
document.addEventListener("keydown", (e) => {
  if (e.key === "Escape" && document.body.classList.contains("menu-open")) {
    setMenu(false);
    menu.focus();
  }
});
theme();
document.querySelector("#theme-button").onclick = () =>
  changeTheme(
    document.documentElement.dataset.theme === "dark" ? "light" : "dark",
  );
matchMedia("(prefers-color-scheme:dark)").addEventListener("change", theme);
let serial = 0,
  cleanup = [];
async function route() {
  const id = ++serial;
  for (const fn of cleanup) fn();
  cleanup = [];
  setMenu(false);
  const url = new URL(
    location.hash.startsWith("#/") ? location.hash.slice(1) : "/",
    location.origin,
  );
  const [key, part] = url.pathname.slice(1).split("/");
  const r = routes[key];
  nav.querySelectorAll("a").forEach((el) => {
    const selected = el.dataset.page === (key === "pakiet" ? "offline" : key);
    if (selected) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  const title = r?.[0] || "Nie znaleziono";
  document.title = `${title} · Prawko B`;
  document.querySelector("#breadcrumb").innerHTML =
    `<span class="crumb-root">Prawko B</span><span class="crumb-divider">/</span>${esc(title)}`;
  main.setAttribute("aria-busy", "true");
  main.innerHTML =
    '<div class="loading" role="status"><span></span>Wczytywanie…</div>';
  window.scrollTo(0, 0);
  main.focus({ preventScroll: true });
  const ctx = {
    id: decodeURIComponent(part || ""),
    params: url.searchParams,
    alive: () => id === serial,
    cleanup: (fn) => cleanup.push(fn),
  };
  try {
    if (!r) throw Error("Pod tą ścieżką nie ma widoku.");
    await r[2](ctx);
  } catch (e) {
    if (!ctx.alive()) return;
    main.innerHTML =
      heading(title) +
      (navigator.onLine
        ? empty(
            "Nie udało się otworzyć widoku",
            e.message || "Sprawdź połączenie z lokalnym serwerem.",
          )
        : empty(
            "Jesteś offline",
            "Otwórz zestaw zapisany wcześniej na tym urządzeniu.",
            "#/offline",
            "Moje pakiety",
          )) +
      '<button class="button secondary block" id="retry-view">Spróbuj ponownie</button>';
    document.querySelector("#retry-view").onclick = route;
  } finally {
    if (ctx.alive()) main.removeAttribute("aria-busy");
  }
}
window.addEventListener("hashchange", route);
if (!navigator.onLine && !location.hash) location.hash = "/offline";
else route();
document.querySelector(".skip").onclick = (e) => {
  e.preventDefault();
  main.focus();
};
if ("serviceWorker" in navigator)
  navigator.serviceWorker
    .register("/sw.js")
    .catch((e) => console.warn("PWA", e.message));
function sync() {
  syncAttempts().catch(() => {});
}
window.addEventListener("online", async () => {
  tell("Połączenie przywrócone.");
  try {
    await syncAttempts();
  } catch {}
  if (location.hash === "#/offline") route();
});
window.addEventListener("offline", () => {
  tell("Tryb offline. Pobrane zestawy znajdziesz w Pakietach offline.");
  if (location.hash === "#/offline") route();
});
sync();
