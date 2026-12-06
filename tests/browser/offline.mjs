import assert from "node:assert/strict";
import fs from "node:fs/promises";
import path from "node:path";
import { expect } from "@playwright/test";
import { until } from "./media.mjs";
import { answerQuickly } from "./quick-feedback.mjs";

async function downloadPack(page, url, media, subset) {
  await page.goto(url + "/#/kreator");
  await page.locator("select[name=media]").selectOption(media);
  await page.locator("select[name=order]").selectOption("ordered");
  await page.locator("select[name=count]").selectOption("10");
  if (subset) {
    await page.locator("select[name=kind]").selectOption(subset.kind);
    await page.locator("select[name=points]").selectOption(String(subset.points));
    await page.locator(".topic-select summary").click();
    const topics = page.locator("input[name=topics]");
    const values = await topics.evaluateAll(items => items.map(item => item.value));
    await topics.nth(values.indexOf(subset.topic)).check();
  }
  await expect(page.locator("#launch")).toBeEnabled();
  await page.locator("#prepare").click();
  await page.locator("#download-pack").click();
  await page.getByRole("link", { name: "Otwórz pakiety offline" }).click({ timeout: 90000 });
}

async function clearPack(page) {
  await page.getByRole("button", { name: "Usuń", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Nie masz jeszcze pakietów" })).toBeVisible();
}

export async function checkQuickOffline(page, { url, db, stop, start }) {
  const subset = db.prepare(`SELECT topic,kind,points FROM questions WHERE active AND media='' AND topic!='' AND kind='ABC'
    GROUP BY topic,kind,points HAVING COUNT(*)=2 ORDER BY MIN(id) LIMIT 1`).get();
  assert.ok(subset);
  const baseline = db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE mode='offline'");
  const previous = baseline.get().n;
  const mode = page.locator("#feedback-mode");
  await page.goto(url + "/#/ustawienia");
  await mode.selectOption("detailed");
  await downloadPack(page, url, "none", subset);
  await stop();
  try {
    await page.goto(url + "/#/ustawienia");
    await expect(mode).toHaveValue("detailed");
    await mode.selectOption("quick");
    await page.reload();
    await expect(mode).toHaveValue("quick");
    await page.goto(url + "/#/offline");
    await page.getByRole("link", { name: "Ucz się", exact: true }).click();
    await expect(page.locator("main")).toContainText("Pytanie 1 z 2");
    await answerQuickly(page, db, false, true);
    await expect(page.locator("main")).toContainText("Pytanie 2 z 2");
    await page.locator("#main").dispatchEvent("keydown", { key: "a", repeat: true });
    await expect(page.locator("#local-submit")).toBeDisabled();
    await answerQuickly(page, db, true, true);
    await expect(page.getByRole("heading", { name: "Podsumowanie offline" })).toBeVisible();
    await expect(page.locator(".progress-number")).toHaveText("1 / 2");
    await page.getByRole("link", { name: "Wróć do pakietów" }).click();
    await expect(page.locator(".offline-status p")).toContainText("2");
  } finally {
    await start();
  }
  await page.locator("#sync").click();
  await expect(page.locator(".offline-status p")).toContainText("0");
  await page.locator("#sync").click();
  assert.equal(baseline.get().n, previous + 2);
  await clearPack(page);
}

export async function checkOffline(page, { url, db, web, stop, start }) {
  const started = Date.now();
  await downloadPack(page, url, "image");
  const study = page.getByRole("link", { name: "Ucz się", exact: true });
  await study.click();
  assert.ok(await page.evaluate(async () => { await navigator.serviceWorker.ready; return !!navigator.serviceWorker.controller; }));
  const packUrl = page.url();
  const names = await page.evaluate(() => caches.keys());
  const shell = names.find(k => k.startsWith("prawko-shell-"));
  const pack = names.find(k => k.startsWith("prawko-pakiet-"));
  assert.ok(shell && pack);
  const count = () => page.evaluate(async k => (await (await caches.open(k)).keys()).length, pack);
  const assets = await count();
  assert.ok(assets > 0);
  await stop();
  await page.reload();
  await expect(page.getByRole("heading", { name: "Nauka offline" })).toBeVisible();
  const loaded = () => document.querySelector("#offline-media img")?.naturalWidth > 0;
  await until(page, loaded);
  await page.locator("[data-k]").first().click();
  await expect(page.locator("#feedback-mode")).toHaveCount(0);
  await page.locator("#local-submit").click();
  await expect(page.locator(".feedback")).toBeVisible();
  await page.goto(url + "/#/offline");
  const pending = page.locator(".offline-status p");
  await expect(pending).toContainText("1");
  const sw = path.join(web, "sw.js");
  const next = shell + "-update-test";
  await fs.writeFile(sw, (await fs.readFile(sw, "utf8")).replace(shell, next));
  await start();
  await page.evaluate(async () => { const r = await navigator.serviceWorker.ready; await r.update(); });
  await until(page, async ([a, b, p]) => { const keys = await caches.keys(); return !keys.includes(a) && keys.includes(b) && keys.includes(p); }, [shell, next, pack]);
  assert.equal(await count(), assets);
  await stop();
  await page.goto(packUrl);
  await page.reload();
  await expect(page.locator(".feedback")).toBeVisible();
  await until(page, loaded);
  await page.locator("#local-next").click();
  await expect(page.locator("main")).toContainText("Pytanie 2 z");
  await page.goto(url + "/#/offline");
  await expect(pending).toContainText("1");
  await start();
  await expect(page.locator("#sync")).toBeEnabled();
  await page.locator("#sync").click();
  await expect(pending).toContainText("0");
  await page.locator("#sync").click();
  assert.equal(db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE mode='offline' AND at>=?").get(started).n, 1);
  await clearPack(page);
  assert.ok(!(await page.evaluate(() => caches.keys())).includes(pack));

  const subset = db.prepare(`SELECT q.topic,q.kind,q.points FROM questions q JOIN assets a ON a.name=q.media
    WHERE q.active AND a.status='ready' AND lower(q.media) LIKE '%.wmv' AND q.topic != '' AND q.kind='TN'
    GROUP BY q.topic,q.kind,q.points HAVING COUNT(DISTINCT a.path)>=2 ORDER BY COUNT(*),MIN(q.id) LIMIT 1`).get();
  assert.ok(subset);
  const mode = page.locator("#video-answer-mode");
  await page.goto(url + "/#/ustawienia");
  await mode.selectOption("ready");
  await downloadPack(page, url, "video", subset);
  await page.evaluate(() => {
    const match = Cache.prototype.match;
    const gate = new Promise(resolve => {
      window.releaseCachedVideo = () => { Cache.prototype.match = match; resolve(); };
    });
    Cache.prototype.match = async function (...args) {
      if (String(args[0]).includes("/media/")) {
        window.awaitingCachedVideo = true;
        await gate;
      }
      return match.apply(this, args);
    };
  });
  await stop();
  try {
    await study.click();
    await until(page, () => window.awaitingCachedVideo === true);
    const videoPackUrl = page.url();
    const first = page.locator("[data-k]").first();
    await expect(mode).toHaveCount(0);
    await expect(first).toBeDisabled();
    await page.locator("#main").focus();
    await page.keyboard.press("p");
    await expect(page.locator('[data-k="T"]')).toHaveAttribute("aria-pressed", "false");
    await page.goto(url + "/#/ustawienia");
    await expect(mode).toHaveValue("ready");
    await mode.selectOption("immediate");
    await page.locator("#video-autoplay").check();
    await page.goto(videoPackUrl);
    await expect(first).toBeEnabled();
    await expect(mode).toHaveCount(0);
    await page.locator("#local-confidence").focus();
    await page.keyboard.press("l");
    await expect(page.locator("#local-submit")).toBeDisabled();
    await page.locator("#main").focus();
    await page.keyboard.press("y");
    await page.keyboard.press("n");
    await expect(page.locator("#local-submit")).toBeDisabled();
    await expect(page.locator('[data-k="T"] .answer-code')).toHaveText("P");
    await expect(page.locator('[data-k="N"] .answer-code')).toHaveText("L");
    await page.locator('[data-k="N"]').click();
    await expect(page.locator("#local-submit")).toBeEnabled();
    await expect(page.locator(".feedback")).toHaveCount(0);
    await page.keyboard.press("p");
    const feedback = page.locator("#local-feedback .feedback");
    await expect(feedback).toBeVisible();
    await expect(page.locator('[data-k="T"]')).toHaveAttribute("aria-pressed", "true");
    await expect(mode).toHaveCount(0);
    await expect(page.locator("#offline-media video")).toHaveCount(0);
    await page.evaluate(() => window.releaseCachedVideo());
    await until(page, () => document.querySelector("#offline-media video")?.readyState >= 2);
    await expect(feedback).toBeVisible();
    const speed = page.locator("#offline-media .speed select");
    const video = page.locator("#offline-media video");
    await expect(video).toHaveJSProperty("paused", true);
    await expect(speed).toHaveValue("1");
    await speed.selectOption("1.5");
    await expect(video).toHaveJSProperty("playbackRate", 1.5);
    await page.reload();
    await expect(speed).toHaveValue("1.5");
    await expect(video).toHaveJSProperty("playbackRate", 1.5);
    await video.evaluate(m => { m.playbackRate = 2; });
    await expect(speed).toHaveValue("2");
    await page.locator("#local-next").click();
    await expect(page.locator("main")).toContainText("Pytanie 2 z");
    await until(page, () => {
      const m = document.querySelector("#offline-media video");
      return m && !m.paused && m.currentTime > .1;
    });
    await expect(speed).toHaveValue("2");
    await expect(video).toHaveJSProperty("playbackRate", 2);
    await page.locator("#main").focus();
    await page.keyboard.press("l");
    await expect(feedback).toBeVisible();
    await expect(page.locator('[data-k="N"]')).toHaveAttribute("aria-pressed", "true");
    await page.goto(url + "/#/offline");
    await expect(pending).toContainText("2");
  } finally {
    await start();
  }
  await page.locator("#sync").click();
  await expect(pending).toContainText("0");
  await clearPack(page);
  await downloadPack(page, url, "video", subset);
  await study.click();
  await expect(page.locator("#offline-media .speed select")).toHaveValue("1");
  await expect(page.locator("#offline-media video")).toHaveJSProperty("playbackRate", 1);
  await page.goto(url + "/#/offline");
  await clearPack(page);
  await page.goto(url + "/#/ustawienia");
  await mode.selectOption("ready");
  await page.locator("#video-autoplay").uncheck();
}
