import {
  icon,
  esc,
  fmt,
  date,
  main,
  $,
  $$,
  heading,
  empty,
  notice,
  api,
  tell,
  action,
  busy,
  start,
  progress,
  topicLabel,
} from "./common.js";
import { preparePack, offlineAvailable, offlineHint } from "./offline.js";
const stateNames = {
  new: "Nowe",
  wrong: "Błędne",
  uncertain: "Niepewne",
  guessed: "Zgadnięte",
  bookmarked: "Zapisane",
  due: "Do powtórki",
  review: "Oznaczone do nauki",
  changed: "Zmienione",
};
const choices = (items, selected) =>
  items
    .map(
      ([v, label]) =>
        `<option value="${esc(v)}"${String(v) === String(selected) ? " selected" : ""}>${esc(label)}</option>`,
    )
    .join("");
const tile = (glyph, color = "") =>
  `<span class="icon-tile ${color}">${icon(glyph, 23)}</span>`;
function tryStart(el, config) {
  action(
    el,
    "click",
    busy(el, () => start(config)),
  );
}
const shortTopic = (t) =>
  `<div class="topic-line"><div><strong>${esc(topicLabel(t.name))}</strong><span>${fmt(t.solved)} / ${fmt(t.total)}</span></div>${progress(t.solved, t.total)}</div>`;
const modeCard = (url, glyph, color, title, description) =>
  `<a href="${url}" class="mode-card">
    ${tile(glyph, color)}<div><h3>${title}</h3><span>${description}</span></div>
    <span class="mode-arrow">${icon("arrow", 17)}</span>
  </a>`;

export async function dashboard(ctx) {
  const d = await api("dashboard");
  if (!ctx.alive()) return;
  const active = d.activeSession;
  const clearable = d.clearableSessionIds || [];
  const goal = Number(d.dailyGoal) || 0;
  const coverage = d.total ? 100 * d.solved / d.total : 0;
  const coverageLabel = coverage.toLocaleString("pl-PL", { maximumFractionDigits: 2 });
  const title = active?.mode === "exam" ? "Dokończ egzamin" :
    active?.mode === "mastery" ? "Wróć do zaliczenia" : active ? "Wróć do nauki" : "Rozpocznij naukę";
  const detail = active
    ? `Pytanie ${fmt(active.position)} z ${fmt(active.total)}`
    : `${fmt(d.total)} pytań w katalogu kategorii B`;
  const day = new Intl.DateTimeFormat("pl-PL", {weekday: "long", day: "numeric", month: "long"}).format(new Date());
  main.innerHTML =
    heading("Twój pulpit", "", `<span class="today">${icon("calendar", 16)} ${esc(day)}</span>`) +
    `<section class="hero">
      <div class="hero-content">
        <p class="hero-caption">${active ? "Rozpoczęta sesja" : "Teoria prawa jazdy"}</p>
        <h2>${title}</h2><p class="hero-detail">${esc(detail)}</p>
        <div class="actions"><button class="button accent" id="hero-start">${active ? "Kontynuuj sesję" : "Zacznij trening"} ${icon("arrow", 18)}</button>${clearable.length ? '<button type="button" class="link-button" id="clear-sessions">Wyczyść rozpoczęte sesje</button>' : ""}</div>
      </div>
      <div class="hero-art" aria-hidden="true"><img src="/hero.webp" alt="" fetchpriority="high"></div>
    </section>
    <section class="dashboard-progress" aria-labelledby="progress-heading">
      <div class="progress-label"><h2 id="progress-heading">Postęp w bazie</h2><a class="text-link" href="#/statystyki">Statystyki ${icon("arrow", 15)}</a></div>
      <div class="progress-cell coverage-cell"><span>Rozwiązane</span><strong>${fmt(d.solved)} <small>/ ${fmt(d.total)}</small></strong></div>
      <div class="progress-cell"><span>Opanowane</span><strong>${fmt(d.mastered)}</strong></div>
      <div class="progress-cell coverage-detail"><span>Pokrycie bazy</span><strong>${coverageLabel}<small>%</small></strong>${progress(d.solved, d.total)}</div>
    </section>
    <div class="section-title"><h2>Tryby nauki</h2><a href="#/kreator">Własny zestaw ${icon("arrow", 16)}</a></div>
    <div class="mode-grid">
      ${modeCard("#/tematy", "map", "sage", "Tematy", "Nauka działami")}
      ${modeCard("#/powtorki", "repeat", "sand", "Powtórki", `${fmt(d.due)} na dziś`)}
      ${modeCard("#/egzamin", "wheel", "blue", "Egzamin próbny", "32 pytania · 25 min")}
    </div>
 <div class="lower-grid"><section class="panel"><div class="section-title tight"><h2>Tematy w nauce</h2><a href="#/tematy">Zobacz wszystkie ${icon("arrow", 16)}</a></div>
 ${
   (d.topics || []).length
     ? d.topics
         .slice()
         .sort((a, b) => b.solved - a.solved || b.total - a.total)
         .slice(0, 3)
         .map(shortTopic)
         .join("")
     : '<p class="muted-text">Brak pytań przypisanych do tematów.</p>'
 }</section>
 <section class="panel"><div class="section-title tight"><h2>Plan nauki</h2>${icon("calendar", 18)}</div>
 <div class="kv"><span>Nowe pytania</span><strong>${fmt(d.new)}</strong></div><div class="kv"><span>Do powtórki</span><strong>${fmt(d.due)}</strong></div><div class="kv"><span>${goal ? "Dzienny cel" : "Termin egzaminu"}</span><strong>${goal ? `${fmt(goal)} pytań` : d.examDate ? esc(date(d.examDate)) : "Nieustalony"}</strong></div><a class="text-link" href="#/ustawienia">Ustaw datę egzaminu ${icon("arrow", 16)}</a></section></div>`;
  const weak = (d.topics || [])
    .filter((t) => t.attempts > t.correct)
    .sort((a, b) => a.correct / a.attempts - b.correct / b.attempts)
    .slice(0, 3);
  const recent = d.exams?.[0];
  if (weak.length || recent || d.added || d.changedSinceStudy)
    main.insertAdjacentHTML(
      "beforeend",
      `<section class="panel block"><div class="section-title tight"><h2>Po ostatniej nauce</h2><a href="#/statystyki">Statystyki ${icon("arrow", 16)}</a></div>
 ${weak.length ? `<p>Tematy do powtórzenia: ${weak.map((t) => esc(topicLabel(t.name))).join(", ")}.</p><div class="kv"><span>Błędy mimo dużej pewności</span><strong>${fmt(d.highConfidenceErrors)}</strong></div>` : ""}
 ${recent ? `<a class="history-row" href="#/sesja/${encodeURIComponent(recent.id)}"><span>Ostatni egzamin · ${esc(date(recent.finishedAt))}</span><b>${fmt(recent.score)} / 74</b></a>` : ""}
 ${d.added || d.changedSinceStudy ? `<div class="kv"><span>Zmiany od ostatniej nauki</span><b>Dodane: ${fmt(d.added)} · zmienione: ${fmt(d.changedSinceStudy)}</b></div>` : ""}</section>`,
    );
  const older = (d.openSessions || []).filter((s) => s.id !== active?.id);
  if (older.length)
    main.insertAdjacentHTML(
      "beforeend",
      `<details class="panel block open-sessions"><summary>Pozostałe rozpoczęte sesje (${fmt(older.length)})</summary>${older.map((s) => `<a class="history-row" href="#/sesja/${encodeURIComponent(s.id)}"><span>${s.mode === "exam" ? "Egzamin próbny" : s.mode === "mastery" ? "Zaliczenie działu" : "Nauka"}</span><b>Pytanie ${fmt(s.position)} z ${fmt(s.total)}</b>${icon("chevron", 16)}</a>`).join("")}</details>`,
    );
  const btn = $("#hero-start");
  if (active)
    action(
      btn,
      "click",
      () => (location.hash = "/sesja/" + encodeURIComponent(active.id)),
    );
  else tryStart(btn, { mode: "study", order: "ordered", count: "all" });
  const clear = $("#clear-sessions");
  if (clear) action(clear, "click", busy(clear, async () => {
    if (!confirm(`Wyczyścić rozpoczęte sesje (${fmt(clearable.length)})? Stracisz możliwość ich wznowienia. Zapisane odpowiedzi i wyniki ukończonych egzaminów pozostaną w statystykach.`)) return;
    const { cleared } = await api("sessions/clear", { ids: clearable });
    if (!ctx.alive()) return;
    tell(`Usunięte sesje: ${fmt(cleared)}.`);
    await dashboard(ctx);
    if (ctx.alive()) $("#hero-start")?.focus({ preventScroll: true });
  }));
}
export async function topics(ctx) {
  const { topics } = await api("topics");
  if (!ctx.alive()) return;
  main.innerHTML =
    heading(
      "Tematy",
      "Wybierz dział, aby uczyć się po kolei lub wracać do pytań sprawiających trudność.",
    ) +
    `<div class="topic-grid">${topics.map((t, i) => `<section class="panel topic-card">${tile(["map", "car", "flag", "book", "wheel"][i % 5], ["sage", "sand", "blue"][i % 3])}<h2>${esc(topicLabel(t.name))}</h2><p>${fmt(t.total)} pytań · rozwiązane ${fmt(t.solved)}</p>${progress(t.solved, t.total)}<div class="actions"><button class="button secondary" data-topic="${i}">Ucz się</button><button class="link-button" data-mastery="${i}">Zalicz dział</button></div></section>`).join("")}</div>`;
  $$("[data-topic]").forEach((el) =>
    tryStart(el, {
      topics: [topics[Number(el.dataset.topic)].name],
      count: "all",
      order: "ordered",
    }),
  );
  $$("[data-mastery]").forEach((el) =>
    tryStart(el, {
      mode: "mastery",
      topics: [topics[Number(el.dataset.mastery)].name],
      count: "all",
    }),
  );
}
export async function reviews(ctx) {
  const d = await api("dashboard");
  if (!ctx.alive()) return;
  main.innerHTML =
    heading(
      "Powtórki",
      "Wybierz pytania na podstawie swoich wcześniejszych odpowiedzi.",
    ) +
    `<div class="topic-grid">${["due", "wrong", "uncertain", "guessed", "bookmarked", "new", "changed", "review"].map((key, i) => `<section class="panel">${tile(i === 4 ? "bookmark" : "repeat", i % 2 ? "sand" : "sage")}<h2>${stateNames[key]}</h2><p>${key === "review" ? "Pytania oznaczone ręcznie" : `${fmt(d[key])} pytań`}</p><a class="button secondary" href="#/kreator?state=${key}">Przygotuj zestaw ${icon("arrow", 16)}</a></section>`).join("")}</div>`;
}
export async function builder(ctx) {
  const [{ topics }, { items: presets }] = await Promise.all([
    api("topics"),
    api("presets"),
  ]);
  if (!ctx.alive()) return;
  let config = {
      count: 20,
      order: "random",
      state: ctx.params.get("state") || "",
      topics: [],
    },
    version = 0,
    available = 0;
  function draw() {
    main.innerHTML =
      heading(
        "Kreator zestawu",
        "Dobierz pytania i kolejność do swojej sesji.",
      ) +
      `<div class="builder-grid"><form class="panel form-stack" id="filters"><h2>Zakres zestawu</h2>
  <details class="topic-select"><summary>Tematy <b>${config.topics?.length ? fmt(config.topics.length) : "Wszystkie"}</b></summary><p class="hint">Bez zaznaczenia zestaw obejmuje wszystkie tematy kategorii B.</p>${topics.map((t) => `<label class="tick"><input type="checkbox" name="topics" value="${esc(t.name)}"${config.topics?.includes(t.name) ? " checked" : ""}> ${esc(topicLabel(t.name))} <small>${fmt(t.total)}</small></label>`).join("")}</details>
  <div class="field-grid">${[
    [
      "count",
      "Liczba pytań",
      [
        [10, "10"],
        [20, "20"],
        [32, "32"],
        [50, "50"],
        [100, "100"],
        ["all", "Wszystkie"],
      ],
    ],
    [
      "order",
      "Kolejność",
      [
        ["ordered", "Po kolei"],
        ["random", "Losowo bez powtórzeń"],
        ["balanced", "Równomiernie między tematami"],
      ],
    ],
    [
      "kind",
      "Format",
      [
        ["", "Dowolny"],
        ["TN", "Tak / Nie"],
        ["ABC", "A / B / C"],
      ],
    ],
    [
      "points",
      "Punkty",
      [
        ["", "Wszystkie"],
        [1, "1 punkt"],
        [2, "2 punkty"],
        [3, "3 punkty"],
      ],
    ],
    [
      "media",
      "Materiał",
      [
        ["", "Dowolny"],
        ["video", "Film"],
        ["image", "Zdjęcie"],
        ["none", "Bez medium"],
      ],
    ],
    ["state", "Stan nauki", [["", "Wszystkie"], ...Object.entries(stateNames)]],
  ]
    .map(
      ([name, label, opts]) =>
        `<label>${label}<select name="${name}">${choices(opts, config[name] ?? "")}</select></label>`,
    )
    .join("")}</div>
  <label class="tick"><input type="checkbox" name="timed"${config.timed ? " checked" : ""}> Limit czasu na pytanie</label>
  <label class="tick"><input type="checkbox" name="autoHints"${config.autoHints ? " checked" : ""}> Podpowiedź po 15 sekundach</label></form>
  <div class="form-stack"><section class="panel count-panel"><h2>Dostępne pytania</h2><div class="progress-number" id="available">…</div><p id="pool-message" role="status">Sprawdzanie puli…</p><button class="button primary wide" id="launch" disabled>Rozpocznij zestaw ${icon("arrow", 18)}</button><button class="button secondary wide" id="prepare">${icon("download", 16)} Przygotuj offline</button>${offlineAvailable ? "" : `<p class="hint" id="offline-hint">${esc(offlineHint)}</p>`}<div id="pack-preview"></div></section>
  <details class="panel"><summary>Zapisane konfiguracje</summary><form id="preset" class="form-stack"><label>Nazwa zestawu<input required maxlength="80" name="name"></label><button class="button secondary">Zapisz konfigurację</button></form>
  ${presets.map((p, i) => `<div class="kv"><button class="link-button" data-load="${i}">${esc(p.name)}</button><button class="icon-button" data-remove="${i}" aria-label="Usuń ${esc(p.name)}">${icon("x", 15)}</button></div>`).join("")}</details></div></div>`;
    const get = () => {
      const f = new FormData($("#filters"));
      const x = Object.fromEntries(f);
      x.topics = f.getAll("topics");
      x.timed = f.has("timed");
      x.autoHints = f.has("autoHints");
      for (const k of ["kind", "points", "media", "state"])
        if (!x[k]) delete x[k];
      if (x.points) x.points = Number(x.points);
      if (x.count !== "all") x.count = Number(x.count);
      return x;
    };
    async function pool() {
      config = get();
      const v = ++version;
      $("#launch").disabled = true;
      $("#prepare").disabled = true;
      $("#pack-preview").replaceChildren();
      const data = await api("pool", config);
      if (v !== version || !ctx.alive()) return;
      available = data.available;
      const n =
        config.count === "all" ? available : Math.min(available, config.count);
      $("#available").textContent = fmt(data.available);
      $("#pool-message").textContent = n
        ? `Zestaw obejmie ${fmt(n)} pytań${config.count !== "all" && n < config.count ? " (całą dostępną pulę)" : ""}.`
        : "Zmień filtry, aby uzyskać pytania.";
      $("#launch").disabled = !n;
      $("#prepare").disabled = !n || !offlineAvailable;
    }
    const effective = () => {
      const c = get();
      if (c.count !== "all" && c.count > available) c.count = "all";
      return c;
    };
    action($("#filters"), "change", pool);
    action(
      $("#launch"),
      "click",
      busy($("#launch"), () => start(effective())),
    );
    action(
      $("#prepare"),
      "click",
      busy($("#prepare"), () => preparePack(effective(), $("#pack-preview"))),
    );
    action($("#preset"), "submit", async (e) => {
      e.preventDefault();
      const name = new FormData(e.target).get("name").trim();
      if (!name) return;
      const value = get();
      const { id } = await api("presets", { name, config: value });
      presets.push({ id, name, config: value });
      tell("Zapisano zestaw.");
      config = value;
      draw();
    });
    $$("[data-load]").forEach((el) =>
      action(el, "click", () => {
        config = { ...presets[+el.dataset.load].config };
        draw();
      }),
    );
    $$("[data-remove]").forEach((el) =>
      action(el, "click", async () => {
        const i = +el.dataset.remove;
        await api("presets/" + encodeURIComponent(presets[i].id), undefined, {
          method: "DELETE",
        });
        presets.splice(i, 1);
        draw();
      }),
    );
    pool().catch((e) => {
      if (ctx.alive()) $("#pool-message").textContent = e.message;
    });
  }
  draw();
}
export async function exam(ctx) {
  const d = await api("dashboard");
  if (!ctx.alive()) return;
  main.innerHTML =
    heading("Egzamin próbny", "Symulacja egzaminu teoretycznego kategorii B.") +
    `<div class="exam-intro">
      <section class="exam-sheet" aria-labelledby="exam-numbers">
        <span class="exam-mark">${icon("wheel", 29)}</span>
        <h2 id="exam-numbers">Parametry egzaminu</h2>
        <dl class="exam-facts">
          <div><dt>Liczba pytań</dt><dd>32</dd></div>
          <div><dt>Limit czasu</dt><dd>25 min</dd></div>
          <div><dt>Próg zaliczenia</dt><dd>68 / 74 pkt</dd></div>
        </dl>
      </section>
      <section class="panel exam-rules"><h2>Przebieg egzaminu</h2>
        <ul class="clean-list"><li>20 pytań podstawowych i 12 specjalistycznych.</li>
          <li>Możesz zmieniać odpowiedź do zatwierdzenia bieżącego pytania. Po przejściu dalej wybór jest ostateczny.</li>
          <li>Film obejrzysz jeden raz. Wyniki i opracowania zobaczysz po zakończeniu.</li></ul>
        ${notice(`Niespójność zakresu i formatu wyłącza z symulacji ${fmt(d.excluded)} pytań. Pytania te pozostają dostępne w nauce.`)}
        <button class="button primary" id="begin-exam">Rozpocznij egzamin ${icon("arrow", 18)}</button>
      </section></div>`;
  tryStart($("#begin-exam"), { mode: "exam" });
}
export async function library(ctx) {
  const { topics } = await api("topics");
  if (!ctx.alive()) return;
  main.innerHTML =
    heading(
      "Baza pytań",
      "Przeglądaj pytania Ministerstwa Infrastruktury dla kategorii B.",
    ) +
    `<div class="panel library-filters"><label>Szukaj po treści lub numerze<div class="search-input">${icon("search", 18)}<input type="search" id="q" placeholder="Wpisz fragment pytania lub ID"></div></label><label>Temat<select id="topic">${choices([["", "Wszystkie"], ...topics.map((t) => [t.name, topicLabel(t.name)])], "")}</select></label><label>Stan nauki<select id="state">${choices([["", "Wszystkie"], ...Object.entries(stateNames)], "")}</select></label></div><div class="results-tools"><div id="matches" tabindex="-1" aria-live="polite"></div><button id="clear-filters" class="link-button" hidden>Wyczyść filtry</button></div><div id="results"></div><div class="pager"></div>`;
  for (const id of ["q", "topic", "state"]) {
    const field = $("#" + id);
    field.value = ctx.params.get(id) || "";
    if (!field.value) field.value = "";
  }
  const pageSize = 24;
  const initialPage = Number(ctx.params.get("page") || 1);
  let offset = Number.isSafeInteger(initialPage) && initialPage > 0 && initialPage < 1000000 ? (initialPage - 1) * pageSize : 0;
  let version = 0, timer;
  ctx.cleanup(() => clearTimeout(timer));
  async function search(focusResults = false) {
    const v = ++version;
    const params = new URLSearchParams({
      q: $("#q").value,
      topic: $("#topic").value,
      state: $("#state").value,
      offset,
      limit: pageSize,
    });
    const { items, total } = await api("questions?" + params);
    if (!ctx.alive() || v !== version) return;
    if (offset > 0 && offset >= total) {
      offset = Math.max(0, Math.ceil(total / pageSize) - 1) * pageSize;
      return search(focusResults);
    }
    const filters = new URLSearchParams();
    for (const key of ["q", "topic", "state"]) {
      if (params.get(key)) filters.set(key, params.get(key));
    }
    $("#clear-filters").hidden = !filters.size;
    if (offset) filters.set("page", String(1 + offset / pageSize));
    history.replaceState(history.state, "", "#/baza" + (filters.size ? "?" + filters : ""));
    $("#matches").textContent = total ? `Pytania ${fmt(offset + 1)}–${fmt(Math.min(offset + pageSize, total))} z ${fmt(total)}` : "Wyniki: 0";
    $("#results").innerHTML = items.length
      ? `<div class="panel question-list">${items.map((q) => `<button class="question-row" data-id="${Number(q.id)}"><span class="id">#${Number(q.id)}</span><span><strong>${esc(q.text)}</strong><small>${esc(topicLabel(q.topic))} · ${Number(q.points)} pkt${q.bookmarked ? " · Zapisane" : ""}</small></span>${icon("chevron", 17)}</button>`).join("")}</div>`
      : empty(
          "Brak wyników",
          "Spróbuj zmienić filtry lub wpisać krótszą frazę.",
        );
    $$("[data-id]").forEach((el) =>
      tryStart(el, { ids: [Number(el.dataset.id)], count: "all" }),
    );
    $(".pager").innerHTML =
      `<button class="button secondary" id="prev" ${offset ? "" : "disabled"}>Poprzednia</button><span>${total ? Math.floor(offset / pageSize) + 1 : 0} / ${Math.ceil(total / pageSize)}</span><button class="button secondary" id="next" ${offset + pageSize < total ? "" : "disabled"}>Następna</button>`;
    action($("#prev"), "click", () => {
      offset -= pageSize;
      return search(true);
    });
    action($("#next"), "click", () => {
      offset += pageSize;
      return search(true);
    });
    if (focusResults) {
      $("#matches").focus({ preventScroll: true });
      $("#matches").scrollIntoView({ block: "start" });
    }
  }
  action($("#clear-filters"), "click", () => {
    for (const id of ["q", "topic", "state"]) $("#" + id).value = "";
    clearTimeout(timer);
    offset = 0;
    $("#q").focus();
    return search();
  });
  action($("#q"), "input", () => {
    offset = 0;
    version++;
    clearTimeout(timer);
    timer = setTimeout(
      () => ctx.alive() && search().catch((e) => tell(e.message)),
      180,
    );
  });
  for (const el of [$("#topic"), $("#state")])
    action(el, "change", () => {
      offset = 0;
      return search();
    });
  await search();
}
export async function stats(ctx) {
  const d = await api("dashboard");
  if (!ctx.alive()) return;
  const metrics = [
    ["Zobaczone", d.seen],
    ["Rozwiązane", d.solved],
    ["Poprawne za pierwszym razem", d.firstCorrect],
    ["Opanowane", d.mastered],
    ["Do powtórki", d.due],
    ["Błędy mimo pewności", d.highConfidenceErrors],
  ];
  main.innerHTML =
    heading("Statystyki", "Postępy w nauce kategorii B.") +
    `<div class="metrics-grid">${metrics.map(([label, n]) => `<section class="panel metric"><span>${label}</span><strong>${fmt(n)}</strong></section>`).join("")}</div><section class="panel block"><h2>Pokrycie tematów</h2>${(d.topics || []).map(shortTopic).join("")}</section>
 <div class="lower-grid"><section class="panel"><h2>Tematy z największą liczbą błędów</h2>${
   (d.topics || [])
     .filter((t) => t.attempts > t.correct)
     .sort((a, b) => b.attempts - b.correct - (a.attempts - a.correct))
     .slice(0, 6)
     .map(
       (t) =>
         `<div class="kv"><span>${esc(topicLabel(t.name))}</span><b>${fmt(t.attempts - t.correct)}</b></div>`,
     )
     .join("") || '<p class="muted-text">Brak błędnych odpowiedzi.</p>'
 }</section>
 <section class="panel"><h2>Zmiany katalogu</h2><div class="kv"><span>Dodane od ostatniej nauki</span><b>${fmt(d.added)}</b></div><div class="kv"><span>Zmienione</span><b>${fmt(d.changedSinceStudy)}</b></div><a class="text-link" href="#/kreator?state=changed">Ćwicz zmienione pytania ${icon("arrow", 16)}</a></section></div>
 <section class="panel block"><h2>Historia egzaminów</h2>${(d.exams || []).length ? d.exams.map((x) => `<a class="history-row" href="#/sesja/${encodeURIComponent(x.id)}"><span>${esc(date(x.finishedAt))}</span><b>${fmt(x.score)} / 74</b><span>${x.passed ? "Zaliczony" : "Niezaliczony"} ${icon("chevron", 15)}</span></a>`).join("") : '<p class="muted-text">Wynik pojawi się tu po zakończeniu pierwszego egzaminu.</p>'}</section>`;
}
