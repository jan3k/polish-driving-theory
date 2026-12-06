import {
  icon,
  esc,
  fmt,
  main,
  $,
  $$,
  heading,
  notice,
  api,
  tell,
  action,
  answerShortcut,
  answerLegend,
  bindAnswerShortcuts,
  busy,
  go,
  start,
  linkSource,
  topicLabel,
} from "./common.js";
import { answersBeforeVideoLoads, videoSpeedControl, bindVideoSpeed, tryStudyAutoplay } from "./media-preference.js";
import { isQuickFeedback, scheduleQuickAdvance } from "./feedback-mode.js";
import { createStudyHint } from "./study-hint.js";

export const statuses = {
  missing: "Brak opracowania",
  draft: "Szkic AI",
  source_checked: "Sprawdzone względem źródła",
  human_reviewed: "Recenzja człowieka",
  disputed: "Opracowanie sporne",
  stale: "Opracowanie nieaktualne",
};
export const optionLabel = (q, k) =>
  k == null
    ? "Brak odpowiedzi"
    : q.kind === "TN"
      ? k === "T"
        ? "Tak"
        : "Nie"
      : `${k}. ${q.options[k] ?? ""}`;
export function explanationHtml(ex) {
  if (!ex || !ex.status || ex.status === "missing")
    return notice(
      "Brak zweryfikowanego opracowania tego pytania. Poprawną odpowiedź wskazuje klucz MI.",
    );
  let html = `<div class="explanation"><span class="tag">${esc(statuses[ex.status] || ex.status)}</span>`;
  if (ex.status === "stale" || ex.status === "disputed")
    return (
      html +
      notice(
        ex.reason ||
          "Treść wymaga ponownego sprawdzenia. Obowiązuje odpowiedź z klucza MI.",
      ) +
      (ex.url
        ? "<p>" +
          linkSource(ex.url, ex.source || "Podstawa zgłoszenia") +
          " " +
          esc(ex.unit) +
          "</p>"
        : "") +
      "</div>"
    );
  if (ex.summary) html += `<h3>Dlaczego?</h3><p>${esc(ex.summary)}</p>`;
  for (const [k, v] of Object.entries(ex.options || {}))
    html += `<p><b>${esc({ T: "Tak", N: "Nie" }[k] || k)}.</b> ${esc(v)}</p>`;
  for (const [k, label] of [
    ["media_evidence", "Na materiale"],
    ["rule", "Zapamiętaj"],
    ["exception", "Wyjątek"],
    ["trap", "Zwróć uwagę"],
  ])
    if (ex[k]) html += `<p><b>${label}.</b> ${esc(ex[k])}</p>`;
  if (ex.source)
    html += `<p class="hint">Źródło: ${linkSource(ex.url, ex.source)} ${esc(ex.unit)}</p>`;
  for (const ref of ex.references || [])
    if (ref.url)
      html += `<p class="hint">Dodatkowe źródło: ${linkSource(ref.url, ref.source || ref.url)} ${esc(ref.unit)}</p>`;
  return html + "</div>";
}
export function feedbackHtml(q, feedback) {
  return `<section class="feedback ${feedback.correct ? "yes" : "no"}"><h2>${icon(feedback.correct ? "check" : "x", 21)} ${feedback.correct ? "Poprawna odpowiedź" : "Błędna odpowiedź"}</h2><p>Twój wybór: <strong>${esc(optionLabel(q, feedback.selected))}</strong></p><p>Klucz MI: <strong>${esc(optionLabel(q, feedback.answer))}</strong></p>${explanationHtml(feedback.explanation)}${relatedHtml(feedback.explanation)}</section>`;
}
function relatedHtml(ex) {
  if (!ex || !["source_checked", "human_reviewed"].includes(ex.status))
    return "";
  let html = "";
  if (ex.related?.id && ex.related.difference)
    html += `<div class="related"><h3>Podobne pytanie</h3><p>${esc(ex.related.difference)}</p><button class="link-button" data-related="${Number(ex.related.id)}">Ćwicz pytanie #${Number(ex.related.id)} ${icon("arrow", 15)}</button></div>`;
  if (Number.isFinite(ex.timestamp_seconds) && ex.timestamp_seconds >= 0)
    html += `<button class="button secondary" data-seek="${ex.timestamp_seconds}">${icon("play", 16)} Kluczowy moment · ${seconds(ex.timestamp_seconds * 1000)}</button>`;
  return html;
}
function bindRelated(container, m) {
  $$("[data-related]", container).forEach((el) =>
    action(
      el,
      "click",
      busy(el, () =>
        start({ ids: [Number(el.dataset.related)], count: "all" }),
      ),
    ),
  );
  $$("[data-seek]", container).forEach((el) => {
    if (!m) {
      el.hidden = true;
      return;
    }
    action(el, "click", async () => {
      if (m.readyState < 1) {
        m.preload = "auto";
        m.load();
        await new Promise((ok, no) => {
          m.addEventListener("loadedmetadata", ok, { once: true });
          m.addEventListener(
            "error",
            () => no(Error("Nie udało się odczytać filmu.")),
            { once: true },
          );
        });
      }
      m.currentTime = Number(el.dataset.seek);
      m.scrollIntoView({ block: "center" });
      await m.play();
    });
  });
}
function mediaMarkup(q, exam) {
  if (q.mediaType === "none") return "";
  if (q.mediaType === "image")
    return `<img id="question-media" alt="Materiał do bieżącego pytania"><button type="button" class="media-expand" aria-label="Powiększ zdjęcie">${icon("expand", 18)}</button>`;
  return `<video id="question-media" playsinline preload="auto" ${exam ? "disablepictureinpicture disableremoteplayback" : "controls"}></video><button class="video-expand" type="button" aria-label="Powiększ film" aria-pressed="false">${icon("expand", 18)}</button>${videoSpeedControl}`;
}
function videoExpansion(box) {
  const button = box.querySelector(".video-expand");
  const active = () => box.classList.contains("expanded-video");
  function display(expanded) {
    box.classList.toggle("expanded-video", expanded);
    button.setAttribute(
      "aria-label",
      expanded ? "Zmniejsz film" : "Powiększ film",
    );
    button.setAttribute("aria-pressed", String(expanded));
    button.innerHTML = icon(expanded ? "x" : "expand", 18);
  }
  function close() {
    if (!active()) return;
    display(false);
    if (document.fullscreenElement === box)
      document.exitFullscreen().catch(() => {});
    if (button.isConnected) button.focus({ preventScroll: true });
  }
  const nativeChange = () => {
    if (active() && !document.fullscreenElement) close();
  };
  const keydown = (event) => {
    if (active() && event.key === "Escape") {
      event.preventDefault();
      close();
    }
  };
  button.onclick = () => {
    if (active()) return close();
    display(true);
    if (document.fullscreenEnabled && box.requestFullscreen)
      box.requestFullscreen().catch(() => {});
  };
  document.addEventListener("fullscreenchange", nativeChange);
  document.addEventListener("keydown", keydown);
  return {
    close,
    dispose() {
      close();
      document.removeEventListener("fullscreenchange", nativeChange);
      document.removeEventListener("keydown", keydown);
    },
  };
}
function studyTools(q) {
  return `<section class="panel study-tools"><h2>Moja nauka</h2><div class="actions"><button id="bookmark" class="button secondary">${icon("bookmark", 16)} ${q.bookmarked ? "Usuń z zapisanych" : "Zapisz pytanie"}</button><button class="button secondary" id="review">Nie rozumiem · powtórz</button></div><details><summary>Notatka i zgłoszenie problemu</summary><form id="note-form"><label>Moja notatka<textarea name="note" rows="2" maxlength="4000">${esc(q.note)}</textarea></label><button class="button secondary">Zapisz notatkę</button></form><form id="problem-form"><label>Zgłoś problem<textarea required name="problem" rows="2" maxlength="2000"></textarea></label><button class="button secondary">Wyślij zgłoszenie</button></form></details></section>`;
}
function bindTools(q) {
  const save = (body) => api("question/" + q.id, body);
  action(
    $("#bookmark"),
    "click",
    busy($("#bookmark"), async () => {
      await save({ bookmarked: !q.bookmarked });
      q.bookmarked = !q.bookmarked;
      $("#bookmark").innerHTML =
        icon("bookmark", 16) +
        (q.bookmarked ? " Usuń z zapisanych" : " Zapisz pytanie");
    }),
  );
  action(
    $("#review"),
    "click",
    busy($("#review"), async () => {
      await save({ review: true });
      tell("Pytanie dodano do ponownej nauki.");
    }),
  );
  for (const name of ["note", "problem"])
    action($("#" + name + "-form"), "submit", async (e) => {
      e.preventDefault();
      const value = new FormData(e.target).get(name);
      await save({ [name]: value });
      if (name === "problem") e.target.reset();
      tell(name === "note" ? "Zapisano notatkę." : "Zapisano zgłoszenie.");
    });
}
const seconds = (ms) => {
  const s = Math.ceil(Math.max(0, ms) / 1000);
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
};
function showResult(s) {
  const r = s.result;
  const exam = s.mode === "exam";
  main.innerHTML =
    heading(exam ? "Wynik egzaminu" : "Podsumowanie sesji") +
    `<section class="panel result-card"><span class="icon-tile ${r.passed === false ? "sand" : "sage"}">${icon("flag")}</span><h2>${exam ? (r.passed ? "Egzamin zaliczony" : "Egzamin niezaliczony") : "Sesja zakończona"}</h2><div class="progress-number">${fmt(exam ? r.score : r.correct)} <small>/ ${fmt(exam ? r.maxScore : r.total)}</small></div><p>${exam ? "Punkty uzyskane w symulacji" : "Poprawne odpowiedzi w tej sesji"}</p>${s.mode === "mastery" ? `<p>Pierwsza runda: ${fmt(r.firstRound?.correct)} z ${fmt(r.firstRound?.total)} poprawnych.</p>` : ""}<div class="actions"><a href="#/" class="button primary">Wróć na pulpit</a><a href="#/powtorki" class="button secondary">Powtórki</a></div></section><h2 class="block">Przegląd odpowiedzi</h2><div id="result-items"></div>`;
  const perPage = 30;
  function renderPage(page) {
    const first = page * perPage;
    $("#result-items").innerHTML =
      r.items
        .slice(first, first + perPage)
        .map(
          (item, i) =>
            `<details class="panel result-item"><summary><span class="${item.correct ? "good" : "bad"}">${icon(item.correct ? "check" : "x", 18)}</span><span>${first + i + 1}. ${esc(item.question.text)}</span></summary>${item.question.mediaUrl ? `<div class="media-box">${item.question.mediaType === "image" ? `<img loading="lazy" src="${esc(item.question.mediaUrl)}" alt="Materiał do pytania">` : `<video preload="none" controls playsinline src="${esc(item.question.mediaUrl)}"></video>`}</div>` : ""}${feedbackHtml(item.question, item)}</details>`,
        )
        .join("") +
      (r.items.length > perPage
        ? `<div class="pager"><button class="button secondary" id="older" ${page ? "" : "disabled"}>Poprzednia</button><span>${page + 1} / ${Math.ceil(r.items.length / perPage)}</span><button class="button secondary" id="newer" ${first + perPage < r.items.length ? "" : "disabled"}>Następna</button></div>`
        : "");
    $$(".result-item").forEach((el) =>
      bindRelated(el, el.querySelector("video")),
    );
    action($("#older"), "click", () => renderPage(page - 1));
    action($("#newer"), "click", () => renderPage(page + 1));
  }
  renderPage(0);
}
export async function session(ctx) {
  bindAnswerShortcuts(ctx);
  const path = "sessions/" + encodeURIComponent(ctx.id);
  let s,
    key = "",
    confidence = "",
    offset = 0,
    clockJob = null,
    request = Promise.resolve(),
    expired = false,
    mediaFailed = false;
  let stalled, expansion, browserReady;
  let submitting = false;
  let hint, answersAvailable = false, pendingAnswers = 0;
  const syncHint = () => hint?.update(answersAvailable && !s.selected && pendingAnswers === 0, s.hinted);
  ctx.cleanup(() => hint?.dispose());
  let applyVideoSpeed, pendingSpeed;
  let cancelQuickAdvance, advancingKey, retryQuickAdvance = false;
  function clearQuickAdvance() {
    cancelQuickAdvance?.();
    cancelQuickAdvance = undefined;
    retryQuickAdvance = false;
  }
  ctx.cleanup(clearQuickAdvance);
  ctx.cleanup(() => expansion?.dispose());
  ctx.cleanup(() => clearTimeout(stalled));
  const update = async (fn) => {
    request = request
      .then(async () => {
        if (!ctx.alive()) return;
        const next = await fn();
        if (next && ctx.alive()) render(next);
      })
      .catch((e) => {
        if (ctx.alive()) tell(e.message);
      });
    await request;
  };
  const emit = (actionName, extra = {}) => {
    const position = s.position,
      round = s.round;
    return update(() =>
      api(path + "/event", { position, round, action: actionName, ...extra }),
    );
  };
  const refresh = () => update(() => api(path));
  async function answer(action, details) {
    pendingAnswers++;
    syncHint();
    try {
      await emit(action, details);
    } finally {
      pendingAnswers--;
      syncHint();
    }
  }
  const clock = () => {
    if (!ctx.alive()) {
      clearInterval(clockJob);
      return;
    }
    const now = Date.now() + offset;
    const output = $("#timer");
    if (!output || !s) return;
    const label = [
      s.examDeadline ? `Egzamin ${seconds(s.examDeadline - now)}` : "",
      s.deadline ? `Pytanie ${seconds(s.deadline - now)}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
    if (output.textContent !== label) output.textContent = label;
    if (!expired && [s.deadline, s.examDeadline].some((d) => d && now >= d)) {
      expired = true;
      refresh().finally(() => {
        if (ctx.alive()) expired = false;
      });
    }
  };
  function reportError() {
    if (
      !ctx.alive() ||
      mediaFailed ||
      s.phase === "technical" ||
      s.phase === "feedback"
    )
      return;
    mediaFailed = true;
    answersAvailable = false;
    syncHint();
    const el = $("#answer-area");
    if (el) el.inert = true;
    emit("mediaError");
  }
  function setupMedia(q, exam) {
    const m = $("#question-media");
    if (q.media && !q.mediaReady) {
      if (s.phase !== "technical") queueMicrotask(reportError);
      return;
    }
    if (!m) {
      if (s.phase === "loading") queueMicrotask(() => emit("ready"));
      return;
    }
    const pos = s.position,
      round = s.round;
    const stillHere = () =>
      ctx.alive() &&
      s.position === pos &&
      s.round === round &&
      m === document.querySelector("#question-media");
    m.addEventListener("error", () => {
      if (stillHere()) reportError();
    });
    const ready = () => {
      if (!stillHere() || mediaFailed) return;
      browserReady = true;
      if (!exam && m.tagName === "VIDEO" && !submitting && ["loading", "answer"].includes(s.phase))
        tryStudyAutoplay(m);
      if (s.phase === "loading") emit("ready");
      else if (s.phase === "answer") render(s);
      else $("#answer-area").inert = false;
    };
    if (m.tagName === "IMG") m.addEventListener("load", ready, { once: true });
    else {
      expansion = videoExpansion($("#media-box"));
      m.addEventListener("loadeddata", ready, { once: true });
      m.addEventListener("playing", () => {
        clearTimeout(stalled);
        if (stillHere() && exam) $("#play-video").hidden = true;
        if (stillHere() && s.phase === "media") emit("videoPlaying");
      });
      if (exam) action($("#play-video"), "click", () => m.play().catch(reportError));
      m.addEventListener("waiting", () => {
        clearTimeout(stalled);
        if (stillHere() && exam && s.phase === "media")
          stalled = setTimeout(() => {
            if (stillHere() && s.phase === "media" && m.readyState < 3)
              reportError();
          }, 6000);
      });
      m.addEventListener("ended", () => {
        clearTimeout(stalled);
        if (stillHere() && s.phase === "media") emit("videoEnded");
      });
      applyVideoSpeed = bindVideoSpeed(m, $(".speed select"), s.playbackRate, async (rate) => {
        if (!stillHere()) return;
        const change = { rate };
        pendingSpeed = change;
        await emit("playbackRate", { playbackRate: rate });
        if (pendingSpeed !== change) return;
        pendingSpeed = undefined;
        if (stillHere()) applyVideoSpeed(s.playbackRate);
      });
    }
    m.src = q.mediaUrl;
    action($(".media-expand"), "click", () => {
      const dialog = document.createElement("dialog");
      dialog.className = "image-dialog";
      dialog.innerHTML = `<button class="button secondary">Zamknij</button><img src="${esc(q.mediaUrl)}" alt="Powiększony materiał do pytania">`;
      document.body.append(dialog);
      dialog.addEventListener("close", () => dialog.remove());
      dialog.querySelector("button").onclick = () => dialog.close();
      dialog.showModal();
    });
  }
  function render(next) {
    const previous = s;
    s = next;
    if (previous !== next) {
      offset = s.serverNow - Date.now();
      expired = false;
    }
    if (s.status === "finished") {
      hint?.dispose();
      hint = undefined;
      clearQuickAdvance();
      clearInterval(clockJob);
      expansion?.dispose();
      showResult(s);
      if (previous?.phase === "feedback") {
        const title = $(".page-heading h1");
        title.tabIndex = -1;
        window.scrollTo(0, 0);
        title.focus({ preventScroll: true });
      }
      return;
    }
    const q = s.question,
      exam = s.mode === "exam",
      feedback = !exam && s.phase === "feedback" ? s.feedback : null,
      quick = Boolean(feedback && isQuickFeedback()),
      studyVideo = !exam && q.mediaType === "video",
      newKey = `${s.round}/${s.position}/${q.rev}`;
    const fresh = key !== newKey;
    if (fresh || !quick) clearQuickAdvance();
    if (fresh) {
      hint?.dispose();
      hint = undefined;
      expansion?.dispose();
      expansion = undefined;
      applyVideoSpeed = undefined;
      pendingSpeed = undefined;
      browserReady = !q.media;
      key = newKey;
      confidence = "";
      mediaFailed = false;
      clearTimeout(stalled);
      main.innerHTML = `<div class="session-bar"><div class="session-type">${icon(exam ? "wheel" : "book")} ${exam ? "Egzamin próbny" : s.mode === "mastery" ? "Zaliczenie działu" : "Nauka"}</div><span class="timer" id="timer" role="timer"></span></div>
   <div class="session-progress"><span>Pytanie ${fmt(s.position)} z ${fmt(s.total)}${s.mode === "mastery" ? ` · Runda ${fmt(s.round)}` : ""}</span><progress value="${Number(s.position - 1)}" max="${Number(s.total)}" aria-label="Postęp sesji"></progress></div>
   <section class="panel session-card"><div class="question-meta"><span>#${Number(q.id)}</span><span>${Number(q.points)} pkt</span><span>${esc(topicLabel(q.topic))}</span></div><h1 tabindex="-1">${esc(q.text)}</h1>
   ${q.issue && !exam ? notice("Zakres urzędowy jest niespójny z formatem odpowiedzi. Pytanie dostępne w nauce.") : ""}
   <div class="session-content">${q.media ? `<div class="media-box" id="media-box">${mediaMarkup(q, exam)}</div>` : ""}<div class="answer-panel"><div id="phase" role="status"></div>${exam && q.mediaType === "video" ? '<button class="button secondary" id="play-video" hidden>Odtwórz film</button>' : ""}<div id="answer-area"></div>${!exam && q.hint ? '<aside class="study-hint" role="status" hidden></aside>' : ""}</div></div></section><div id="feedback-area"></div>
   <div class="session-bottom"><a class="text-link" href="#/">Wróć na pulpit</a><button type="button" class="link-button" id="finish">Zakończ sesję</button></div>`;
      if (!exam && q.hint) {
        hint = createStudyHint($(".study-hint"), q.hint, () =>
          emit("hintShown", s.phase === "loading" ? { beforeVideo: true } : {}),
        );
      }
      action($("#finish"), "click", () => {
        if (
          confirm(
            exam
              ? "Zakończyć egzamin i obliczyć wynik?"
              : "Zakończyć sesję z bieżącym wynikiem?",
          )
        )
          return emit("finish");
      });
      setupMedia(q, exam);
      if (previous && (previous.position !== s.position || previous.round !== s.round)) {
        window.scrollTo(0, 0);
        $(".session-card h1").focus({ preventScroll: true });
      }
    }
    const m = $("#question-media"),
      mediaBox = $("#media-box");
    if (mediaBox)
      mediaBox.hidden =
        exam && ["loading", "read", "technical"].includes(s.phase);
    const phase = $("#phase");
    if (applyVideoSpeed) {
      if (!pendingSpeed) applyVideoSpeed(s.playbackRate);
      if (exam) {
        const control = $(".speed");
        if (s.phase === "read" && control.parentNode === mediaBox)
          phase.before(control);
        else if (s.phase !== "read" && control.parentNode !== mediaBox)
          mediaBox.append(control);
      }
    }
    const area = $("#answer-area");
    const immediate = studyVideo && answersBeforeVideoLoads();
    const canAnswer = !mediaFailed && (browserReady || (immediate && q.mediaReady));
    const choosingEarly = s.phase === "loading" && immediate && q.mediaReady;
    answersAvailable = canAnswer && (s.phase === "answer" || choosingEarly);
    syncHint();
    area.inert = !canAnswer && s.phase !== "feedback";
    if (s.phase !== "media" && exam) expansion?.close();
    const canPlayExamVideo = exam && m?.tagName === "VIDEO" &&
      (s.phase === "media" || (s.phase === "answer" && q.scope === "special"));
    const playButton = $("#play-video");
    if (playButton && !canPlayExamVideo) playButton.hidden = true;
    if (s.phase === "technical") {
      phase.innerHTML =
        notice(
          exam
            ? "Błąd materiału przerwał egzamin bez oceny. Rozpocznij nową symulację."
            : "Nie udało się wczytać wymaganego materiału. Próba nie została oceniona.",
        ) +
        (exam
          ? '<a class="button primary" href="#/egzamin">Nowy egzamin</a>'
          : '<button id="retry-media" class="button secondary">Wczytaj ponownie</button> <button id="skip-media" class="link-button">Odłóż pytanie</button>');
      action($("#skip-media"), "click", () => emit("skip"));
      if (!exam)
        action($("#retry-media"), "click", async () => {
          const stillHere = () => ctx.alive() && key === newKey && s.phase === "technical";
          const v = await api(path);
          if (!stillHere() || v.position !== s.position || v.round !== s.round) return;
          if (v.question.mediaReady) {
            const probe = document.createElement(
              v.question.mediaType === "image" ? "img" : "video",
            );
            probe.preload = "auto";
            probe.addEventListener(
              v.question.mediaType === "image" ? "load" : "loadeddata",
              () => {
                if (!stillHere()) return;
                key = "";
                mediaFailed = false;
                emit("ready");
              },
              { once: true },
            );
            probe.onerror = () => { if (stillHere()) tell("Materiał nadal jest niedostępny."); };
            probe.src = v.question.mediaUrl;
          } else tell("Materiał nadal oczekuje na przygotowanie.");
        });
      area.replaceChildren();
      return;
    }
    if (s.phase === "read") {
      phase.innerHTML = `${notice("Przeczytaj pytanie. Rozpocznij prezentację, gdy będziesz gotowy.")}<button class="button primary" id="start-material">Rozpocznij ${icon("play", 16)}</button>`;
      action(
        $("#start-material"),
        "click",
        busy($("#start-material"), () => emit("start")),
      );
    } else if (studyVideo && !browserReady && ["loading", "answer"].includes(s.phase))
      phase.innerHTML = immediate
        ? '<p class="hint">Film się ładuje. Możesz już odpowiedzieć.</p>'
        : '<p class="hint">Odpowiedzi pojawią się po załadowaniu pierwszej klatki.</p>';
    else if (s.phase === "loading")
      phase.innerHTML = '<p class="hint">Przygotowywanie pytania…</p>';
    else if (s.phase === "media")
      phase.innerHTML =
        '<p class="hint">Obejrzyj film. Po projekcji rozpocznie się czas na odpowiedź.</p>';
    else if (!quick) phase.replaceChildren();
    if (
      exam &&
      m?.tagName === "VIDEO" &&
      ["answer", "media"].includes(s.phase)
    ) {
      if (fresh && q.scope === "basic") {
        const seek = () => {
          if (!ctx.alive() || !Number.isFinite(m.duration)) return;
          if (s.phase === "answer") {
            m.pause();
            m.currentTime = Math.max(0, m.duration - 0.04);
          } else if (s.mediaStartedAt) {
            const elapsed = Math.max(
              0,
              (Date.now() + offset - s.mediaStartedAt) * s.playbackRate / 1000,
            );
            if (elapsed >= m.duration) {
              reportError();
              return;
            }
            m.currentTime = elapsed;
          }
        };
        if (m.readyState >= 1) seek();
        else m.addEventListener("loadedmetadata", seek, { once: true });
      }
      const shouldPlay = canPlayExamVideo &&
        (previous?.phase !== s.phase ||
          previous?.position !== s.position ||
          previous?.round !== s.round);
      if (shouldPlay && !m.ended) {
        m.play().catch(() => {
          if (ctx.alive() && key === newKey && !m.ended && s.phase === next.phase)
            playButton.hidden = false;
        });
      }
    }
    if ((!["answer", "feedback"].includes(s.phase) && !choosingEarly) ||
        (s.phase === "answer" && studyVideo && !canAnswer)) {
      area.replaceChildren();
      clock();
      return;
    }
    const focusChoice = document.activeElement?.dataset.choice;
    area.innerHTML = `<fieldset class="answer-group ${q.kind === "TN" ? "binary-choices" : ""} ${quick ? "quick-answer-feedback" : ""}"><legend>${answerLegend(q.kind, feedback)}</legend>${Object.entries(
      q.options,
    )
      .map(
        ([k, v]) => {
          const shortcut = answerShortcut(q.kind, k);
          return `<button type="button" class="answer ${s.selected === k ? "selected" : ""} ${feedback ? (feedback.answer === k ? "correct" : s.selected === k ? "incorrect" : "") : ""}" data-choice="${esc(k)}" ${shortcut ? `aria-keyshortcuts="${shortcut}"` : ""} aria-pressed="${s.selected === k}" ${feedback ? "disabled" : ""}><span class="answer-code"${q.kind === "TN" ? ' aria-hidden="true"' : ""}>${esc(shortcut || k)}</span><span>${esc(q.kind === "TN" ? optionLabel(q, k) : v)}</span><span class="answer-dot" aria-hidden="true">${feedback && feedback.answer === k ? icon("check", 14) : feedback && s.selected === k ? icon("x", 14) : ""}</span></button>`;
        },
      )
      .join("")}</fieldset>`;
    if (!exam && !feedback)
      area.innerHTML += `<fieldset class="confidence"><legend>Pewność <small>(opcjonalnie)</small></legend>${[
        ["sure", "Wiem"],
        ["uncertain", "Waham się"],
        ["guess", "Zgaduję"],
      ]
        .map(
          ([k, v]) =>
            `<label><input type="radio" name="confidence" value="${k}" ${k === confidence ? "checked" : ""}><span>${v}</span></label>`,
        )
        .join("")}</fieldset>`;
    if (!feedback)
      area.innerHTML += `<button id="submit-choice" class="button primary" ${!s.selected && !exam ? "disabled" : ""}>${exam ? (s.selected ? "Zatwierdź i przejdź dalej" : "Dalej bez odpowiedzi") : "Zatwierdź odpowiedź"} ${icon("arrow", 17)}</button>`;
    if (focusChoice && !feedback) area.querySelector(`[data-choice="${CSS.escape(focusChoice)}"]`)?.focus({ preventScroll: true });
    $$("[data-choice]").forEach((el) =>
      action(el, "click", () => {
        if (!submitting && canAnswer && !mediaFailed && (s.phase === "answer" || choosingEarly))
          return answer("select", { choice: el.dataset.choice, confidence, ...(choosingEarly && { beforeVideo: true }) });
      }),
    );
    $$("[name=confidence]").forEach((el) =>
      action(el, "change", () => (confidence = el.value)),
    );
    if (!feedback) {
      const submit = $("#submit-choice");
      async function submitAnswer(choice) {
        if (submitting || !canAnswer || mediaFailed) return;
        submitting = true;
        try {
          await answer("submit", { choice, confidence, ...(hint?.shown && { hinted: true }), ...(choosingEarly && { beforeVideo: true }) });
        } finally {
          submitting = false;
        }
      }
      action(submit, "click", busy(submit, () => submitAnswer()));
      action($(".answer-group", area), "quick-answer", e => submitAnswer(e.target.dataset.choice));
    }
    if (feedback) {
      const feedbackArea = $("#feedback-area");
      const nextButton = `<button class="button primary block" id="next-question">${s.position === s.total && s.mode !== "mastery" ? "Pokaż podsumowanie" : "Następne pytanie"} ${icon("arrow", 17)}</button>`;
      const stillOnFeedback = () =>
        ctx.alive() && key === newKey && s.status !== "finished" && s.phase === "feedback";
      const advance = async () => {
        if (!stillOnFeedback() || advancingKey === newKey) return;
        advancingKey = newKey;
        try {
          await emit("next");
        } finally {
          if (advancingKey === newKey) advancingKey = undefined;
        }
        if (quick && stillOnFeedback()) {
          retryQuickAdvance = true;
          render(s);
        }
      };
      if (quick) {
        const announcement = `${feedback.correct ? "" : "Błędna odpowiedź. "}Poprawna odpowiedź: ${optionLabel(q, feedback.answer)}`;
        if (phase.textContent !== announcement)
          phase.innerHTML = `<span class="sr-only">${esc(announcement)}</span>`;
        feedbackArea.innerHTML = retryQuickAdvance ? nextButton : "";
        if (!cancelQuickAdvance) {
          area.querySelector(".answer.correct")?.scrollIntoView({ block: "nearest" });
          cancelQuickAdvance = scheduleQuickAdvance(advance);
        }
      } else {
        feedbackArea.innerHTML = feedbackHtml(q, feedback) + nextButton + studyTools(q);
        bindTools(q);
        bindRelated(feedbackArea, m?.tagName === "VIDEO" ? m : null);
        if (previous?.phase === "answer" || previous?.phase === "loading") {
          const heading = $("#feedback-area h2");
          heading.tabIndex = -1;
          heading.focus({ preventScroll: true });
          feedbackArea.scrollIntoView({ block: "start" });
        }
      }
      action($("#next-question"), "click", busy($("#next-question"), advance));
    }
    clock();
  }
  const initial = await api(path);
  if (!ctx.alive()) return;
  render(initial);
  if (s.status !== "finished") {
    clockJob = setInterval(clock, 300);
    ctx.cleanup(() => clearInterval(clockJob));
    const visible = () => {
      if (!document.hidden && ctx.alive()) refresh();
    };
    document.addEventListener("visibilitychange", visible);
    ctx.cleanup(() =>
      document.removeEventListener("visibilitychange", visible),
    );
  }
}
