import {
  icon,
  esc,
  fmt,
  date,
  main,
  $,
  heading,
  notice,
  action,
  busy,
  api,
  tell,
  linkSource,
} from "./common.js";
import { lookupForm, bindLookup } from "./editor.js";
import { videoPreferenceControls, bindVideoPreferences } from "./media-preference.js";
import { feedbackModeControl, bindFeedbackMode } from "./feedback-mode.js";
import { statuses } from "./session.js";
let token = "";
function download(name, obj) {
  const href = URL.createObjectURL(
    new Blob([JSON.stringify(obj, null, 2)], { type: "application/json" }),
  );
  const a = document.createElement("a");
  a.href = href;
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(href), 3000);
}
export async function settings(ctx) {
  main.innerHTML = heading("Ustawienia") +
    `<div class="settings-grid"><section class="panel"><h2>Odpowiedzi i filmy</h2><div class="form-stack">${feedbackModeControl}${videoPreferenceControls}</div><p class="hint">Ustawienia dotyczą nauki, zaliczeń działów i pakietów offline w tej przeglądarce.</p></section></div>`;
  bindFeedbackMode();
  bindVideoPreferences();
  const grid = $(".settings-grid");
  let dashboard;
  try {
    dashboard = await api("dashboard");
  } catch {
    if (ctx.alive())
      grid.insertAdjacentHTML("beforeend", notice("Połącz się z serwerem, aby wczytać pozostałe ustawienia."));
    return;
  }
  if (!ctx.alive()) return;
  grid.insertAdjacentHTML("beforeend", `<section class="panel"><h2>Plan nauki</h2><form id="plan" class="form-stack"><label>Planowana data egzaminu<input type="date" name="date" value="${esc(dashboard.examDate || "")}"></label><p class="hint">Dzienny cel uwzględnia pozostały czas i pytania do nauki.</p><button class="button primary">Zapisz datę</button></form></section>
   <section class="panel"><h2>Wygląd</h2><label>Motyw<select id="appearance"><option value="system">Zgodny z systemem</option><option value="light">Jasny</option><option value="dark">Ciemny</option></select></label></section>
   <section class="panel"><h2>Kopia postępu</h2><p>Eksportuj historię nauki i ustawienia do pliku JSON. Kopię możesz odtworzyć z tego urządzenia.</p><div class="form-stack"><button class="button secondary" id="export">${icon("download", 16)} Eksportuj postęp</button><form id="restore" class="form-stack"><label>Plik kopii<input name="backup" type="file" accept=".json,application/json" required></label><button class="button secondary">Przywróć postęp</button></form></div></section>
   <section class="panel"><h2>Dane i zawartość</h2><p>Wersja katalogu, pochodzenie materiałów i postęp opracowania pytań.</p><div class="form-stack"><a class="button secondary" href="#/zrodla">Źródła i opracowanie ${icon("arrow", 16)}</a><a class="text-link" href="#/admin">${icon("lock", 15)} Panel administratora</a></div></section>`);
  $("#appearance").value = window.prawkoTheme.preference;
  action($("#appearance"), "change", (e) => window.prawkoTheme.set(e.target.value));
  action($("#plan"), "submit", async (e) => {
    e.preventDefault();
    await api("settings", { examDate: new FormData(e.target).get("date") });
    tell("Zapisano plan nauki.");
  });
  action(
    $("#export"),
    "click",
    busy($("#export"), async () =>
      download(
        `prawko-postep-${new Date().toISOString().slice(0, 10)}.json`,
        await api("backup"),
      ),
    ),
  );
  action($("#restore"), "submit", async (e) => {
    e.preventDefault();
    const file = new FormData(e.target).get("backup");
    const data = JSON.parse(await file.text());
    if (!confirm("Przywrócić dane nauki z wybranego pliku?")) return;
    await api("restore", data);
    tell("Przywrócono postęp.");
    await settings(ctx);
  });
}
export async function sources(ctx) {
  const d = await api("info");
  if (!ctx.alive()) return;
  const c = d.content || {};
  main.innerHTML =
    heading("Źródła i opracowanie") +
    `<div class="settings-grid"><section class="panel"><h2>Katalog kategorii B</h2><div class="kv"><span>Wydanie</span><strong>${esc(d.release || "—")}</strong></div><div class="kv"><span>Liczba pytań</span><strong>${fmt(d.total)}</strong></div><div class="kv"><span>Gotowe materiały</span><strong>${fmt(d.mediaReady)} / ${fmt(d.mediaTotal)}</strong></div><div class="kv"><span>Sprawdzono źródło</span><b>${esc(date(d.checkedAt))}</b></div><p>${esc(d.attribution || "Pytania, klucze i przypisane multimedia opublikowało Ministerstwo Infrastruktury.")}</p><p>${linkSource("https://www.gov.pl/web/infrastruktura/prawo-jazdy", "Strona Ministerstwa Infrastruktury")}</p><p>${linkSource("https://www.gov.pl/web/infrastruktura/ponowne-wykorzystanie-informacji-sektora-publicznego", "Warunki ponownego wykorzystania")}</p><p class="hint">Ilustrację drogi na pulpicie wygenerowano na potrzeby aplikacji. Zdjęcia i filmy w pytaniach pochodzą z katalogu MI.</p></section>
 <section class="panel"><h2>Opracowanie autorskie</h2><p>Tematy i wyjaśnienia są dodatkiem do urzędowego klucza. Stan recenzji podajemy przy każdym opracowaniu.</p>
 <div class="kv"><span>Przypisany temat</span><b>${fmt(c.topics_assigned)} / ${fmt(d.total)}</b></div><div class="kv"><span>Temat do ustalenia</span><b>${fmt(c.topics_pending)}</b></div>${Object.entries(
   statuses,
 )
   .map(
     ([k, label]) =>
       `<div class="kv"><span>${label}</span><b>${fmt(c.statuses?.[k])}</b></div>`,
   )
   .join("")}</section></div>`;
}
export async function admin(ctx) {
  const protectedApi = (path, body) =>
    api("admin/" + path, body, { headers: { "X-Admin-Token": token } });
  if (!token) {
    main.innerHTML =
      heading("Panel administratora") +
      `<form class="panel narrow form-stack" id="login"><span class="icon-tile sage">${icon("lock")}</span><h2>Dostęp do danych</h2><label>Token administratora<input required name="token" autocomplete="off" type="password"></label><button class="button primary">Otwórz panel</button></form>`;
    action($("#login"), "submit", async (e) => {
      e.preventDefault();
      token = new FormData(e.target).get("token");
      try {
        await admin(ctx);
      } catch (err) {
        token = "";
        throw err;
      }
    });
    return;
  }
  const report = await protectedApi("report");
  if (!ctx.alive()) return;
  main.innerHTML =
    heading(
      "Panel administratora",
      "Import, kontrola źródeł i redakcja opracowań.",
    ) +
    `<div class="actions"><button id="check-source" class="button primary">Sprawdź aktualizację</button><button id="queue" class="button secondary">Pobierz kolejkę opracowań</button><button id="logout" class="link-button">Zablokuj panel</button></div><div id="check-result"></div>
 ${lookupForm}
 <details class="panel block"><summary>Korekta tematu i import gotowego rekordu JSON</summary><div class="settings-grid block"><form id="edit-topic" class="panel form-stack"><h2>Korekta tematu</h2><label>Numer pytania<input name="id" type="number" required min="1"></label><label>Rewizja pytania<input name="rev" required></label><label>Główny temat<input name="topic" required></label><button class="button primary">Zapisz temat</button></form>
 <form id="edit-explanation" class="panel form-stack"><h2>Zapis opracowania</h2><label>Rekord JSON uzupełniony zgodnie z formatem redakcji<textarea rows="6" name="record" required></textarea></label><button class="button primary">Zapisz opracowanie</button></form></div></details>
 <details class="panel block"><summary>Pełny raport importu i mediów</summary><pre>${esc(JSON.stringify(report, null, 2))}</pre></details>`;
  bindLookup(protectedApi);
  action(
    $("#check-source"),
    "click",
    busy($("#check-source"), async () => {
      $("#check-result").innerHTML = notice("Sprawdzanie źródeł MI…");
      try {
        const result = await protectedApi("check", {});
        if (ctx.alive())
          $("#check-result").innerHTML =
            `<details class="panel block" open><summary>Wynik sprawdzenia</summary><pre>${esc(JSON.stringify(result, null, 2))}</pre></details>`;
      } catch (e) {
        if (ctx.alive()) $("#check-result").innerHTML = notice(e.message);
      }
    }),
  );
  action(
    $("#queue"),
    "click",
    busy($("#queue"), async () =>
      download("kolejka-opracowan.json", await protectedApi("queue")),
    ),
  );
  action($("#edit-topic"), "submit", async (e) => {
    e.preventDefault();
    const form = Object.fromEntries(new FormData(e.target));
    await protectedApi("topic", { ...form, id: Number(form.id) });
    tell("Zapisano temat.");
  });
  action($("#edit-explanation"), "submit", async (e) => {
    e.preventDefault();
    const record = JSON.parse(new FormData(e.target).get("record"));
    if (!confirm(`Zaimportować opracowanie pytania #${record.id}?`)) return;
    await protectedApi("explanation", record);
    tell("Zapisano opracowanie.");
  });
  action($("#logout"), "click", () => {
    token = "";
    return admin(ctx);
  });
}
