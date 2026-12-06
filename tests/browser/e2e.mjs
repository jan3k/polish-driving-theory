import assert from "node:assert/strict";
import { parseArgs } from "node:util";
import { chromium, webkit, expect } from "@playwright/test";
import { withFixture } from "./fixture.mjs";
import { checkHttp } from "./http.mjs";
import { checkTheme, checkStudy, checkAnswerKeys } from "./navigation.mjs";
import { checkVideoTiming, checkFailures, checkExamVideo, checkPracticeSpeed } from "./media.mjs";
import { checkOffline, checkQuickOffline } from "./offline.mjs";
import { checkQuickFeedback } from "./quick-feedback.mjs";
import { checkClearSessions } from "./clear-sessions.mjs";
import { checkStudyHints } from "./study-hints.mjs";
import { checkAdmin } from "./editor.mjs";

const { values } = parseArgs({ options: {
  browser: { type: "string", default: "webkit" }, executable: { type: "string" },
  data: { type: "string" }, screenshot: { type: "string" }, "server-bin": { type: "string" },
  "admin-only": { type: "boolean" },
} });
const launcher = { chromium, webkit }[values.browser];
assert.ok(launcher, "Choose chromium or webkit");
await withFixture(values, async fixture => {
  const { url, db } = fixture;
  await checkHttp(fixture);
  console.log("HTTP integration checks passed");
  const browser = await launcher.launch({ executablePath: values.executable });
  try {
    const mobile = launcher === webkit;
    const context = await browser.newContext({ viewport: { width: mobile ? 390 : 1440, height: mobile ? 844 : 960 }, isMobile: mobile, hasTouch: mobile, locale: "pl-PL" });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", e => errors.push(e.message));
    page.on("dialog", dialog => dialog.accept());
    page.setDefaultTimeout(20000);
    if (values["admin-only"]) await checkAdmin(page, fixture);
    else {
      const query = db.prepare("SELECT q.id,q.answer FROM questions q JOIN assets a ON a.name=q.media WHERE q.active AND a.status='ready' AND lower(q.media) LIKE ? ORDER BY q.id LIMIT 1");
      const cases = { image: query.get("%.jp%"), video: query.get("%.wmv") };
      assert.ok(cases.image && cases.video);
      await checkTheme(browser, url, mobile);
      await checkVideoTiming(browser, fixture, cases.video);
      await checkStudy(page, url, cases, mobile, values.screenshot);
      await checkAnswerKeys(page, fixture);
      await checkPracticeSpeed(page, fixture);
      console.log("Navigation, study sessions, and video preferences passed");
      await checkOffline(page, fixture);
      await checkQuickFeedback(page, fixture);
      await checkQuickOffline(page, fixture);
      console.log("Quick feedback, automatic progression, and offline scoring passed");
      await checkAdmin(page, fixture);
      console.log("Offline packages, synchronization, and editorial checks passed");
      await checkFailures(page, fixture);
      await checkExamVideo(page, fixture);
      await page.goto(url + "/#/statystyki");
      await expect(page.getByRole("heading", { name: "Historia egzaminów" })).toBeVisible();
      await page.goto(url + "/#/egzamin");
      await page.locator("#begin-exam").click();
      await expect(page.locator(".session-type")).toContainText("Egzamin próbny");
      await expect(page.locator(".session-progress")).toContainText("1 z 32");
      await expect(page.locator(".feedback")).toHaveCount(0);
      await page.locator("#finish").click();
      await expect(page.getByRole("heading", { name: "Wynik egzaminu" })).toBeVisible();
      await page.goto(url + "/#/zrodla");
      await expect(page.getByRole("heading", { name: "Opracowanie autorskie" })).toBeVisible();
      await checkClearSessions(context, fixture);
      await checkStudyHints(browser, fixture, mobile);
    }
    assert.deepEqual(errors, []);
    console.log(values.browser + " end-to-end checks passed");
  } finally {
    await browser.close();
  }
});
