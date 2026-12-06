import {
  icon,
  esc,
  fmt,
  date,
  bytes,
  main,
  $,
  $$,
  heading,
  notice,
  empty,
  api,
  tell,
  action,
  answerShortcut,
  answerLegend,
  bindAnswerShortcuts,
  busy,
  go,
} from "./common.js";
import {
  answersBeforeVideoLoads,
  bindVideoSpeed,
  tryStudyAutoplay,
  videoSpeedControl,
} from "./media-preference.js";
import { isQuickFeedback, scheduleQuickAdvance } from "./feedback-mode.js";
import { createStudyHint } from "./study-hint.js";
import { feedbackHtml, optionLabel } from "./session.js";
export const offlineAvailable = window.isSecureContext && "serviceWorker" in navigator && "caches" in window;
export const offlineHint = window.isSecureContext
  ? "Ta przeglądarka nie obsługuje zapisu pakietów offline."
  : "Możesz uczyć się przez Wi-Fi. Pobieranie pakietów offline wymaga HTTPS lub adresu localhost na laptopie.";
let connection;
function database() {
  if (!connection)
    connection = new Promise((resolve, reject) => {
      const req = indexedDB.open("prawko-b-offline", 1);
      req.onupgradeneeded = () => {
        req.result.createObjectStore("packs", { keyPath: "id" });
        req.result.createObjectStore("attempts", { keyPath: "id" });
      };
      req.onsuccess = () => resolve(req.result);
      req.onerror = () => reject(req.error);
    });
  return connection;
}
async function read(store, id) {
  const db = await database();
  return new Promise((ok, no) => {
    const s = db.transaction(store).objectStore(store);
    const r = id === undefined ? s.getAll() : s.get(id);
    r.onsuccess = () => ok(r.result);
    r.onerror = () => no(r.error);
  });
}
async function write(stores, fn) {
  const db = await database();
  return new Promise((ok, no) => {
    const tx = db.transaction(stores, "readwrite");
    tx.oncomplete = ok;
    tx.onerror = () => no(tx.error);
    tx.onabort = () => no(tx.error || Error("Przerwano zapis."));
    fn(tx);
  });
}
const cacheName = (id) => "prawko-pakiet-" + id;
let syncing;
export async function syncAttempts() {
  if (!offlineAvailable || !navigator.onLine) return 0;
  if (syncing) return syncing;
  syncing = (async () => {
    const all = await read("attempts");
    for (let i = 0; i < all.length; i += 75) {
      const { accepted = [], stale = [] } = await api("offline/sync", {
        attempts: all.slice(i, i + 75),
      });
      await write(["attempts"], (tx) => {
        for (const id of accepted) tx.objectStore("attempts").delete(id);
      });
      if (stale.length)
        tell(`Wykryto starsze rewizje w ${fmt(stale.length)} próbach offline.`);
    }
    return all.length;
  })().finally(() => {
    syncing = null;
  });
  return syncing;
}
export async function preparePack(config, target) {
  if (!offlineAvailable) {
    target.innerHTML = notice(offlineHint);
    return;
  }
  const p = await api("offline/pack", config);
  if (!target.isConnected) return;
  if (!p.items.length || p.missingMedia?.length || Number(p.missingMedia) > 0) {
    target.innerHTML = notice(
      "Brakuje wymaganych materiałów w tym zestawie. Wybierz inny zakres lub wróć po zakończeniu importu.",
    );
    return;
  }
  const name = config.topics?.length
    ? config.topics.join(", ")
    : "Zestaw własny";
  target.innerHTML = `<div class="pack-preview"><p>${fmt(p.items.length)} pytań · ${bytes(p.bytes)}</p><label>Nazwa pakietu<input id="pack-name" value="${esc(name)}" maxlength="100"></label><button class="button primary wide" id="download-pack">Pobierz pakiet ${icon("download", 16)}</button><small id="download-progress" role="status"></small></div>`;
  const b = $("#download-pack", target);
  action(
    b,
    "click",
    busy(b, async () => {
      const id = crypto.randomUUID(),
        cache = await caches.open(cacheName(id));
      const paths = [
        ...new Set(p.items.map((i) => i.question.mediaUrl).filter(Boolean)),
      ];
      let actual = 0;
      try {
        for (let i = 0; i < paths.length; i++) {
          const u = new URL(paths[i], location.origin);
          if (u.origin !== location.origin || !u.pathname.startsWith("/media/"))
            throw Error("Niepoprawny adres materiału.");
          const res = await fetch(u, { cache: "no-store" });
          if (!res.ok || res.status !== 200)
            throw Error(
              "Nie udało się pobrać kompletnego medium. Powtórz pobieranie.",
            );
          actual += Number(res.headers.get("Content-Length")) || 0;
          await cache.put(u, res);
          $("#download-progress", target).textContent =
            `Media ${fmt(i + 1)} / ${fmt(paths.length)} · ${bytes(actual)}`;
        }
        const pack = {
          ...p,
          id,
          name: $("#pack-name", target).value.trim() || name,
          actualBytes: p.bytes,
          position: 0,
          correct: 0,
          feedback: null,
          stale: [],
        };
        await write(["packs"], (tx) => tx.objectStore("packs").put(pack));
        target.innerHTML =
          '<a href="#/offline" class="button secondary wide">Otwórz pakiety offline</a>';
        tell("Pakiet gotowy do nauki bez sieci.");
      } catch (error) {
        await caches.delete(cacheName(id));
        throw error;
      }
    }),
  );
}
async function inspectPack(p) {
  const stale = [];
  for (let i = 0; i < p.items.length; i += 100) {
    const items = p.items.slice(i, i + 100).map((row) => ({
      id: row.question.id,
      rev: row.question.rev,
      explanationVersion: row.explanationVersion,
    }));
    const r = await api("offline/status", { items });
    stale.push(...r.stale);
  }
  await write(["packs"], (tx) => {
    const s = tx.objectStore("packs");
    const r = s.get(p.id);
    r.onsuccess = () => {
      if (r.result) s.put({ ...r.result, stale, checkedAt: Date.now() });
    };
  });
  return stale;
}
export async function offline(ctx) {
  if (!offlineAvailable) {
    main.innerHTML = heading("Nauka offline") + empty("Pakiety offline są niedostępne", offlineHint, "#/kreator", "Utwórz zestaw do nauki online");
    return;
  }
  const [packs, queue] = await Promise.all([read("packs"), read("attempts")]);
  if (!ctx.alive()) return;
  main.innerHTML =
    heading(
      "Nauka offline",
      "Pobrane zestawy i próby zapisane na tym urządzeniu.",
    ) +
    `<div class="panel offline-status"><div>${icon("cloud")} <b>${navigator.onLine ? "Połączenie dostępne" : "Tryb offline"}</b><p>Próby oczekujące na synchronizację: ${fmt(queue.length)}</p></div><button class="button secondary" id="sync"${navigator.onLine ? "" : " disabled"}>Synchronizuj</button></div><div class="section-title"><h2>Moje pakiety</h2><a href="#/kreator">Przygotuj pakiet ${icon("arrow", 16)}</a></div><div class="topic-grid">${packs.map((p, i) => `<section class="panel"><div class="tag">${fmt(p.items.length)} pytań · ${bytes(p.actualBytes || p.bytes)}</div><h2>${esc(p.name)}</h2><p>Pobrano ${esc(date(p.createdAt))}</p><p id="fresh-${i}" class="hint">${p.stale?.length ? "Zestaw ma nieaktualne pozycje: " + fmt(p.stale.length) : ""}</p><div class="actions"><a class="button primary" href="#/pakiet/${encodeURIComponent(p.id)}">${p.position >= p.items.length ? "Podsumowanie" : p.position ? "Kontynuuj" : "Ucz się"}</a><button class="link-button" data-delete="${i}">Usuń</button></div></section>`).join("")}</div>` +
    (packs.length
      ? ""
      : empty(
          "Nie masz jeszcze pakietów",
          "W kreatorze wybierz pytania i sprawdź rozmiar materiałów przed pobraniem.",
          "#/kreator",
          "Otwórz kreator",
        ));
  action(
    $("#sync"),
    "click",
    busy($("#sync"), async () => {
      await syncAttempts();
      tell("Zakończono synchronizację.");
      await offline(ctx);
    }),
  );
  $$("[data-delete]").forEach((el) =>
    action(el, "click", async () => {
      const p = packs[+el.dataset.delete];
      if (!confirm(`Usunąć pakiet „${p.name}” z tego urządzenia?`)) return;
      await write(["packs"], (tx) => tx.objectStore("packs").delete(p.id));
      await caches.delete(cacheName(p.id));
      await offline(ctx);
    }),
  );
  if (navigator.onLine)
    for (const [i, p] of packs.entries()) {
      try {
        const stale = await inspectPack(p);
        if (!ctx.alive()) return;
        const el = $("#fresh-" + i);
        if (el)
          el.textContent = stale.length
            ? `Nieaktualne pytania lub opracowania: ${fmt(stale.length)}. Przygotuj nowy pakiet.`
            : "Sprawdzono aktualność zestawu.";
      } catch {
        if (ctx.alive() && $("#fresh-" + i))
          $("#fresh-" + i).textContent = "Nie udało się sprawdzić aktualności.";
      }
    }
}
export async function offlineSession(ctx) {
  bindAnswerShortcuts(ctx);
  let p = await read("packs", ctx.id);
  if (!p) throw Error("Nie znaleziono pakietu na tym urządzeniu.");
  let playbackRate = p.playbackRate ?? 1;
  let blobUrl = "";
  let cancelAdvance;
  let activeHint;
  ctx.cleanup(() => {
    cancelAdvance?.();
    activeHint?.dispose();
    if (blobUrl) URL.revokeObjectURL(blobUrl);
  });

  async function updatePack(stores, apply) {
    let saved;
    await write(stores, (tx) => {
      const packs = tx.objectStore("packs");
      const request = packs.get(ctx.id);
      request.onsuccess = () => {
        saved = request.result;
        if (saved && apply(saved, tx)) packs.put(saved);
      };
    });
    if (!saved) throw Error("Nie znaleziono pakietu na tym urządzeniu.");
    return saved;
  }

  function focusHeading(selector) {
    const title = $(selector);
    title.tabIndex = -1;
    window.scrollTo(0, 0);
    title.focus({ preventScroll: true });
  }

  async function draw(focus = false) {
    if (!ctx.alive()) return;
    cancelAdvance?.();
    activeHint?.dispose();
    activeHint = null;
    if (blobUrl) {
      URL.revokeObjectURL(blobUrl);
      blobUrl = "";
    }
    if (p.position >= p.items.length) {
      main.innerHTML =
        heading("Podsumowanie offline") +
        `<section class="panel"><h2>${esc(p.name)}</h2><div class="progress-number">${fmt(p.correct)} / ${fmt(p.items.length)}</div><p>Poprawne odpowiedzi</p><a class="button primary" href="#/offline">Wróć do pakietów</a></section>`;
      if (focus) focusHeading("h1");
      return;
    }
    const position = p.position,
      item = p.items[position],
      q = item.question;
    let choice = p.feedback?.selected || null,
      confidence = "";
    let hinted = p.hintedPosition === position;
    main.innerHTML =
      heading(
        "Nauka offline",
        `${p.name} · Pytanie ${p.position + 1} z ${p.items.length}`,
      ) +
      `<section class="panel session-card"><div class="question-meta">#${Number(q.id)} · ${Number(q.points)} pkt</div><h2>${esc(q.text)}</h2>${p.stale?.includes(q.id) ? notice("W katalogu jest nowsza wersja pytania lub opracowania. Otwórz aktualny zestaw online.") : ""}<div class="session-content"><div id="offline-media"></div><div class="answer-panel"><p id="local-media-status" class="hint" role="status" hidden></p><fieldset id="local-choices" class="answer-group ${q.kind === "TN" ? "binary-choices" : ""}" disabled><legend>${answerLegend(q.kind, p.feedback)}</legend>${Object.entries(
        q.options,
      )
        .map(
          ([k, v]) => {
            const shortcut = answerShortcut(q.kind, k);
            return `<button class="answer" data-k="${esc(k)}" ${shortcut ? `aria-keyshortcuts="${shortcut}"` : ""} aria-pressed="${choice === k}"><span class="answer-code"${q.kind === "TN" ? ' aria-hidden="true"' : ""}>${esc(shortcut || k)}</span><span>${esc(q.kind === "TN" ? optionLabel(q, k) : v)}</span></button>`;
          },
        )
        .join("")}</fieldset>${q.hint && !p.feedback ? '<aside class="study-hint" role="status" hidden></aside>' : ""}<span class="sr-only" id="local-quick-result" role="status" aria-atomic="true"></span>
  ${!p.feedback ? `<div id="local-actions"><label class="standalone-field">Pewność<select id="local-confidence"><option value="">Bez oceny</option><option value="sure">Wiem</option><option value="uncertain">Waham się</option><option value="guess">Zgaduję</option></select></label><button id="local-submit" class="button primary" disabled>Zatwierdź odpowiedź</button></div>` : ""}</div></div></section><div id="local-feedback"></div><a class="text-link block" href="#/offline">Wróć do pakietów</a>`;
    if (focus) focusHeading(".session-card h2");
    const mediaBox = $("#offline-media"),
      choices = $("#local-choices"),
      submit = $("#local-submit"),
      status = $("#local-media-status");
    let ready = !q.mediaUrl, failed = false, saving = false;
    const current = () => ctx.alive() && mediaBox.isConnected;
    const isVideo = q.mediaType === "video";
    if (q.hint && !p.feedback) {
      activeHint = createStudyHint($(".study-hint"), q.hint, () => {
        if (hinted || !current()) return;
        hinted = true;
        updatePack(["packs"], (pack) => {
          if (pack.position !== position || pack.feedback || pack.hintedPosition === position) return false;
          pack.hintedPosition = position;
          return true;
        }).catch(() => {
          if (current()) tell("Nie udało się zapisać użycia podpowiedzi w pakiecie.");
        });
      });
    }

    function refreshChoices() {
      if (!current()) return;
      const immediate = isVideo && answersBeforeVideoLoads();
      choices.disabled = !!p.feedback || saving || failed || (!ready && !immediate);
      activeHint?.update(!choices.disabled && !choice, hinted);
      if (submit) submit.disabled = choices.disabled || !choice;
      status.hidden = !!p.feedback || !isVideo || ready || failed;
      if (!status.hidden)
        status.textContent = immediate
          ? "Film się ładuje. Możesz już odpowiedzieć."
          : "Odpowiedzi pojawią się po załadowaniu pierwszej klatki.";
    }

    function unavailable(message) {
      if (!current()) return;
      failed = true;
      mediaBox.classList.remove("media-box");
      mediaBox.innerHTML = notice(message);
      refreshChoices();
    }

    async function loadMedia() {
      const cache = await caches.open(cacheName(p.id));
      const response = await cache.match(q.mediaUrl);
      if (!current()) return;
      if (!response) {
        unavailable("Brakuje pliku w pamięci urządzenia. Pobierz pakiet ponownie.");
        return;
      }
      const blob = await response.blob();
      if (!current()) return;
      blobUrl = URL.createObjectURL(blob);
      mediaBox.className = "media-box";
      const m = document.createElement(q.mediaType === "image" ? "img" : "video");
      if (m.tagName === "IMG") m.alt = "Materiał do pytania";
      else {
        m.controls = true;
        m.playsInline = true;
        m.preload = "auto";
      }
      m.addEventListener(m.tagName === "IMG" ? "load" : "loadeddata", () => {
        if (!current() || !m.isConnected) return;
        ready = true;
        refreshChoices();
        if (isVideo && !p.feedback && !saving) tryStudyAutoplay(m);
      }, { once: true });
      m.onerror = () => unavailable("Nie udało się odczytać materiału. Pobierz pakiet ponownie.");
      m.src = blobUrl;
      mediaBox.append(m);
      if (m.tagName === "VIDEO") {
        mediaBox.insertAdjacentHTML("beforeend", videoSpeedControl);
        bindVideoSpeed(m, $(".speed select", mediaBox), playbackRate, (rate) => {
          if (!current() || !m.isConnected) return;
          playbackRate = rate;
          updatePack(["packs"], (pack) => {
            pack.playbackRate = rate;
            return true;
          }).catch(() => {
            if (current()) tell("Nie udało się zapisać prędkości filmu w pakiecie.");
          });
        });
      }
    }

    refreshChoices();
    if (q.mediaUrl)
      loadMedia().catch(() => unavailable("Nie udało się odczytać materiału. Pobierz pakiet ponownie."));
    function showFeedback() {
      const quick = isQuickFeedback();
      const panel = $("#local-feedback");
      if (quick) {
        $("#local-actions")?.remove();
        choices.disabled = true;
        choices.classList.add("quick-answer-feedback");
        $("legend", choices).textContent = "Odpowiedzi";
        for (const button of $$("[data-k]", choices)) {
          const key = button.dataset.k;
          button.setAttribute("aria-pressed", String(key === p.feedback.selected));
          if (key !== item.answer && key !== p.feedback.selected) continue;
          const correct = key === item.answer;
          button.classList.add(correct ? "correct" : "incorrect");
          button.insertAdjacentHTML("beforeend", `<span class="answer-dot" aria-hidden="true">${icon(correct ? "check" : "x", 14)}</span>`);
        }
        $("#local-quick-result").textContent = `${p.feedback.correct ? "" : "Błędna odpowiedź. "}Poprawna odpowiedź: ${optionLabel(q, item.answer)}.`;
        $(".answer.correct", choices)?.scrollIntoView({ block: "nearest" });
      } else {
        panel.innerHTML = feedbackHtml(q, {
          ...p.feedback,
          answer: item.answer,
          explanation: item.explanation,
        });
        $$("[data-related],[data-seek]", panel).forEach((el) => el.remove());
      }
      panel.insertAdjacentHTML("beforeend", `<button id="local-next" class="button primary block"${quick ? " hidden" : ""}>Dalej</button>`);
      const next = $("#local-next", panel);
      async function advance() {
        if (!current() || next.disabled) return;
        next.disabled = true;
        try {
          const saved = await updatePack(["packs"], (pack) => {
            if (!current() || pack.position !== position || !pack.feedback) return false;
            pack.position++;
            pack.feedback = null;
            delete pack.hintedPosition;
            return true;
          });
          if (!current()) return;
          p = saved;
          await draw(saved.position !== position);
        } catch (error) {
          if (!current()) return;
          next.hidden = false;
          next.disabled = false;
          tell(error.message || "Nie udało się przejść dalej. Spróbuj ponownie.");
        }
      }
      action(next, "click", advance);
      if (quick) cancelAdvance = scheduleQuickAdvance(advance);
    }

    if (p.feedback) {
      showFeedback();
      return;
    }
    const opened = Date.now();
    $$("[data-k]").forEach((el) =>
      action(el, "click", () => {
        choice = el.dataset.k;
        $$("[data-k]").forEach((b) =>
          b.setAttribute("aria-pressed", String(b === el)),
        );
        refreshChoices();
      }),
    );
    action(
      $("#local-confidence"),
      "change",
      (e) => (confidence = e.target.value),
    );
    async function submitAnswer(selected) {
      if (!selected || choices.disabled || saving) return;
      saving = true;
      refreshChoices();
      const at = Date.now(),
        attempt = {
          id: crypto.randomUUID(),
          questionId: q.id,
          rev: q.rev,
          choice: selected,
          confidence,
          at,
          timeMs: Math.max(0, at - opened),
        };
      try {
        p = await updatePack(["packs", "attempts"], (saved, tx) => {
          if (saved.position !== position || saved.feedback) return false;
          saved.feedback = {
            selected: attempt.choice,
            correct: attempt.choice === item.answer,
          };
          saved.correct += Number(saved.feedback.correct);
          tx.objectStore("attempts").add({ ...attempt, hinted: hinted || saved.hintedPosition === position });
          return true;
        });
      } finally {
        saving = false;
        refreshChoices();
      }
      if (current()) {
        if (p.position === position && p.feedback && isQuickFeedback()) showFeedback();
        else await draw(p.position !== position);
      }
      syncAttempts().catch(() => {});
    }
    action(submit, "click", () => submitAnswer(choice));
    action(choices, "quick-answer", e => submitAnswer(e.target.dataset.k));
  }
  await draw();
}
