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
import { settings, sources, admin } from "./settings.js";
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
const quickNav = document.querySelector("#quick-nav");
quickNav.innerHTML = [["", "Pulpit"], ["tematy", "Tematy"], ["powtorki", "Powtórki"], ["egzamin", "Egzamin"]]
  .map(([key, label]) => `<a href="#/${key}" data-page="${key}">${icon(routes[key][1], 20)}<span>${label}</span></a>`).join("");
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
const sidebar = document.querySelector("#sidebar");
const closeMenu = document.querySelector("#close-menu");
const compact = matchMedia("(max-width: 860px)");
closeMenu.innerHTML = icon("close");
function setMenu(open) {
  document.body.classList.toggle("menu-open", open);
  menu.setAttribute("aria-expanded", String(open));
  overlay.hidden = !open;
  menu.setAttribute("aria-label", open ? "Zamknij menu" : "Otwórz menu");
  sidebar.inert = compact.matches && !open;
  document.querySelector("#page").inert = open;
  if (open) (nav.querySelector('[aria-current="page"]') || nav.querySelector("a")).focus();
}
function dismissMenu() {
  setMenu(false);
  menu.focus();
}
closeMenu.onclick = dismissMenu;
compact.addEventListener("change", () => setMenu(false));
menu.onclick = () => setMenu(menu.getAttribute("aria-expanded") !== "true");
overlay.onclick = dismissMenu;
sidebar.addEventListener("click", (e) => {
  if (e.target.closest("a") && document.body.classList.contains("menu-open")) dismissMenu();
});
document.addEventListener("keydown", (e) => {
  if (!document.body.classList.contains("menu-open")) return;
  if (e.key === "Escape") dismissMenu();
  if (e.key === "Tab") {
    const links = sidebar.querySelectorAll("button, a");
    const edge = e.shiftKey ? links[0] : links[links.length - 1];
    if (document.activeElement === edge) {
      e.preventDefault();
      (e.shiftKey ? links[links.length - 1] : links[0]).focus();
    }
  }
});
const themeButton = document.querySelector("#theme-button");
function syncThemeControls() {
  const dark = document.documentElement.dataset.theme === "dark";
  themeButton.innerHTML = icon(dark ? "sun" : "moon", 19);
  themeButton.setAttribute("aria-label", dark ? "Włącz jasny motyw" : "Włącz ciemny motyw");
  const field = document.querySelector("#appearance");
  if (field) field.value = window.prawkoTheme.preference;
}
syncThemeControls();
window.addEventListener("prawko-theme-change", syncThemeControls);
themeButton.onclick = () => window.prawkoTheme.set(
  document.documentElement.dataset.theme === "dark" ? "light" : "dark",
);
let serial = 0,
  cleanup = [];
let currentView, entryAnimation;
const reducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
reducedMotion.addEventListener("change", () => {
  if (reducedMotion.matches) entryAnimation?.cancel();
});
async function route() {
  const id = ++serial;
  for (const fn of cleanup) fn();
  const disposers = (cleanup = []);
  entryAnimation?.cancel();
  setMenu(false);
  const url = new URL(
    location.hash.startsWith("#/") ? location.hash.slice(1) : "/",
    location.origin,
  );
  const [key, part] = url.pathname.slice(1).split("/");
  const r = routes[key];
  document.body.dataset.page = key;
  quickNav.hidden = key === "sesja" || key === "pakiet";
  document.querySelectorAll("a[data-page]").forEach((el) => {
    const selected = el.dataset.page === (key === "pakiet" ? "offline" : key);
    if (selected) el.setAttribute("aria-current", "page");
    else el.removeAttribute("aria-current");
  });
  const title = r?.[0] || "Nie znaleziono";
  document.title = `${title} · Prawko B`;
  document.querySelector("#breadcrumb").innerHTML =
    `<span class="crumb-root">Prawko B</span><span class="crumb-divider">/</span>${esc(title)}`;
  main.setAttribute("aria-busy", "true");
  // Keep the previous frame until the next view arrives on a fast connection.
  const previous = main.firstElementChild;
  for (const child of main.children) child.inert = true;
  const loading = setTimeout(() => {
    if (id === serial && main.firstElementChild === previous) {
      main.innerHTML = '<div class="loading" role="status"><span></span>Wczytywanie…</div>';
    }
  }, 220);
  window.scrollTo(0, 0);
  main.focus({ preventScroll: true });
  const ctx = {
    id: decodeURIComponent(part || ""),
    params: url.searchParams,
    alive: () => id === serial,
    cleanup: (fn) => id === serial ? disposers.push(fn) : fn(),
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
    clearTimeout(loading);
    if (ctx.alive()) {
      main.removeAttribute("aria-busy");
      const view = url.pathname;
      if (currentView && currentView !== view && !reducedMotion.matches) {
        entryAnimation = main.animate(
          [{ opacity: 0.94, translate: "0 5px" }, { opacity: 1, translate: "0 0" }],
          { duration: 180, easing: "cubic-bezier(.2,.7,.25,1)" },
        );
      }
      currentView = view;
    }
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
