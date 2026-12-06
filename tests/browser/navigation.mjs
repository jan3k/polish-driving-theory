import assert from "node:assert/strict";
import { expect } from "@playwright/test";
import { checkEnlargedVideo, until } from "./media.mjs";

export async function checkTheme(browser, url, mobile) {
  const ctx = await browser.newContext({ colorScheme: "light", serviceWorkers: "block", viewport: { width: mobile ? 390 : 1440, height: 900 }, isMobile: mobile, hasTouch: mobile });
  try {
    const page = await ctx.newPage();
    let documents = 0;
    page.on("request", r => { if (r.resourceType() === "document") documents++; });
    await page.route("**/app.js", route => route.abort());
    await page.goto(url + "/#/ustawienia");
    const light = await page.locator("body").evaluate(b => getComputedStyle(b).backgroundColor);
    await page.evaluate(() => localStorage.setItem("prawko-theme", "dark"));
    await page.reload();
    const dark = await page.evaluate(() => {
      const sample = document.createElement("span");
      sample.style.backgroundColor = "var(--bg)";
      document.body.append(sample);
      const color = getComputedStyle(sample).backgroundColor;
      sample.remove();
      return color;
    });
    assert.notEqual(dark, light);
    assert.notEqual(dark, "rgba(0, 0, 0, 0)");
    await expect(page.locator("body")).toHaveCSS("background-color", dark);
    await expect(page.locator("html")).toHaveCSS("color-scheme", "dark");
    await expect(page.locator("#main")).not.toContainText("Otwieranie pulpitu");
    await expect(page.locator("#breadcrumb")).not.toContainText("Pulpit");
    assert.ok(!(await page.title()).includes("Pulpit"));
    await page.unroute("**/app.js");
    const settings = Promise.withResolvers();
    await page.route("**/api/dashboard", route => settings.resolve(route), { times: 1 });
    await page.reload();
    await expect(page.locator("main h1")).toHaveText("Ustawienia");
    const appearance = page.locator("#appearance");
    await expect(appearance).toHaveCount(0);
    await (await settings.promise).continue();
    await expect(appearance).toHaveValue("dark");
    const count = documents;
    await page.emulateMedia({ colorScheme: "dark" });
    await page.locator("#theme-button").click();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
    await appearance.selectOption("system");
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    const topics = Promise.withResolvers();
    await page.route("**/api/topics", route => topics.resolve(route), { times: 1 });
    await page.locator(mobile ? "#quick-nav" : "#nav").getByRole("link", { name: "Tematy", exact: true }).click();
    const topicRoute = await topics.promise;
    await expect(page.locator("main h1")).toHaveText("Tematy");
    await expect(appearance).toHaveCount(0);
    await page.goBack();
    await expect(appearance).toHaveValue("system");
    await Promise.all([page.waitForEvent("requestfinished", r => r.url().endsWith("/api/topics")), topicRoute.continue()]);
    await page.evaluate(() => new Promise(done => requestAnimationFrame(() => requestAnimationFrame(done))));
    await expect(page.locator("main h1")).toHaveText("Ustawienia");
    await page.goto(url + "/#/baza");
    await expect(page.locator("#q")).toBeVisible();
    await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
    assert.equal(documents, count);
    await page.emulateMedia({ colorScheme: "light" });
    await expect(page.locator("html")).toHaveAttribute("data-theme", "light");
  } finally {
    await ctx.close();
  }
}

export async function checkStudy(page, url, cases, mobile, screenshot) {
  await page.goto(url);
  await expect(page.getByRole("heading", { name: "Twój pulpit" })).toBeVisible({ timeout: 20000 });
  if (screenshot) await page.screenshot({ path: screenshot, fullPage: true });
  const fits = () => document.documentElement.scrollWidth <= window.innerWidth;
  assert.ok(await page.evaluate(fits));
  if (mobile) {
    const quick = page.locator("#quick-nav");
    await expect(quick.getByRole("link", { name: "Pulpit" })).toHaveAttribute("aria-current", "page");
    const topics = quick.getByRole("link", { name: "Tematy" });
    await topics.click();
    await expect(topics).toHaveAttribute("aria-current", "page");
    const menu = page.locator("#menu-button");
    await menu.click();
    await expect(page.locator("#close-menu")).toBeVisible();
    await page.keyboard.press("Escape");
    await expect(menu).toBeFocused();
    await menu.click();
    await page.locator("#nav a[href='#/baza']").click();
  } else await page.goto(url + "/#/baza");
  await page.locator("#next").click();
  const matches = page.locator("#matches");
  await expect(matches).toContainText("25–48");
  await expect(matches).toBeFocused();
  await page.reload();
  await expect(matches).toContainText("25–48");
  const search = page.locator("#q");
  await search.fill(String(cases.image.id));
  await expect(page.locator("#clear-filters")).toBeVisible();
  await page.goto(url + "/#/tematy");
  await page.goBack();
  await expect(search).toHaveValue(String(cases.image.id));
  await page.locator("#clear-filters").click();
  await expect(search).toHaveValue("");
  await expect(matches).toContainText("1–24");
  for (const [kind, { id, answer }] of Object.entries(cases)) {
    await page.goto(url + "/#/baza");
    await search.fill(String(id));
    await page.locator('[data-id="' + id + '"]').click();
    if (mobile) await expect(page.locator("#quick-nav")).toBeHidden();
    const media = page.locator("#question-media");
    const submit = page.locator("#submit-choice");
    await expect(media).toBeVisible();
    await expect(submit).toBeDisabled();
    await expect(page.locator("#feedback-mode")).toHaveCount(0);
    const box = await page.locator("#media-box").boundingBox();
    const answers = await page.locator("#answer-area").boundingBox();
    if (mobile) {
      assert.ok(answers.y >= box.y + box.height - 1);
      if (await page.locator(".binary-choices").count()) {
        const [yes, no] = await page.locator("[data-choice]").all();
        assert.ok(Math.abs((await yes.boundingBox()).y - (await no.boundingBox()).y) < 1);
      }
    } else assert.ok(answers.x >= box.x + box.width - 1);
    assert.ok(await page.evaluate(fits));
    await expect(page.locator(".feedback")).toHaveCount(0);
    if (kind === "video") {
      await media.evaluate(m => m.play());
      await until(page, () => document.querySelector("video").currentTime > .1);
      await media.evaluate(m => m.pause());
      await checkEnlargedVideo(page, true);
    } else {
      assert.ok(await media.evaluate(m => m.complete && m.naturalWidth > 0 && getComputedStyle(m).objectFit === "contain"));
      await page.getByRole("button", { name: "Powiększ zdjęcie" }).click();
      await expect(page.locator("dialog img")).toBeVisible();
      await page.getByRole("button", { name: "Zamknij", exact: true }).click();
    }
    const choice = page.locator('[data-choice="' + answer + '"]');
    await choice.click();
    await expect(submit).toBeEnabled();
    await page.reload();
    await expect(choice).toHaveAttribute("aria-pressed", "true");
    await page.locator("[name=confidence][value=sure]").check();
    await submit.click();
    await expect(page.getByRole("heading", { name: "Poprawna odpowiedź" })).toBeVisible();
    await page.locator("#bookmark").click();
    await expect(page.locator("#bookmark")).toContainText("Usuń");
    await page.locator("#next-question").click();
    await expect(page.getByRole("heading", { name: "Podsumowanie sesji" })).toBeVisible();
  }
}

export async function checkAnswerKeys(page, { url, db }) {
  const question = db.prepare("SELECT id FROM questions WHERE active AND media='' AND kind=? ORDER BY id LIMIT 1");
  const submit = page.locator("#submit-choice");
  const attempts = db.prepare("SELECT choice FROM study_attempt WHERE sid=?");
  for (const [kind, choice, key] of [["TN", "T", "P"], ["TN", "N", "l"], ["ABC", "A", "a"], ["ABC", "B", "b"], ["ABC", "C", "c"]]) {
    const response = await page.request.post(url + "/api/sessions", { data: { ids: [question.get(kind).id] } });
    const session = await response.json();
    await page.goto(url + "/#/sesja/" + session.id);
    await expect(submit).toBeDisabled();
    await page.locator("#main").focus();
    const selected = page.locator(`[data-choice="${choice}"]`);
    await expect(selected).toHaveAttribute("aria-keyshortcuts", key.toUpperCase());
    await expect(selected.locator(".answer-code")).toHaveText(key.toUpperCase());
    if (kind === "TN") await expect(page.locator(".shortcut-hint")).toContainText("P lub L");
    for (const ignored of kind === "TN" ? ["a", "b", "c", "y", "n"] : ["p", "l", "y", "n"]) await page.keyboard.press(ignored);
    await page.keyboard.press("Alt+" + key);
    await page.locator("#main").dispatchEvent("keydown", { key, repeat: true });
    await expect(submit).toBeDisabled();
    const pointerChoice = page.locator(`[data-choice]:not([data-choice="${choice}"])`).first();
    const alternativeKey = await pointerChoice.getAttribute("aria-keyshortcuts");
    await pointerChoice.click();
    await expect(pointerChoice).toHaveAttribute("aria-pressed", "true");
    await expect(submit).toBeEnabled();
    assert.equal(attempts.all(session.id).length, 0);
    await page.keyboard.press(key);
    await expect(page.locator(".feedback")).toBeVisible();
    await expect(selected).toHaveAttribute("aria-pressed", "true");
    await page.keyboard.press(alternativeKey);
    await expect(selected).toHaveAttribute("aria-pressed", "true");
    assert.deepEqual(attempts.all(session.id).map(attempt => attempt.choice), [choice]);
  }
  const exam = await (await page.request.post(url + "/api/sessions", { data: { mode: "exam" } })).json();
  const specialist = db.prepare("SELECT pos FROM study_item WHERE sid=? AND json_extract(snapshot,'$.kind')='ABC' ORDER BY pos LIMIT 1").get(exam.id);
  assert.equal(specialist.pos, 21);
  db.prepare("UPDATE study_session SET pos=? WHERE id=?").run(specialist.pos, exam.id);
  await page.goto(url + "/#/sesja/" + exam.id);
  const options = page.locator("[data-choice]");
  await expect(options).toHaveCount(3);
  await expect(options.first()).toBeEnabled();
  await page.locator("#main").focus();
  await page.keyboard.press("c");
  await expect(page.locator(".session-progress")).toContainText("Pytanie 22 z 32");
  await expect(page.locator(".feedback")).toHaveCount(0);
  const answer = db.prepare("SELECT selected FROM study_item WHERE sid=? AND pos=? AND submitted IS NOT NULL").get(exam.id, specialist.pos);
  assert.equal(answer.selected, "C");
}
