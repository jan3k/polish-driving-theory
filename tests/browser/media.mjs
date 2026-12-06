import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";

export const until = (page, expression, arg) =>
  expect.poll(() => page.evaluate(expression, arg), { timeout: 20000 }).toBeTruthy();

export async function exampleExamVideo(page, url, matches = () => true) {
  for (let i = 0; i < 48; i++) {
    const session = await (await page.request.post(url + "/api/sessions", { data: { mode: "exam" } })).json();
    if (session.question.mediaType === "video" && matches(session)) return session;
  }
  throw new Error("No matching video questions drawn in 48 practice exams");
}

async function expectSpeed(page, rate) {
  await expect(page.locator(".speed select")).toHaveValue(String(rate));
  await expect(page.locator("#question-media")).toHaveJSProperty("playbackRate", rate);
}

export async function checkPracticeSpeed(page, { url, db }) {
  const videos = db.prepare("SELECT min(q.id) AS id FROM questions q JOIN assets a ON a.name=q.media WHERE q.active AND a.status='ready' AND lower(q.media) LIKE '%.wmv' GROUP BY q.media ORDER BY id LIMIT 2").all();
  assert.equal(videos.length, 2);
  const autoplay = page.getByRole("checkbox", { name: "Automatycznie odtwarzaj filmy" });
  await page.goto(url + "/#/ustawienia");
  await expect(autoplay).not.toBeChecked();
  await autoplay.check();
  await page.reload();
  await expect(autoplay).toBeChecked();
  await page.getByRole("heading", { name: "Ustawienia", exact: true }).click();
  const playing = () => {
    const video = document.querySelector("#question-media");
    return video && !video.paused && video.currentTime > .1;
  };
  for (const mode of ["study", "mastery"]) {
    const body = { mode, ids: videos.map(q => q.id), order: "ordered" };
    const session = await (await page.request.post(url + "/api/sessions", { data: body })).json();
    const route = url + "/#/sesja/" + session.id;
    await page.goto(route);
    await expect(autoplay).toHaveCount(0);
    await until(page, playing);
    await expectSpeed(page, 1);
    if (mode === "study") await page.locator(".speed select").selectOption("1.5");
    else await page.locator("#question-media").evaluate(video => { video.playbackRate = 1.5; });
    await expectSpeed(page, 1.5);
    const { answer } = db.prepare("SELECT answer FROM questions WHERE id=?").get(session.question.id);
    await page.locator("#question-media").evaluate(video => video.pause());
    await page.locator(`[data-choice="${answer}"]`).click();
    await page.locator("#submit-choice").click();
    await expect(page.locator("#question-media")).toHaveJSProperty("paused", true);
    await page.locator("#next-question").click();
    await expect(page.locator(".session-progress")).toContainText("Pytanie 2 z 2");
    await until(page, playing);
    await expectSpeed(page, 1.5);
    await page.goto(url + "/#/ustawienia");
    await page.reload();
    if (mode === "study") {
      await page.evaluate(() => {
        const play = HTMLMediaElement.prototype.play;
        HTMLMediaElement.prototype.play = function () {
          HTMLMediaElement.prototype.play = play;
          this.dataset.autoplayBlocked = "true";
          return Promise.reject(new DOMException("Autoplay blocked", "NotAllowedError"));
        };
      });
    }
    await page.goto(route);
    await expectSpeed(page, 1.5);
    if (mode === "study") {
      const video = page.locator("#question-media");
      await expect(video).toHaveAttribute("data-autoplay-blocked", "true");
      await expect(video).toHaveJSProperty("paused", true);
      await expect(video).toHaveJSProperty("controls", true);
      await expect(page.locator("[data-choice]").first()).toBeEnabled();
      await video.evaluate(m => m.play());
      await until(page, playing);
    }
  }
  await page.goto(url + "/#/ustawienia");
  await autoplay.uncheck();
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
    await page.clock.install();
    await page.goto(url + "/#/ustawienia");
    const mode = page.locator("#video-answer-mode");
    await expect(mode).toHaveValue("ready");
    for (const [studyMode, timing] of [["study", "ready"], ["study", "immediate"], ["mastery", "immediate"]]) {
      await mode.selectOption(timing);
      await page.locator("#video-autoplay").setChecked(timing === "immediate");
      await page.reload();
      await expect(mode).toHaveValue(timing);
      const session = await (await page.request.post(url + "/api/sessions", { data: { ids: [videoCase.id], mode: studyMode, autoHints: true } })).json();
      assert.equal(session.mode, studyMode);
      const gate = Promise.withResolvers();
      const hold = async route => { await gate.promise; await route.continue(); };
      await page.route("**/media/**", hold);
      try {
        await Promise.all([page.waitForRequest("**/media/**"), page.goto(url + "/#/sesja/" + session.id, { waitUntil: "commit" })]);
        const video = page.locator("#question-media");
        await expect(video).toBeAttached();
        await expect(mode).toHaveCount(0);
        assert.equal(await video.evaluate(m => m.readyState), 0);
        if (timing === "ready") {
          assert.ok(await page.locator("[data-choice]").evaluateAll(nodes => nodes.every(b => b.disabled || b.closest("[inert], :disabled, [hidden]"))));
          await page.clock.fastForward(16000);
          await expect(page.locator(".study-hint")).toBeHidden();
          gate.resolve();
          await until(page, () => document.querySelector("#question-media")?.readyState >= 2);
          assert.ok(await video.evaluate(m => m.paused && !m.ended));
        }
        const answer = page.locator('[data-choice="' + videoCase.answer + '"]');
        await expect(answer).toBeEnabled();
        await expect(page.locator(".study-hint")).toBeHidden();
        if (timing === "ready") {
          await page.clock.fastForward(15000);
          await expect(page.locator(".study-hint")).toBeVisible();
        }
        if (timing === "immediate" && ["T", "N"].includes(videoCase.answer)) {
          await page.keyboard.press(videoCase.answer === "T" ? "p" : "l");
        } else {
          await answer.click();
          await page.locator("#submit-choice").click();
        }
        const feedback = page.getByRole("heading", { name: "Poprawna odpowiedź" });
        await expect(feedback).toBeVisible();
        await expect(mode).toHaveCount(0);
        if (timing === "immediate") {
          assert.equal(await video.evaluate(m => m.readyState), 0);
          gate.resolve();
          await until(page, () => document.querySelector("#question-media")?.readyState >= 2);
          await expect(feedback).toBeVisible();
          await expect(video).toHaveJSProperty("paused", true);
        }
      } finally {
        gate.resolve();
        await page.unroute("**/media/**", hold);
      }
      assert.equal(db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE sid=?").get(session.id).n, 1);
      await page.goto(url + "/#/ustawienia");
      await expect(mode).toHaveValue(timing);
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

export async function checkExamVideo(page, { url, db }) {
  await page.goto(url + "/#/ustawienia");
  await page.locator("#video-autoplay").check();
  await page.locator("#video-answer-mode").selectOption("immediate");
  await page.locator("#feedback-mode").selectOption("quick");
  const openingVideos = db.prepare("SELECT json_extract(snapshot,'$.media') AS media, json_extract(snapshot,'$.durationMs') AS duration FROM study_item WHERE sid=? AND round=1 AND pos<=2 ORDER BY pos");
  const session = await exampleExamVideo(page, url, ({ id }) => {
    const [first, second] = openingVideos.all(id);
    return first.media !== second.media && [first, second].every(q => q.duration >= 6000 && /\.(wmv|mp4)$/i.test(q.media));
  });
  await page.goto(url + "/#/sesja/" + session.id);
  await expect(page.locator("#video-answer-mode")).toHaveCount(0);
  await expect(page.locator("#feedback-mode")).toHaveCount(0);
  await expect(page.locator("#media-box")).toBeHidden();
  await expect(page.locator("#question-media")).toHaveJSProperty("paused", true);
  await page.keyboard.press("p");
  await expect(page.locator("[data-choice]")).toHaveCount(0);
  await expectSpeed(page, 1);
  const media = page.locator("video");
  await media.evaluate(video => {
    video.play = () => {
      delete video.play;
      return Promise.reject(new DOMException("Autoplay blocked", "NotAllowedError"));
    };
  });
  await page.locator("#start-material").click();
  await expect(media).toBeVisible();
  assert.ok(await media.evaluate(m => !m.controls && !m.loop));
  const play = page.locator("#play-video");
  await expect(play).toBeVisible();
  const saved = page.waitForResponse(response =>
    response.url().endsWith("/event") && response.request().postDataJSON()?.action === "playbackRate");
  await page.locator(".speed select").selectOption("0.75");
  await saved;
  await play.click();
  await until(page, () => document.querySelector("video").currentTime > .1);
  await expectSpeed(page, 0.75);
  await page.locator(".speed select").selectOption("2");
  await expectSpeed(page, 2);
  await expect(page.locator("[data-choice]")).toHaveCount(0);
  await checkEnlargedVideo(page, false);
  await page.locator("[data-choice]").first().waitFor({ timeout: 100000 });
  assert.ok(await media.evaluate(m => m.ended && m.currentTime > m.duration - .2));
  await page.reload();
  await until(page, () => { const m = document.querySelector("video"); return m?.readyState >= 2 && m.currentTime > m.duration - .2; });
  assert.ok(await media.evaluate(m => m.paused && !m.controls));
  await expect(page.locator(".feedback")).toHaveCount(0);
  await expect(page.locator("#feedback-mode, .answer.correct")).toHaveCount(0);
  await page.keyboard.press("p");
  await expect(page.locator(".session-progress")).toContainText("Pytanie 2 z 32");
  assert.equal(db.prepare("SELECT selected FROM study_item WHERE sid=? AND round=1 AND pos=1 AND submitted IS NOT NULL").get(session.id).selected, "T");
  await expect(page.locator("#feedback-mode, .feedback, .answer.correct")).toHaveCount(0);
  await page.locator("#start-material").click();
  await expectSpeed(page, 2);
  if (await page.locator("#play-video").isVisible()) await page.locator("#play-video").click();
  await until(page, () => document.querySelector("video").currentTime > .5);
  await page.reload();
  await until(page, () => document.querySelector("video")?.readyState >= 2);
  await expectSpeed(page, 2);
  const fresh = await exampleExamVideo(page, url);
  await page.goto(url + "/#/sesja/" + fresh.id);
  await page.locator("#start-material").click();
  await expectSpeed(page, 1);
}
