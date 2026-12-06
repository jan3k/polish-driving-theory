import assert from "node:assert/strict";
import { expect } from "@playwright/test";

async function configure(page, url, hints) {
  await page.goto(url + "/#/kreator");
  const toggle = page.getByRole("checkbox", { name: /Podpowiedź po 15 sekundach/i });
  await expect(toggle).not.toBeChecked();
  await page.locator("select[name=media]").selectOption("none");
  await page.locator("select[name=kind]").selectOption("ABC");
  await page.locator("select[name=order]").selectOption("ordered");
  await page.locator("select[name=count]").selectOption("10");
  if (hints) await toggle.check();
  await expect(page.locator("#launch")).toBeEnabled();
}

async function waitForHint(page, hint) {
  await expect(hint).toBeHidden();
  await page.clock.fastForward(13000);
  await expect(hint).toBeHidden();
  await page.clock.fastForward(2000);
  await expect(hint).toBeVisible();
}

export async function checkStudyHints(browser, { url, db }, mobile) {
  const context = await browser.newContext({
    locale: "pl-PL", isMobile: mobile, hasTouch: mobile,
    viewport: mobile ? { width: 390, height: 844 } : { width: 1440, height: 960 },
  });
  try {
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", error => errors.push(error.message));
    await page.clock.install();
    const hint = page.locator(".study-hint");
    const submit = page.locator("#submit-choice");
    await configure(page, url, false);
    await page.locator("#launch").click();
    await expect(submit).toBeDisabled();
    await page.clock.fastForward(16000);
    await expect(hint).toBeHidden();

    await configure(page, url, true);
    await page.getByText("Zapisane konfiguracje", { exact: true }).click();
    await page.locator("#preset input").fill("Zestaw z podpowiedziami");
    const saved = page.waitForResponse(r => r.url().endsWith("/api/presets") && r.request().method() === "POST");
    await page.getByRole("button", { name: "Zapisz konfigurację" }).click();
    assert.ok((await saved).ok());
    await page.reload();
    await page.getByText("Zapisane konfiguracje", { exact: true }).click();
    await page.getByRole("button", { name: "Zestaw z podpowiedziami", exact: true }).click();
    await expect(page.locator('[name="autoHints"]')).toBeChecked();
    await page.locator("#launch").click();
    await expect(submit).toBeDisabled();
    const id = page.url().split("/").at(-1);
    const attempts = db.prepare("SELECT hinted FROM study_attempt WHERE sid=? ORDER BY pos");
    await waitForHint(page, hint);
    const session = await (await page.request.get(url + "/api/sessions/" + id)).json();
    assert.ok(session.question.hint);
    await expect(hint).toContainText(session.question.hint);
    await expect(submit).toBeDisabled();
    assert.deepEqual(attempts.all(id), []);
    await page.reload();
    await expect(hint).toBeVisible();
    await page.keyboard.press("a");
    await expect(page.locator(".feedback")).toBeVisible();
    await expect(hint).toBeHidden();
    await page.locator("#next-question").click();
    const first = page.locator("[data-choice]").first();
    await first.click();
    await expect(first).toHaveAttribute("aria-pressed", "true");
    await page.clock.fastForward(16000);
    await expect(hint).toBeHidden();
    await submit.click();
    await expect(page.locator(".feedback")).toBeVisible();
    assert.deepEqual(attempts.all(id).map(row => row.hinted), [1, 0]);

    await configure(page, url, true);
    await page.locator("#prepare").click();
    await page.locator("#download-pack").click();
    await page.getByRole("link", { name: "Otwórz pakiety offline" }).click();
    await context.setOffline(true);
    await page.getByRole("link", { name: "Ucz się", exact: true }).click();
    const localSubmit = page.locator("#local-submit");
    await expect(localSubmit).toBeDisabled();
    await waitForHint(page, hint);
    await expect(localSubmit).toBeDisabled();
    const offlineHints = db.prepare("SELECT COUNT(*) AS n FROM study_attempt WHERE mode='offline' AND hinted=1");
    const before = offlineHints.get().n;
    await page.keyboard.press("b");
    await expect(page.locator("#local-feedback .feedback")).toBeVisible();
    await expect(hint).toBeHidden();
    await context.setOffline(false);
    await page.goto(url + "/#/offline");
    await page.locator("#sync").click();
    await expect.poll(() => offlineHints.get().n).toBe(before + 1);

    const exam = await (await page.request.post(url + "/api/sessions", { data: { mode: "exam", autoHints: true } })).json();
    assert.ok(!exam.question.hint);
    await page.goto(url + "/#/sesja/" + exam.id);
    await expect(page.locator(".session-type")).toContainText("Egzamin próbny");
    await page.clock.fastForward(16000);
    await expect(hint).toBeHidden();
    assert.deepEqual(errors, []);
  } finally {
    await context.close();
  }
}
