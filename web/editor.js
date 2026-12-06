import {
  $,
  $$,
  action,
  busy,
  esc,
  icon,
  linkSource,
  notice,
  tell,
} from "./common.js";
import { statuses, optionLabel, explanationHtml } from "./session.js";

export const lookupForm = `<section class="panel block"><h2>Warsztat redakcyjny</h2><form id="lookup-question" class="editor-search"><label>Numer pytania w katalogu MI<input name="id" type="number" min="1" step="1" placeholder="np. 6016" required></label><button class="button primary">${icon("search", 16)} Otwórz pytanie</button></form></section><div id="editor-workspace" aria-live="polite"></div>`;

const states = {
  awaiting: "Oczekuje na opracowanie",
  draft: "Szkic do recenzji",
  needs_review: "Wymaga sprawdzenia",
};
const input = (key, label, type = "text") =>
  `<label>${label}<input name="${key}" type="${type}"></label>`;
const textarea = (key, label, rows = 2) =>
  `<label>${label}<textarea name="${key}" rows="${rows}"></textarea></label>`;

function mediaView(q) {
  if (q.mediaType === "none" || !q.mediaType)
    return '<p class="hint">Pytanie bez zdjęcia i filmu.</p>';
  if (!q.mediaReady || !q.mediaUrl)
    return notice("Materiał oczekuje na przygotowanie.");
  return `<div class="media-box editor-media">${
    q.mediaType === "video"
      ? `<video controls playsinline preload="metadata" src="${esc(q.mediaUrl)}"></video>`
      : `<img alt="Urzędowy materiał pytania ${Number(q.id)}" src="${esc(q.mediaUrl)}">`
  }</div>
    <a class="text-link" target="_blank" rel="noopener" href="${esc(q.mediaUrl)}">Otwórz pełny materiał w nowej karcie ↗</a>`;
}

function candidateHtml(c) {
  if (!c) return '<p class="hint">Brak zapisanego szkicu.</p>';
  return `<p><b>Odpowiedź modelu</b> · ${esc(c.choice || "—")}</p><p>${esc(c.summary)}</p>
    ${Object.entries(c.options || {})
      .map(([key, v]) => `<p><b>${esc(key)}.</b> ${esc(v)}</p>`)
      .join("")}
    ${c.observation ? `<p><b>Obserwacja szkicu.</b> ${esc(c.observation)}</p>` : ""}
    ${c.quote ? `<blockquote>${esc(c.quote)}</blockquote>` : ""}
    ${Number.isInteger(c.source) ? `<p class="hint">Źródło wskazane przez model · ${Number(c.source)}</p>` : ""}
    <button class="button secondary" type="button" id="load-private">Wczytaj szkic do edytora</button>`;
}

function evidenceHtml(refs) {
  if (!refs.length)
    return '<p class="hint">Brak propozycji źródeł dla tej rewizji.</p>';
  return refs
    .map(
      (
        r,
        i,
      ) => `<details class="evidence"><summary>${i + 1}. ${esc(r.title)} · ${esc(r.unit)}</summary>
    <blockquote>${esc(r.text)}</blockquote><p>${linkSource(r.url, "Otwórz źródło")}</p>
    <p class="hint">SHA-256 dokumentu <code>${esc(r.hash || "—")}</code></p>
    <button type="button" class="button secondary" data-use-source="${i}">Wstaw dane źródła do edytora</button></details>`,
    )
    .join("");
}

const plainFields = [
  "summary",
  "media_evidence",
  "reason",
  "source",
  "unit",
  "url",
  "source_sha256",
  "act",
  "verified_on",
  "source_as_of",
  "reviewer",
  "rule",
  "exception",
  "trap",
];

function editorForm(q) {
  return `<form id="record-editor" class="panel form-stack block"><h2>Edytor opracowania</h2>
    <label>Stan opracowania<select name="status">${Object.entries(statuses)
      .filter(([k]) => k !== "missing")
      .map(([k, v]) => `<option value="${k}">${esc(v)}</option>`)
      .join("")}</select></label>
    ${textarea("summary", "Uzasadnienie odpowiedzi z klucza MI", 3)}
    ${Object.entries(q.options)
      .map(([k]) =>
        textarea("option-" + esc(k), `Uzasadnienie opcji ${esc(k)}`),
      )
      .join("")}
    ${q.mediaType !== "none" ? textarea("media_evidence", "Zaobserwowany szczegół zdjęcia lub przebiegu filmu", 3) : ""}
    ${textarea("reason", "Powód sporu lub potrzebnej korekty")}
    <fieldset class="editor-group"><legend>Podstawa opracowania</legend>
      ${input("source", "Tytuł źródła")}${input("unit", "Jednostka lub nagłówek")}${input("url", "Adres źródła", "url")}
      ${input("source_sha256", "SHA-256 dokumentu")}${input("act", "Identyfikator aktu prawnego")}
      <div class="editor-pair">${input("source_as_of", "Stan źródła na dzień", "date")}${input("verified_on", "Data weryfikacji", "date")}</div>
    </fieldset>
    <fieldset class="editor-group"><legend>Autor weryfikacji</legend>${input("reviewer", "Nazwa lub imię i nazwisko")}
      <label>Rodzaj recenzenta<select name="reviewer_type"><option value="">Wybierz</option><option value="ai">AI</option><option value="human">Człowiek</option></select></label></fieldset>
    <details class="editor-more"><summary>Dodatkowe pola</summary>
      ${textarea("rule", "Zasada do zapamiętania")}${textarea("exception", "Istotny wyjątek")}${textarea("trap", "Najczęstsza pomyłka")}
      ${textarea("extra", "Pozostałe właściwości JSON, np. dodatkowe źródła, podobne pytanie lub czas filmu", 4)}</details>
    <div><button class="button primary" type="submit">Zatwierdź i zapisz opracowanie</button></div></form>`;
}

function bindEditor(root, data, protectedApi, reload) {
  const { question: q, explanation: ex = {}, work } = data;
  const refs = work?.evidence || [];
  const c = work?.candidate;
  root.innerHTML = `<section class="panel block editor-question"><div class="question-meta"><span>#${Number(q.id)}</span><span>${esc(q.topic || "Do przypisania")}</span></div>
    <h2>${esc(q.text)}</h2>${mediaView(q)}
    <h3>Odpowiedzi urzędowe</h3><ul class="editor-options">${Object.keys(
      q.options,
    )
      .map(
        (k) =>
          `<li><b>${esc(k)}</b> ${esc(q.options[k] || optionLabel(q, k))} ${k === q.answer ? '<span class="tag">Klucz MI</span>' : ""}</li>`,
      )
      .join("")}</ul>
    <details><summary>Rewizja i materiał</summary><p>Rewizja <code>${esc(q.rev)}</code></p>${q.mediaSha256 ? `<p>SHA-256 materiału <code>${esc(q.mediaSha256)}</code></p>` : ""}</details></section>
    <section class="panel block"><h2>Źródła do sprawdzenia</h2><p class="hint">Automatycznie dobrane fragmenty. Zgodność z tym pytaniem wymaga weryfikacji.</p>${evidenceHtml(refs)}</section>
    <div class="settings-grid block"><section class="panel"><h2>Prywatny szkic AI</h2><p class="tag">${esc(states[work?.state] || "Brak pracy w kolejce")}</p>
      ${work?.reason ? `<p>${esc(work.reason)}</p>` : ""}${candidateHtml(c)}</section>
      <section class="panel"><h2>Bieżące opracowanie</h2>${explanationHtml(ex)}
      ${ex.id ? '<button type="button" class="button secondary" id="load-current">Wczytaj bieżące opracowanie do edytora</button>' : ""}</section></div>
    ${editorForm(q)}`;
  const form = $("#record-editor", root);
  const fields = form.elements;
  let dirty = false;
  const mayReplace = () =>
    !dirty || confirm("Odrzucić niezapisane zmiany w edytorze?");
  const fixed = { id: q.id, rev: q.rev, answer: q.answer };
  function populate(record, modified) {
    form.reset();
    fields.status.value =
      statuses[record.status] && record.status !== "missing"
        ? record.status
        : "draft";
    for (const k of plainFields)
      if (fields[k]) fields[k].value = record[k] || "";
    fields.reviewer_type.value = record.reviewer_type || "";
    for (const k of Object.keys(q.options))
      fields["option-" + k].value = record.options?.[k] || "";
    const known = new Set([
      ...Object.keys(fixed),
      ...plainFields,
      "status",
      "options",
      "reviewer_type",
      "media_sha256",
    ]);
    fields.extra.value = JSON.stringify(
      Object.fromEntries(Object.entries(record).filter(([k]) => !known.has(k))),
      null,
      2,
    );
    dirty = modified;
  }
  populate(ex, false);
  form.oninput = () => {
    dirty = true;
  };
  action($("#load-current", root), "click", () => {
    if (mayReplace()) {
      populate(ex, false);
      form.scrollIntoView({ block: "start" });
    }
  });
  action($("#load-private", root), "click", () => {
    if (!mayReplace()) return;
    populate(
      {
        status: "draft",
        summary: c.summary,
        options: c.options,
        media_evidence: c.observation,
        reviewer_type: "ai",
      },
      true,
    );
    form.scrollIntoView({ block: "start" });
  });
  for (const b of $$("[data-use-source]", root))
    action(b, "click", () => {
      const r = refs[Number(b.dataset.useSource)];
      fields.source.value = r.title || "";
      fields.unit.value = r.unit || "";
      fields.url.value = r.url || "";
      fields.source_sha256.value = r.hash || "";
      fields.act.value = "";
      fields.status.value = "draft";
      fields.verified_on.value = "";
      fields.source_as_of.value = "";
      dirty = true;
      form.scrollIntoView({ block: "start" });
      tell("Wstawiono źródło do szkicu.");
    });
  action(form, "submit", async (e) => {
    e.preventDefault();
    let extra;
    try {
      extra = JSON.parse(fields.extra.value.trim() || "{}");
    } catch {
      throw Error("Sprawdź zapis dodatkowych właściwości JSON.");
    }
    if (!extra || typeof extra !== "object" || Array.isArray(extra))
      throw Error("Dodatkowe właściwości muszą tworzyć obiekt JSON.");
    const record = {
      ...extra,
      ...fixed,
      status: fields.status.value,
      options: {},
    };
    for (const k of [...plainFields, "reviewer_type"]) {
      const value = fields[k]?.value.trim();
      if (value) record[k] = value;
      else delete record[k];
    }
    for (const k of Object.keys(q.options))
      record.options[k] = fields["option-" + k].value.trim();
    if (q.mediaSha256) record.media_sha256 = q.mediaSha256;
    else delete record.media_sha256;
    if (
      !confirm(
        `Zapisać opracowanie pytania #${q.id} ze stanem „${statuses[record.status]}”?`,
      )
    )
      return;
    const save = form.querySelector('button[type="submit"]');
    if (save.disabled) return;
    save.disabled = true;
    try {
      await protectedApi("explanation", record);
      dirty = false;
      tell("Zapisano opracowanie.");
      if (form.isConnected) await reload(q.id);
    } finally {
      save.disabled = false;
    }
  });
  const media = $(".editor-media video,.editor-media img", root);
  if (media)
    media.addEventListener(
      "error",
      () => {
        media
          .closest(".media-box")
          .insertAdjacentHTML(
            "afterend",
            notice(
              "Nie udało się odczytać materiału. Sprawdź jego dostępność przed zatwierdzeniem opracowania.",
            ),
          );
      },
      { once: true },
    );
  return mayReplace;
}

export function bindLookup(protectedApi) {
  const search = $("#lookup-question"),
    root = $("#editor-workspace");
  let mayReplace = () => true;
  async function load(id) {
    const data = await protectedApi("question?id=" + encodeURIComponent(id));
    if (!root.isConnected) return;
    mayReplace = bindEditor(root, data, protectedApi, load);
    const topic = $("#edit-topic");
    if (topic) {
      topic.elements.id.value = data.question.id;
      topic.elements.rev.value = data.question.rev;
      topic.elements.topic.value = data.question.topic || "";
    }
  }
  const button = search.querySelector("button");
  action(search, "submit", (e) => {
    e.preventDefault();
    if (mayReplace())
      return busy(button, () => load(search.elements.id.value))();
  });
}
