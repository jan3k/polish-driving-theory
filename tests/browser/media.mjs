import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";

export const until = (page, expression, arg) =>
  expect.poll(() => page.evaluate(expression, arg), { timeout: 20000 }).toBeTruthy();

export async function exampleExamVideo(page, url) {
  for (let i = 0; i < 48; i++) {
    const session = await (await page.request.post(url + "/api/sessions", { data: { mode: "exam" } })).json();
    if (session.question.mediaType === "video") return session;
  }
  throw new Error("No basic video question drawn in 48 practice exams");
}

export async function checkEnlargedVideo(page, paused) {
  const video = page.locator("#question-media");
  const before = await video.evaluate(m => { window.observedVideo = m; return m.currentTime; });
  await page.getByRole("button", { name: "Powiększ film" }).click();
  const close = page.getByRole("button", { name: "Zmniejsz film" });
  await expect(close).toBeVisible();
  const unchanged = (m, paused) => m === window.observedVideo && m.paused === paused;
  assert.ok(await video.evaluate(unchanged, paused));
  assert.ok(await page.locator("#media-box").evaluate(b => b.getBoundingClientRect().width >= innerWidth - 2));
  if (!paused) await until(page, t => document.querySelector("video").currentTime >= t + .2, before);
  await close.click();
  const after = await video.evaluate(m => m.currentTime);
  assert.ok(await video.evaluate(unchanged, paused));
  assert.ok(paused ? Math.abs(after - before) < .15 : after >= before);
}

export async function checkVideoTiming(browser, { url, db }, videoCase) {
  const mobile = browser.browserType().name() === "webkit";
  const ctx = await browser.newContext({ serviceWorkers: "block", isMobile: mobile, hasTouch: mobile, viewport: { width: mobile ? 390 : 1440, height: mobile ? 844 : 960 } });
  try {
    const page = await ctx.newPage();
    await page.goto(url + "/#/ustawienia");
    const mode = page.locator("#video-answer-mode");
    await expect(mode).toHaveValue("ready");
    for (const scenario of ["ready", "switch", "immediate"]) {
      const studyMode = scenario === "immediate" ? "mastery" : "study";
      const session = await (await page.request.post(url + "/api/sessions", { data: { ids: [videoCase.id], mode: studyMode } })).json();
      assert.equal(session.mode, studyMode);
      const gate = Promise.withResolvers();
      const hold = async route => { await gate.promise; await route.continue(); };
      await page.route("**/media/**", hold);
      try {
        await Promise.all([page.waitForRequest("**/media/**"), page.goto(url + "/#/sesja/" + session.id, { waitUntil: "commit" })]);
        const video = page.locator("#question-media");
        await expect(video).toBeAttached();
        await expect(mode).toHaveValue(scenario === "immediate" ? "immediate" : "ready");
        assert.equal(await video.evaluate(m => m.readyState), 0);
        if (scenario !== "immediate") {
          assert.ok(await page.locator("[data-choice]").evaluateAll(nodes => nodes.every(b => b.disabled || b.closest("[inert], :disabled, [hidden]"))));
        }
        if (scenario === "ready") {
          gate.resolve();
          await until(page, () => document.querySelector("#question-media")?.readyState >= 2);
          assert.ok(await video.evaluate(m => m.paused && !m.ended));
        } else if (scenario === "switch") {
          await mode.selectOption("immediate");
        }
        await page.locator('[data-choice="' + videoCase.answer + '"]').click({ timeout: 5000 });
        await page.locator("#submit-choice").click();
        const feedback = page.getByRole("heading", { name: "Poprawna odpowiedź" });
        await expect(feedback).toBeVisible();
        if (scenario !== "ready") {
          assert.equal(await video.evaluate(m => m.readyState), 0);
          gate.resolve();
          await until(page, () => document.querySelector("#question-media")?.readyState >= 2);
          await expect(feedback).toBeVisible();
        }
      } finally {
        gate.resolve();
        await page.unroute("**/media/**", hold);
      }
      assert.equal(db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE sid=?").get(session.id).n, 1);
      await page.goto(url + "/#/ustawienia");
      await page.reload();
      await expect(mode).toHaveValue(scenario === "ready" ? "ready" : "immediate");
    }
  } finally {
    await ctx.close();
  }
}

export async function checkFailures(page, { url, target, db }) {
  for (const kind of ["image", "video", "exam"]) {
    let session;
    if (kind === "exam") session = await exampleExamVideo(page, url);
    else {
      const { id } = db.prepare("SELECT q.id FROM questions q JOIN assets a ON a.name=q.media WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ? ORDER BY q.id DESC LIMIT 1").get(kind === "image" ? "%.jp%" : "%.wmv");
      session = await (await page.request.post(url + "/api/sessions", { data: { ids: [id], count: "all" } })).json();
    }
    const { file } = db.prepare("SELECT a.path AS file FROM questions q JOIN assets a ON a.name=q.media WHERE q.id=?").get(session.question.id);
    const original = path.join(target, file);
    const missing = original + ".temporarily-missing";
    await fs.rename(original, missing);
    try {
      await page.goto(url + "/#/sesja/" + session.id);
      await expect(page.locator("#phase")).toContainText(kind === "exam" ? "Błąd materiału przerwał egzamin bez oceny" : "Próba nie została oceniona");
      await expect(page.locator("[data-choice]")).toHaveCount(0);
      assert.equal(db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE sid=?").get(session.id).n, 0);
    } finally {
      await fs.rename(missing, original);
    }
    if (kind === "exam") await expect(page.getByRole("link", { name: "Nowy egzamin" })).toBeVisible();
    else {
      await page.getByRole("button", { name: "Wczytaj ponownie" }).click();
      const first = page.locator("[data-choice]").first();
      await expect(first).toBeEnabled();
      await first.click();
      await expect(page.locator("#submit-choice")).toBeEnabled();
    }
  }
}

export async function checkExamVideo(page, url) {
  await page.goto(url + "/#/ustawienia");
  await page.locator("#video-answer-mode").selectOption("immediate");
  await page.locator("#feedback-mode").selectOption("quick");
  const session = await exampleExamVideo(page, url);
  await page.goto(url + "/#/sesja/" + session.id);
  await expect(page.locator("#video-answer-mode")).toHaveCount(0);
  await expect(page.locator("#feedback-mode")).toHaveCount(0);
  await expect(page.locator("#media-box")).toBeHidden();
  await page.locator("#start-material").click();
  const media = page.locator("video");
  await expect(media).toBeVisible();
  assert.ok(await media.evaluate(m => !m.controls && !m.loop));
  if (await page.locator("#play-video").isVisible()) await page.locator("#play-video").click();
  await until(page, () => document.querySelector("video").currentTime > .1);
  await expect(page.locator("[data-choice]")).toHaveCount(0);
  await checkEnlargedVideo(page, false);
  await page.locator("[data-choice]").first().waitFor({ timeout: 100000 });
  assert.ok(await media.evaluate(m => m.ended && m.currentTime > m.duration - .2));
  await page.reload();
  await until(page, () => { const m = document.querySelector("video"); return m?.readyState >= 2 && m.currentTime > m.duration - .2; });
  assert.ok(await media.evaluate(m => m.paused && !m.controls));
  await expect(page.locator(".feedback")).toHaveCount(0);
  await expect(page.locator("#feedback-mode, .answer.correct")).toHaveCount(0);
  await page.locator("[data-choice]").first().click();
  await page.locator("#submit-choice").click();
  await expect(page.locator(".session-progress")).toContainText("Pytanie 2 z 32");
  await expect(page.locator("#feedback-mode, .feedback, .answer.correct")).toHaveCount(0);
}
